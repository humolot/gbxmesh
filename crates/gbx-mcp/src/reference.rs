//! Ferramentas de referência por imagem.
//!
//! # Sem estado entre chamadas
//!
//! O conjunto de referências é reconstruído a cada chamada a partir dos
//! argumentos, em vez de viver numa sessão no servidor. Custa decodificar as
//! imagens de novo e compra três coisas: o servidor pode morrer e voltar sem
//! perder nada, duas chamadas nunca brigam por estado, e a chamada é
//! auto-contida — quem lê o registro vê exatamente o que foi usado.
//!
//! # Procedência não é opcional
//!
//! Cada referência precisa declarar `source`. Não há caminho que aceite imagem
//! sem origem, e o SHA-256 de cada arquivo sai no resultado.

use gbx_core::Srgb;
use gbx_ref::{MaskOptions, Reference, ReferenceSet};
use gbx_render::Image;
use serde_json::{json, Value};

use crate::tools::{Args, Context, Output, Result, ToolError};

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError(msg.into())
}

/// Monta o conjunto a partir do argumento `references`.
fn build_set(a: &Args, ctx: &Context) -> Result<ReferenceSet> {
    let list = a
        .0
        .get("references")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            bad("`references` must be a list of {path, view, source} — and `source` is \
required: a reference image has an owner")
        })?;
    if list.is_empty() {
        return Err(bad("`references` is empty"));
    }
    let height = a
        .0
        .get("height_m")
        .and_then(Value::as_f64)
        .ok_or_else(|| {
            bad("declare `height_m`, the object's real height: a silhouette has no scale, \
and without a real measurement nothing after this is in metres")
        })?;
    let tolerance = a.f64_or("tolerance", 0.08);
    let background = a
        .0
        .get("background")
        .and_then(Value::as_str)
        .and_then(Srgb::parse);
    let o = MaskOptions {
        tolerance,
        background,
    };

    let mut refs: Vec<Reference> = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let get = |k: &str| item.get(k).and_then(Value::as_str);
        let path = get("path")
            .ok_or_else(|| bad(format!("reference {i}: `path` is missing")))?;
        let view = get("view")
            .ok_or_else(|| bad(format!("reference {i}: `view` is missing (front, left, back, right, three_quarter, or `yaw,pitch`)")))?;
        let source = get("source").unwrap_or("").trim();
        if source.is_empty() {
            return Err(bad(format!(
                "reference {i} (`{path}`): `source` is missing. Declare where the image came \
from and under what licence — it goes into the audit record with the SHA-256"
            )));
        }
        let label = get("label").unwrap_or(view).to_string();
        let full = ctx.scoped(path)?;
        refs.push(
            ReferenceSet::load(&full, &label, view, source, &o)
                .map_err(|e| bad(format!("reference {i} (`{path}`): {e}")))?,
        );
    }
    ReferenceSet::new(refs, height).map_err(|e| bad(e.to_string()))
}

/// Máscaras, registro e procedência.
pub fn inspect(a: &Args, ctx: &Context) -> Result<Output> {
    let set = build_set(a, ctx)?;
    // Uma tira com as máscaras extraídas: é o que deixa o agente ver se a
    // extração acertou, em vez de confiar no número de cobertura.
    let panels: Vec<Image> = set
        .refs
        .iter()
        .map(|r| {
            let mut img = gbx_ref::critic::to_image(
                &r.mask,
                [235, 238, 242, 255],
                [18, 18, 22, 255],
            );
            img.label(4, 4, &r.label.to_uppercase(), 1, [235, 238, 242, 255], [16, 18, 22, 200]);
            img
        })
        .collect();
    let strip = gbx_render::sheet::hstack(&panels, [18, 18, 22, 255], 2);
    let mut data = set.audit();
    data["image"] = json!({
        "width": strip.width(),
        "height": strip.height(),
        "approx_tokens": gbx_render::approx_tokens(&strip),
        "note": "the extracted masks, so you can check whether extraction got it right",
    });
    Ok(Output::json(data).image(strip))
}

/// Paleta pronta para colar num `.gbx`.
pub fn palette(a: &Args, ctx: &Context) -> Result<Output> {
    let set = build_set(a, ctx)?;
    let k = a.usize_or("colors", 6);
    let swatches = set.palette(k);
    if swatches.is_empty() {
        return Err(bad("could not extract any colour; check the mask"));
    }
    let prefix = a.str_or("prefix", "cor_");
    Ok(Output::json(json!({
        "colors": gbx_ref::palette::to_json(&swatches),
        "gbx": gbx_ref::palette::to_gbx(&swatches, prefix),
        "note": "clustering in linear space; in sRGB the mean of two dark colours pulls \
towards light and the palette comes out washed out",
    })))
}

