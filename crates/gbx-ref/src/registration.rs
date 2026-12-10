//! Registro: converter pixels em metros, e dizer quando as fotos não combinam.
//!
//! # A única informação que o usuário precisa dar
//!
//! Uma silhueta não tem escala. Sem uma medida real declarada — a altura do
//! objeto — não existe conversão de pixel para metro, e tudo que vem depois
//! (casco, comparação, proporção) seria em unidade arbitrária. Então a altura é
//! obrigatória, e é a única coisa obrigatória.
//!
//! # O erro de registro é a parte que mais importa
//!
//! Duas fotos do mesmo objeto, em escalas diferentes, produzem um casco errado e
//! uma crítica que acusa diferença que não existe. O registro mede isso: vistas
//! que olham o mesmo eixo têm de concordar na largura implícita. Quando não
//! concordam, o número sai no relatório e nada finge que está tudo bem.

use gbx_core::Aabb;
use gbx_core::V3;
use serde_json::{json, Value};

use crate::mask::{Landmarks, Mask};

/// Qual eixo do mundo a horizontal da imagem mede.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis2d {
    /// Vistas de frente e de costas medem a largura, em X.
    Width,
    /// Vistas de lado medem a profundidade, em Z.
    Depth,
    /// Vista oblíqua: a horizontal mistura os dois eixos e não serve para medir.
    Mixed,
}

/// Classifica a vista pelo ângulo. Tolerância de cinco graus.
pub fn axis_of(yaw: f64, pitch: f64) -> Axis2d {
    if pitch.abs() > 5.0 {
        return Axis2d::Mixed;
    }
    let y = yaw.rem_euclid(360.0);
    let near = |a: f64| (y - a).abs() < 5.0 || (y - a).abs() > 355.0;
    if near(0.0) || near(180.0) {
        Axis2d::Width
    } else if near(90.0) || near(270.0) {
        Axis2d::Depth
    } else {
        Axis2d::Mixed
    }
}

/// Registro de uma vista.
#[derive(Clone, Copy, Debug)]
pub struct ViewRegistration {
    pub px_per_m: f64,
    pub axis: Axis2d,
    /// Largura do objeto nessa vista, convertida para metros.
    pub implied_span_m: f64,
    pub landmarks: Landmarks,
}

/// Registro do conjunto.
#[derive(Clone, Debug)]
pub struct Registration {
    pub height_m: f64,
    pub width_m: f64,
    pub depth_m: f64,
    /// Maior discordância relativa entre vistas que medem o mesmo eixo.
    pub error: f64,
    pub views: Vec<ViewRegistration>,
    pub notes: Vec<String>,
}

impl Registration {
    /// Caixa do objeto no mundo: centrada em X e Z, apoiada em `y = 0`.
    pub fn frame(&self) -> Aabb {
        Aabb::new(
            V3::new(-self.width_m * 0.5, 0.0, -self.depth_m * 0.5),
            V3::new(self.width_m * 0.5, self.height_m, self.depth_m * 0.5),
        )
    }

    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "declared_height_m": self.height_m,
            "derived_width_m": r(self.width_m),
            "derived_depth_m": r(self.depth_m),
            "error": r(self.error),
            "error_note": "maior discordância relativa entre vistas que medem o mesmo eixo; \
acima de 0,1 as fotos provavelmente não estão na mesma escala",
            "views": self.views.iter().map(|v| json!({
                "px_per_m": r(v.px_per_m),
                "axis": match v.axis {
                    Axis2d::Width => "width", Axis2d::Depth => "depth", Axis2d::Mixed => "mixed",
                },
                "implied_span_m": r(v.implied_span_m),
                "landmarks": v.landmarks.to_json(),
            })).collect::<Vec<_>>(),
            "notes": self.notes,
        })
    }
}

/// Calcula o registro a partir das máscaras e da altura declarada.
pub fn register(
    views: &[(f64, f64)],
    masks: &[Mask],
    height_m: f64,
) -> std::result::Result<Registration, String> {
    if masks.is_empty() || views.len() != masks.len() {
        return Err("é preciso uma vista declarada por imagem".into());
    }
    if height_m <= 0.0 || !height_m.is_finite() {
        return Err("declare a altura real do objeto em metros".into());
    }
    let mut out = Vec::with_capacity(masks.len());
    let mut notes = Vec::new();
    for (i, mask) in masks.iter().enumerate() {
        let lm = mask
            .landmarks()
            .ok_or_else(|| format!("a máscara da vista {i} está vazia"))?;
        let h = (lm.bottom - lm.top) as f64;
        if h < 8.0 {
            return Err(format!(
                "a vista {i} tem só {h} pixels de altura; a imagem é pequena demais para registrar"
            ));
        }
        let px_per_m = h / height_m;
        let (yaw, pitch) = views[i];
        let axis = axis_of(yaw, pitch);
        out.push(ViewRegistration {
            px_per_m,
            axis,
            implied_span_m: (lm.right - lm.left) as f64 / px_per_m,
            landmarks: lm,
        });
    }

    // Vistas que medem o mesmo eixo têm de concordar.
    let spread = |axis: Axis2d| -> Option<(f64, f64)> {
        let spans: Vec<f64> = out
            .iter()
            .filter(|v| v.axis == axis)
            .map(|v| v.implied_span_m)
            .collect();
        if spans.is_empty() {
            return None;
        }
        let lo = spans.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = spans.iter().cloned().fold(0.0, f64::max);
        let mean = spans.iter().sum::<f64>() / spans.len() as f64;
        Some((mean, if hi > 0.0 { (hi - lo) / hi } else { 0.0 }))
    };

    let (width_m, w_err) = spread(Axis2d::Width).unwrap_or_else(|| {
        notes.push(
            "nenhuma vista de frente ou de costas: a largura foi estimada pela altura".into(),
        );
        (height_m * 0.4, 0.0)
    });
    let (depth_m, d_err) = spread(Axis2d::Depth).unwrap_or_else(|| {
        notes.push("nenhuma vista de lado: a profundidade foi estimada pela largura".into());
        (width_m * 0.5, 0.0)
    });
    let error = w_err.max(d_err);
    if error > 0.1 {
        notes.push(format!(
            "as vistas discordam em {:.0}% no mesmo eixo; confira se as fotos estão na mesma \
escala e enquadramento",
            error * 100.0
        ));
    }
    if !out.iter().any(|v| v.axis == Axis2d::Mixed) {
        notes.push(
            "só vistas axiais: o casco visual fica solto nas diagonais; uma vista de três \
quartos restringe bem mais".into(),
        );
    }
    Ok(Registration {
        height_m,
        width_m,
        depth_m,
        error,
        views: out,
        notes,
    })
}
