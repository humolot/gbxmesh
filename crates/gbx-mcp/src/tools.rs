//! As ferramentas. Cada uma devolve JSON, imagem, ou os dois.
//!
//! # A ferramenta que faltava no estado da arte
//!
//! Um servidor que expõe "construir" e "inspecionar" mas não devolve imagem
//! deixa o agente dirigindo um loop de crítica visual sem poder olhar. Aqui
//! [`render`], [`sheet`], [`zoom`], [`turntable`], [`diff`] e [`overlay`]
//! devolvem **conteúdo de imagem do protocolo**, não um caminho de arquivo que o
//! agente não consegue abrir.
//!
//! # Orçamento de token é parâmetro, não acidente
//!
//! Toda ferramenta de imagem reporta o custo aproximado em tokens junto com a
//! imagem, e o padrão é econômico: uma tira de quatro painéis em vez de quatro
//! imagens. Quem precisa de mais resolução pede.
//!
//! # `list_api` existe por um motivo específico
//!
//! Um agente inventa função que não existe. A referência da linguagem **como
//! dado**, devolvida pelo próprio motor, custa uma chamada e elimina a classe
//! inteira de erro.

use std::path::{Component, Path, PathBuf};

use gbx_core::V3;
use gbx_graph::Cache;
use gbx_mesh::Mesh;
use gbx_render::{Camera, Image, RenderOptions, Style};
use serde_json::{json, Map, Value};

use crate::base64;

/// Erro de ferramenta. Vira `isError` no protocolo, com a mensagem.
#[derive(Debug)]
pub struct ToolError(pub String);

impl<E: std::fmt::Display> From<E> for ToolError {
    fn from(e: E) -> ToolError {
        ToolError(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ToolError>;

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError(msg.into())
}

/// Contexto do servidor: a raiz do espaço de trabalho e o que é permitido.
pub struct Context {
    pub root: PathBuf,
    /// Escrita em disco. Desligada por padrão.
    pub allow_write: bool,
    pub cache: Cache,
}

impl Context {
    /// Resolve um caminho relativo ao espaço de trabalho.
    ///
    /// Recusa caminho absoluto e qualquer `..`. A verificação é sintática **e**
    /// canônica: um link simbólico apontando para fora passaria pela primeira e
    /// não passa pela segunda.
    pub fn scoped(&self, path: &str) -> Result<PathBuf> {
        let rel = Path::new(path);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(bad(format!(
                "`{path}`: use a path relative to the workspace, with no `..`"
            )));
        }
        let full = self.root.join(rel);
        let mut probe = full.clone();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        let real = std::fs::canonicalize(&probe)
            .map_err(|e| bad(format!("{}: {e}", probe.display())))?;
        if !real.starts_with(&self.root) {
            return Err(bad(format!("`{path}` escapes the workspace")));
        }
        Ok(full)
    }

    /// Versão pública, para os módulos de ferramenta fora deste arquivo.
    pub fn require_write_public(&self, tool: &str) -> Result<()> {
        self.require_write(tool)
    }

    fn require_write(&self, tool: &str) -> Result<()> {
        if self.allow_write {
            return Ok(());
        }
        Err(bad(format!(
            "`{tool}` writes to disk and this server is in read-only mode; \
start it with --allow-write"
        )))
    }
}

/// Argumentos de uma chamada, com leitores que erram com mensagem útil.
pub struct Args<'a>(pub &'a Value);

impl<'a> Args<'a> {
    pub fn str(&self, key: &str) -> Result<&'a str> {
        self.0
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| bad(format!("the text argument `{key}` is missing")))
    }
    pub fn str_or(&self, key: &str, default: &'a str) -> &'a str {
        self.0.get(key).and_then(Value::as_str).unwrap_or(default)
    }
    pub fn usize_or(&self, key: &str, default: usize) -> usize {
        self.0
            .get(key)
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(default)
    }
    pub fn f64_or(&self, key: &str, default: f64) -> f64 {
        self.0.get(key).and_then(Value::as_f64).unwrap_or(default)
    }
    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }
    /// Fonte do modelo: `model` é caminho, `source` é texto `.gbx` embutido.
    pub fn model(&self, ctx: &Context) -> Result<gbx_lang::Model> {
        if let Some(src) = self.0.get("source").and_then(Value::as_str) {
            return Ok(gbx_lang::parse(src)?);
        }
        let path = self.str("model").map_err(|_| {
            bad("give `model` (a relative path to a .gbx) or `source` (.gbx text)")
        })?;
        Ok(gbx_lang::load(&ctx.scoped(path)?)?)
    }
}

