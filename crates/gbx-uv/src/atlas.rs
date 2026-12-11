//! Empacotamento no atlas e as medidas que dizem se o desdobramento presta.
//!
//! # Densidade de texel uniforme é o objetivo, não o tamanho do atlas
//!
//! Cada chart é escalado para que a área no UV seja igual à área no espaço, em
//! metros. Com isso todos os charts recebem a mesma quantidade de texel por
//! metro quadrado, e a textura tem resolução uniforme sobre a peça inteira. Um
//! empacotamento que maximize ocupação sem isso produz um rosto com um quarto da
//! resolução da bota, e é o tipo de defeito que só aparece na textura pronta.
//!
//! # As três medidas que o portão cobra
//!
//! - **Distorção**: a razão entre os valores singulares do mapa de cada
//!   triângulo. Um vale conforme; quanto maior, mais cisalhado.
//! - **Sobreposição**: texels cobertos por mais de um triângulo. Qualquer
//!   sobreposição corrompe o baking, porque dois pedaços da superfície escrevem
//!   no mesmo lugar.
//! - **Densidade de texel**: texels por metro, com a dispersão entre charts.

use gbx_core::{V2, V3};
use serde_json::{json, Value};

/// Retângulo de um chart no atlas, em metros.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Empacota retângulos em prateleiras, num quadrado.
///
/// Prateleira é o algoritmo mais simples que não é ruim: ordena por altura e
/// enche linha a linha. Empacotamento ótimo é NP-difícil, e a diferença de
/// ocupação não paga a complexidade num atlas que já tem folga para a borda.
pub fn pack(sizes: &[(f64, f64)], padding: f64) -> Option<(Vec<Placement>, f64)> {
    if sizes.is_empty() {
        return None;
    }
    let total: f64 = sizes.iter().map(|(w, h)| (w + padding) * (h + padding)).sum();
    if total <= 0.0 || total.is_nan() {
        return None;
    }
    let widest = sizes
        .iter()
        .map(|(w, _)| w + padding)
        .fold(0.0f64, f64::max);
    let mut side = total.sqrt().max(widest) * 1.08;

    // Da mais alta para a mais baixa: é o que faz as prateleiras ficarem cheias.
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_unstable_by(|a, b| sizes[*b].1.total_cmp(&sizes[*a].1));

    for _ in 0..16 {
        let mut out = vec![
            Placement {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            };
            sizes.len()
        ];
        let (mut cursor_x, mut shelf_y, mut shelf_h) = (padding, padding, 0.0f64);
        let mut ok = true;
        for &i in &order {
            let (w, h) = sizes[i];
            if cursor_x + w + padding > side && cursor_x > padding {
                shelf_y += shelf_h + padding;
                cursor_x = padding;
                shelf_h = 0.0;
            }
            if shelf_y + h + padding > side {
                ok = false;
                break;
            }
            out[i] = Placement {
                x: cursor_x,
                y: shelf_y,
                width: w,
                height: h,
            };
            cursor_x += w + padding;
            shelf_h = shelf_h.max(h);
        }
        if ok {
            return Some((out, side));
        }
        side *= 1.18;
    }
    None
}

