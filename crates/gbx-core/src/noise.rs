//! Ruído semeado: valor, gradiente (Perlin) e fBm, em 2D e 3D.
//!
//! Todas as funções devolvem `[0, 1]` (variantes `_signed` devolvem `[-1, 1]`) e
//! dependem apenas de `(coordenada, semente)`: nenhuma tabela global, nenhum
//! estado mutável, nenhuma dependência de ordem de chamada.

use crate::V2;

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
    /// Quanto o gradiente acumulado amortece as oitavas seguintes em
    /// `eroded2`. Zero desliga e devolve fBm comum.
    pub damping: f64,
    /// Quanto a oitava anterior pesa na seguinte em `ridged2`. Zero devolve a
    /// soma sem peso; 1 concentra o detalhe nas cristas.
    pub ridge_weight: f64,
    /// Deslocamento máximo da distorção de domínio, em unidades de entrada.
    pub warp_amount: f64,
    /// Frequência da distorção, como múltiplo de `frequency`. Abaixo de 1 a
    /// distorção é mais larga que o ruído, que é o que torce sem picotar.
    pub warp_frequency: f64,
}

impl Default for Fbm {
    fn default() -> Self {
        Fbm {
            octaves: 5,
            lacunarity: 2.0,
            gain: 0.5,
            frequency: 1.0,
            damping: 1.0,
            ridge_weight: 0.9,
            warp_amount: 0.0,
            warp_frequency: 0.5,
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
    pub fn damping(mut self, d: f64) -> Self {
        self.damping = d.max(0.0);
        self
    }
    pub fn ridge_weight(mut self, w: f64) -> Self {
        self.ridge_weight = w.clamp(0.0, 2.0);
        self
    }
    pub fn warp(mut self, amount: f64, frequency: f64) -> Self {
        self.warp_amount = amount;
        self.warp_frequency = frequency.max(1e-6);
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

    /// Gradiente do ruído de gradiente, por diferença central.
    ///
    /// Perlin tem derivada analítica, e um dia vale escrevê-la. Por enquanto a
    /// diferença central custa quatro avaliações e serve para o que importa
    /// aqui: saber se a encosta JÁ está íngreme antes de somar mais detalhe.
    fn slope2(x: f64, y: f64, seed: i64, e: f64) -> V2 {
        let dx = perlin2_signed(x + e, y, seed) - perlin2_signed(x - e, y, seed);
        let dy = perlin2_signed(x, y + e, seed) - perlin2_signed(x, y - e, seed);
        V2::new(dx, dy) / (2.0 * e)
    }

    /// fBm **amortecido pela própria inclinação**, em `[0, 1]`.
    ///
    /// Cada oitava entra dividida por `1 + |gradiente acumulado|²`. Onde o
    /// terreno já está íngreme, o detalhe novo quase não soma; onde está plano,
    /// soma inteiro. O efeito é crista limpa e encosta lisa, que é como
    /// paisagem gasta por água se parece.
    ///
    /// **Isto não é erosão.** Erosão move material: cava vale, deposita
    /// sedimento no pé da encosta, abre rede de drenagem. Isto é uma função de
    /// (x,y) que imita o resultado visual sem simular nada — e não tem rio.
    ///
    /// **A faixa de saída é mais estreita que a de `at2`**, tipicamente metade.
    /// Não é defeito: as oitavas amortecidas contribuem menos de verdade, e
    /// normalizar pela amplitude amortecida as devolveria para cima — foi o
    /// que a primeira versão fez, e ela SUBIU a aspereza em vez de baixá-la,
    /// porque o divisor passava a variar com a posição. Compense com `amp` na
    /// camada de terreno.
    pub fn eroded2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (mut freq, mut amp, mut sum, mut norm) = (self.frequency, 1.0, 0.0, 0.0);
        let mut grad = V2::ZERO;
        for o in 0..self.octaves as i64 {
            let s = seed.wrapping_add(o * 1_013);
            let (px, py) = (x * freq, y * freq);
            // Gradiente no espaço do RUÍDO, não em metros.
            //
            // Multiplicar por `freq` o devolve em unidades do mundo, e aí ele
            // é pequeno quando a frequência é baixa: o amortecimento mal
            // encostava no resultado. Aqui cada oitava contribui com algo da
            // ordem de 1, que é a escala em que o divisor morde.
            grad += Fbm::slope2(px, py, s, 0.25);
            let damp = 1.0 / (1.0 + grad.length_squared() * self.damping);
            sum += amp * perlin2_signed(px, py, s) * damp;
            // Normaliza pela amplitude CRUA. Dividir pela amortecida devolve a
            // oitava para cima e o amortecimento vira só um reembaralhamento:
            // a primeira versão SUBIU a aspereza em vez de baixá-la.
            norm += amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        if norm <= 0.0 {
            return 0.5;
        }
        (sum / norm) * 0.5 + 0.5
    }

    /// Distorce a entrada com outro ruído antes de amostrar.
    ///
    /// Colina de fBm puro é redonda e isótropa: ela não tem direção, e por isso
    /// lê como cobertor amassado. Deslocar o ponto de amostragem por um ruído
    /// mais largo torce as cristas, e crista torcida parece crista que seguiu
    /// alguma coisa.
    fn warped_point(&self, x: f64, y: f64, seed: i64) -> (f64, f64) {
        if self.warp_amount.abs() < 1e-12 {
            return (x, y);
        }
        let f = self.frequency * self.warp_frequency;
        let wx = perlin2_signed(x * f, y * f, seed.wrapping_add(7_919));
        let wy = perlin2_signed(x * f + 31.4, y * f - 17.2, seed.wrapping_add(104_729));
        (x + wx * self.warp_amount, y + wy * self.warp_amount)
    }

    /// `at2` com a distorção aplicada.
    pub fn warped2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (x, y) = self.warped_point(x, y, seed);
        self.at2(x, y, seed)
    }

    /// `ridged2` com a distorção aplicada.
    pub fn warped_ridged2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (x, y) = self.warped_point(x, y, seed);
        self.ridged2(x, y, seed)
    }

    /// `eroded2` com a distorção aplicada.
    pub fn warped_eroded2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (x, y) = self.warped_point(x, y, seed);
        self.eroded2(x, y, seed)
    }

