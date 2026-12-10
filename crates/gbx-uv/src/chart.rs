//! Segmentação em charts: onde cortar a casca para poder achatá-la.
//!
//! # Por que cortar
//!
//! Superfície que não é desenvolvível não tem parametrização sem distorção.
//! Como a distorção é inevitável, a escolha real é **onde** ela cai, e cortar é
//! o instrumento: cada corte troca distorção por uma costura. Charts demais dão
//! um atlas fragmentado e costura visível em todo canto; charts de menos dão
//! textura esticada.
//!
//! # O critério
//!
//! Crescimento por região a partir da face de maior área, aceitando o vizinho
//! enquanto a normal dele não se afastar demais da normal média do chart **e**
//! a aresta entre os dois não for uma quina viva. O primeiro critério mantém o
//! chart perto de plano; o segundo põe a costura exatamente onde a quina já
//! quebra a continuidade visual, que é onde ela menos aparece.

use std::collections::HashMap;

use gbx_core::V3;

/// Um chart: um conjunto conexo de faces.
#[derive(Clone, Debug)]
pub struct Chart {
    pub faces: Vec<u32>,
    /// Normal média, ponderada pela área.
    pub normal: V3,
    pub area: f64,
}

/// Como segmentar.
#[derive(Clone, Copy, Debug)]
pub struct ChartOptions {
    /// Ângulo máximo entre a normal da face e a média do chart, em graus.
    pub spread_degrees: f64,
    /// Ângulo entre faces vizinhas acima do qual a aresta é quina e vira costura.
    pub crease_degrees: f64,
    /// Teto de faces por chart. Chart gigante é lento de resolver e costuma
    /// distorcer; o teto também limita o pior caso do solucionador.
    pub max_faces: usize,
}

impl Default for ChartOptions {
    fn default() -> Self {
        ChartOptions {
            spread_degrees: 55.0,
            crease_degrees: 62.0,
            max_faces: 20_000,
        }
    }
}

/// Faces vizinhas por aresta compartilhada, sobre índices já soldados por posição.
pub fn face_adjacency(faces: &[[u32; 3]]) -> Vec<Vec<u32>> {
    let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(faces.len() * 2);
    for (fi, f) in faces.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (f[k], f[(k + 1) % 3]);
            let key = if a < b { (a, b) } else { (b, a) };
            by_edge.entry(key).or_default().push(fi as u32);
        }
    }
    let mut out = vec![Vec::new(); faces.len()];
    for group in by_edge.values() {
        for (i, &a) in group.iter().enumerate() {
            for &b in &group[i + 1..] {
                out[a as usize].push(b);
                out[b as usize].push(a);
            }
        }
    }
    // Ordena cada lista. A iteração de um `HashMap` não tem ordem estável, e
    // sem isto a ordem dos vizinhos muda entre execuções, o crescimento por
    // região pega faces em outra sequência, e os charts saem diferentes — mesma
    // geometria, atlas diferente, cache inútil.
    for list in out.iter_mut() {
        list.sort_unstable();
        list.dedup();
    }
    out
}

