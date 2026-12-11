//! Imagem de referência e extração de máscara.
//!
//! # O que dá para extrair sem rede neural
//!
//! Silhueta, paleta, marcos grosseiros e simetria. É pouco perto do que um
//! modelo de segmentação faz, e é o bastante para o que mais importa: **comparar
//! a forma que o agente construiu com a forma que foi pedida**. E não depende de
//! nada instalado nem de rede.
//!
//! # A extração reporta a própria confiança
//!
//! Uma máscara ruim é pior que máscara nenhuma: o agente passa a perseguir uma
//! silhueta errada e não tem como saber. Então cada extração diz **qual método
//! usou** e **o que não bateu**: borda não uniforme, cobertura absurda, muitos
//! pedaços soltos. Quem lê decide se confia.

use std::collections::VecDeque;
use std::path::Path;

use gbx_core::Srgb;
use serde_json::{json, Value};

use crate::sha256;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{path}: could not read as PNG: {source}")]
    Decode {
        path: String,
        #[source]
        source: png::DecodingError,
    },
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Imagem de referência carregada, com a procedência junto.
#[derive(Clone, Debug)]
pub struct RefImage {
    pub width: usize,
    pub height: usize,
    /// RGBA, quatro bytes por pixel.
    pub rgba: Vec<u8>,
    /// SHA-256 do arquivo como veio do disco, não dos pixels decodificados.
    pub sha256: String,
    pub bytes: usize,
}

impl RefImage {
    /// Decodifica um PNG em memória.
    pub fn from_png(bytes: &[u8], label: &str) -> Result<RefImage> {
        let decoder = png::Decoder::new(bytes);
        let mut reader = decoder.read_info().map_err(|source| Error::Decode {
            path: label.to_string(),
            source,
        })?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).map_err(|source| Error::Decode {
            path: label.to_string(),
            source,
        })?;
        let (w, h) = (info.width as usize, info.height as usize);
        // Normaliza qualquer formato de entrada para RGBA de 8 bits: cinza,
        // paleta e RGB sem alfa entram todos por aqui.
        let rgba = match (info.color_type, info.bit_depth) {
            (png::ColorType::Rgba, png::BitDepth::Eight) => buf[..w * h * 4].to_vec(),
            (png::ColorType::Rgb, png::BitDepth::Eight) => buf[..w * h * 3]
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            (png::ColorType::Grayscale, png::BitDepth::Eight) => buf[..w * h]
                .iter()
                .flat_map(|g| [*g, *g, *g, 255])
                .collect(),
            (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => buf[..w * h * 2]
                .chunks_exact(2)
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            (c, d) => {
                return Err(Error::Invalid(format!(
                    "{label}: format {c:?}/{d:?} is not supported; convert to 8-bit RGBA PNG"
                )))
            }
        };
        Ok(RefImage {
            width: w,
            height: h,
            rgba,
            sha256: sha256::hex(bytes),
            bytes: bytes.len(),
        })
    }

    /// Lê um PNG do disco.
    pub fn load(path: &Path) -> Result<RefImage> {
        let bytes = std::fs::read(path)?;
        RefImage::from_png(&bytes, &path.display().to_string())
    }

    #[inline]
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let i = (y * self.width + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Verdadeiro quando algum pixel é parcialmente transparente.
    pub fn has_alpha(&self) -> bool {
        self.rgba.chunks_exact(4).any(|p| p[3] < 250)
    }
}

/// Como a máscara foi obtida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskMethod {
    /// Canal alfa do PNG. É o caminho confiável, quando existe.
    Alpha,
    /// Preenchimento a partir das bordas, assumindo fundo uniforme.
    FloodBorder,
    /// Cor declarada como fundo.
    Chroma,
}

impl MaskMethod {
    pub fn name(self) -> &'static str {
        match self {
            MaskMethod::Alpha => "alpha",
            MaskMethod::FloodBorder => "flood_border",
            MaskMethod::Chroma => "chroma",
        }
    }
}

/// Máscara booleana: verdadeiro é objeto.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub bits: Vec<bool>,
    pub method: MaskMethod,
    /// O que não bateu durante a extração. Vazio é bom sinal, não garantia.
    pub warnings: Vec<String>,
}

