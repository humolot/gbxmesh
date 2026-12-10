//! Aleatoriedade determinística: PCG64 (XSL-RR 128/64) semeado por SplitMix64.
//!
//! # Por que fluxos nomeados
//!
//! Num gerador único e sequencial, inserir uma peça nova no meio do script
//! desloca todo o consumo seguinte: a árvore que estava ali vira outra árvore, e
//! a crítica da revisão anterior deixa de valer. O remédio é [`Rng::stream`]:
//! o fluxo é derivado de `(semente, rótulo)`, então `"braco.L"` recebe sempre a
//! mesma sequência, qualquer que seja a ordem das chamadas.
//!
//! Regra do motor: **um fluxo nomeado por peça**, nunca um gerador global
//! passado adiante.

/// Multiplicador do LCG de 128 bits do PCG (constante publicada do algoritmo).
const MULT: u128 = 0x2360_ED05_1FC6_5DA4_4385_DF64_9FCC_F645;

/// Mistura de 64 bits do SplitMix64, usada só para semear.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Hash estável de um rótulo, independente de `DefaultHasher` (que não é estável
/// entre versões do Rust e portanto não serve para reprodutibilidade).
fn label_hash(label: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325; // offset FNV-1a de 64 bits
    for b in label.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    // Finalizador para espalhar os bits altos, que o FNV deixa fracos.
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    h
}

/// Gerador PCG64. Clonar duplica o estado: as duas cópias seguem iguais.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u128,
    inc: u128,
}

impl Rng {
    /// Gerador a partir de uma semente.
    pub fn new(seed: u64) -> Rng {
        let mut s = seed;
        let w = [
            splitmix64(&mut s),
            splitmix64(&mut s),
            splitmix64(&mut s),
            splitmix64(&mut s),
        ];
        let initial = ((w[0] as u128) << 64) | w[1] as u128;
        let stream = ((w[2] as u128) << 64) | w[3] as u128;
        let inc = (stream << 1) | 1; // o incremento precisa ser ímpar
        let mut r = Rng {
            state: inc.wrapping_add(initial),
            inc,
        };
        r.step();
        r
    }

    /// Fluxo independente para `(seed, label)`.
    ///
    /// Estável: o mesmo par devolve sempre a mesma sequência, hoje e em outra
    /// plataforma, e não depende da ordem em que os fluxos são criados.
    pub fn stream(seed: u64, label: &str) -> Rng {
        Rng::new(seed ^ label_hash(label))
    }

    /// Sub-fluxo deste gerador, sem consumir nada dele.
    pub fn substream(&self, label: &str) -> Rng {
        Rng::new((self.state as u64) ^ label_hash(label))
    }

    #[inline]
    fn step(&mut self) {
        self.state = self.state.wrapping_mul(MULT).wrapping_add(self.inc);
    }