/// Divide as faces em charts.
pub fn segment(
    positions: &[V3],
    faces: &[[u32; 3]],
    o: &ChartOptions,
) -> Vec<Chart> {
    if faces.is_empty() {
        return Vec::new();
    }
    let cross: Vec<V3> = faces
        .iter()
        .map(|f| {
            let p = f.map(|i| positions[i as usize]);
            (p[1] - p[0]).cross(p[2] - p[0])
        })
        .collect();
    let areas: Vec<f64> = cross.iter().map(|c| c.length() * 0.5).collect();
    let normals: Vec<V3> = cross.iter().map(|c| c.normalize_or_zero()).collect();
    let adjacency = face_adjacency(faces);

    // Sementes da maior área para a menor: começar pela face grande dá chart
    // com orientação estável, em vez de um chart definido por um sliver.
    let mut order: Vec<u32> = (0..faces.len() as u32).collect();
    order.sort_unstable_by(|a, b| areas[*b as usize].total_cmp(&areas[*a as usize]));

    let spread_cos = o.spread_degrees.clamp(1.0, 179.0).to_radians().cos();
    let crease_cos = o.crease_degrees.clamp(1.0, 179.0).to_radians().cos();
    let cap = o.max_faces.max(1);

    let mut chart_of = vec![u32::MAX; faces.len()];
    let mut charts: Vec<Chart> = Vec::new();
    for seed in order {
        if chart_of[seed as usize] != u32::MAX {
            continue;
        }
        let id = charts.len() as u32;
        let mut members = vec![seed];
        chart_of[seed as usize] = id;
        // Acumulador da normal média: ponderado por área, para uma face grande
        // pesar mais que um sliver.
        let mut sum = normals[seed as usize] * areas[seed as usize];
        let mut area = areas[seed as usize];
        let mut queue = std::collections::VecDeque::from([seed]);

        while let Some(current) = queue.pop_front() {
            if members.len() >= cap {
                break;
            }
            let mean = sum.normalize_or_zero();
            for &next in &adjacency[current as usize] {
                if chart_of[next as usize] != u32::MAX || members.len() >= cap {
                    continue;
                }
                let n = normals[next as usize];
                if n == V3::ZERO {
                    continue; // face degenerada não entra em chart nenhum
                }
                // Quina viva entre as duas faces: a costura fica aqui.
                if normals[current as usize].dot(n) < crease_cos {
                    continue;
                }
                // E a face não pode fugir da orientação média do chart.
                if mean != V3::ZERO && mean.dot(n) < spread_cos {
                    continue;
                }
                chart_of[next as usize] = id;
                members.push(next);
                sum += n * areas[next as usize];
                area += areas[next as usize];
                queue.push_back(next);
            }
        }
        charts.push(Chart {
            faces: members,
            normal: sum.normalize_or_zero(),
            area,
        });
    }
    charts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cubo em faces planas, soldado por posição.
    fn cube() -> (Vec<V3>, Vec<[u32; 3]>) {
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let (groups, n) = gbx_mesh::weld::position_groups(&m, gbx_core::EPS_M);
        let mut positions = vec![V3::ZERO; n];
        for i in 0..m.vertex_count() {
            positions[groups[i] as usize] = m.vertex(i);
        }
        let faces = (0..m.triangle_count())
            .map(|t| m.tri_indices(t).map(|i| groups[i as usize]))
            .collect();
        (positions, faces)
    }

    #[test]
    fn a_cube_splits_into_its_six_faces() {
        // O caso em que a resposta certa é óbvia: cada lado é um chart.
        let (p, f) = cube();
        let charts = segment(&p, &f, &ChartOptions::default());
        assert_eq!(charts.len(), 6, "{} charts", charts.len());
        for c in &charts {
            assert_eq!(c.faces.len(), 2, "cada lado tem dois triângulos");
            assert!((c.area - 1.0).abs() < 1e-9, "área {}", c.area);
            // A normal média é um eixo.
            let axes = [c.normal.x.abs(), c.normal.y.abs(), c.normal.z.abs()];
            assert!(axes.iter().any(|a| (*a - 1.0).abs() < 1e-9), "{:?}", c.normal);
        }
        // Toda face entrou em exatamente um chart.
        let total: usize = charts.iter().map(|c| c.faces.len()).sum();
        assert_eq!(total, f.len());
    }

    #[test]
    fn a_smooth_sphere_makes_a_handful_of_charts() {
        let m = gbx_mesh::prims::icosphere(0.5, 3, gbx_core::Srgb::WHITE);
        let (groups, n) = gbx_mesh::weld::position_groups(&m, gbx_core::EPS_M);
        let mut p = vec![V3::ZERO; n];
        for i in 0..m.vertex_count() {
            p[groups[i] as usize] = m.vertex(i);
        }
        let f: Vec<[u32; 3]> = (0..m.triangle_count())
            .map(|t| m.tri_indices(t).map(|i| groups[i as usize]))
            .collect();
        let charts = segment(&p, &f, &ChartOptions::default());
        // Uma esfera não é desenvolvível: tem de virar vários charts, e poucos.
        assert!(charts.len() >= 4, "{} charts", charts.len());
        assert!(charts.len() <= 40, "{} charts; fragmentou demais", charts.len());
        let total: usize = charts.iter().map(|c| c.faces.len()).sum();
        assert_eq!(total, f.len(), "nenhuma face pode ficar de fora");
    }

    #[test]
    fn a_tighter_spread_makes_more_charts() {
        let (p, f) = {
            let m = gbx_mesh::prims::sphere(0.5, 24, 12, gbx_core::Srgb::WHITE);
            let (groups, n) = gbx_mesh::weld::position_groups(&m, gbx_core::EPS_M);
            let mut p = vec![V3::ZERO; n];
            for i in 0..m.vertex_count() {
                p[groups[i] as usize] = m.vertex(i);
            }
            let f: Vec<[u32; 3]> = (0..m.triangle_count())
                .map(|t| m.tri_indices(t).map(|i| groups[i as usize]))
                .collect();
            (p, f)
        };
        let loose = segment(&p, &f, &ChartOptions { spread_degrees: 80.0, ..Default::default() });
        let tight = segment(&p, &f, &ChartOptions { spread_degrees: 20.0, ..Default::default() });
        assert!(
            tight.len() > loose.len(),
            "apertado {} contra solto {}",
            tight.len(),
            loose.len()
        );
    }

    #[test]
    fn the_face_cap_is_respected() {
        let (p, f) = cube();
        let charts = segment(&p, &f, &ChartOptions { max_faces: 1, ..Default::default() });
        assert_eq!(charts.len(), f.len(), "um chart por face");
        assert!(charts.iter().all(|c| c.faces.len() == 1));
    }

    #[test]
    fn adjacency_finds_the_shared_edges() {
        let (_, f) = cube();
        let adj = face_adjacency(&f);
        assert_eq!(adj.len(), f.len());
        // Num cubo triangulado, cada triângulo faz fronteira com três outros.
        for (i, n) in adj.iter().enumerate() {
            assert_eq!(n.len(), 3, "face {i} tem {} vizinhos", n.len());
        }
    }

    #[test]
    fn segmentation_is_deterministic() {
        // A ordem de iteração de um `HashMap` não pode vazar para os charts.
        let (p, f) = cube();
        let first: Vec<Vec<u32>> = segment(&p, &f, &ChartOptions::default())
            .into_iter()
            .map(|c| c.faces)
            .collect();
        for _ in 0..5 {
            let again: Vec<Vec<u32>> = segment(&p, &f, &ChartOptions::default())
                .into_iter()
                .map(|c| c.faces)
                .collect();
            assert_eq!(again, first);
        }
    }

    #[test]
    fn empty_input_gives_no_charts() {
        assert!(segment(&[], &[], &ChartOptions::default()).is_empty());
        assert!(face_adjacency(&[]).is_empty());
    }
}
