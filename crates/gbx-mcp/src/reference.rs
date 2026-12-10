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
            bad("`references` precisa ser uma lista de {path, view, source} — e `source` é \
obrigatório: imagem de referência tem dono")
        })?;
    if list.is_empty() {
        return Err(bad("`references` está vazia"));
    }
    let height = a
        .0
        .get("height_m")
        .and_then(Value::as_f64)
        .ok_or_else(|| {
            bad("declare `height_m`, a altura real do objeto: silhueta não tem escala, e sem \
uma medida real nada depois disso está em metros")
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
            .ok_or_else(|| bad(format!("referência {i}: falta `path`")))?;
        let view = get("view")
            .ok_or_else(|| bad(format!("referência {i}: falta `view` (front, left, back, right, three_quarter, ou `yaw,pitch`)")))?;
        let source = get("source").unwrap_or("").trim();
        if source.is_empty() {
            return Err(bad(format!(
                "referência {i} (`{path}`): falta `source`. Declare de onde a imagem veio e sob \
que licença — vai para o registro de auditoria junto com o SHA-256"
            )));
        }
        let label = get("label").unwrap_or(view).to_string();
        let full = ctx.scoped(path)?;
        refs.push(
            ReferenceSet::load(&full, &label, view, source, &o)
                .map_err(|e| bad(format!("referência {i} (`{path}`): {e}")))?,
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
        "note": "as máscaras extraídas, para conferir se a extração acertou",
    });
    Ok(Output::json(data).image(strip))
}

/// Paleta pronta para colar num `.gbx`.
pub fn palette(a: &Args, ctx: &Context) -> Result<Output> {
    let set = build_set(a, ctx)?;
    let k = a.usize_or("colors", 6);
    let swatches = set.palette(k);
    if swatches.is_empty() {
        return Err(bad("não consegui extrair cor nenhuma; confira a máscara"));
    }
    let prefix = a.str_or("prefix", "cor_");
    Ok(Output::json(json!({
        "colors": gbx_ref::palette::to_json(&swatches),
        "gbx": gbx_ref::palette::to_gbx(&swatches, prefix),
        "note": "agrupamento em espaço linear; em sRGB a média de duas cores escuras puxa para \
o claro e a paleta sai lavada",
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
        "warning": "ENVELOPE, não reconstrução: serve de blockout e nunca de entrega final. \
Silhueta não enxerga concavidade.",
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
        "note": "referência em cinza, modelo em ciano; uma vista por painel",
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
        return Err(bad("o desdobramento não produziu UV utilizável"));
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
        "note": "a costura é vértice dividido: a malha com UV tem mais vértices",
    });
    data["image"] = json!({
        "width": albedo.width(),
        "height": albedo.height(),
        "approx_tokens": gbx_render::approx_tokens(&albedo),
        "note": "atlas de albedo; nele dá para reconhecer a peça achatada e ver se o \
desdobramento prestou",
    });
    Ok(Output::json(data).image(albedo))
}
