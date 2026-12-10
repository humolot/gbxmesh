//! Cor: autoria em sRGB, armazenamento em 4 bytes, exportação em linear.
//!
//! # A cadeia
//!
//! Paleta é escrita em hexadecimal sRGB (`0x4A3528`), que é o que um olho
//! humano escolhe e o que um seletor de cor mostra. A malha guarda
//! [`Rgba8`] — quatro bytes por vértice em vez de doze. A exportação converte
//! para linear, porque é isso que `COLOR_0` do glTF significa.
//!
//! Misturar cor **em sRGB** escurece o meio do caminho; [`Srgb::mix`] converte
//! para linear, mistura e volta.

/// Cor de autoria em sRGB, componentes em `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Srgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

/// Cor armazenada: sRGB mais alfa, um byte por componente.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Rgba8(pub [u8; 4]);

/// sRGB (`0..=1`) para linear.
#[inline]
pub fn to_linear(c: f64) -> f64 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear para sRGB (`0..=1`).
#[inline]
pub fn to_srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

impl Srgb {
    pub const WHITE: Srgb = Srgb::rgb(1.0, 1.0, 1.0);
    pub const BLACK: Srgb = Srgb::rgb(0.0, 0.0, 0.0);
    /// Cinza neutro usado quando nenhuma cor foi declarada.
    pub const DEFAULT: Srgb = Srgb::rgb(0.8, 0.8, 0.8);

    pub const fn rgb(r: f64, g: f64, b: f64) -> Srgb {
        Srgb { r, g, b, a: 1.0 }
    }

    pub const fn rgba(r: f64, g: f64, b: f64, a: f64) -> Srgb {
        Srgb { r, g, b, a }
    }

    /// `0xRRGGBB`. Alfa opaco.
    pub fn hex(c: u32) -> Srgb {
        Srgb::rgb(
            ((c >> 16) & 0xFF) as f64 / 255.0,
            ((c >> 8) & 0xFF) as f64 / 255.0,
            (c & 0xFF) as f64 / 255.0,
        )
    }

    /// Aceita `#RGB`, `#RRGGBB` e `#RRGGBBAA`, com ou sem `#`.
    pub fn parse(s: &str) -> Option<Srgb> {
        let h = s.trim().trim_start_matches('#');
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        let nib = |i: usize| {
            u8::from_str_radix(&h[i..i + 1], 16)
                .ok()
                .map(|v| v * 17) // 0xA -> 0xAA
        };
        let q = |v: u8| v as f64 / 255.0;
        match h.len() {
            3 => Some(Srgb::rgb(q(nib(0)?), q(nib(1)?), q(nib(2)?))),
            6 => Some(Srgb::rgb(q(byte(0)?), q(byte(2)?), q(byte(4)?))),
            8 => Some(Srgb::rgba(
                q(byte(0)?),
                q(byte(2)?),
                q(byte(4)?),
                q(byte(6)?),
            )),
            _ => None,
        }
    }

    /// Fixa todos os componentes em `0..=1`.
    pub fn clamped(self) -> Srgb {
        Srgb {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: self.a.clamp(0.0, 1.0),
        }
    }