/// Casco visual: o envelope das silhuetas.
pub fn hull(a: &Args, ctx: &Context) -> Result<Output> {
    let set = build_set(a, ctx)?;
    let resolution = a.usize_or("resolution", 48);
    let (mesh, _, report) = set
        .visual_hull(resolution, Srgb::hex(0x8899AA))
        .map_err(|e| bad(e.to_string()))?;

    let mut o = gbx_render::RenderOptions::default().size(a.usize_or("size", 256), a.usize_or("size", 256));
    o.frame = mesh.used_bounds();
    let strip = gbx_render::sheet(&mesh, &gbx_render::DEFAULT_VIEWS, &o);

    let mut data = json!({
        "hull": report.to_json(),
        "measures": {
            "triangles": mesh.triangle_count(),
            "vertices": mesh.vertex_count(),
        },
        "warning": "an ENVELOPE, not a reconstruction: good for blockout and never for a \
final deliverable. A silhouette cannot see concavity.",
        "image": {
            "width": strip.width(),
            "height": strip.height(),
            "approx_tokens": gbx_render::approx_tokens(&strip),
        },
    });
    if let Some(out) = a.0.get("out").and_then(Value::as_str) {
        ctx.require_write_public("reference_hull")?;
        let path = ctx.scoped(out)?;
        gbx_io::write(&mesh, &path).map_err(|e| bad(e.to_string()))?;
        data["file"] = json!(out);
        data["bytes"] = json!(std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
    }
    Ok(Output::json(data).image(strip))
}

/// Compara um modelo com as referências, por vista.
pub fn critic(a: &Args, ctx: &Context) -> Result<Output> {
    let set = build_set(a, ctx)?;
    let model = a.model(ctx)?;
    let mesh = model.graph.eval_main(&ctx.cache)?.mesh;
    let size = a.usize_or("size", 256);
    let (report, overlays) = set.critic(&mesh, size).map_err(|e| bad(e.to_string()))?;
    let strip = gbx_render::sheet::hstack(&overlays, [18, 18, 22, 255], 2);
    let mut data = report.to_json();
    data["image"] = json!({
        "width": strip.width(),
        "height": strip.height(),
        "approx_tokens": gbx_render::approx_tokens(&strip),
        "note": "the reference in grey, the model in cyan; one view per panel",
    });
    data["provenance"] = json!(set
        .refs
        .iter()
        .map(|r| r.provenance())
        .collect::<Vec<_>>());
    Ok(Output::json(data).image(strip))
}

/// Desdobra a UV, assa os mapas e devolve o atlas de albedo como imagem.
///
/// O albedo é o mapa que se olha para saber se o desdobramento prestou: nele
/// dá para reconhecer a peça achatada. Oclusão e curvatura são medidas, e os
/// números delas estão no relatório.
pub fn unwrap(a: &Args, ctx: &Context) -> Result<Output> {
    let model = a.model(ctx)?;
    let mesh = model.graph.eval_main(&ctx.cache)?.mesh;
    let size = a.usize_or("size", 512);
    let o = gbx_uv::UvOptions {
        chart: gbx_uv::ChartOptions {
            spread_degrees: a.f64_or("spread", 55.0),
            ..Default::default()
        },
        texture_size: size,
        padding_texels: a.usize_or("padding", 4),
        max_overlap_fraction: a.f64_or("max_overlap", 1e-4),
        max_attempts: 3,
    };
    let (uvm, report) = gbx_uv::unwrap(&mesh, &o);
    let Some(g) = gbx_bake::gbuffer(&uvm, size) else {
        return Err(bad("unwrapping produced no usable UV"));
    };
    let albedo = gbx_bake::dilate(
        &gbx_bake::albedo(&uvm, &g),
        &g.valid,
        o.padding_texels.max(2),
    );
    let mut data = report.to_json();
    data["atlas_coverage"] = json!((g.coverage() * 10_000.0).round() / 10_000.0);
    data["mesh"] = json!({
        "triangles": uvm.triangle_count(),
        "vertices_before": mesh.vertex_count(),
        "vertices_after": uvm.vertex_count(),
        "note": "a seam is a split vertex: the mesh with UVs has more vertices",
    });
    data["image"] = json!({
        "width": albedo.width(),
        "height": albedo.height(),
        "approx_tokens": gbx_render::approx_tokens(&albedo),
        "note": "the albedo atlas; in it you can recognize the flattened part and see \
whether the unwrap was any good",
    });
    Ok(Output::json(data).image(albedo))
}
