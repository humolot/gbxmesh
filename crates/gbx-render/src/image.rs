//! Imagem RGBA, codificação PNG, texto e desenho.
//!
//! # Por que o texto entra na imagem
//!
//! Um render sem escala é uma figura bonita e inútil: não dá para dizer se o
//! personagem tem 1,7 m ou 17 cm, nem comparar duas revisões. Régua, cotas e
//! rótulo de vista **desenhados na própria imagem** custam zero token extra para
//! quem olha e transformam "olhar" em "medir". É a diferença entre um agente que
//! adivinha e um que afere.

use std::path::Path;

/// Imagem RGBA de 8 bits por canal, em linhas contíguas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: usize,
    height: usize,
    px: Vec<u8>,
}

/// Cor de desenho, RGBA direto.
pub type Rgba = [u8; 4];

pub const BLACK: Rgba = [0, 0, 0, 255];
pub const WHITE: Rgba = [255, 255, 255, 255];
pub const TRANSPARENT: Rgba = [0, 0, 0, 0];

impl Image {
    /// Imagem preenchida com uma cor.
    pub fn new(width: usize, height: usize, fill: Rgba) -> Image {
        let (width, height) = (width.max(1), height.max(1));
        let mut px = Vec::with_capacity(width * height * 4);
        for _ in 0..width * height {
            px.extend_from_slice(&fill);
        }
        Image { width, height, px }
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.px
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> Rgba {
        if x >= self.width || y >= self.height {
            return TRANSPARENT;
        }
        let i = (y * self.width + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    /// Escreve um pixel. Coordenada fora da imagem é ignorada em silêncio: o
    /// desenho é recortado pela borda, e checar na chamada encheria tudo de `if`.
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, c: Rgba) {
        if x >= self.width || y >= self.height {
            return;
        }
        let i = (y * self.width + x) * 4;
        self.px[i..i + 4].copy_from_slice(&c);
    }

    /// Mistura um pixel sobre o que já está lá, pelo alfa do novo.
    #[inline]
    pub fn blend(&mut self, x: usize, y: usize, c: Rgba) {
        if x >= self.width || y >= self.height || c[3] == 0 {
            return;
        }
        if c[3] == 255 {
            self.set(x, y, c);
            return;
        }
        let a = c[3] as u32;
        let i = (y * self.width + x) * 4;
        for k in 0..3 {
            let old = self.px[i + k] as u32;
            self.px[i + k] = ((c[k] as u32 * a + old * (255 - a)) / 255) as u8;
        }
        self.px[i + 3] = 255;
    }

    pub fn fill_rect(&mut self, x: isize, y: isize, w: usize, h: usize, c: Rgba) {
        for dy in 0..h as isize {
            for dx in 0..w as isize {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 {
                    self.blend(px as usize, py as usize, c);
                }
            }
        }
    }

    /// Reta por Bresenham. Serve a cota, régua e moldura.
    pub fn line(&mut self, a: (isize, isize), b: (isize, isize), c: Rgba) {
        let (mut x0, mut y0) = a;
        let (x1, y1) = b;
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            if x0 >= 0 && y0 >= 0 {
                self.blend(x0 as usize, y0 as usize, c);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// Cola outra imagem nesta posição.
    pub fn paste(&mut self, other: &Image, x: isize, y: isize) {
        for sy in 0..other.height {
            for sx in 0..other.width {
                let (px, py) = (x + sx as isize, y + sy as isize);
                if px >= 0 && py >= 0 {
                    self.blend(px as usize, py as usize, other.get(sx, sy));
                }
            }
        }
    }

    /// Reduz por média de blocos `factor × factor`.
    ///
    /// É o fim do supersampling: renderizar grande e reduzir é o antisserrilhado
    /// mais simples que existe e o único que não depende de heurística.
    pub fn downsample(&self, factor: usize) -> Image {
        let f = factor.max(1);
        if f == 1 {
            return self.clone();
        }
        let (w, h) = (self.width / f, self.height / f);
        let mut out = Image::new(w.max(1), h.max(1), TRANSPARENT);
        for y in 0..out.height {
            for x in 0..out.width {
                let mut acc = [0u32; 4];
                for dy in 0..f {
                    for dx in 0..f {
                        let p = self.get(x * f + dx, y * f + dy);
                        for k in 0..4 {
                            acc[k] += p[k] as u32;
                        }
                    }
                }
                let n = (f * f) as u32;
                out.set(x, y, [
                    (acc[0] / n) as u8,
                    (acc[1] / n) as u8,
                    (acc[2] / n) as u8,
                    (acc[3] / n) as u8,
                ]);
            }
        }
        out
    }

    /// Recorta uma região. A região é fixada dentro da imagem.
    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Image {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let w = w.min(self.width - x).max(1);
        let h = h.min(self.height - y).max(1);
        let mut out = Image::new(w, h, TRANSPARENT);
        for dy in 0..h {
            for dx in 0..w {
                out.set(dx, dy, self.get(x + dx, y + dy));
            }
        }
        out
    }

    /// Amplia por repetição exata de pixel.
    ///
    /// Repetição e não interpolação: para inspecionar um detalhe, o pixel tem de
    /// continuar sendo o pixel. Interpolar inventaria informação que o render não
    /// tem.
    pub fn scale_nearest(&self, factor: usize) -> Image {
        let f = factor.clamp(1, 32);
        if f == 1 {
            return self.clone();
        }
        let mut out = Image::new(self.width * f, self.height * f, TRANSPARENT);
        for y in 0..self.height {
            for x in 0..self.width {
                let c = self.get(x, y);
                out.fill_rect((x * f) as isize, (y * f) as isize, f, f, c);
            }
        }
        out
    }

    /// Codifica em PNG.
    pub fn to_png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            // Compressão padrão: o arquivo é para olhar, não para arquivar.
            let mut writer = match enc.write_header() {
                Ok(w) => w,
                Err(_) => return Vec::new(),
            };
            let _ = writer.write_image_data(&self.px);
        }
        out
    }

    /// Grava em PNG, criando as pastas do caminho.
    pub fn save(&self, path: &Path) -> std::io::Result<usize> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let bytes = self.to_png();
        std::fs::write(path, &bytes)?;
        Ok(bytes.len())
    }

    /// Desenha texto com a fonte de mapa de bits 8×8.
    ///
    /// `scale` repete o pixel do glifo; 1 é 8 px de altura, 2 é 16.
    pub fn text(&mut self, x: isize, y: isize, s: &str, scale: usize, c: Rgba) {
        let scale = scale.clamp(1, 8);
        let mut cx = x;
        for ch in s.chars() {
            if ch == ' ' {
                cx += 8 * scale as isize;
                continue;
            }
            if let Some(glyph) = glyph_of(ch) {
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..8 {
                        if bits & (1 << col) != 0 {
                            self.fill_rect(
                                cx + (col * scale) as isize,
                                y + (row * scale) as isize,
                                scale,
                                scale,
                                c,
                            );
                        }
                    }
                }
            }
            cx += 8 * scale as isize;
        }
    }