    /// Mistura **em espaço linear**, que é onde a mistura de luz acontece.
    pub fn mix(self, other: Srgb, t: f64) -> Srgb {
        let t = t.clamp(0.0, 1.0);
        let f = |a: f64, b: f64| to_srgb(to_linear(a) + (to_linear(b) - to_linear(a)) * t);
        Srgb {
            r: f(self.r, other.r),
            g: f(self.g, other.g),
            b: f(self.b, other.b),
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Multiplica a luminância em linear: `>1` clareia, `<1` escurece.
    pub fn scaled(self, k: f64) -> Srgb {
        let f = |c: f64| to_srgb((to_linear(c) * k).clamp(0.0, 1.0));
        Srgb {
            r: f(self.r),
            g: f(self.g),
            b: f(self.b),
            a: self.a,
        }
    }

    /// Luminância relativa (Rec. 709), em linear. Usada para checar contraste.
    pub fn luminance(self) -> f64 {
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    /// Razão de contraste WCAG entre duas cores, de 1.0 a 21.0.
    ///
    /// É o número por trás da regra de ofício "separe volumes vizinhos por cor":
    /// peças adjacentes com razão perto de 1 leem como um bloco só.
    pub fn contrast(self, other: Srgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    pub fn to_rgba8(self) -> Rgba8 {
        let q = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgba8([q(self.r), q(self.g), q(self.b), q(self.a)])
    }

    /// Para `COLOR_0` do glTF, que é linear.
    pub fn to_linear_f32(self) -> [f32; 4] {
        [
            to_linear(self.r) as f32,
            to_linear(self.g) as f32,
            to_linear(self.b) as f32,
            self.a as f32,
        ]
    }

    /// Linear em bytes normalizados: quatro bytes por vértice no arquivo.
    ///
    /// Em sombra profunda o passo de quantização é visível; quem precisa de
    /// gradiente escuro limpo exporta em 16 bits.
    pub fn to_linear_u8(self) -> [u8; 4] {
        let q = |c: f64| (to_linear(c).clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(self.r), q(self.g), q(self.b), (self.a.clamp(0.0, 1.0) * 255.0).round() as u8]
    }

    /// Linear em 16 bits normalizados, para quando 8 bits bandeiam.
    pub fn to_linear_u16(self) -> [u16; 4] {
        let q = |c: f64| (to_linear(c).clamp(0.0, 1.0) * 65_535.0).round() as u16;
        [
            q(self.r),
            q(self.g),
            q(self.b),
            (self.a.clamp(0.0, 1.0) * 65_535.0).round() as u16,
        ]
    }
}

impl From<u32> for Srgb {
    fn from(c: u32) -> Srgb {
        Srgb::hex(c)
    }
}

impl Rgba8 {
    pub const WHITE: Rgba8 = Rgba8([255, 255, 255, 255]);

    pub fn to_srgb(self) -> Srgb {
        let q = |v: u8| v as f64 / 255.0;
        Srgb::rgba(q(self.0[0]), q(self.0[1]), q(self.0[2]), q(self.0[3]))
    }

    #[inline]
    pub fn to_linear_u8(self) -> [u8; 4] {
        self.to_srgb().to_linear_u8()
    }
}

impl From<Srgb> for Rgba8 {
    fn from(c: Srgb) -> Rgba8 {
        c.to_rgba8()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn hex_and_parse() {
        assert_eq!(Srgb::hex(0xFF8000).to_rgba8(), Rgba8([255, 128, 0, 255]));
        assert_eq!(Srgb::parse("#ff8000"), Some(Srgb::hex(0xFF8000)));
        assert_eq!(Srgb::parse("ff8000"), Some(Srgb::hex(0xFF8000)));
        assert_eq!(Srgb::parse("#f80"), Some(Srgb::hex(0xFF8800)));
        assert_eq!(Srgb::parse("#ff800080").map(|c| c.to_rgba8()), Some(Rgba8([255, 128, 0, 128])));
        assert_eq!(Srgb::parse("#zzz"), None);
        assert_eq!(Srgb::parse("#ff80"), None);
        assert_eq!(Srgb::parse(""), None);
    }

    #[test]
    fn transfer_functions_round_trip() {
        for i in 0..=255 {
            let c = i as f64 / 255.0;
            assert!(close(to_srgb(to_linear(c)), c));
        }
        assert!(close(to_linear(0.0), 0.0));
        assert!(close(to_linear(1.0), 1.0));
    }

    #[test]
    fn mixing_happens_in_linear() {
        let mid = Srgb::BLACK.mix(Srgb::WHITE, 0.5);
        // Meio caminho em luz é ~0.5 linear, que em sRGB é ~0.735, não 0.5.
        assert!(mid.r > 0.70 && mid.r < 0.77, "sRGB do meio: {}", mid.r);
        assert!(close(Srgb::BLACK.mix(Srgb::WHITE, -1.0).r, 0.0));
        assert!(close(Srgb::BLACK.mix(Srgb::WHITE, 2.0).r, 1.0));
    }

    #[test]
    fn storage_is_four_bytes_and_round_trips() {
        assert_eq!(std::mem::size_of::<Rgba8>(), 4);
        let c = Srgb::hex(0x4A3528);
        assert_eq!(c.to_rgba8().to_srgb().to_rgba8(), c.to_rgba8());
    }

    #[test]
    fn contrast_matches_wcag_endpoints() {
        assert!(close(Srgb::WHITE.contrast(Srgb::BLACK), 21.0));
        assert!(close(Srgb::WHITE.contrast(Srgb::WHITE), 1.0));
        // simétrico
        assert!(close(
            Srgb::hex(0x4A3528).contrast(Srgb::hex(0x33406B)),
            Srgb::hex(0x33406B).contrast(Srgb::hex(0x4A3528))
        ));
    }

    #[test]
    fn linear_export_is_darker_than_srgb() {
        let c = Srgb::rgb(0.5, 0.5, 0.5);
        assert!(c.to_linear_u8()[0] < c.to_rgba8().0[0]);
        assert_eq!(Srgb::WHITE.to_linear_u8(), [255, 255, 255, 255]);
        assert_eq!(Srgb::BLACK.to_linear_u8(), [0, 0, 0, 255]);
        assert_eq!(Srgb::WHITE.to_linear_u16()[0], 65_535);
    }

    #[test]
    fn scaled_clamps() {
        assert_eq!(Srgb::WHITE.scaled(5.0).to_rgba8(), Rgba8::WHITE);
        assert_eq!(Srgb::WHITE.scaled(0.0).to_rgba8().0[0], 0);
    }
}
