//! Ruído semeado: valor, gradiente (Perlin) e fBm, em 2D e 3D.
//!
//! Todas as funções devolvem `[0, 1]` (variantes `_signed` devolvem `[-1, 1]`) e
//! dependem apenas de `(coordenada, semente)`: nenhuma tabela global, nenhum
//! estado mutável, nenhuma dependência de ordem de chamada.

/// Hash inteiro de três coordenadas e uma semente, espalhado nos 64 bits.
#[inline]
fn hash3(x: i64, y: i64, z: i64, seed: i64) -> u64 {
    let mut h = (x as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ (seed as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 29;
    h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    h ^ (h >> 32)
}

/// Hash em `[0, 1)` de uma célula inteira. Útil para escolher variante por célula.
#[inline]
pub fn cell(x: i64, y: i64, z: i64, seed: i64) -> f64 {
    (hash3(x, y, z, seed) >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// Hash em `[0, 1)` de duas coordenadas.
#[inline]
pub fn cell2(x: i64, y: i64, seed: i64) -> f64 {
    cell(x, y, 0, seed)
}

/// Rampa de quinta ordem do Perlin melhorado: derivadas primeira e segunda nulas
/// nos nós, o que remove a quadriculação visível da rampa cúbica.
#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Ruído de valor 2D em `[0, 1]`.
pub fn value2(x: f64, y: f64, seed: i64) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ix, iy) = (ix as i64, iy as i64);
    let (ux, uy) = (fade(fx), fade(fy));
    let c = |dx, dy| cell(ix + dx, iy + dy, 0, seed);
    let a = c(0, 0) + (c(1, 0) - c(0, 0)) * ux;
    let b = c(0, 1) + (c(1, 1) - c(0, 1)) * ux;
    a + (b - a) * uy
}

/// Ruído de valor 3D em `[0, 1]`.
pub fn value3(x: f64, y: f64, z: f64, seed: i64) -> f64 {
    let (ix, iy, iz) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (x - ix, y - iy, z - iz);
    let (ix, iy, iz) = (ix as i64, iy as i64, iz as i64);
    let (ux, uy, uz) = (fade(fx), fade(fy), fade(fz));
    let c = |dx, dy, dz| cell(ix + dx, iy + dy, iz + dz, seed);
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), ux);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), ux);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), ux);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), ux);
    lerp(lerp(x00, x10, uy), lerp(x01, x11, uy), uz)
}

/// Gradiente 2D unitário escolhido por hash entre oito direções.
#[inline]
fn grad2(ix: i64, iy: i64, seed: i64, dx: f64, dy: f64) -> f64 {
    const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const G: [(f64, f64); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (D, D),
        (-D, D),
        (D, -D),
        (-D, -D),
    ];
    let (gx, gy) = G[(hash3(ix, iy, 0, seed) & 7) as usize];
    gx * dx + gy * dy
}

/// Ruído de gradiente (Perlin) 2D em `[-1, 1]`.
///
/// Comparado ao ruído de valor: sem viés de célula, cristas mais naturais. É o
/// que se usa para terreno; o de valor serve para dispersão e variação discreta.
pub fn perlin2_signed(x: f64, y: f64, seed: i64) -> f64 {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let (ix, iy) = (fx as i64, fy as i64);
    let (ux, uy) = (fade(tx), fade(ty));
    let n00 = grad2(ix, iy, seed, tx, ty);
    let n10 = grad2(ix + 1, iy, seed, tx - 1.0, ty);
    let n01 = grad2(ix, iy + 1, seed, tx, ty - 1.0);
    let n11 = grad2(ix + 1, iy + 1, seed, tx - 1.0, ty - 1.0);
    let a = n00 + (n10 - n00) * ux;
    let b = n01 + (n11 - n01) * ux;
    // O Perlin 2D fica em ±1/√2; normaliza para ±1.
    (a + (b - a) * uy) * std::f64::consts::SQRT_2
}

/// Ruído de gradiente 2D em `[0, 1]`.
#[inline]
pub fn perlin2(x: f64, y: f64, seed: i64) -> f64 {
    perlin2_signed(x, y, seed) * 0.5 + 0.5
}

/// Parâmetros de ruído fractal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fbm {
    /// Quantas camadas somar. 1 a 8 é a faixa útil.
    pub octaves: u32,
    /// Quanto a frequência cresce por camada. 2.0 é o padrão.
    pub lacunarity: f64,
    /// Quanto a amplitude cai por camada. 0.5 é o padrão.
    pub gain: f64,
    /// Frequência da primeira camada, em ciclos por metro.
    pub frequency: f64,
}

