//! glTF 2.0 binário (GLB), indexado.
//!
//! # O arquivo que sai
//!
//! - Um **nó e uma malha por parte nomeada**, para a engine importar peças
//!   selecionáveis em vez de um blob.
//! - **Índices**: `u16` quando a parte tem até 65 536 vértices, `u32` acima.
//!   A maioria das peças de um asset cabe em 16 bits, o que corta o buffer de
//!   índices pela metade.
//! - **COLOR_0** em quatro bytes normalizados, em **linear**, que é o que o
//!   glTF define. A conversão de sRGB acontece aqui, uma vez, não no sombreador.
//! - **Material por slot**: partes que declaram o mesmo slot compartilham o
//!   material, então vinte tijolos não geram vinte materiais.
//!
//! # O que ainda não sai (fases seguintes)
//!
//! Quantização de posição (`KHR_mesh_quantization`), compressão
//! (`EXT_meshopt_compression`/Draco), textura, skin e animação. O lugar deles no
//! documento é a fase 3, 6 e 7; aqui o compromisso é um arquivo correto e
//! pequeno sem extensão nenhuma, que todo importador abre.

use std::collections::BTreeMap;

use gbx_mesh::Mesh;
use serde_json::{json, Map, Value};

use crate::Result;

const MAGIC: u32 = 0x4654_6C67; // "glTF"
const VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

const TARGET_ARRAY_BUFFER: u32 = 34_962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34_963;
const COMP_U8: u32 = 5_121;
const COMP_U16: u32 = 5_123;
const COMP_U32: u32 = 5_125;
const COMP_F32: u32 = 5_126;

/// Opções de exportação.
#[derive(Clone, Debug)]
pub struct GlbOptions {
    /// Solda os vértices antes de exportar, com esta tolerância em metros.
    /// `None` exporta como está.
    pub weld_tolerance: Option<f64>,
    /// Inclui UV quando a malha tiver.
    pub include_uv: bool,
    /// Inclui cor por vértice quando a malha tiver.
    pub include_color: bool,
    /// Texto do campo `asset.generator`.
    pub generator: String,
    /// Fator de metalicidade do material padrão.
    pub metallic: f64,
    /// Fator de rugosidade do material padrão.
    pub roughness: f64,
}

impl Default for GlbOptions {
    fn default() -> Self {
        GlbOptions {
            weld_tolerance: Some(gbx_core::EPS_M),
            include_uv: true,
            include_color: true,
            generator: format!("gbxmesh {}", env!("CARGO_PKG_VERSION")),
            metallic: 0.0,
            roughness: 0.85,
        }
    }
}

/// Acumula os bytes do buffer único, mantendo o alinhamento que o glTF exige.
#[derive(Default)]
struct Blob {
    data: Vec<u8>,
    views: Vec<Value>,
}

impl Blob {
    /// O glTF exige que `byteOffset` de um acessor seja múltiplo do tamanho do
    /// seu componente. Alinhar em 4 cobre todos os casos usados aqui.
    fn align(&mut self) {
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
    }

    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.align();
        let offset = self.data.len();
        self.data.extend_from_slice(bytes);
        let mut v = Map::new();
        v.insert("buffer".into(), json!(0));
        v.insert("byteOffset".into(), json!(offset));
        v.insert("byteLength".into(), json!(bytes.len()));
        if let Some(t) = target {
            v.insert("target".into(), json!(t));
        }
        self.views.push(Value::Object(v));
        self.views.len() - 1
    }
}

fn accessor(
    view: usize,
    component: u32,
    count: usize,
    kind: &str,
    normalized: bool,
    bounds: Option<([f32; 3], [f32; 3])>,
) -> Value {
    let mut a = Map::new();
    a.insert("bufferView".into(), json!(view));
    a.insert("componentType".into(), json!(component));
    a.insert("count".into(), json!(count));
    a.insert("type".into(), json!(kind));
    if normalized {
        a.insert("normalized".into(), json!(true));
    }
    // POSITION exige min/max; o visualizador usa para enquadrar sem ler o buffer.
    if let Some((lo, hi)) = bounds {
        a.insert("min".into(), json!(lo));
        a.insert("max".into(), json!(hi));
    }
    Value::Object(a)
}

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Empacota documento e buffer no contêiner GLB.
pub fn pack_glb(doc: &Value, binary: Vec<u8>) -> Vec<u8> {
    let mut json_chunk = serde_json::to_vec(doc).unwrap_or_default();
    // Preenchimento do JSON é espaço; do binário é zero. O validador cobra isso.
    while json_chunk.len() % 4 != 0 {
        json_chunk.push(b' ');
    }
    let mut bin = binary;
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + json_chunk.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_chunk);
    if !bin.is_empty() {
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bin);
    }
    out
}

