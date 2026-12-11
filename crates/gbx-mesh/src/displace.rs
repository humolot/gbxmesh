//! Deslocar vértice por ruído: pedra, tronco, terreno rugoso, casca.
//!
//! O que esta operação resolve é a variação que nenhuma primitiva tem. Uma
//! esfera é uma esfera; uma esfera deslocada por ruído é um matacão. É o passo
//! que separa "forma" de "objeto".
//!
//! E tem uma armadilha que não perdoa: **vértice coincidente precisa andar
//! junto**. Malha de face viva guarda três vértices por triângulo na mesma
//! posição, cada um com sua normal. Deslocar cada um pela PRÓPRIA normal
//! rasga a malha em todas as quinas — o mesmo erro que rasgou o personagem na
//! fase 7, pela mesma causa. Aqui a direção é decidida por POSIÇÃO, uma só por
//! lugar, e todos os vértices daquele lugar recebem o mesmo empurrão.

use crate::Mesh;
use gbx_core::math::{Axis, V3};
use gbx_core::noise::Fbm;
use serde_json::{json, Value};

/// Para onde o vértice anda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Along {
    /// Pela normal média daquela posição. É o caso geral.
    Normal,
    /// Para fora do centro da malha. Serve quando a normal é ruim — malha
    /// aberta, casca fina — e para matacão, onde o resultado é mais redondo.
    Radial,
    /// Só num eixo: onda no chão, veio na parede.
    Axis(Axis),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaceOptions {
    /// Quanto desloca, em metros, no pico do ruído.
    pub amplitude: f64,
    /// Frequência da primeira oitava, em ciclos por metro.
    pub frequency: f64,
    pub octaves: u32,
    pub gain: f64,
    pub lacunarity: f64,
    pub seed: i64,
    pub along: Along,
    /// Desloca o ruído para um lado: -1 só afunda, +1 só levanta, 0 os dois.
    ///
    /// Matacão quer `bias` positivo, porque pedra é feita de bossa e não de
    /// cratera; casca de árvore quer negativo, porque sulco é o que se vê.
    pub bias: f64,
}

impl Default for DisplaceOptions {
    fn default() -> Self {
        Self {
            amplitude: 0.1,
            frequency: 1.0,
            octaves: 3,
            gain: 0.5,
            lacunarity: 2.0,
            seed: 1,
            along: Along::Normal,
            bias: 0.0,
        }
    }
}

/// O que o deslocamento conta de si.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplaceReport {
    pub vertices: usize,
    /// Posições distintas. Bem menor que `vertices` é malha de face viva, e é
    /// exatamente o caso em que deslocar por normal própria rasgaria.
    pub groups: usize,
    pub max_move: f64,
    pub mean_move: f64,
    /// Comprimento mediano de aresta, antes.
    pub median_edge: f64,
    /// `max_move` sobre `median_edge`.
    ///
    /// Acima de uns 0,7 a superfície começa a dobrar sobre si mesma: o
    /// deslocamento passou a ser maior que o detalhe que a malha consegue
    /// representar. O remédio é malha mais fina ou amplitude menor — e o
    /// número diz qual dos dois está faltando.
    pub move_vs_edge: f64,
}

impl DisplaceReport {
    pub fn to_json(&self) -> Value {
        let r = |v: f64| (v * 100_000.0).round() / 100_000.0;
        json!({
            "vertices": self.vertices,
            "groups": self.groups,
            "max_move": r(self.max_move),
            "mean_move": r(self.mean_move),
            "median_edge": r(self.median_edge),
            "move_vs_edge": r(self.move_vs_edge),
        })
    }
}

/// Chave de posição para agrupar coincidentes.
///
/// Quantiza em um décimo de milímetro. Comparar `f32` exato funcionaria para
/// vértices nascidos iguais, mas não para os que passaram por transformação
/// diferente e chegaram ao mesmo lugar com o último bit distinto — e é
/// justamente aí que a rachadura apareceria.
fn chave(p: V3) -> (i64, i64, i64) {
    let q = |v: f64| (v * 10_000.0).round() as i64;
    (q(p.x), q(p.y), q(p.z))
}