    /// Texto com tarja atrás, para ler sobre qualquer fundo.
    pub fn label(&mut self, x: isize, y: isize, s: &str, scale: usize, fg: Rgba, bg: Rgba) {
        let scale = scale.clamp(1, 8);
        let w = text_width(s, scale);
        let h = 8 * scale;
        self.fill_rect(x - scale as isize, y - scale as isize, w + scale * 2, h + scale * 2, bg);
        self.text(x, y, s, scale, fg);
    }
}

/// Largura em pixels de um texto.
pub fn text_width(s: &str, scale: usize) -> usize {
    s.chars().count() * 8 * scale.clamp(1, 8)
}

/// Glifo de um caractere, oito linhas de oito bits.
fn glyph_of(ch: char) -> Option<[u8; 8]> {
    font8x8::legacy::BASIC_LEGACY
        .get(ch as usize)
        .copied()
        .or_else(|| font8x8::legacy::BASIC_LEGACY.get('?' as usize).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_fills_and_reads_back() {
        let img = Image::new(4, 3, [10, 20, 30, 255]);
        assert_eq!(img.width(), 4);
        assert_eq!(img.height(), 3);
        assert_eq!(img.get(0, 0), [10, 20, 30, 255]);
        assert_eq!(img.get(3, 2), [10, 20, 30, 255]);
        assert_eq!(img.pixels().len(), 4 * 3 * 4);
        // Tamanho zero é corrigido para um, em vez de entrar em pânico depois.
        assert_eq!(Image::new(0, 0, BLACK).width(), 1);
    }

    #[test]
    fn out_of_range_access_is_clipped_not_fatal() {
        let mut img = Image::new(2, 2, BLACK);
        img.set(99, 99, WHITE);
        img.blend(99, 99, WHITE);
        assert_eq!(img.get(99, 99), TRANSPARENT, "leitura fora devolve transparente");
        assert_eq!(img.get(0, 0), BLACK, "nada foi corrompido");
        img.line((-50, -50), (50, 50), WHITE);
        img.fill_rect(-10, -10, 5, 5, WHITE);
        assert_eq!(img.get(1, 1), WHITE, "a diagonal passou pelo canto");
    }

    #[test]
    fn blend_respects_alpha() {
        let mut img = Image::new(1, 1, [0, 0, 0, 255]);
        img.blend(0, 0, [255, 255, 255, 0]);
        assert_eq!(img.get(0, 0), [0, 0, 0, 255], "alfa zero não pinta");
        img.blend(0, 0, [255, 255, 255, 128]);
        let c = img.get(0, 0);
        assert!(c[0] > 100 && c[0] < 155, "meio caminho: {c:?}");
        img.blend(0, 0, [10, 20, 30, 255]);
        assert_eq!(img.get(0, 0), [10, 20, 30, 255], "alfa cheio substitui");
    }

    #[test]
    fn downsample_averages() {
        let mut img = Image::new(2, 2, BLACK);
        img.set(0, 0, WHITE);
        let small = img.downsample(2);
        assert_eq!(small.width(), 1);
        // Um branco em quatro: média 255/4 = 63.
        assert_eq!(small.get(0, 0)[0], 63);
        assert_eq!(img.downsample(1), img, "fator 1 não muda nada");
    }

    #[test]
    fn scale_nearest_repeats_pixels_exactly() {
        let mut img = Image::new(2, 1, BLACK);
        img.set(1, 0, WHITE);
        let big = img.scale_nearest(3);
        assert_eq!((big.width(), big.height()), (6, 3));
        assert_eq!(big.get(0, 0), BLACK);
        assert_eq!(big.get(3, 0), WHITE);
        assert_eq!(big.get(5, 2), WHITE);
        // Nenhum pixel intermediário inventado.
        for y in 0..3 {
            for x in 0..6 {
                let c = big.get(x, y);
                assert!(c == BLACK || c == WHITE, "pixel interpolado em {x},{y}: {c:?}");
            }
        }
    }

    #[test]
    fn crop_clamps_instead_of_panicking() {
        let img = Image::new(8, 8, WHITE);
        let c = img.crop(6, 6, 10, 10);
        assert_eq!((c.width(), c.height()), (2, 2));
        let c = img.crop(100, 100, 4, 4);
        assert_eq!((c.width(), c.height()), (1, 1));
    }

    #[test]
    fn png_has_the_right_signature_and_decodes() {
        let img = Image::new(16, 9, [1, 2, 3, 255]);
        let bytes = img.to_png();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "assinatura PNG");
        let decoder = png::Decoder::new(bytes.as_slice());
        let mut reader = decoder.read_info().unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (16, 9));
        let mut buf = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[..4], &[1, 2, 3, 255]);
        assert_eq!(frame.width, 16);
    }

    #[test]
    fn text_draws_something_and_measures_right() {
        let mut img = Image::new(200, 20, BLACK);
        img.text(2, 2, "ALTURA 1.72 m", 1, WHITE);
        let lit = img.pixels().chunks(4).filter(|p| p[0] > 200).count();
        assert!(lit > 40, "o texto desenhou {lit} pixels");
        assert_eq!(text_width("ABC", 1), 24);
        assert_eq!(text_width("ABC", 2), 48);
        // Caractere fora da fonte não derruba nada.
        let mut img = Image::new(40, 20, BLACK);
        img.text(0, 0, "日本", 1, WHITE);
    }

    #[test]
    fn label_puts_a_band_behind_the_text() {
        let mut img = Image::new(100, 20, WHITE);
        img.label(4, 4, "FRENTE", 1, WHITE, BLACK);
        // A tarja escureceu a área atrás.
        assert_eq!(img.get(4, 4 + 7)[0], 0, "tarja presente");
        let lit = img.pixels().chunks(4).filter(|p| p[0] > 200).count();
        assert!(lit > 20, "o texto claro continua legível: {lit}");
    }

    #[test]
    fn paste_composites_without_moving_the_rest() {
        let mut base = Image::new(10, 10, BLACK);
        let patch = Image::new(4, 4, WHITE);
        base.paste(&patch, 3, 3);
        assert_eq!(base.get(3, 3), WHITE);
        assert_eq!(base.get(6, 6), WHITE);
        assert_eq!(base.get(7, 7), BLACK);
        assert_eq!(base.get(0, 0), BLACK);
        // Cola parcialmente fora: recorta.
        base.paste(&patch, 8, 8);
        assert_eq!(base.get(9, 9), WHITE);
    }
}