/// Resultado de uma ferramenta: JSON estruturado e imagens opcionais.
pub struct Output {
    pub data: Value,
    pub images: Vec<Image>,
}

impl Output {
    pub fn json(data: Value) -> Output {
        Output {
            data,
            images: Vec::new(),
        }
    }
    pub fn image(mut self, img: Image) -> Output {
        self.images.push(img);
        self
    }

    /// Monta o conteúdo do protocolo: texto com o JSON, e uma parte por imagem.
    pub fn to_content(&self) -> Vec<Value> {
        let mut out = vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&self.data).unwrap_or_default(),
        })];
        for img in &self.images {
            out.push(json!({
                "type": "image",
                "data": base64::encode(&img.to_png()),
                "mimeType": "image/png",
            }));
        }
        out
    }
}

/// Opções de render lidas dos argumentos.
fn render_options(a: &Args, mesh: &Mesh) -> Result<RenderOptions> {
    let mut o = RenderOptions::default();
    let size = a.usize_or("size", 512);
    o.size = (size, size);
    if let Some(v) = a.0.get("view").and_then(Value::as_str) {
        o.camera = Camera::parse(v)
            .ok_or_else(|| bad(format!("`{v}`: unknown view; see list_api")))?;
    }
    if let Some(s) = a.0.get("style").and_then(Value::as_str) {
        o.style = Style::parse(s).ok_or_else(|| bad(format!("`{s}`: use studio, toon or mask")))?;
    }
    o.supersample = a.usize_or("supersample", 2);
    o.shadows = a.bool_or("shadows", true);
    o.ambient_occlusion = a.bool_or("ambient_occlusion", true);
    o.outline = a.bool_or("outline", true);
    o.dimensions = a.bool_or("dimensions", false);
    o.zoom = a.f64_or("zoom", 1.0);
    if let Some(u) = a.0.get("ruler").and_then(Value::as_f64) {
        o.ruler = Some(u);
    }
    if let Some(l) = a.0.get("label").and_then(Value::as_str) {
        o.label = Some(l.to_string());
    }
    // Enquadramento compartilhado é o padrão: é o que torna duas chamadas
    // comparáveis.
    o.frame = mesh.used_bounds();
    Ok(o)
}

/// Resumo de uma imagem devolvida, com o custo em token.
fn image_info(img: &Image, note: &str) -> Value {
    json!({
        "width": img.width(),
        "height": img.height(),
        "approx_tokens": gbx_render::approx_tokens(img),
        "note": note,
    })
}

fn measures(mesh: &Mesh) -> Value {
    let t = mesh.topology();
    let b = mesh.used_bounds();
    let size = b.map(|x| x.size()).unwrap_or(V3::ZERO);
    let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
    json!({
        "triangles": mesh.triangle_count(),
        "vertices": mesh.vertex_count(),
        "size_m": {"x": r(size.x), "y": r(size.y), "z": r(size.z)},
        "center_m": b.map(|x| json!({"x": r(x.center().x), "y": r(x.center().y), "z": r(x.center().z)})),
        "volume_m3": r(mesh.volume()),
        "area_m2": r(mesh.area()),
        "parts": mesh.parts_or_whole().iter().map(|p| json!({
            "name": p.name, "triangles": p.triangle_count(), "material": p.material,
        })).collect::<Vec<_>>(),
        "topology": {
            "components": t.components,
            "open_edges": t.open_edges,
            "nonmanifold_edges": t.nonmanifold_edges,
            "flipped_edges": t.flipped_edges,
            "euler": t.euler,
            "closed": t.is_closed(),
            "consistently_oriented": t.is_consistently_oriented(),
        },
        "hash": mesh.hash().short(),
    })
}

