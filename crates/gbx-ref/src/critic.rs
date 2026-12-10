//! Crítica: comparar a forma construída com a forma pedida.
//!
//! # O nível que já paga sozinho
//!
//! Antes de reconstruir qualquer coisa a partir de foto, vale o passo mais
//! simples: o agente modela por código e o motor diz, **por vista e em número**,
//! quanto a silhueta bate com a referência. É o que tira o "parece parecido" do
//! caminho e põe um valor que sobe ou desce a cada revisão.
//!
//! # Comparação de forma, não de enquadramento
//!
//! As duas máscaras são recortadas na própria caixa e reamostradas num quadro
//! canônico antes de comparar. Sem isso, o número mediria diferença de
//! enquadramento junto com diferença de forma, e o agente perseguiria a câmera.
//!
//! A escala absoluta não some do relatório: ela aparece como a **altura medida
//! contra a altura declarada**, que é a pergunta certa a fazer separadamente.

use gbx_mesh::Mesh;
use gbx_render::{Image, RenderOptions, Style};
use serde_json::{json, Value};

use crate::mask::{Mask, MaskMethod};

/// Recorta na caixa e reamostra num quadro quadrado, preservando a proporção.
///
/// A proporção é preservada de propósito: esticar para preencher esconderia
/// exatamente o erro que mais importa, o de proporção.
pub fn normalize(mask: &Mask, size: usize) -> Mask {
    let size = size.clamp(16, 1024);
    let mut bits = vec![false; size * size];
    if let Some((x0, y0, x1, y1)) = mask.bbox() {
        let (w, h) = ((x1 - x0) as f64, (y1 - y0) as f64);
        let scale = (size as f64 * 0.94) / w.max(h);
        let (ox, oy) = (
            (size as f64 - w * scale) * 0.5,
            (size as f64 - h * scale) * 0.5,
        );
        for y in 0..size {
            for x in 0..size {
                let sx = (x as f64 - ox) / scale;
                let sy = (y as f64 - oy) / scale;
                if sx < 0.0 || sy < 0.0 {
                    continue;
                }
                let (px, py) = (x0 + sx as usize, y0 + sy as usize);
                if px < x1 && py < y1 && mask.get(px, py) {
                    bits[y * size + x] = true;
                }
            }
        }
    }
    Mask {
        width: size,
        height: size,
        bits,
        method: mask.method,
        warnings: Vec::new(),
    }
}

/// Máscara da malha numa vista, no tamanho pedido.
pub fn mesh_mask(mesh: &Mesh, view: (f64, f64), size: usize) -> Mask {
    let mut o = RenderOptions::default().size(size, size);
    o.camera = gbx_render::Camera::new(view.0, view.1);
    o.style = Style::Mask;
    o.outline = false;
    o.frame = mesh.used_bounds();
    let img = gbx_render::render(mesh, &o);
    from_image(&img, 128)
}

/// Máscara a partir de uma imagem clara sobre fundo escuro.
pub fn from_image(img: &Image, threshold: u8) -> Mask {
    let mut bits = vec![false; img.width() * img.height()];
    for y in 0..img.height() {
        for x in 0..img.width() {
            let c = img.get(x, y);
            bits[y * img.width() + x] = c[0] >= threshold;
        }
    }
    Mask {
        width: img.width(),
        height: img.height(),
        bits,
        method: MaskMethod::Alpha,
        warnings: Vec::new(),
    }
}

/// Imagem a partir de uma máscara, para sobrepor e para gravar.
pub fn to_image(mask: &Mask, on: [u8; 4], off: [u8; 4]) -> Image {
    let mut img = Image::new(mask.width.max(1), mask.height.max(1), off);
    for y in 0..mask.height {
        for x in 0..mask.width {
            if mask.get(x, y) {
                img.set(x, y, on);
            }
        }
    }
    img
}

/// Resultado por vista.
#[derive(Clone, Debug)]
pub struct ViewVerdict {
    pub label: String,
    pub yaw: f64,
    pub pitch: f64,
    pub iou: f64,
    /// Fração da referência que o modelo não cobre.
    pub missing: f64,
    /// Fração do modelo que a referência não cobre.
    pub extra: f64,
}

/// Resultado do conjunto.
#[derive(Clone, Debug)]
pub struct CriticReport {
    pub views: Vec<ViewVerdict>,
    pub worst_iou: f64,
    pub mean_iou: f64,
    pub measured_height_m: f64,
    pub declared_height_m: f64,
    /// Erro relativo de altura entre o modelo e a altura declarada.
    pub height_error: f64,
    pub notes: Vec<String>,
}