/// Valores singulares do mapa de um triângulo, do espaço para o UV.
///
/// Devolve `(maior, menor)`. A razão entre eles é a distorção de ângulo; o
/// produto é a razão de área.
pub fn singular_values(p: [V3; 3], uv: [V2; 3]) -> Option<(f64, f64)> {
    // Achata o triângulo no próprio plano para ter um domínio 2D.
    let e1 = p[1] - p[0];
    let len = e1.length();
    if len < 1e-12 {
        return None;
    }
    let x = e1 / len;
    let e2 = p[2] - p[0];
    let px = e2.dot(x);
    let py = (e2 - x * px).length();
    if py < 1e-12 {
        return None;
    }
    // Matriz do domínio: colunas (len, 0) e (px, py). Inversa explícita.
    let det = len * py;
    let inv = [[1.0 / len, -px / det], [0.0, 1.0 / py]];
    // Matriz do contradomínio: colunas (uv1-uv0) e (uv2-uv0).
    let d1 = uv[1] - uv[0];
    let d2 = uv[2] - uv[0];
    let m = [
        [
            d1.x * inv[0][0] + d2.x * inv[1][0],
            d1.x * inv[0][1] + d2.x * inv[1][1],
        ],
        [
            d1.y * inv[0][0] + d2.y * inv[1][0],
            d1.y * inv[0][1] + d2.y * inv[1][1],
        ],
    ];
    // Valores singulares de uma 2x2, pela forma fechada.
    let (a, b, c, d) = (m[0][0], m[0][1], m[1][0], m[1][1]);
    let e = (a + d) * 0.5;
    let f = (a - d) * 0.5;
    let g = (c + b) * 0.5;
    let h = (c - b) * 0.5;
    let q = (e * e + h * h).sqrt();
    let r = (f * f + g * g).sqrt();
    let s1 = q + r;
    let s2 = (q - r).abs();
    (s1.is_finite() && s2.is_finite()).then_some((s1, s2))
}

/// O que o desdobramento produziu.
#[derive(Clone, Debug)]
pub struct UvReport {
    pub charts: usize,
    pub atlas_side_m: f64,
    pub occupancy: f64,
    /// Razão entre valores singulares: 1 é conforme.
    pub stretch_mean: f64,
    pub stretch_max: f64,
    /// Texels por metro, na resolução declarada.
    pub texel_density_mean: f64,
    pub texel_density_min: f64,
    pub texel_density_max: f64,
    /// Dispersão da densidade entre as MÉDIAS de cada chart.
    ///
    /// Separada da dispersão por triângulo de propósito. A normalização de
    /// escala controla esta: todos os charts recebem a mesma resolução média.
    /// A outra é inerente ao método — um mapa conforme preserva ângulo e deixa
    /// a escala variar dentro do chart, e nenhum ajuste de empacotamento muda
    /// isso.
    pub chart_density_spread: f64,
    pub texture_size: usize,
    /// Folga efetiva entre charts, em texels, depois do empacotamento.
    pub padding_texels: f64,
    pub overlapping_texels: usize,
    pub covered_texels: usize,
    pub flipped_triangles: usize,
    pub skipped_triangles: usize,
    pub charts_not_converged: usize,
    /// Quantas tentativas de desdobramento foram precisas.
    pub attempts: usize,
    pub notes: Vec<String>,
}

impl UvReport {
    /// Fração dos texels cobertos que estão sobrepostos.
    pub fn overlap_fraction(&self) -> f64 {
        if self.covered_texels == 0 {
            return 0.0;
        }
        self.overlapping_texels as f64 / self.covered_texels as f64
    }