/// Avalia um modelo e devolve a malha principal.
fn evaluate(a: &Args, ctx: &Context) -> Result<(gbx_lang::Model, Mesh)> {
    let model = a.model(ctx)?;
    let ev = model.graph.eval_main(&ctx.cache)?;
    Ok((model, ev.mesh))
}

// --------------------------------------------------------------- ferramentas

/// A API da linguagem, como dado.
pub fn list_api(_a: &Args, _ctx: &Context) -> Result<Output> {
    Ok(Output::json(json!({
        "language": "gbx",
        "conventions": {
            "length": "meter", "up": "+Y", "front": "+Z",
            "left_of_character": "+X",
            "primitive_origin": "every primitive is born centred; resting it is `ground`",
            "comment": "//",
        },
        "blocks": ["part", "field", "voxel"],
        "header": ["meta title", "meta note", "meta expect <dim> <min> <max>", "palette <name> #RRGGBB"],
        "primitives": [
            "cube w= h= d=", "plane w= d=", "grid w= d= nx= nz=",
            "sphere r= seg= rings=", "icosphere r= sub=",
            "cylinder r= h= seg=", "cone r= h= seg=", "frustum r0= r1= h= seg=",
            "capsule r= h= seg= rings=", "torus major= minor= seg= sides=",
            "lathe r,y r,y ... seg= cap=", "tube x,y,z ... r= sides=",
        ],
        "modifiers": [
            "move x y z", "scale s | scale x y z", "rotate <axis> <degrees> [about x,y,z]",
            "mirror <axis>", "material <slot>", "paint <colour> [where <region>]",
            "drop where <region>", "ground", "center", "standing", "flip", "outward",
            "weld [tol]", "flat", "smooth [degrees]", "pivot x,y,z [parent <name>]",
            "budget <n> [crease=]",
        ],
        "field_shapes": [
            "sphere x,y,z r", "ellipsoid x,y,z rx,ry,rz", "cube x,y,z hx,hy,hz [round=]",
            "capsule a b r", "tapered a b ra rb", "cone x,y,z r0 r1 h",
            "torus x,y,z major minor", "below_y v",
            "cut <shape>", "isect <shape>", "shell t", "offset d",
        ],
        "field_options": {"res": 0.012, "blend": 0.0, "sharp": true, "block": 8,
            "blend_guidance": "0.03 to 0.05 keeps neck and waist visible; above 0.06 everything melts"},
        "voxel": ["pal <char> #RRGGBB", "layer <slice> ...", "row <slice>"],
        "regions": ["all", "sphere c r", "ellipsoid c radii", "box min max",
            "slab <axis> min max", "above <axis> v", "below <axis> v",
            "cylinder <axis> c r", "and", "or", "not", "( )"],
        "outputs": ["model budget <n>", "lod <n> <n> ...", "collision hull|boxes|auto"],
        "reuse": ["copy <part> as <new>", "mirror <part> as <new> [axis]"],
        "views": gbx_render::NAMED.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "styles": ["studio", "toon", "mask"],
        "pitfalls": [
            "a colour patch is not a volume: use `paint ... where`, not a volume crossing the body",
            "an organic body is ONE fused mesh: use a `field` block with `blend`",
            "an unknown parameter is an error, not a silent default",
            "a LOD budget is an absolute number, not a fraction",
        ],
    })))
}

/// Mede um modelo sem escrever nada.
pub fn inspect(a: &Args, ctx: &Context) -> Result<Output> {
    let (model, mesh) = evaluate(a, ctx)?;
    let size = mesh.used_bounds().map(|b| b.size()).unwrap_or(V3::ZERO);
    Ok(Output::json(json!({
        "measures": measures(&mesh),
        "meta": model.meta.to_json(),
        "expect": model.check_expect(size),
        "graph": {"nodes": model.graph.len(), "deduped_inserts": model.graph.deduped(),
                  "outputs": model.graph.outputs().iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()},
    })))
}

/// Avalia texto `.gbx` embutido. Atalho para experimentar sem criar arquivo.
pub fn eval(a: &Args, ctx: &Context) -> Result<Output> {
    let src = a.str("source")?;
    let model = gbx_lang::parse(src)?;
    let mesh = model.graph.eval_main(&ctx.cache)?.mesh;
    let size = mesh.used_bounds().map(|b| b.size()).unwrap_or(V3::ZERO);
    Ok(Output::json(json!({
        "measures": measures(&mesh),
        "expect": model.check_expect(size),
    })))
}