impl CriticReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "worst_iou": r(self.worst_iou),
            "mean_iou": r(self.mean_iou),
            "measured_height_m": r(self.measured_height_m),
            "declared_height_m": self.declared_height_m,
            "height_error": r(self.height_error),
            "views": self.views.iter().map(|v| json!({
                "label": v.label, "yaw": v.yaw, "pitch": v.pitch,
                "iou": r(v.iou), "missing": r(v.missing), "extra": r(v.extra),
            })).collect::<Vec<_>>(),
            "iou_note": "comparação de FORMA: as duas máscaras são recortadas na própria caixa \
antes de comparar, então enquadramento não entra. A escala aparece em height_error",
            "notes": self.notes,
        })
    }
}

/// Compara uma malha com um conjunto de referências.
pub fn compare(
    mesh: &Mesh,
    views: &[(f64, f64)],
    labels: &[String],
    reference_masks: &[Mask],
    declared_height_m: f64,
    size: usize,
) -> std::result::Result<(CriticReport, Vec<Image>), String> {
    if reference_masks.is_empty() || views.len() != reference_masks.len() {
        return Err("é preciso uma vista declarada por máscara de referência".into());
    }
    let size = size.clamp(64, 1024);
    let mut verdicts = Vec::with_capacity(views.len());
    let mut overlays = Vec::with_capacity(views.len());

    for (i, reference) in reference_masks.iter().enumerate() {
        let candidate = mesh_mask(mesh, views[i], size);
        let a = normalize(reference, size);
        let b = normalize(&candidate, size);
        let (mut inter, mut only_a, mut only_b) = (0usize, 0usize, 0usize);
        for (x, y) in a.bits.iter().zip(&b.bits) {
            match (x, y) {
                (true, true) => inter += 1,
                (true, false) => only_a += 1,
                (false, true) => only_b += 1,
                _ => {}
            }
        }
        let union = inter + only_a + only_b;
        let ref_area = (inter + only_a).max(1);
        let cand_area = (inter + only_b).max(1);
        verdicts.push(ViewVerdict {
            label: labels
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("vista {i}")),
            yaw: views[i].0,
            pitch: views[i].1,
            iou: if union == 0 {
                1.0
            } else {
                inter as f64 / union as f64
            },
            missing: only_a as f64 / ref_area as f64,
            extra: only_b as f64 / cand_area as f64,
        });

        // Sobreposição em TRÊS cores, e não referência tingida pelo candidato:
        // tingindo, uma coincidência quase perfeita vira uma mancha azul
        // uniforme, e quem olha não distingue "bateu" de "a referência não
        // carregou". Aqui o acordo recua para o escuro e o erro salta.
        //
        // Mesma convenção do tríptico de diferença: vermelho é o que falta,
        // verde é o que sobra.
        let mut over = Image::new(size, size, [18, 18, 22, 255]);
        for y in 0..size {
            for x in 0..size {
                let (ra, cb) = (a.get(x, y), b.get(x, y));
                let c = match (ra, cb) {
                    (true, true) => [58, 62, 72, 255],
                    (true, false) => [220, 70, 70, 255],
                    (false, true) => [70, 210, 110, 255],
                    (false, false) => continue,
                };
                over.set(x, y, c);
            }
        }
        over.label(6, 4, "FALTA / SOBRA", 1, [235, 238, 242, 255], [16, 18, 22, 190]);
        over.label(
            6,
            over.height() as isize - 14,
            &format!("IOU {:.3}", verdicts[i].iou),
            1,
            [235, 238, 242, 255],
            [16, 18, 22, 190],
        );
        overlays.push(over);
    }

    let worst = verdicts.iter().map(|v| v.iou).fold(1.0f64, f64::min);
    let mean = verdicts.iter().map(|v| v.iou).sum::<f64>() / verdicts.len() as f64;
    let measured = mesh.used_bounds().map(|b| b.size().y).unwrap_or(0.0);
    let height_error = if declared_height_m > 0.0 {
        (measured - declared_height_m).abs() / declared_height_m
    } else {
        0.0
    };
    let mut notes = Vec::new();
    if height_error > 0.05 {
        notes.push(format!(
            "o modelo mede {measured:.3} m contra {declared_height_m:.3} m declarados: \
{:.0}% de diferença",
            height_error * 100.0
        ));
    }
    if let Some(w) = verdicts.iter().min_by(|a, b| a.iou.total_cmp(&b.iou)) {
        if w.missing > w.extra * 1.5 {
            notes.push(format!(
                "na vista `{}` falta mais do que sobra: o modelo está magro ou curto demais",
                w.label
            ));
        } else if w.extra > w.missing * 1.5 {
            notes.push(format!(
                "na vista `{}` sobra mais do que falta: o modelo está gordo ou longo demais",
                w.label
            ));
        }
    }
    Ok((
        CriticReport {
            views: verdicts,
            worst_iou: worst,
            mean_iou: mean,
            measured_height_m: measured,
            declared_height_m,
            height_error,
            notes,
        },
        overlays,
    ))
}
