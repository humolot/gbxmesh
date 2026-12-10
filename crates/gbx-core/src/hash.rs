//! Identidade de conteúdo: o endereço de tudo que o motor guarda em cache.
//!
//! O cache do grafo de operações é endereçado por conteúdo, então o hash precisa
//! ser *estável para sempre*: mudar a função de hash invalida todo cache em disco
//! de todo usuário. Daí a escolha de um hash criptográfico publicado (BLAKE3) e
//! não de um `Hasher` da biblioteca padrão, que não promete estabilidade entre
//! versões do Rust.
//!
//! Regras de quem alimenta um [`Hasher`]:
//!
//! - Float entra pelos **bits**, com `-0.0` normalizado para `0.0` — senão duas
//!   malhas idênticas recebem endereços diferentes.
//! - `NaN` entra num padrão único: qualquer `NaN` vira o mesmo endereço.
//! - Toda sequência entra com o **comprimento antes**, para que `["ab"]` e
//!   `["a", "b"]` não colidam.

use std::fmt;

/// Hash de 256 bits de um conteúdo.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Hexadecimal completo, 64 caracteres.
    pub fn hex(&self) -> String {
        let mut s = String::with_capacity(64);
        for b in self.0 {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    /// Prefixo curto para log, nome de arquivo e relatório.
    pub fn short(&self) -> String {
        self.hex()[..12].to_string()
    }

    /// Hash de um bloco de bytes.
    pub fn of(data: &[u8]) -> ContentHash {
        ContentHash(*blake3::hash(data).as_bytes())
    }

    /// Reconstrói a partir dos 32 bytes. Para ler um hash que foi gravado —
    /// não calcula nada, apenas embrulha.
    pub fn from_bytes(bytes: [u8; 32]) -> ContentHash {
        ContentHash(bytes)
    }
}

/// Mostra a forma curta: é a que aparece em log e em relatório.
impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.short())
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.short())
    }
}

/// Acumulador de hash com regras de canonicalização embutidas.
#[derive(Clone, Default)]
pub struct Hasher(blake3::Hasher);

impl Hasher {
    pub fn new() -> Hasher {
        Hasher(blake3::Hasher::new())
    }

    /// Hasher marcado por um domínio, para que o mesmo byte a byte em contextos
    /// diferentes não dê o mesmo endereço.
    pub fn with_domain(domain: &str) -> Hasher {
        let mut h = Hasher::new();
        h.str(domain);
        h
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.update(&(b.len() as u64).to_le_bytes());
        self.0.update(b);
        self
    }

    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.update(&[v]);
        self
    }

    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.update(&v.to_le_bytes());
        self
    }

    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.0.update(&v.to_le_bytes());
        self
    }

    pub fn usize(&mut self, v: usize) -> &mut Self {
        self.u64(v as u64)
    }

    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.0.update(&v.to_le_bytes());
        self
    }

    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v as u8)
    }

    /// `f64` canônico: `-0.0` vira `0.0`, todo `NaN` vira o mesmo padrão.
    pub fn f64(&mut self, v: f64) -> &mut Self {
        let bits = if v.is_nan() {
            f64::NAN.to_bits()
        } else if v == 0.0 {
            0f64.to_bits()
        } else {
            v.to_bits()
        };
        self.u64(bits)
    }

    /// `f32` canônico, pelas mesmas regras.
    pub fn f32(&mut self, v: f32) -> &mut Self {
        let bits = if v.is_nan() {
            f32::NAN.to_bits()
        } else if v == 0.0 {
            0f32.to_bits()
        } else {
            v.to_bits()
        };
        self.u32(bits)
    }

    pub fn f32s(&mut self, v: &[f32]) -> &mut Self {
        self.usize(v.len());
        for x in v {
            self.f32(*x);
        }
        self
    }

    pub fn f64s(&mut self, v: &[f64]) -> &mut Self {
        self.usize(v.len());
        for x in v {
            self.f64(*x);
        }
        self
    }

    pub fn u32s(&mut self, v: &[u32]) -> &mut Self {
        self.usize(v.len());
        for x in v {
            self.u32(*x);
        }
        self
    }

    /// Mistura um hash já calculado (para compor nó a partir das entradas).
    pub fn hash(&mut self, h: &ContentHash) -> &mut Self {
        self.0.update(h.bytes());
        self
    }

    pub fn finish(&self) -> ContentHash {
        ContentHash(*self.0.finalize().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_and_sensitive() {
        let h = |v: &[f32]| Hasher::new().f32s(v).finish();
        assert_eq!(h(&[1.0, 2.0]), h(&[1.0, 2.0]));
        assert_ne!(h(&[1.0, 2.0]), h(&[2.0, 1.0]));
        assert_ne!(h(&[1.0, 2.0]), h(&[1.0, 2.0, 0.0]));
    }

    #[test]
    fn negative_zero_is_zero() {
        assert_eq!(
            Hasher::new().f64(-0.0).finish(),
            Hasher::new().f64(0.0).finish()
        );
        assert_eq!(
            Hasher::new().f32(-0.0).finish(),
            Hasher::new().f32(0.0).finish()
        );
    }

    #[test]
    fn every_nan_hashes_the_same() {
        let a = Hasher::new().f64(f64::NAN).finish();
        let b = Hasher::new().f64(-f64::NAN).finish();
        let c = Hasher::new().f64(f64::from_bits(0x7FF8_0000_0000_0001)).finish();
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn length_prefix_prevents_collision() {
        let a = Hasher::new().str("ab").str("c").finish();
        let b = Hasher::new().str("a").str("bc").finish();
        assert_ne!(a, b, "concatenação ambígua colidiria sem o prefixo");
    }

    #[test]
    fn domains_separate() {
        assert_ne!(
            Hasher::with_domain("mesh").u32(7).finish(),
            Hasher::with_domain("field").u32(7).finish()
        );
    }

    #[test]
    fn display_is_short_hex() {
        let h = ContentHash::of(b"gbxmesh");
        assert_eq!(h.hex().len(), 64);
        assert_eq!(h.short().len(), 12);
        assert_eq!(h.to_string(), h.short());
        assert!(h.hex().starts_with(&h.short()));
        assert!(h.hex().chars().all(|c| c.is_ascii_hexdigit()));
    }
}