/// Uma vista.
pub fn render(a: &Args, ctx: &Context) -> Result<Output> {
    let (_, mesh) = evaluate(a, ctx)?;
    let o = render_options(a, &mesh)?;
    let img = gbx_render::render(&mesh, &o);
    let data = json!({
        "view": o.camera.name(),
        "style": format!("{:?}", o.style).to_lowercase(),
        "image": image_info(&img, "an orthographic render; the scale does not change with the angle"),
        "measures": measures(&mesh),
    });
    Ok(Output::json(data).image(img))
}

/// Folha de contato: várias vistas numa tira, na mesma escala.
pub fn sheet(a: &Args, ctx: &Context) -> Result<Output> {
    let (_, mesh) = evaluate(a, ctx)?;
    let mut o = render_options(a, &mesh)?;
    if o.size.0 == 512 {
        // O padrão de uma vista é grande demais para quatro painéis: 512 cada um
        // custaria o dobro do orçamento da folha.
        o.size = (320, 320);
    }
    if o.ruler.is_none() {
        o.ruler = mesh
            .used_bounds()
            .map(|b| nice_unit(b.size().y.max(b.extent())));
    }
    o.dimensions = a.bool_or("dimensions", true);
    let views: Vec<Camera> = match a.0.get("views").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(|s| {
                Camera::parse(s).ok_or_else(|| bad(format!("`{s}`: unknown view")))
            })
            .collect::<Result<Vec<_>>>()?,
        None => gbx_render::DEFAULT_VIEWS.to_vec(),
    };
    let img = gbx_render::sheet(&mesh, &views, &o);
    let data = json!({
        "views": views.iter().map(|c| c.name()).collect::<Vec<_>>(),
        "image": image_info(&img, "one strip at the same scale; the first panel's ruler applies to all of them"),
        "measures": measures(&mesh),
    });
    Ok(Output::json(data).image(img))
}

/// Unidade de régua redonda para uma altura.
fn nice_unit(extent: f64) -> f64 {
    for u in [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0] {
        if extent / u <= 12.0 {
            return u;
        }
    }
    20.0
}

/// Aproxima numa parte nomeada.
pub fn zoom(a: &Args, ctx: &Context) -> Result<Output> {
    let (_, mesh) = evaluate(a, ctx)?;
    let part = a.str("part")?;
    let o = render_options(a, &mesh)?;
    let img = gbx_render::zoom_part(&mesh, part, &o)
        .ok_or_else(|| {
            let names: Vec<String> = mesh
                .parts_or_whole()
                .iter()
                .map(|p| p.name.clone())
                .collect();
            bad(format!("part `{part}` does not exist; there is {}", names.join(", ")))
        })?;
    let sub = mesh.part_mesh(part).unwrap_or_else(Mesh::empty);
    Ok(Output::json(json!({
        "part": part,
        "image": image_info(&img, "WARNING: zooming changes the scale; do not compare it with the sheet"),
        "measures": measures(&sub),
    }))
    .image(img))
}

/// Vários ângulos numa grade.
pub fn turntable(a: &Args, ctx: &Context) -> Result<Output> {
    let (_, mesh) = evaluate(a, ctx)?;
    let mut o = render_options(a, &mesh)?;
    if o.size.0 == 512 {
        o.size = (200, 200);
    }
    let count = a.usize_or("count", 8);
    let img = gbx_render::turntable(&mesh, count, &o);
    Ok(Output::json(json!({
        "count": count.clamp(2, 36),
        "image": image_info(&img, "angles around the model, same scale"),
    }))
    .image(img))
}

