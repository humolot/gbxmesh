//! Cadeia de níveis de detalhe.
//!
//! # Como os níveis são escolhidos
//!
//! Cada nível recebe uma fração do orçamento do nível anterior, e cada um é
//! decimado **a partir do original**, não do nível acima. Decimar em cascata
//! acumula erro: o LOD 3 herdaria todos os colapsos ruins do LOD 1. Partindo
//! sempre do original, o erro de cada nível é só o dele.
//!
//! O custo é decimar `n` vezes em vez de uma. Vale: a decimação é barata perto
//! da malhagem do campo, e o cache do grafo guarda cada nível por conteúdo.
//!
//! # O desvio é reportado por nível
//!
//! Um nível que respeitou o orçamento mas destruiu a silhueta é pior que um que
//! ficou acima do orçamento. A decisão é de quem lê o relatório, não do motor.

use gbx_mesh::Mesh;
use gbx_par::prelude::*;

use crate::decimate::{decimate_parts, DecimateOptions, DecimateReport};
use crate::deviation::{measure, Deviation};

/// Um nível da cadeia.
#[derive(Clone, Debug)]
pub struct Level {
    /// Zero é o original.
    pub index: usize,
    pub mesh: Mesh,
    pub budget: usize,
    pub decimate: DecimateReport,
    pub deviation: Deviation,
}

/// Opções da cadeia.
#[derive(Clone, Debug)]
pub struct LodOptions {
    /// Fração do orçamento anterior em cada degrau. 0,5 corta pela metade.
    pub ratio: f64,
    /// Quantos níveis além do original.
    pub levels: usize,
    /// Orçamento do nível 1. `None` usa `ratio` sobre o original.
    pub base_budget: Option<usize>,
    /// Pontos amostrados por sentido na medição de desvio.
    pub deviation_samples: usize,
    pub decimate: DecimateOptions,
}

impl Default for LodOptions {
    fn default() -> Self {
        LodOptions {
            ratio: 0.5,
            levels: 3,
            base_budget: None,
            deviation_samples: 4_000,
            decimate: DecimateOptions::default(),
        }
    }
}