    /// Próximos 64 bits (XSL-RR: dobra o estado em 64 bits e rotaciona).
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let hi = (self.state >> 64) as u64;
        let lo = self.state as u64;
        (hi ^ lo).rotate_right((hi >> 58) as u32)
    }

    /// Inteiro uniforme em `0..limit`, sem viés (método de Lemire).
    ///
    /// # Panics
    /// Se `limit` for zero.
    pub fn below(&mut self, limit: u64) -> u64 {
        assert!(limit > 0, "below(0) não tem resultado possível");
        if limit.is_power_of_two() {
            return self.next_u64() & (limit - 1);
        }
        let threshold = limit.wrapping_neg() % limit;
        loop {
            let x = self.next_u64();
            let m = (x as u128) * (limit as u128);
            if (m as u64) >= threshold {
                return (m >> 64) as u64;
            }
        }
    }

    /// Uniforme em `[0, 1)`, com os 53 bits de mantissa do `f64`.
    #[inline]
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Uniforme em `[lo, hi)`. Aceita `lo > hi` trocando as pontas.
    #[inline]
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        lo + (hi - lo) * self.unit()
    }

    /// Inteiro uniforme em `lo..=hi`.
    pub fn int(&mut self, lo: i64, hi: i64) -> i64 {
        let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        lo + self.below((hi - lo + 1) as u64) as i64
    }

    /// Verdadeiro com probabilidade `p`.
    #[inline]
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    /// Sinal aleatório, `-1.0` ou `1.0`.
    #[inline]
    pub fn sign(&mut self) -> f64 {
        if self.next_u64() & 1 == 0 {
            -1.0
        } else {
            1.0
        }
    }

    /// Normal padrão (Box-Muller na forma polar).
    pub fn gauss(&mut self) -> f64 {
        loop {
            let u = self.range(-1.0, 1.0);
            let v = self.range(-1.0, 1.0);
            let s = u * u + v * v;
            if s > 0.0 && s < 1.0 {
                return u * (-2.0 * s.ln() / s).sqrt();
            }
        }
    }

    /// Um elemento qualquer. `None` para fatia vazia — nunca entra em pânico.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            return None;
        }
        Some(&items[self.below(items.len() as u64) as usize])
    }

    /// Índice sorteado por pesos. Pesos negativos contam como zero;
    /// devolve `None` se a soma não for positiva.
    pub fn weighted(&mut self, weights: &[f64]) -> Option<usize> {
        let total: f64 = weights.iter().map(|w| w.max(0.0)).sum();
        // `is_finite` cobre NaN e infinito: uma soma de pesos inválida não pode
        // virar um índice sorteado.
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let mut t = self.unit() * total;
        for (i, w) in weights.iter().enumerate() {
            t -= w.max(0.0);
            if t < 0.0 {
                return Some(i);
            }
        }
        Some(weights.len() - 1)
    }

    /// Embaralha no lugar (Fisher-Yates para trás).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let seq = |s| {
            let mut r = Rng::new(s);
            (0..16).map(|_| r.next_u64()).collect::<Vec<_>>()
        };
        assert_eq!(seq(42), seq(42));
        assert_ne!(seq(42), seq(43));
    }

    #[test]
    fn named_streams_do_not_depend_on_order() {
        let a = {
            let mut r = Rng::stream(7, "braco.L");
            (0..8).map(|_| r.next_u64()).collect::<Vec<_>>()
        };
        // criar outros fluxos antes não muda nada neste
        let _ = Rng::stream(7, "cabeca");
        let _ = Rng::stream(7, "perna.R");
        let b = {
            let mut r = Rng::stream(7, "braco.L");
            (0..8).map(|_| r.next_u64()).collect::<Vec<_>>()
        };
        assert_eq!(a, b);
        let c = {
            let mut r = Rng::stream(7, "braco.R");
            (0..8).map(|_| r.next_u64()).collect::<Vec<_>>()
        };
        assert_ne!(a, c, "rótulos diferentes dão fluxos diferentes");
    }

    #[test]
    fn ranges_are_respected() {
        let mut r = Rng::new(1);
        for _ in 0..10_000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u));
            assert!((-2.0..5.0).contains(&r.range(-2.0, 5.0)));
            assert!((3..=3).contains(&r.int(3, 3)));
            let i = r.int(-4, 4);
            assert!((-4..=4).contains(&i));
            assert!(r.below(1) == 0);
            assert!(r.below(7) < 7);
            assert!(r.below(8) < 8); // caminho de potência de dois
        }
        // Pontas trocadas valem o mesmo intervalo, não um intervalo vazio.
        for _ in 0..1_000 {
            assert!((1.0..5.0).contains(&r.range(5.0, 1.0)));
            assert!((-4..=4).contains(&r.int(4, -4)));
        }
    }

    #[test]
    fn below_is_roughly_uniform() {
        let mut r = Rng::new(99);
        let mut counts = [0u32; 7];
        for _ in 0..70_000 {
            counts[r.below(7) as usize] += 1;
        }
        // 10.000 esperados por célula; folga generosa para não ficar frágil.
        for c in counts {
            assert!((8_500..11_500).contains(&c), "distribuição torta: {counts:?}");
        }
    }

    #[test]
    fn pick_shuffle_weighted() {
        let mut r = Rng::new(3);
        assert_eq!(r.pick::<u8>(&[]), None);
        assert_eq!(r.pick(&[9]), Some(&9));
        let mut v: Vec<u32> = (0..32).collect();
        let before = v.clone();
        r.shuffle(&mut v);
        assert_ne!(v, before);
        v.sort_unstable();
        assert_eq!(v, before, "embaralhar não perde nem duplica elemento");
        assert_eq!(r.weighted(&[0.0, 0.0]), None);
        assert_eq!(r.weighted(&[]), None);
        assert_eq!(r.weighted(&[0.0, 1.0, 0.0]), Some(1));
        assert_eq!(r.weighted(&[-5.0, 1.0]), Some(1), "peso negativo conta como zero");
    }

    #[test]
    fn gauss_is_centered() {
        let mut r = Rng::new(11);
        let n = 20_000;
        let mean: f64 = (0..n).map(|_| r.gauss()).sum::<f64>() / n as f64;
        assert!(mean.abs() < 0.05, "média {mean}");
    }

    #[test]
    fn substream_does_not_consume_the_parent() {
        let mut r = Rng::new(5);
        let before = r.clone().next_u64();
        let _child = r.substream("detalhe");
        assert_eq!(r.next_u64(), before, "substream não avança o pai");
    }
}
