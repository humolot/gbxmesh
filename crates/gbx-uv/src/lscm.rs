//! Parametrização conforme por mínimos quadrados.
//!
//! # O que "conforme" quer dizer, e por que é a escolha certa aqui
//!
//! Uma parametrização conforme preserva **ângulo**, não área. Um hemisfério
//! desdobrado assim mantém o quadrado da textura quadrado em cima da superfície,
//! e paga esticando o tamanho perto da borda. A alternativa — preservar área —
//! mantém o tamanho e torce os ângulos, o que num mapa de textura aparece como
//! cisalhamento visível. Para asset, ângulo importa mais.
//!
//! Superfície que não é desenvolvível **não tem** parametrização sem distorção:
//! é teorema, não limitação de implementação. O trabalho é escolher onde a
//! distorção cai, e a segmentação em charts é quem faz isso.
//!
//! # O método
//!
//! Cada triângulo é achatado no próprio plano e vira duas equações lineares nas
//! coordenadas UV dos seus três vértices — as condições de Cauchy-Riemann
//! discretas. O sistema é resolvido por mínimos quadrados com dois vértices
//! fixados, que é o que tira a liberdade de rotação, translação e escala.

use gbx_core::{V2, V3};

use crate::solver::{least_squares, Sparse};

/// Resultado da parametrização de um chart.
#[derive(Clone, Debug)]
pub struct Param {
    pub uv: Vec<V2>,
    /// Iterações do solucionador e se convergiu.
    pub iterations: usize,
    pub converged: bool,
    /// Triângulos ignorados por serem degenerados.
    pub skipped: usize,
}

/// Achata um triângulo no próprio plano, com o primeiro vértice na origem.
fn flatten(a: V3, b: V3, c: V3) -> Option<[V2; 3]> {
    let e1 = b - a;
    let len = e1.length();
    if len < 1e-12 {
        return None;
    }
    let x = e1 / len;
    let e2 = c - a;
    let px = e2.dot(x);
    let py = (e2 - x * px).length();
    if py <= 1e-12 || py.is_nan() {
        return None; // colinear: área nula
    }
    Some([V2::ZERO, V2::new(len, 0.0), V2::new(px, py)])
}

/// Os dois vértices a fixar: os mais distantes entre si.
///
/// Fixar dois vizinhos daria um sistema tecnicamente resolvível e numericamente
/// péssimo — toda a malha pendurada numa aresta curta. Os extremos espalham o
/// erro.
fn pin_pair(positions: &[V3]) -> Option<(usize, usize)> {
    if positions.len() < 2 {
        return None;
    }
    let centroid = positions.iter().fold(V3::ZERO, |a, b| a + *b) / positions.len() as f64;
    let first = (0..positions.len())
        .max_by(|a, b| {
            (positions[*a] - centroid)
                .length_squared()
                .total_cmp(&(positions[*b] - centroid).length_squared())
        })?;
    let second = (0..positions.len())
        .filter(|i| *i != first)
        .max_by(|a, b| {
            (positions[*a] - positions[first])
                .length_squared()
                .total_cmp(&(positions[*b] - positions[first]).length_squared())
        })?;
    ((positions[second] - positions[first]).length() > 1e-9).then_some((first, second))
}