/// Diferença entre duas fontes, lado a lado.
pub fn diff(a: &Args, ctx: &Context) -> Result<Output> {
    let before = {
        let args = Args(a.0.get("before").ok_or_else(|| bad("falta `before`"))?);
        evaluate(&args, ctx)?.1
    };
    let after = {
        let args = Args(a.0.get("after").ok_or_else(|| bad("falta `after`"))?);
        evaluate(&args, ctx)?.1
    };
    // Enquadramento comum às duas: sem isso o diff mediria a diferença de
    // enquadramento, não de forma.
    let frame = gbx_render::shared_frame([&before, &after]);
    let mut o = render_options(a, &before)?;
    o.frame = frame;
    if o.size.0 == 512 {
        o.size = (320, 320);
    }
    let img = gbx_render::diff(
        &gbx_render::render(&before, &o),
        &gbx_render::render(&after, &o),
    );
    let deviation = gbx_remesh::measure(&before, &after, 4_000);
    let r = |x: f64| (x * 100_000.0).round() / 100_000.0;
    Ok(Output::json(json!({
        "image": image_info(&img, "before | after | difference; red disappeared, green appeared"),
        "triangles": {"before": before.triangle_count(), "after": after.triangle_count()},
        "deviation": {"max_m": r(deviation.max), "mean_m": r(deviation.mean),
                      "max_relative": r(deviation.max_relative),
                      "note": "a lower bound on the Hausdorff distance, by area sampling"},
    }))
    .image(img))
}

/// Confere `expect`, topologia e orçamento.
pub fn validate(a: &Args, ctx: &Context) -> Result<Output> {
    let (model, mesh) = evaluate(a, ctx)?;
    let size = mesh.used_bounds().map(|b| b.size()).unwrap_or(V3::ZERO);
    let expect = model.check_expect(size);
    let expect_ok = expect.iter().all(|e| e["ok"] == json!(true));
    let t = mesh.topology();
    let budget = a.0.get("budget").and_then(Value::as_u64).map(|b| b as usize);
    let mut findings: Vec<Value> = Vec::new();
    for e in &expect {
        if e["ok"] != json!(true) {
            findings.push(json!({
                "severity": "fail",
                "what": format!("dimension `{}` outside the declared range", e["dim"].as_str().unwrap_or("")),
                "measured": e["measured"], "min": e["min"], "max": e["max"],
            }));
        }
    }
    if t.nonmanifold_edges > 0 {
        findings.push(json!({"severity": "fail", "what": "non-manifold edges",
                             "count": t.nonmanifold_edges,
                             "why": "no engine deals well with an edge shared by three faces"}));
    }
    if t.flipped_edges > 0 {
        findings.push(json!({"severity": "fail", "what": "inconsistent orientation",
                             "count": t.flipped_edges, "why": "aparece como face preta no render"}));
    }
    if t.open_edges > 0 {
        findings.push(json!({"severity": "note", "what": "arestas abertas",
                             "count": t.open_edges,
                             "why": "correct on a sheet or cloth; a hole in a solid"}));
    }
    if let Some(b) = budget {
        if mesh.triangle_count() > b {
            findings.push(json!({"severity": "fail", "what": "above the requested budget",
                                 "triangles": mesh.triangle_count(), "budget": b}));
        }
    }
    let ok = findings.iter().all(|f| f["severity"] != json!("fail"));
    Ok(Output::json(json!({
        "ok": ok,
        "expect": expect,
        "expect_ok": if model.meta.expect.is_empty() { Value::Null } else { json!(expect_ok) },
        "findings": findings,
        "measures": measures(&mesh),
    })))
}

/// Distância entre duas partes, de centro e de superfície.
pub fn measure(a: &Args, ctx: &Context) -> Result<Output> {
    let (_, mesh) = evaluate(a, ctx)?;
    let names: Vec<String> = mesh.parts_or_whole().iter().map(|p| p.name.clone()).collect();
    let pick = |key: &str| -> Result<Mesh> {
        let n = a.str(key)?;
        mesh.part_mesh(n)
            .ok_or_else(|| bad(format!("part `{n}` does not exist; there is {}", names.join(", "))))
    };
    let first = pick("part")?;
    let r = |x: f64| (x * 100_000.0).round() / 100_000.0;
    let Some(fb) = first.used_bounds() else {
        return Err(bad("the part is empty"));
    };
    let mut out = json!({
        "part": a.str("part")?,
        "size_m": {"x": r(fb.size().x), "y": r(fb.size().y), "z": r(fb.size().z)},
        "center_m": {"x": r(fb.center().x), "y": r(fb.center().y), "z": r(fb.center().z)},
        "min_y_m": r(fb.min.y),
        "max_y_m": r(fb.max.y),
        "triangles": first.triangle_count(),
    });
    if a.0.get("other").is_some() {
        let second = pick("other")?;
        let Some(sb) = second.used_bounds() else {
            return Err(bad("the other part is empty"));
        };
        // Distância de superfície, não só de centro: é ela que diz se as peças
        // se tocam, flutuam ou se interpenetram.
        let bvh = gbx_remesh::Bvh::build(&second);
        let mut closest = f64::INFINITY;
        for i in 0..first.vertex_count() {
            closest = closest.min(bvh.distance(first.vertex(i)));
        }
        out["other"] = json!(a.str("other")?);
        out["center_distance_m"] = json!(r((fb.center() - sb.center()).length()));
        out["surface_gap_m"] = json!(r(closest));
        out["touching"] = json!(closest <= fb.extent().max(sb.extent()) * 0.01);
    }
    Ok(Output::json(out))
}