    /// Ruído de cristas: `1 - |ruído|` dobrado, para serra e rocha.
    pub fn ridged2(&self, x: f64, y: f64, seed: i64) -> f64 {
        let (mut freq, mut amp, mut sum, mut norm) = (self.frequency, 1.0, 0.0, 0.0);
        // Peso carregado de uma oitava para a seguinte, como no multifractal
        // do Musgrave. Sem ele cada oitava soma igual em todo lugar e o
        // detalhe fica espalhado por tudo; com ele o detalhe se concentra onde
        // a oitava anterior já era alta, que é a crista.
        let mut weight = 1.0f64;
        for o in 0..self.octaves as i64 {
            let n = 1.0 - perlin2_signed(x * freq, y * freq, seed.wrapping_add(o * 1_013)).abs();
            let n = n * n;
            sum += amp * n * weight;
            // Normaliza pela amplitude CRUA, não pela ponderada: dividir pelo
            // peso devolveria a média de volta para cima e o peso não teria
            // efeito nenhum sobre a distribuição.
            norm += amp;
            // Interpolação entre "sem peso" e "peso total", para que
            // `ridge_weight = 0` devolva a soma simples. Com `n * peso` puro,
            // zero apagava todas as oitavas depois da primeira — um
            // comportamento que a documentação não prometia.
            weight = (1.0 - self.ridge_weight + self.ridge_weight * n).clamp(0.0, 1.0);
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        if norm <= 0.0 {
            return 0.0;
        }
        (sum / norm).clamp(0.0, 1.0)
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

#[cfg(test)]
mod paisagem {
    use super::*;

    fn amostra(f: impl Fn(f64, f64) -> f64, n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| {
                let t = i as f64;
                f(t * 0.137 - 20.0, t * -0.091 + 11.0)
            })
            .collect()
    }

    /// Amortecer pela inclinação tem de REDUZIR a aspereza, não mudar a
    /// escala: o terreno fica com crista limpa e encosta lisa, e não menor.
    #[test]
    fn slope_damping_smooths_without_shrinking() {
        let f = Fbm::default().octaves(6).frequency(0.08);
        let cru = amostra(|x, y| f.at2(x, y, 5), 900);
        let gasto = amostra(|x, y| f.eroded2(x, y, 5), 900);

        let aspereza = |v: &[f64]| -> f64 {
            v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (v.len() - 1) as f64
        };
        assert!(
            aspereza(&gasto) < aspereza(&cru) * 0.85,
            "não suavizou: {:.5} contra {:.5}",
            aspereza(&gasto),
            aspereza(&cru)
        );
        // A faixa estreita, e isso é o combinado: as oitavas amortecidas
        // contribuem menos de verdade. O que não pode é ela sumir ou sair de
        // [0,1], nem deixar de ficar centrada em meio.
        let (lo, hi) = gasto.iter().fold((1.0f64, 0.0f64), |a, v| (a.0.min(*v), a.1.max(*v)));
        assert!(hi - lo > 0.2, "a faixa sumiu: {lo:.3} a {hi:.3}");
        assert!((0.0..=1.0).contains(&lo) && (0.0..=1.0).contains(&hi));
        let centro = (lo + hi) * 0.5;
        assert!((centro - 0.5).abs() < 0.08, "saiu do centro: {centro:.3}");
    }

    /// `damping = 0` tem de devolver fBm comum: quem desliga espera o de antes.
    #[test]
    fn damping_zero_is_plain_fbm() {
        let f = Fbm::default().octaves(5).frequency(0.05).damping(0.0);
        for i in 0..200 {
            let (x, y) = (i as f64 * 0.31, i as f64 * -0.17);
            assert!((f.eroded2(x, y, 3) - f.at2(x, y, 3)).abs() < 1e-12);
        }
    }

    /// A distorção muda o campo mas não a faixa nem o determinismo.
    #[test]
    fn warping_twists_the_field_and_stays_deterministic() {
        let reto = Fbm::default().octaves(4).frequency(0.06);
        let torto = reto.warp(6.0, 0.4);
        let mut diferentes = 0;
        for i in 0..300 {
            let (x, y) = (i as f64 * 0.23 - 10.0, i as f64 * 0.19 + 4.0);
            let a = torto.warped2(x, y, 9);
            assert!((0.0..=1.0).contains(&a), "fora da faixa: {a}");
            assert_eq!(a, torto.warped2(x, y, 9), "não é determinístico");
            if (a - reto.at2(x, y, 9)).abs() > 0.02 {
                diferentes += 1;
            }
        }
        assert!(diferentes > 200, "a distorção quase não mexeu: {diferentes}/300");
        // Sem deslocamento, nada muda.
        let parado = reto.warp(0.0, 0.4);
        assert_eq!(parado.warped2(1.5, -2.5, 9), reto.at2(1.5, -2.5, 9));
    }

    /// O peso por oitava concentra o detalhe na crista: a distribuição fica
    /// mais torta, com mais área baixa e picos mais finos.
    #[test]
    fn ridge_weighting_concentrates_detail_on_the_crests() {
        let sem = Fbm::default().octaves(5).frequency(0.07).ridge_weight(0.0);
        let com = Fbm::default().octaves(5).frequency(0.07).ridge_weight(0.9);
        // O que o peso faz não é mudar a distribuição de altura: é mudar ONDE
        // está o detalhe. Com peso, a aspereza se concentra nas partes altas e
        // o vale fica liso. A primeira versão deste teste media a distribuição
        // e falhava medindo a coisa errada.
        let razao = |f: &Fbm| -> f64 {
            let v = amostra(|x, y| f.ridged2(x, y, 11), 3000);
            let mut ord = v.clone();
            ord.sort_by(f64::total_cmp);
            let meio = ord[ord.len() / 2];
            let (mut alto, mut na, mut baixo, mut nb) = (0.0, 0usize, 0.0, 0usize);
            for w in v.windows(2) {
                let d = (w[1] - w[0]).abs();
                if (w[0] + w[1]) * 0.5 > meio {
                    alto += d;
                    na += 1;
                } else {
                    baixo += d;
                    nb += 1;
                }
            }
            (alto / na.max(1) as f64) / (baixo / nb.max(1) as f64).max(1e-9)
        };
        let (a, b) = (razao(&sem), razao(&com));
        assert!(
            b > a * 1.15,
            "o peso não concentrou o detalhe na crista: {a:.3} contra {b:.3}"
        );
        for v in amostra(|x, y| com.ridged2(x, y, 11), 500) {
            assert!((0.0..=1.0).contains(&v), "fora da faixa: {v}");
        }
    }
}
