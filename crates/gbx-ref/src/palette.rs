//! Paleta a partir da imagem, por k-médias.
//!
//! As cores saem prontas para colar num `.gbx`. Agrupar em espaço **linear** e
//! não em sRGB não é preciosismo: em sRGB a média de duas cores escuras puxa
//! para o claro, e a paleta sai lavada.

use gbx_core::{color, Srgb};
use serde_json::{json, Value};

use crate::mask::{Mask, RefImage};

/// Uma cor da paleta, com quanto da imagem ela ocupa.
#[derive(Clone, Copy, Debug)]
pub struct Swatch {
    pub color: Srgb,
    pub share: f64,
}

/// Extrai `k` cores dos pixels cobertos pela máscara.
///
/// Determinístico: as sementes iniciais vêm do **ponto mais distante**, não de
/// sorteio nem de espaçamento regular sobre os pixels. Espaçamento regular
/// parece razoável e falha feio — os pixels chegam em ordem de linha, então numa
/// imagem de três faixas verticais as três sementes caem todas na primeira
/// faixa, e a paleta sai com uma cor só.
pub fn extract(img: &RefImage, mask: &Mask, k: usize) -> Vec<Swatch> {
    let k = k.clamp(1, 16);
    let mut samples: Vec<[f64; 3]> = Vec::new();
    for y in 0..img.height.min(mask.height) {
        for x in 0..img.width.min(mask.width) {
            if !mask.get(x, y) {
                continue;
            }
            let p = img.pixel(x, y);
            if p[3] < 128 {
                continue;
            }
            samples.push([
                color::to_linear(p[0] as f64 / 255.0),
                color::to_linear(p[1] as f64 / 255.0),
                color::to_linear(p[2] as f64 / 255.0),
            ]);
        }
    }
    if samples.is_empty() {
        return Vec::new();
    }
    // Semeadura pelo ponto mais distante: começa no primeiro e, a cada passo,
    // escolhe a amostra mais longe da semente mais próxima já escolhida.
    // Determinística e muito melhor espalhada que qualquer regra de índice.
    let mut centers: Vec<[f64; 3]> = vec![samples[0]];
    let mut nearest: Vec<f64> = samples.iter().map(|s| dist2(s, &samples[0])).collect();
    while centers.len() < k {
        let Some(far) = nearest
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
        else {
            break;
        };
        // Todas as amostras já coincidem com alguma semente: não há k cores.
        if nearest[far] <= 0.0 {
            break;
        }
        let pick = samples[far];
        centers.push(pick);
        for (i, s) in samples.iter().enumerate() {
            nearest[i] = nearest[i].min(dist2(s, &pick));
        }
    }
    let k = centers.len();

    let mut assign = vec![0usize; samples.len()];
    for _ in 0..24 {
        let mut moved = false;
        for (i, s) in samples.iter().enumerate() {
            let best = centers
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| dist2(s, a).total_cmp(&dist2(s, b)))
                .map(|(j, _)| j)
                .unwrap_or(0);
            if assign[i] != best {
                assign[i] = best;
                moved = true;
            }
        }
        let mut sums = vec![[0.0f64; 3]; k];
        let mut counts = vec![0usize; k];
        for (i, s) in samples.iter().enumerate() {
            let c = assign[i];
            counts[c] += 1;
            for ch in 0..3 {
                sums[c][ch] += s[ch];
            }
        }
        for j in 0..k {
            if counts[j] > 0 {
                for ch in 0..3 {
                    centers[j][ch] = sums[j][ch] / counts[j] as f64;
                }
            }
        }
        if !moved {
            break;
        }
    }

    let mut counts = vec![0usize; k];
    for a in &assign {
        counts[*a] += 1;
    }
    let total = samples.len() as f64;
    let mut out: Vec<Swatch> = (0..k)
        .filter(|j| counts[*j] > 0)
        .map(|j| Swatch {
            color: Srgb::rgb(
                color::to_srgb(centers[j][0]),
                color::to_srgb(centers[j][1]),
                color::to_srgb(centers[j][2]),
            ),
            share: counts[j] as f64 / total,
        })
        .collect();
    // Da cor mais presente para a menos: é a ordem em que alguém escreveria a
    // paleta à mão.
    out.sort_by(|a, b| b.share.total_cmp(&a.share));
    out
}

/// A paleta escrita como linhas `.gbx`, prontas para colar.
pub fn to_gbx(swatches: &[Swatch], prefix: &str) -> String {
    swatches
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let b = s.color.to_rgba8().0;
            format!(
                "palette {prefix}{} #{:02X}{:02X}{:02X}   // {:.0}% of the image\n",
                i + 1,
                b[0],
                b[1],
                b[2],
                s.share * 100.0
            )
        })
        .collect()
}

pub fn to_json(swatches: &[Swatch]) -> Value {
    json!(swatches
        .iter()
        .map(|s| {
            let b = s.color.to_rgba8().0;
            json!({
                "hex": format!("#{:02X}{:02X}{:02X}", b[0], b[1], b[2]),
                "share": (s.share * 10_000.0).round() / 10_000.0,
            })
        })
        .collect::<Vec<_>>())
}

#[inline]
fn dist2(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}