/// Gera a cadeia. O nível 0 é o original, sem decimação e com desvio zero.
pub fn chain(original: &Mesh, o: &LodOptions) -> Vec<Level> {
    let base = original.triangle_count();
    let mut out = vec![Level {
        index: 0,
        mesh: original.clone(),
        budget: base,
        decimate: DecimateReport {
            triangles_before: base,
            triangles_after: base,
            budget: base,
            budget_met: true,
            ..Default::default()
        },
        deviation: Deviation::default(),
    }];
    if original.is_empty() || o.levels == 0 {
        return out;
    }
    let ratio = o.ratio.clamp(0.05, 0.95);

    // Orçamentos de todos os níveis antes de decimar, para os níveis irem em
    // paralelo: cada um parte do original e não depende do anterior.
    let mut budgets = Vec::with_capacity(o.levels);
    let mut budget = o
        .base_budget
        .unwrap_or_else(|| (base as f64 * ratio).round() as usize);
    for _ in 0..o.levels {
        budgets.push(budget.max(4));
        budget = (budget as f64 * ratio).round() as usize;
    }

    let levels: Vec<Level> = budgets
        .par_iter()
        .enumerate()
        .map(|(i, &budget)| {
            let (mesh, decimate) = decimate_parts(original, budget, &o.decimate);
            let deviation = measure(original, &mesh, o.deviation_samples);
            Level {
                index: i + 1,
                mesh,
                budget,
                decimate,
                deviation,
            }
        })
        .collect();
    out.extend(levels);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn model() -> Mesh {
        prims::sphere(0.5, 64, 32, Srgb::hex(0x33406B)).named("bola")
    }

    #[test]
    fn the_chain_halves_and_level_zero_is_the_original() {
        let m = model();
        let levels = chain(&m, &LodOptions::default());
        assert_eq!(levels.len(), 4, "original mais três níveis");
        assert_eq!(levels[0].index, 0);
        assert_eq!(levels[0].mesh.hash(), m.hash(), "o nível 0 é intocado");
        assert_eq!(levels[0].deviation, Deviation::default());
        for w in levels.windows(2) {
            assert!(
                w[1].mesh.triangle_count() < w[0].mesh.triangle_count(),
                "nível {} não reduziu: {} contra {}",
                w[1].index,
                w[1].mesh.triangle_count(),
                w[0].mesh.triangle_count()
            );
            assert!(w[1].budget <= w[0].budget);
        }
    }

    #[test]
    fn deviation_grows_down_the_chain() {
        let levels = chain(&model(), &LodOptions::default());
        for w in levels.windows(2) {
            assert!(
                w[1].deviation.max >= w[0].deviation.max,
                "nível {}: desvio {} não cresceu de {}",
                w[1].index,
                w[1].deviation.max,
                w[0].deviation.max
            );
        }
        // Mesmo o último nível não pode destruir a forma de uma esfera de 0,5 m.
        assert!(levels.last().unwrap().deviation.max < 0.08);
    }

    #[test]
    fn every_level_stays_a_usable_surface() {
        for level in chain(&model(), &LodOptions::default()) {
            let t = level.mesh.topology();
            assert_eq!(t.open_edges, 0, "nível {}: {t:?}", level.index);
            assert_eq!(t.nonmanifold_edges, 0, "nível {}: {t:?}", level.index);
            assert_eq!(t.components, 1, "nível {}: {t:?}", level.index);
            assert!(level.mesh.volume() > 0.0, "nível {}", level.index);
            assert!(level.decimate.budget_met, "nível {}: {:?}", level.index, level.decimate);
        }
    }

    #[test]
    fn levels_do_not_cascade_their_error() {
        // Cada nível parte do original. Se fosse em cascata, o desvio do último
        // seria bem maior que o de uma decimação direta ao mesmo orçamento.
        let m = model();
        let levels = chain(&m, &LodOptions::default());
        let last = levels.last().unwrap();
        let direct = crate::decimate::decimate_parts(
            &m,
            last.budget,
            &DecimateOptions::default(),
        )
        .0;
        assert_eq!(
            direct.hash(),
            last.mesh.hash(),
            "o último nível tem de ser idêntico a decimar o original de uma vez"
        );
    }

    #[test]
    fn options_control_the_chain() {
        let m = model();
        let one = chain(&m, &LodOptions { levels: 1, ..Default::default() });
        assert_eq!(one.len(), 2);
        let none = chain(&m, &LodOptions { levels: 0, ..Default::default() });
        assert_eq!(none.len(), 1, "sem níveis sobra só o original");
        let explicit = chain(
            &m,
            &LodOptions {
                levels: 2,
                base_budget: Some(300),
                ..Default::default()
            },
        );
        assert_eq!(explicit[1].budget, 300);
        assert_eq!(explicit[2].budget, 150);
        // Razão fora de faixa é fixada, não entra em pânico nem gera cadeia infinita.
        let wild = chain(&m, &LodOptions { ratio: 0.0, levels: 2, ..Default::default() });
        assert_eq!(wild.len(), 3);
        assert!(wild[1].budget >= 4);
    }

    #[test]
    fn an_empty_mesh_gives_only_level_zero() {
        let levels = chain(&Mesh::empty(), &LodOptions::default());
        assert_eq!(levels.len(), 1);
        assert!(levels[0].mesh.is_empty());
    }

    #[test]
    fn the_chain_is_deterministic() {
        let m = model();
        let a = chain(&m, &LodOptions::default());
        let b = chain(&m, &LodOptions::default());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.mesh.hash(), y.mesh.hash(), "nível {}", x.index);
        }
    }
}