impl Default for Fbm {
    fn default() -> Self {
        Fbm {
            octaves: 5,
            lacunarity: 2.0,
            gain: 0.5,
            frequency: 1.0,
        }
    }
}

impl Fbm {
    pub fn octaves(mut self, n: u32) -> Self {
        self.octaves = n.clamp(1, 16);
        self
    }
    pub fn frequency(mut self, f: f64) -> Self {
        self.frequency = f;
        self
    }
    pub fn gain(mut self, g: f64) -> Self {
        self.gain = g;
        self
    }
    pub fn lacunarity(mut self, l: f64) -> Self {
        self.lacunarity = l;
        self
    }

    /// fBm de gradiente em `[0, 1]`. Normalizado pela soma das amplitudes, então
    /// mudar `octaves` não muda a faixa de saída.
    pub fn at2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (mut freq, mut amp, mut sum, mut norm) = (self.frequency, 1.0, 0.0, 0.0);
        for o in 0..self.octaves as i64 {
            sum += amp * perlin2_signed(x * freq, y * freq, seed.wrapping_add(o * 1_013));
            norm += amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        (sum / norm) * 0.5 + 0.5
    }

    /// fBm de valor 3D em `[0, 1]`. Mais barato que o de gradiente; serve para
    /// perturbar volume e escolher material.
    pub fn at3(&self, x: f64, y: f64, z: f64, seed: i64) -> f64 {
        let (mut freq, mut amp, mut sum, mut norm) = (self.frequency, 1.0, 0.0, 0.0);
        for o in 0..self.octaves as i64 {
            sum += amp * value3(x * freq, y * freq, z * freq, seed.wrapping_add(o * 1_013));
            norm += amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        sum / norm
    }

    /// Ruído de cristas: `1 - |ruído|` dobrado, para serra e rocha.
    pub fn ridged2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (mut freq, mut amp, mut sum, mut norm) = (self.frequency, 1.0, 0.0, 0.0);
        for o in 0..self.octaves as i64 {
            let n = 1.0 - perlin2_signed(x * freq, y * freq, seed.wrapping_add(o * 1_013)).abs();
            sum += amp * n * n;
            norm += amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        sum / norm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_in_range() {
        for i in 0..200 {
            let (x, y, z) = (i as f64 * 0.37, i as f64 * -0.11, i as f64 * 0.73);
            for (name, v) in [
                ("value2", value2(x, y, 5)),
                ("value3", value3(x, y, z, 5)),
                ("perlin2", perlin2(x, y, 5)),
                ("fbm2", Fbm::default().at2(x, y, 5)),
                ("fbm3", Fbm::default().at3(x, y, z, 5)),
                ("ridged", Fbm::default().ridged2(x, y, 5)),
                ("cell", cell2(i, -i, 5)),
            ] {
                assert!((0.0..=1.0).contains(&v), "{name} fora de faixa: {v}");
            }
            assert_eq!(value2(x, y, 5), value2(x, y, 5));
            assert!((-1.0..=1.0).contains(&perlin2_signed(x, y, 5)));
        }
    }

    #[test]
    fn seeds_decorrelate() {
        let a: Vec<f64> = (0..64).map(|i| value2(i as f64 * 0.3, 0.5, 1)).collect();
        let b: Vec<f64> = (0..64).map(|i| value2(i as f64 * 0.3, 0.5, 2)).collect();
        assert_ne!(a, b);
    }

    #[test]
    fn perlin_vanishes_on_the_lattice() {
        // Ruído de gradiente é zero nos nós inteiros; é o que o diferencia do de valor.
        for i in -4..4 {
            for j in -4..4 {
                assert!(perlin2_signed(i as f64, j as f64, 9).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn octave_count_does_not_shift_the_range() {
        let f = |n| Fbm::default().octaves(n);
        let sample = |n| {
            (0..400)
                .map(|i| f(n).at2(i as f64 * 0.13, i as f64 * 0.07, 3))
                .fold((1.0f64, 0.0f64), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (lo1, hi1) = sample(1);
        let (lo8, hi8) = sample(8);
        assert!(lo1 >= 0.0 && hi1 <= 1.0 && lo8 >= 0.0 && hi8 <= 1.0);
    }

    #[test]
    fn noise_is_continuous() {
        // Passos pequenos não podem produzir saltos grandes: é o que garante que
        // um terreno amostrado em grade não fique com degraus.
        let mut worst = 0.0f64;
        for i in 0..2_000 {
            let x = i as f64 * 0.001;
            let d = (perlin2(x + 0.001, 0.25, 4) - perlin2(x, 0.25, 4)).abs();
            worst = worst.max(d);
        }
        assert!(worst < 0.05, "salto máximo {worst}");
    }
}