/// Exporta a malha como GLB.
pub fn to_glb(mesh: &Mesh, o: &GlbOptions) -> Result<Vec<u8>> {
    let welded = match o.weld_tolerance {
        Some(tol) => mesh.welded(tol),
        None => mesh.clone(),
    };

    let mut blob = Blob::default();
    let mut accessors: Vec<Value> = Vec::new();
    let mut meshes: Vec<Value> = Vec::new();
    let mut nodes: Vec<Value> = Vec::new();
    // Slot de material -> índice. `None` é o material padrão, sempre o índice 0.
    let mut material_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut materials: Vec<Value> = vec![json!({
        "name": "default",
        "doubleSided": true,
        "pbrMetallicRoughness": {
            "metallicFactor": o.metallic,
            "roughnessFactor": o.roughness,
        }
    })];

    for part in welded.parts_or_whole() {
        if part.triangle_count() == 0 {
            continue;
        }
        let tris: Vec<usize> = (part.tris.start..part.tris.end).collect();
        let sub = welded.subset_tris(&tris);
        if sub.is_empty() {
            continue;
        }
        let n = sub.vertex_count();

        // POSITION
        let flat: Vec<f32> = sub.positions().iter().flatten().copied().collect();
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in sub.positions() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let view = blob.view(&f32_bytes(&flat), Some(TARGET_ARRAY_BUFFER));
        let pos_acc = accessors.len();
        accessors.push(accessor(view, COMP_F32, n, "VEC3", false, Some((lo, hi))));

        let mut attributes = Map::new();
        attributes.insert("POSITION".into(), json!(pos_acc));

        if let Some(ns) = sub.normals() {
            let flat: Vec<f32> = ns.iter().flatten().copied().collect();
            let view = blob.view(&f32_bytes(&flat), Some(TARGET_ARRAY_BUFFER));
            attributes.insert("NORMAL".into(), json!(accessors.len()));
            accessors.push(accessor(view, COMP_F32, n, "VEC3", false, None));
        }
        if o.include_uv {
            if let Some(uv) = sub.uvs() {
                let flat: Vec<f32> = uv.iter().flatten().copied().collect();
                let view = blob.view(&f32_bytes(&flat), Some(TARGET_ARRAY_BUFFER));
                attributes.insert("TEXCOORD_0".into(), json!(accessors.len()));
                accessors.push(accessor(view, COMP_F32, n, "VEC2", false, None));
            }
        }
        if o.include_color {
            if let Some(cs) = sub.colors() {
                // Quatro bytes por vértice, em linear: um terço do custo de f32x3.
                let bytes: Vec<u8> = cs.iter().flat_map(|c| c.to_linear_u8()).collect();
                let view = blob.view(&bytes, Some(TARGET_ARRAY_BUFFER));
                attributes.insert("COLOR_0".into(), json!(accessors.len()));
                accessors.push(accessor(view, COMP_U8, n, "VEC4", true, None));
            }
        }

        // Índices: 16 bits quando couberem.
        let (bytes, component) = if n <= u16::MAX as usize + 1 {
            let mut b = Vec::with_capacity(sub.indices().len() * 2);
            for i in sub.indices() {
                b.extend_from_slice(&(*i as u16).to_le_bytes());
            }
            (b, COMP_U16)
        } else {
            let mut b = Vec::with_capacity(sub.indices().len() * 4);
            for i in sub.indices() {
                b.extend_from_slice(&i.to_le_bytes());
            }
            (b, COMP_U32)
        };
        let view = blob.view(&bytes, Some(TARGET_ELEMENT_ARRAY_BUFFER));
        let idx_acc = accessors.len();
        accessors.push(accessor(
            view,
            component,
            sub.indices().len(),
            "SCALAR",
            false,
            None,
        ));

        let material = match &part.material {
            None => 0,
            Some(slot) => *material_index.entry(slot.clone()).or_insert_with(|| {
                materials.push(json!({
                    "name": slot,
                    "doubleSided": true,
                    "pbrMetallicRoughness": {
                        "metallicFactor": o.metallic,
                        "roughnessFactor": o.roughness,
                    }
                }));
                materials.len() - 1
            }),
        };

        meshes.push(json!({
            "name": part.name,
            "primitives": [{
                "attributes": Value::Object(attributes),
                "indices": idx_acc,
                "material": material,
                "mode": 4,
            }],
        }));
        let mut node = Map::new();
        node.insert("name".into(), json!(part.name));
        node.insert("mesh".into(), json!(meshes.len() - 1));
        if let Some(p) = part.pivot {
            // O pivô vira a origem do nó: a engine gira a peça em torno dele.
            node.insert("extras".into(), json!({"pivot": [p.x, p.y, p.z]}));
        }
        if let Some(parent) = &part.parent {
            node.insert("extras".into(), json!({"parent": parent}));
        }
        nodes.push(Value::Object(node));
    }

    let doc = json!({
        "asset": {"version": "2.0", "generator": o.generator},
        "scene": 0,
        "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": blob.views,
        "buffers": [{"byteLength": blob.data.len()}],
    });
    Ok(pack_glb(&doc, blob.data))
}

/// Lê o documento JSON e o buffer de um GLB. Serve aos testes e à inspeção.
pub fn unpack_glb(raw: &[u8]) -> Result<(Value, Vec<u8>)> {
    let bad = |m: &str| crate::Error::Invalid(m.to_string());
    if raw.len() < 20 {
        return Err(bad("GLB truncado"));
    }
    let u32_at = |i: usize| u32::from_le_bytes([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]]);
    if u32_at(0) != MAGIC {
        return Err(bad("não é um GLB"));
    }
    if u32_at(4) != VERSION {
        return Err(bad("GLB não é versão 2"));
    }
    let mut doc = None;
    let mut bin = Vec::new();
    let mut at = 12usize;
    while at + 8 <= raw.len() {
        let len = u32_at(at) as usize;
        let kind = u32_at(at + 4);
        let start = at + 8;
        let end = start.checked_add(len).ok_or_else(|| bad("chunk inválido"))?;
        if end > raw.len() {
            return Err(bad("chunk passa do fim do arquivo"));
        }
        match kind {
            CHUNK_JSON => {
                doc = Some(
                    serde_json::from_slice::<Value>(&raw[start..end])
                        .map_err(|e| bad(&format!("JSON do GLB inválido: {e}")))?,
                )
            }
            CHUNK_BIN => bin = raw[start..end].to_vec(),
            _ => {}
        }
        at = end + (4 - end % 4) % 4;
    }
    Ok((doc.ok_or_else(|| bad("GLB sem chunk JSON"))?, bin))
}