pub fn displace(m: &Mesh, o: &DisplaceOptions) -> (Mesh, DisplaceReport) {
    let n = m.vertex_count();
    let mut report = DisplaceReport {
        vertices: n,
        ..Default::default()
    };
    if n == 0 || o.amplitude == 0.0 {
        return (m.clone(), report);
    }

    let pos: Vec<V3> = (0..n).map(|i| m.vertex(i)).collect();
    let centro = m.bounds().map(|b| b.center()).unwrap_or(V3::ZERO);

    // Normal média por POSIÇÃO, não por vértice.
    let mut grupos: std::collections::HashMap<(i64, i64, i64), (V3, usize)> = Default::default();
    let normais = m.normals();
    for (i, p) in pos.iter().enumerate() {
        let nrm = match normais {
            Some(ns) => V3::new(ns[i][0] as f64, ns[i][1] as f64, ns[i][2] as f64),
            None => V3::ZERO,
        };
        let e = grupos.entry(chave(*p)).or_insert((V3::ZERO, 0));
        e.0 += nrm;
        e.1 += 1;
    }
    // Sem fluxo de normal, a normal vem das faces.
    if normais.is_none() {
        for t in 0..m.triangle_count() {
            let idx = m.tri_indices(t);
            let c = m.tri_cross(t);
            for k in idx {
                let e = grupos
                    .entry(chave(pos[k as usize]))
                    .or_insert((V3::ZERO, 0));
                e.0 += c;
            }
        }
    }
    report.groups = grupos.len();

    // Aresta mediana, para o relatório saber dizer se o deslocamento cabe.
    let mut arestas: Vec<f64> = Vec::with_capacity(m.triangle_count() * 3);
    for t in 0..m.triangle_count() {
        let [a, b, c] = m.tri(t);
        arestas.push((b - a).length());
        arestas.push((c - b).length());
        arestas.push((a - c).length());
    }
    if !arestas.is_empty() {
        arestas.sort_by(|a, b| a.partial_cmp(b).unwrap());
        report.median_edge = arestas[arestas.len() / 2];
    }

    let fbm = Fbm::default()
        .octaves(o.octaves.clamp(1, 8))
        .frequency(o.frequency.max(1e-6))
        .gain(o.gain.clamp(0.05, 0.95))
        .lacunarity(o.lacunarity.clamp(1.1, 4.0));

    // Deslocamento por POSIÇÃO: calculado uma vez por lugar e aplicado a todos
    // os vértices que moram nele.
    let mut passo: std::collections::HashMap<(i64, i64, i64), V3> = Default::default();
    for (k, (soma, _)) in &grupos {
        let p = V3::new(
            k.0 as f64 / 10_000.0,
            k.1 as f64 / 10_000.0,
            k.2 as f64 / 10_000.0,
        );
        let dir = match o.along {
            Along::Axis(a) => a.unit(),
            Along::Radial => {
                let d = p - centro;
                if d.length() > 1e-9 {
                    d.normalize()
                } else {
                    V3::Y
                }
            }
            Along::Normal => {
                if soma.length() > 1e-9 {
                    soma.normalize()
                } else {
                    let d = p - centro;
                    if d.length() > 1e-9 {
                        d.normalize()
                    } else {
                        V3::Y
                    }
                }
            }
        };
        // `at3` devolve mais ou menos -1 a 1. O viés empurra a faixa para um
        // lado sem estourar a amplitude pedida.
        let v = fbm.at3(p.x, p.y, p.z, o.seed).clamp(-1.0, 1.0);
        let b = o.bias.clamp(-1.0, 1.0);
        let v = (v * (1.0 - b.abs()) + b).clamp(-1.0, 1.0);
        passo.insert(*k, dir * (v * o.amplitude));
    }

    let mut soma_mov = 0.0;
    let novas: Vec<V3> = pos
        .iter()
        .map(|p| {
            let d = passo.get(&chave(*p)).copied().unwrap_or(V3::ZERO);
            let l = d.length();
            soma_mov += l;
            report.max_move = report.max_move.max(l);
            *p + d
        })
        .collect();
    report.mean_move = soma_mov / n as f64;
    report.move_vs_edge = if report.median_edge > 1e-12 {
        report.max_move / report.median_edge
    } else {
        0.0
    };

    (m.clone().with_positions(&novas), report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims;
    use gbx_core::Srgb;

    fn opts() -> DisplaceOptions {
        DisplaceOptions {
            amplitude: 0.12,
            frequency: 2.0,
            seed: 3,
            ..Default::default()
        }
    }

    #[test]
    fn a_flat_shaded_mesh_does_not_crack() {
        // ESTE é o teste. Malha de face viva guarda vários vértices na mesma
        // posição, cada um com sua normal. Deslocar cada um pela própria
        // normal abre a malha em todas as quinas — e a esfera vira estilhaço
        // sem que nada reclame.
        let m = prims::sphere(0.5, 24, 14, Srgb::WHITE).with_flat_normals();
        let antes = m.topology();
        assert!(antes.is_closed(), "a esfera de partida já estava aberta");
        assert!(
            antes.positions < m.vertex_count(),
            "o teste precisa de malha com vértice coincidente, e esta não tem"
        );

        let (d, r) = displace(&m, &opts());
        let depois = d.topology();
        assert!(
            depois.is_closed(),
            "a malha rachou: {} bordas abertas, {} não-manifold",
            depois.open_edges,
            depois.nonmanifold_edges
        );
        assert_eq!(
            depois.positions, antes.positions,
            "posições coincidentes se separaram: {} viraram {}",
            antes.positions, depois.positions
        );
        assert_eq!(r.groups, antes.positions);
        assert!(r.max_move > 0.0);
    }

    #[test]
    fn the_same_seed_gives_the_same_shape() {
        let m = prims::icosphere(0.5, 2, Srgb::WHITE);
        let (a, _) = displace(&m, &opts());
        let (b, _) = displace(&m, &opts());
        assert_eq!(a.positions(), b.positions());
        let (c, _) = displace(
            &m,
            &DisplaceOptions {
                seed: 4,
                ..opts()
            },
        );
        assert_ne!(a.positions(), c.positions(), "a semente não mudou nada");
    }

    #[test]
    fn zero_amplitude_changes_nothing() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let (d, r) = displace(
            &m,
            &DisplaceOptions {
                amplitude: 0.0,
                ..opts()
            },
        );
        assert_eq!(d.positions(), m.positions());
        assert_eq!(r.max_move, 0.0);
    }

    #[test]
    fn the_report_says_when_the_surface_is_about_to_fold() {
        // Deslocamento maior que a aresta local não é detalhe: é a superfície
        // dobrando sobre si. O número tem que acusar isso antes do olho.
        let m = prims::icosphere(0.5, 1, Srgb::WHITE);
        let (_, calmo) = displace(
            &m,
            &DisplaceOptions {
                amplitude: 0.02,
                ..opts()
            },
        );
        let (_, bravo) = displace(
            &m,
            &DisplaceOptions {
                amplitude: 0.6,
                ..opts()
            },
        );
        assert!(calmo.move_vs_edge < 0.3, "{}", calmo.move_vs_edge);
        assert!(bravo.move_vs_edge > 1.0, "{}", bravo.move_vs_edge);
        assert!(bravo.median_edge > 0.0);
    }

    #[test]
    fn bias_pushes_the_noise_to_one_side() {
        // Matacão é feito de bossa, não de cratera: com viés positivo nenhum
        // vértice pode entrar para dentro da forma de partida.
        let m = prims::icosphere(0.5, 2, Srgb::WHITE);
        let o = DisplaceOptions {
            amplitude: 0.1,
            bias: 1.0,
            along: Along::Radial,
            ..opts()
        };
        let (d, _) = displace(&m, &o);
        for i in 0..m.vertex_count() {
            let antes = m.vertex(i).length();
            let depois = d.vertex(i).length();
            assert!(
                depois >= antes - 1e-9,
                "com viés cheio o vértice afundou: {antes} para {depois}"
            );
        }
    }
}