/// Desdobra um chart. `faces` indexa `positions`.
pub fn parameterize(positions: &[V3], faces: &[[u32; 3]]) -> Option<Param> {
    let n = positions.len();
    if n < 3 || faces.is_empty() {
        return None;
    }
    let (p0, p1) = pin_pair(positions)?;
    let span = (positions[p1] - positions[p0]).length();
    // Os fixados definem escala e orientação; o resto segue.
    let pinned = [(p0, V2::ZERO), (p1, V2::new(span, 0.0))];

    // Variáveis livres compactadas: u e v de cada vértice não fixado.
    let mut free_index = vec![usize::MAX; n];
    let mut free_count = 0;
    for (i, slot) in free_index.iter_mut().enumerate() {
        if i != p0 && i != p1 {
            *slot = free_count;
            free_count += 1;
        }
    }
    let unknowns = free_count * 2;
    if unknowns == 0 {
        // Chart com três vértices e dois fixados: resolve direto.
        let mut uv = vec![V2::ZERO; n];
        uv[p0] = pinned[0].1;
        uv[p1] = pinned[1].1;
        return Some(Param {
            uv,
            iterations: 0,
            converged: true,
            skipped: 0,
        });
    }

    let mut a = Sparse::new(unknowns);
    let mut b: Vec<f64> = Vec::with_capacity(faces.len() * 2);
    let mut skipped = 0usize;

    for f in faces {
        let idx = [f[0] as usize, f[1] as usize, f[2] as usize];
        if idx.iter().any(|i| *i >= n) {
            skipped += 1;
            continue;
        }
        let Some(local) = flatten(positions[idx[0]], positions[idx[1]], positions[idx[2]]) else {
            skipped += 1;
            continue;
        };
        let area = ((local[1].x - local[0].x) * (local[2].y - local[0].y)
            - (local[1].y - local[0].y) * (local[2].x - local[0].x))
            * 0.5;
        if area.abs() < 1e-14 {
            skipped += 1;
            continue;
        }
        // Peso 1/sqrt(2A): é o que torna a energia independente do tamanho do
        // triângulo, de modo que um triângulo grande não domine o resultado.
        let w = 1.0 / (2.0 * area.abs()).sqrt();
        // Coeficientes complexos de Lévy, por vértice.
        let coef: [(f64, f64); 3] = [
            (local[2].x - local[1].x, local[2].y - local[1].y),
            (local[0].x - local[2].x, local[0].y - local[2].y),
            (local[1].x - local[0].x, local[1].y - local[0].y),
        ];

        // Duas linhas reais por triângulo: parte real e parte imaginária do
        // produto complexo W·U.
        for real_part in [true, false] {
            let mut rhs = 0.0;
            for (k, &(wr, wi)) in coef.iter().enumerate() {
                let v = idx[k];
                // (u, v) recebem coeficientes trocados entre as duas linhas.
                let (cu, cv) = if real_part { (wr, -wi) } else { (wi, wr) };
                if free_index[v] == usize::MAX {
                    let fixed = if v == p0 { pinned[0].1 } else { pinned[1].1 };
                    rhs -= w * (cu * fixed.x + cv * fixed.y);
                } else {
                    a.push(free_index[v] * 2, w * cu);
                    a.push(free_index[v] * 2 + 1, w * cv);
                }
            }
            a.finish_row();
            b.push(rhs);
        }
    }
    if a.rows() == 0 {
        return None;
    }

    // Regularização mínima: não muda um sistema bem posto e salva um chart com
    // triângulo quase degenerado de devolver infinito.
    let (x, report) = least_squares(&a, &b, 1e-10, unknowns.max(64) * 4, 1e-10);

    let mut uv = vec![V2::ZERO; n];
    uv[p0] = pinned[0].1;
    uv[p1] = pinned[1].1;
    for i in 0..n {
        if free_index[i] != usize::MAX {
            uv[i] = V2::new(x[free_index[i] * 2], x[free_index[i] * 2 + 1]);
        }
    }
    if !uv.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return None;
    }

    // Orientação: se a maioria dos triângulos saiu espelhada, espelha tudo.
    // Um chart invertido faz a textura aparecer ao contrário na superfície.
    let flipped = faces
        .iter()
        .filter(|f| {
            let (a, b, c) = (
                uv[f[0] as usize],
                uv[f[1] as usize],
                uv[f[2] as usize],
            );
            (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) < 0.0
        })
        .count();
    if flipped * 2 > faces.len() {
        for p in uv.iter_mut() {
            p.y = -p.y;
        }
    }
    Some(Param {
        uv,
        iterations: report.iterations,
        converged: report.converged,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Razão entre o comprimento de uma aresta no UV e no espaço, normalizada
    /// pela mediana. Um desdobramento sem distorção dá tudo igual a 1.
    fn edge_ratios(positions: &[V3], faces: &[[u32; 3]], uv: &[V2]) -> Vec<f64> {
        let mut out = Vec::new();
        for f in faces {
            for k in 0..3 {
                let (i, j) = (f[k] as usize, f[(k + 1) % 3] as usize);
                let l3 = (positions[i] - positions[j]).length();
                let l2 = (uv[i] - uv[j]).length();
                if l3 > 1e-12 {
                    out.push(l2 / l3);
                }
            }
        }
        out
    }

    fn spread(v: &[f64]) -> f64 {
        let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = v.iter().cloned().fold(0.0, f64::max);
        if hi <= 0.0 {
            return 0.0;
        }
        (hi - lo) / hi
    }

    /// Malha plana `n × n` no plano XY.
    fn flat_grid(n: usize) -> (Vec<V3>, Vec<[u32; 3]>) {
        let mut p = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                p.push(V3::new(i as f64 / n as f64, j as f64 / n as f64, 0.0));
            }
        }
        let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        let mut f = Vec::new();
        for j in 0..n {
            for i in 0..n {
                f.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                f.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        (p, f)
    }

    #[test]
    fn a_flat_patch_unwraps_without_distortion() {
        // É o caso em que a resposta certa é conhecida: uma superfície plana é
        // desenvolvível, e uma parametrização conforme tem de achá-la exata.
        let (p, f) = flat_grid(4);
        let r = parameterize(&p, &f).expect("plano desdobra");
        assert_eq!(r.skipped, 0);
        let ratios = edge_ratios(&p, &f, &r.uv);
        assert!(
            spread(&ratios) < 0.01,
            "distorção num plano: dispersão {}",
            spread(&ratios)
        );
    }

    #[test]
    fn a_developable_strip_unwraps_almost_exactly() {
        // Faixa de cilindro: curva no espaço, desenvolvível no papel.
        let (segments, rows) = (12usize, 3usize);
        let mut p = Vec::new();
        for j in 0..=rows {
            for i in 0..=segments {
                let a = std::f64::consts::PI * i as f64 / segments as f64;
                p.push(V3::new(a.cos() * 0.5, j as f64 * 0.2, a.sin() * 0.5));
            }
        }
        let at = |i: usize, j: usize| (j * (segments + 1) + i) as u32;
        let mut f = Vec::new();
        for j in 0..rows {
            for i in 0..segments {
                f.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                f.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        let r = parameterize(&p, &f).expect("faixa desdobra");
        let ratios = edge_ratios(&p, &f, &r.uv);
        assert!(
            spread(&ratios) < 0.06,
            "faixa desenvolvível: dispersão {}",
            spread(&ratios)
        );
    }

    #[test]
    fn a_curved_patch_distorts_but_stays_finite() {
        // Calota esférica: NÃO é desenvolvível, então distorção é teorema, não
        // defeito. O que não pode é explodir.
        let n = 6usize;
        let mut p = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                let (theta, phi) = (u * 1.2 - 0.6, v * 1.2 - 0.6);
                p.push(V3::new(
                    theta.sin(),
                    phi.sin(),
                    (1.0 - theta.sin().powi(2) - phi.sin().powi(2)).max(0.1).sqrt(),
                ));
            }
        }
        let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        let mut f = Vec::new();
        for j in 0..n {
            for i in 0..n {
                f.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                f.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        let r = parameterize(&p, &f).expect("calota desdobra");
        assert!(r.uv.iter().all(|q| q.x.is_finite() && q.y.is_finite()));
        let ratios = edge_ratios(&p, &f, &r.uv);
        assert!(spread(&ratios) < 0.6, "dispersão {}", spread(&ratios));
        assert!(!ratios.is_empty());
    }

    #[test]
    fn the_result_is_not_mirrored() {
        // Um chart espelhado faz a textura aparecer ao contrário na superfície.
        let (p, f) = flat_grid(3);
        let r = parameterize(&p, &f).unwrap();
        let flipped = f
            .iter()
            .filter(|t| {
                let (a, b, c) = (r.uv[t[0] as usize], r.uv[t[1] as usize], r.uv[t[2] as usize]);
                (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) < 0.0
            })
            .count();
        assert!(flipped * 2 <= f.len(), "{flipped} de {} invertidos", f.len());
    }

    #[test]
    fn a_single_triangle_is_laid_out_directly() {
        let p = vec![V3::ZERO, V3::new(1.0, 0.0, 0.0), V3::new(0.0, 1.0, 0.0)];
        let f = vec![[0u32, 1, 2]];
        let r = parameterize(&p, &f).expect("um triângulo desdobra");
        let ratios = edge_ratios(&p, &f, &r.uv);
        assert!(spread(&ratios) < 1e-6, "{ratios:?}");
    }

    #[test]
    fn degenerate_input_is_rejected_or_skipped() {
        // Menos de três vértices, ou sem face: não há o que desdobrar.
        assert!(parameterize(&[V3::ZERO], &[]).is_none());
        assert!(parameterize(&[V3::ZERO, V3::X, V3::Y], &[]).is_none());
        // Todos no mesmo ponto: não há par para fixar.
        assert!(parameterize(&[V3::ZERO; 4], &[[0, 1, 2]]).is_none());
        // Triângulo colinear é ignorado, não derruba a malha.
        let p = vec![
            V3::ZERO,
            V3::new(1.0, 0.0, 0.0),
            V3::new(2.0, 0.0, 0.0),
            V3::new(0.0, 1.0, 0.0),
        ];
        let f = vec![[0u32, 1, 2], [0, 1, 3]];
        let r = parameterize(&p, &f).expect("sobra um triângulo bom");
        assert_eq!(r.skipped, 1, "o colinear tem de ser contado, não escondido");
    }

    #[test]
    fn the_solve_is_deterministic() {
        let (p, f) = flat_grid(5);
        let a = parameterize(&p, &f).unwrap();
        let b = parameterize(&p, &f).unwrap();
        for (x, y) in a.uv.iter().zip(&b.uv) {
            assert!((x.x - y.x).abs() < 1e-15 && (x.y - y.y).abs() < 1e-15);
        }
    }
}