/// Compara o malhador rápido com o de referência, campo por campo.
pub fn verify(a: &Args, ctx: &Context) -> Result<Output> {
    let model = a.model(ctx)?;
    let min_iou = a.f64_or("min_iou", 0.98);
    let size = a.usize_or("silhouette", 256);
    let mut fields = Vec::new();
    for (i, node) in model.graph.nodes().iter().enumerate() {
        let gbx_graph::Op::Field {
            tape, res, sharp, block, color,
        } = &node.op
        else {
            continue;
        };
        let mut o = gbx_field::MeshOptions::default().res(*res).sharp(*sharp);
        o.block = *block;
        o.color = *color;
        let (fast, stats) = gbx_field::mesh(tape, &o);
        let (slow, _) = gbx_field::reference(tape, &o);
        let iou = gbx_field::silhouette::worst_iou(&fast, &slow, size);
        fields.push(json!({
            "node": i,
            "instructions": tape.len(),
            "res": res,
            "triangles": fast.triangle_count(),
            "reference_triangles": slow.triangle_count(),
            "pruned_percent": (stats.pruned_fraction() * 1000.0).round() / 10.0,
            "sample_ratio": (stats.sample_ratio() * 100.0).round() / 100.0,
            "worst_iou": (iou * 100_000.0).round() / 100_000.0,
            "ok": iou >= min_iou,
        }));
    }
    if fields.is_empty() {
        return Err(bad("the model has no distance field to compare"));
    }
    let ok = fields.iter().all(|f| f["ok"] == json!(true));
    Ok(Output::json(json!({"min_iou": min_iou, "fields": fields, "ok": ok})))
}

/// Constrói e escreve os artefatos. Precisa de permissão de escrita.
pub fn build(a: &Args, ctx: &Context) -> Result<Output> {
    ctx.require_write("build")?;
    let (model, mesh) = evaluate(a, ctx)?;
    let out_dir = ctx.scoped(a.str_or("out", "out"))?;
    let stem = a.str_or("name", "model").to_string();
    std::fs::create_dir_all(&out_dir)?;

    let mut written = Vec::new();
    let mut total = 0usize;
    for (name, node) in model.graph.outputs() {
        let sub = if name == "model" {
            mesh.clone()
        } else {
            model.graph.eval(*node, &ctx.cache)?.mesh
        };
        if sub.is_empty() {
            continue;
        }
        let file = if name == "model" {
            format!("{stem}.glb")
        } else {
            format!("{stem}.{name}.glb")
        };
        let path = out_dir.join(&file);
        gbx_io::write(&sub, &path)?;
        let bytes = std::fs::metadata(&path)?.len() as usize;
        total += bytes;
        written.push(json!({
            "name": name, "file": file, "triangles": sub.triangle_count(), "bytes": bytes,
        }));
    }
    let size = mesh.used_bounds().map(|b| b.size()).unwrap_or(V3::ZERO);
    Ok(Output::json(json!({
        "outputs": written,
        "total_bytes": total,
        "measures": measures(&mesh),
        "expect": model.check_expect(size),
    })))
}

/// Descrição de uma ferramenta para `tools/list`.
pub fn schema(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    let mut p = Map::new();
    if let Value::Object(o) = props {
        p.extend(o);
    }
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(p),
            "required": required,
            "additionalProperties": false,
        },
    })
}