impl Mask {
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.bits[y * self.width + x]
    }

    pub fn area(&self) -> usize {
        self.bits.iter().filter(|b| **b).count()
    }

    /// Fração da imagem coberta pelo objeto.
    pub fn coverage(&self) -> f64 {
        if self.bits.is_empty() {
            return 0.0;
        }
        self.area() as f64 / self.bits.len() as f64
    }

    /// Caixa do objeto em pixels: `(x0, y0, x1, y1)`, fim exclusivo.
    pub fn bbox(&self) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for y in 0..self.height {
            for x in 0..self.width {
                if self.get(x, y) {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        (x0 != usize::MAX).then_some((x0, y0, x1, y1))
    }

    /// Quantos pedaços soltos a máscara tem.
    ///
    /// Mais de um costuma significar ruído de fundo ou uma peça destacada; é
    /// aviso, não erro — uma figura com um objeto na mão tem dois de verdade.
    pub fn components(&self) -> usize {
        let mut seen = vec![false; self.bits.len()];
        let mut count = 0;
        for start in 0..self.bits.len() {
            if !self.bits[start] || seen[start] {
                continue;
            }
            count += 1;
            let mut queue = VecDeque::from([start]);
            seen[start] = true;
            while let Some(i) = queue.pop_front() {
                let (x, y) = (i % self.width, i / self.width);
                for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= self.width as i64 || ny >= self.height as i64 {
                        continue;
                    }
                    let j = ny as usize * self.width + nx as usize;
                    if self.bits[j] && !seen[j] {
                        seen[j] = true;
                        queue.push_back(j);
                    }
                }
            }
        }
        count
    }

    /// Interseção sobre união com outra máscara do mesmo tamanho.
    pub fn iou(&self, other: &Mask) -> f64 {
        if self.width != other.width || self.height != other.height {
            return 0.0;
        }
        let (mut inter, mut union) = (0usize, 0usize);
        for (a, b) in self.bits.iter().zip(&other.bits) {
            if *a && *b {
                inter += 1;
            }
            if *a || *b {
                union += 1;
            }
        }
        if union == 0 {
            return 1.0;
        }
        inter as f64 / union as f64
    }

    /// Simetria em torno do eixo vertical da própria caixa.
    ///
    /// Um personagem em pose simétrica dá perto de 1. Valor baixo diz que a foto
    /// está em pose assimétrica ou torta, e que comparar silhueta com um modelo
    /// simétrico vai acusar diferença que não é do modelo.
    pub fn symmetry(&self) -> f64 {
        let Some((x0, y0, x1, y1)) = self.bbox() else {
            return 1.0;
        };
        let (mut inter, mut union) = (0usize, 0usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let mirrored = x1 - 1 - (x - x0);
                let a = self.get(x, y);
                let b = self.get(mirrored, y);
                if a && b {
                    inter += 1;
                }
                if a || b {
                    union += 1;
                }
            }
        }
        if union == 0 {
            return 1.0;
        }
        inter as f64 / union as f64
    }

    /// Marcos grosseiros, em pixels.
    pub fn landmarks(&self) -> Option<Landmarks> {
        let (x0, y0, x1, y1) = self.bbox()?;
        let row_width = |y: usize| {
            let lo = (x0..x1).find(|x| self.get(*x, y));
            let hi = (x0..x1).rev().find(|x| self.get(*x, y));
            match (lo, hi) {
                (Some(a), Some(b)) => b + 1 - a,
                _ => 0,
            }
        };
        let widths: Vec<usize> = (y0..y1).map(row_width).collect();
        let widest = widths
            .iter()
            .enumerate()
            .max_by_key(|(_, w)| **w)
            .map(|(i, w)| (y0 + i, *w))?;
        // Cintura: a linha mais estreita do terço do meio. Procurar na imagem
        // inteira acharia o topo da cabeça ou os pés.
        let band = (y1 - y0) / 3;
        let waist = widths
            .iter()
            .enumerate()
            .filter(|(i, w)| **w > 0 && *i >= band && *i < (y1 - y0) - band)
            .min_by_key(|(_, w)| **w)
            .map(|(i, w)| (y0 + i, *w));
        let total: usize = widths.iter().sum();
        let cx = if total > 0 {
            let mut acc = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    if self.get(x, y) {
                        acc += x;
                    }
                }
            }
            acc as f64 / self.area().max(1) as f64
        } else {
            (x0 + x1) as f64 / 2.0
        };
        Some(Landmarks {
            top: y0,
            bottom: y1,
            left: x0,
            right: x1,
            widest_row: widest.0,
            widest_width: widest.1,
            waist_row: waist.map(|w| w.0),
            waist_width: waist.map(|w| w.1),
            centroid_x: cx,
        })
    }

    pub fn to_json(&self) -> Value {
        let b = self.bbox();
        json!({
            "method": self.method.name(),
            "width": self.width,
            "height": self.height,
            "coverage": (self.coverage() * 10_000.0).round() / 10_000.0,
            "components": self.components(),
            "symmetry": (self.symmetry() * 10_000.0).round() / 10_000.0,
            "bbox_px": b.map(|(x0, y0, x1, y1)| json!({"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0})),
            "warnings": self.warnings,
        })
    }
}

/// Marcos em pixels, do topo da imagem para baixo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landmarks {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
    pub widest_row: usize,
    pub widest_width: usize,
    pub waist_row: Option<usize>,
    pub waist_width: Option<usize>,
    pub centroid_x: f64,
}

impl Landmarks {
    pub fn to_json(&self) -> Value {
        json!({
            "top_px": self.top,
            "bottom_px": self.bottom,
            "height_px": self.bottom - self.top,
            "width_px": self.right - self.left,
            "widest_row_px": self.widest_row,
            "widest_width_px": self.widest_width,
            "waist_row_px": self.waist_row,
            "waist_width_px": self.waist_width,
            "centroid_x_px": (self.centroid_x * 100.0).round() / 100.0,
        })
    }
}

/// Como pedir a extração.
#[derive(Clone, Copy, Debug)]
pub struct MaskOptions {
    /// Tolerância de cor para o fundo, em 0..1.
    pub tolerance: f64,
    /// Cor de fundo declarada. Força o método por croma.
    pub background: Option<Srgb>,
}

impl Default for MaskOptions {
    fn default() -> Self {
        MaskOptions {
            tolerance: 0.08,
            background: None,
        }
    }
}

/// Extrai a máscara, escolhendo o método conforme o que a imagem oferece.
pub fn extract(img: &RefImage, o: &MaskOptions) -> Mask {
    let n = img.width * img.height;
    let mut warnings = Vec::new();
    if n == 0 {
        return Mask {
            width: img.width,
            height: img.height,
            bits: Vec::new(),
            method: MaskMethod::Alpha,
            warnings: vec!["empty image".into()],
        };
    }

    let (bits, method) = if let Some(bg) = o.background {
        let target = [bg.r, bg.g, bg.b];
        let bits = (0..n)
            .map(|i| {
                let p = img.rgba[i * 4..i * 4 + 3].to_vec();
                !close(&p, &target, o.tolerance)
            })
            .collect();
        (bits, MaskMethod::Chroma)
    } else if img.has_alpha() {
        ((0..n).map(|i| img.rgba[i * 4 + 3] >= 128).collect(), MaskMethod::Alpha)
    } else {
        (flood_from_border(img, o, &mut warnings), MaskMethod::FloodBorder)
    };

    let mask = Mask {
        width: img.width,
        height: img.height,
        bits,
        method,
        warnings,
    };
    finish_warnings(mask)
}

/// Acrescenta os avisos que dependem da máscara pronta.
fn finish_warnings(mut mask: Mask) -> Mask {
    let c = mask.coverage();
    if c < 0.005 {
        mask.warnings.push(format!(
            "the object covers only {:.2}% of the image; extraction may have failed",
            c * 100.0
        ));
    }
    if c > 0.95 {
        mask.warnings.push(format!(
            "the object covers {:.1}% of the image; the background was probably not recognized",
            c * 100.0
        ));
    }
    let parts = mask.components();
    if parts > 3 {
        mask.warnings.push(format!(
            "{parts} loose pieces; usually background noise"
        ));
    }
    mask
}

#[inline]
fn close(a: &[u8], b: &[f64; 3], tolerance: f64) -> bool {
    let t = tolerance.clamp(0.0, 1.0) * 255.0;
    (0..3).all(|k| (a[k] as f64 - b[k] * 255.0).abs() <= t)
}

/// Fundo por preenchimento a partir das bordas.
///
/// Só marca como fundo o que é **alcançável a partir da borda**: um buraco
/// interno da mesma cor do fundo (o vão entre as pernas visto de frente é o
/// caso clássico) continua sendo fundo porque é alcançável, mas uma região
/// fechada dentro do objeto não vira buraco por acidente.
fn flood_from_border(img: &RefImage, o: &MaskOptions, warnings: &mut Vec<String>) -> Vec<bool> {
    let (w, h) = (img.width, img.height);
    // Cor do fundo: a mais comum na borda.
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    let border: Vec<(usize, usize)> = (0..w)
        .flat_map(|x| [(x, 0), (x, h - 1)])
        .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]))
        .collect();
    for (x, y) in &border {
        let p = img.pixel(*x, *y);
        *counts.entry([p[0], p[1], p[2]]).or_insert(0) += 1;
    }
    let Some((bg, hits)) = counts.into_iter().max_by_key(|(_, c)| *c) else {
        return vec![false; w * h];
    };
    let agree = hits as f64 / border.len() as f64;
    if agree < 0.6 {
        warnings.push(format!(
            "only {:.0}% of the border is the same colour; the background does not look \
uniform and the mask may be wrong — prefer a PNG with alpha",
            agree * 100.0
        ));
    }
    let target = [
        bg[0] as f64 / 255.0,
        bg[1] as f64 / 255.0,
        bg[2] as f64 / 255.0,
    ];

    let mut background = vec![false; w * h];
    let mut queue: VecDeque<usize> = VecDeque::new();
    for (x, y) in border {
        let i = y * w + x;
        let p = img.pixel(x, y);
        if !background[i] && close(&p[..3], &target, o.tolerance) {
            background[i] = true;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (x, y) = (i % w, i / w);
        for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x as i64 + dx, y as i64 + dy);
            if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            if background[j] {
                continue;
            }
            let p = img.pixel(nx as usize, ny as usize);
            if close(&p[..3], &target, o.tolerance) {
                background[j] = true;
                queue.push_back(j);
            }
        }
    }
    background.into_iter().map(|b| !b).collect()
}