    /// Dispersão da densidade de texel entre charts.
    pub fn density_spread(&self) -> f64 {
        if self.texel_density_max <= 0.0 {
            return 0.0;
        }
        (self.texel_density_max - self.texel_density_min) / self.texel_density_max
    }

    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "charts": self.charts,
            "atlas_side_m": r(self.atlas_side_m),
            "occupancy": r(self.occupancy),
            "stretch": {
                "mean": r(self.stretch_mean),
                "max": r(self.stretch_max),
                "note": "the ratio between the singular values of each triangle's map; 1 is conformal",
            },
            "texel_density": {
                "texture_size": self.texture_size,
                "mean_per_m": r(self.texel_density_mean),
                "min_per_m": r(self.texel_density_min),
                "max_per_m": r(self.texel_density_max),
                "spread_per_triangle": r(self.density_spread()),
                "spread_between_charts": r(self.chart_density_spread),
                "note": "the spread BETWEEN CHARTS is what normalization controls; the spread \
PER TRIANGLE is inherent to a conformal map, which preserves angle and lets scale vary within \
the chart",
            },
            "padding_texels": r(self.padding_texels),
            "overlap": {
                "texels": self.overlapping_texels,
                "covered_texels": self.covered_texels,
                "fraction": r(self.overlap_fraction()),
                "note": "a texel covered by more than one triangle corrupts baking: two pieces \
of the surface write to the same place",
            },
            "flipped_triangles": self.flipped_triangles,
            "skipped_triangles": self.skipped_triangles,
            "charts_not_converged": self.charts_not_converged,
            "attempts": self.attempts,
            "notes": self.notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_fits_everything_without_overlapping() {
        let sizes: Vec<(f64, f64)> = (1..=12)
            .map(|i| (0.1 * i as f64, 0.07 * (13 - i) as f64))
            .collect();
        let (places, side) = pack(&sizes, 0.01).expect("cabe");
        for (i, p) in places.iter().enumerate() {
            assert!(p.x >= 0.0 && p.y >= 0.0, "{i}: {p:?}");
            assert!(p.x + p.width <= side + 1e-9, "{i} passa à direita");
            assert!(p.y + p.height <= side + 1e-9, "{i} passa embaixo");
        }
        // Nenhum par se sobrepõe.
        for i in 0..places.len() {
            for j in i + 1..places.len() {
                let (a, b) = (places[i], places[j]);
                let apart = a.x + a.width <= b.x + 1e-9
                    || b.x + b.width <= a.x + 1e-9
                    || a.y + a.height <= b.y + 1e-9
                    || b.y + b.height <= a.y + 1e-9;
                assert!(apart, "{i} e {j} se sobrepõem: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn packing_a_single_rectangle_is_tight_enough() {
        let (places, side) = pack(&[(1.0, 1.0)], 0.0).unwrap();
        assert!((1.0..1.3).contains(&side), "lado {side}");
        assert_eq!(places.len(), 1);
    }

    #[test]
    fn packing_rejects_nothing_to_pack() {
        assert!(pack(&[], 0.0).is_none());
        assert!(pack(&[(0.0, 0.0)], 0.0).is_none());
    }

    #[test]
    fn an_isometric_map_has_both_singular_values_at_one() {
        // Triângulo no plano XY mapeado para ele mesmo.
        let p = [V3::ZERO, V3::new(1.0, 0.0, 0.0), V3::new(0.0, 1.0, 0.0)];
        let uv = [V2::ZERO, V2::new(1.0, 0.0), V2::new(0.0, 1.0)];
        let (s1, s2) = singular_values(p, uv).unwrap();
        assert!((s1 - 1.0).abs() < 1e-9 && (s2 - 1.0).abs() < 1e-9, "{s1} {s2}");
    }

    #[test]
    fn a_uniform_scale_keeps_the_map_conformal() {
        let p = [V3::ZERO, V3::new(2.0, 0.0, 0.0), V3::new(0.0, 2.0, 0.0)];
        let uv = [V2::ZERO, V2::new(1.0, 0.0), V2::new(0.0, 1.0)];
        let (s1, s2) = singular_values(p, uv).unwrap();
        assert!((s1 / s2 - 1.0).abs() < 1e-9, "conforme: {s1} {s2}");
        assert!((s1 - 0.5).abs() < 1e-9, "escala {s1}");
    }

    #[test]
    fn stretching_one_axis_shows_up_as_distortion() {
        let p = [V3::ZERO, V3::new(1.0, 0.0, 0.0), V3::new(0.0, 1.0, 0.0)];
        let uv = [V2::ZERO, V2::new(3.0, 0.0), V2::new(0.0, 1.0)];
        let (s1, s2) = singular_values(p, uv).unwrap();
        assert!((s1 / s2 - 3.0).abs() < 1e-6, "esticou 3x: {s1} {s2}");
    }

    #[test]
    fn a_degenerate_triangle_has_no_singular_values() {
        let zero = [V3::ZERO; 3];
        let uv = [V2::ZERO, V2::new(1.0, 0.0), V2::new(0.0, 1.0)];
        assert!(singular_values(zero, uv).is_none());
        let colinear = [V3::ZERO, V3::new(1.0, 0.0, 0.0), V3::new(2.0, 0.0, 0.0)];
        assert!(singular_values(colinear, uv).is_none());
    }
}
