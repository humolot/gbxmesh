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
    /// Esqueleto, pesos e animações. Com isto preenchido, a malha sai como
    /// **skin** e a solda é DESLIGADA: os pesos são por vértice, e soldar
    /// mudaria a lista deles por baixo.
    pub skin: Option<SkinData>,
    /// Alvos de morph, em DELTA de posição sobre a malha dada.
    ///
    /// Com algum alvo presente a solda é DESLIGADA, pela mesma razão que com
    /// skin: o delta é por vértice, na ordem da malha de entrada, e soldar
    /// reordenaria a lista por baixo. Um delta aplicado ao vértice errado não
    /// dá erro em lugar nenhum — o modelo abre e o personagem se contorce.
    pub morphs: Vec<MorphData>,
    /// Texturas de cor base, por slot de material.
    ///
    /// O PNG vai DENTRO do GLB, como `bufferView` e `image`. Arquivo solto ao
    /// lado chega quebrado em metade dos destinos: quem recebe um `.glb`
    /// espera um arquivo, e um caminho relativo que valia na máquina de quem
    /// exportou não vale na de quem importa.
    pub textures: Vec<TextureData>,
}

/// Um alvo de morph: o deslocamento de cada vértice em relação à malha base.
#[derive(Clone, Debug, PartialEq)]
pub struct MorphData {
    pub name: String,
    /// Um delta por vértice da malha, na mesma ordem.
    pub positions: Vec<[f32; 3]>,
}

/// Uma textura a embutir.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureData {
    /// Slot de material a que ela se aplica. Partes com este slot a recebem.
    pub slot: String,
    /// Os bytes de um PNG.
    pub png: Vec<u8>,
}

/// O rig, em dado puro.
///
/// `gbx-io` não conhece `gbx-rig` de propósito: o exportador só precisa das
/// listas, e manter a dependência de um lado só deixa os dois testáveis
/// sozinhos.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinData {
    pub joint_names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    /// Translação local de cada osso, do pai para ele.
    pub translations: Vec<[f32; 3]>,
    /// Matriz de bind inversa, 16 floats em ordem de COLUNA, como o glTF pede.
    pub inverse_bind: Vec<[f32; 16]>,
    /// Quatro ossos e quatro pesos por vértice da malha inteira.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub clips: Vec<Clip>,
}

/// Uma animação: tempos e, por osso, um quatérnio por tempo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub name: String,
    pub times: Vec<f32>,
    /// `rotations[osso][quadro]` em `[x, y, z, w]`. Osso sem trilha fica
    /// vazio e não vira canal.
    pub rotations: Vec<Vec<[f32; 4]>>,
}

impl Default for GlbOptions {
    fn default() -> Self {
        GlbOptions {
            weld_tolerance: Some(gbx_core::EPS_M),
            include_uv: true,
            include_color: true,
            generator: format!("gbxmesh {}", env!("CARGO_PKG_VERSION")),
            skin: None,
            morphs: Vec::new(),
            textures: Vec::new(),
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
    // Com skin, NÃO solda: os pesos são indexados por vértice da malha que
    // entrou, e soldar trocaria a lista por baixo deles. Quem quiser malha
    // soldada solda ANTES de calcular os pesos.
    // Solda desligada quando há skin OU morph: os dois guardam dado POR
    // VÉRTICE na ordem da malha de entrada, e soldar reordena a lista por
    // baixo sem avisar ninguém.
    let welded = match (o.weld_tolerance, &o.skin, o.morphs.is_empty()) {
        (_, Some(_), _) | (_, _, false) => mesh.clone(),
        (Some(tol), None, true) => mesh.welded(tol),
        (None, None, true) => mesh.clone(),
    };
    if let Some(s) = &o.skin {
        if s.joints.len() != welded.vertex_count() {
            return Err(crate::Error::Invalid(format!(
                "the rig has weights for {} vertices and the mesh has {}",
                s.joints.len(),
                welded.vertex_count()
            )));
        }
    }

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

    // As imagens entram antes das partes: o material precisa do índice da
    // textura no momento em que é criado, e material é criado sob demanda.
    let mut images: Vec<Value> = Vec::new();
    let mut textures: Vec<Value> = Vec::new();
    let mut textura_de_slot: BTreeMap<String, usize> = BTreeMap::new();
    for t in &o.textures {
        if t.png.is_empty() {
            continue;
        }
        let view = blob.view(&t.png, None);
        images.push(json!({
            "name": t.slot,
            "mimeType": "image/png",
            "bufferView": view,
        }));
        textures.push(json!({ "sampler": 0, "source": images.len() - 1 }));
        textura_de_slot.insert(t.slot.clone(), textures.len() - 1);
    }

    for part in welded.parts_or_whole() {
        if part.triangle_count() == 0 {
            continue;
        }
        let tris: Vec<usize> = (part.tris.start..part.tris.end).collect();
        let (sub, origem) = welded.subset_tris_mapped(&tris);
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

        // JOINTS_0 e WEIGHTS_0, remapeados pelo índice original do vértice.
        if let Some(s) = &o.skin {
            let mut jb = Vec::with_capacity(origem.len() * 8);
            let mut wb = Vec::with_capacity(origem.len() * 16);
            for v in &origem {
                let j = s.joints[*v as usize];
                let w = s.weights[*v as usize];
                for k in 0..4 {
                    jb.extend_from_slice(&j[k].to_le_bytes());
                    wb.extend_from_slice(&w[k].to_le_bytes());
                }
            }
            let view = blob.view(&jb, Some(TARGET_ARRAY_BUFFER));
            attributes.insert("JOINTS_0".into(), json!(accessors.len()));
            accessors.push(accessor(view, COMP_U16, n, "VEC4", false, None));
            let view = blob.view(&wb, Some(TARGET_ARRAY_BUFFER));
            attributes.insert("WEIGHTS_0".into(), json!(accessors.len()));
            accessors.push(accessor(view, COMP_F32, n, "VEC4", false, None));
        }

        let material = match &part.material {
            None => 0,
            Some(slot) => match material_index.get(slot) {
                Some(i) => *i,
                None => {
                    let mut pbr = json!({
                        "metallicFactor": o.metallic,
                        "roughnessFactor": o.roughness,
                    });
                    if let Some(i) = textura_de_slot.get(slot) {
                        pbr["baseColorTexture"] = json!({ "index": i, "texCoord": 0 });
                        // A cor base vira branca quando há textura: o fator
                        // MULTIPLICA a textura, e um fator colorido tingiria
                        // o desenho inteiro.
                        pbr["baseColorFactor"] = json!([1.0, 1.0, 1.0, 1.0]);
                    }
                    materials.push(json!({
                        "name": slot,
                        "doubleSided": true,
                        "pbrMetallicRoughness": pbr,
                    }));
                    material_index.insert(slot.clone(), materials.len() - 1);
                    materials.len() - 1
                }
            },
        };

        // Alvos de morph desta primitiva.
        //
        // Cada parte do glTF é um subconjunto de vértices da malha, com sua
        // própria numeração; `origem` é o que leva de volta ao índice
        // original, que é onde o delta mora.
        let mut alvos: Vec<Value> = Vec::new();
        for m in &o.morphs {
            if m.positions.len() != welded.vertex_count() {
                continue;
            }
            let deltas: Vec<[f32; 3]> = origem
                .iter()
                .map(|&i| m.positions[i as usize])
                .collect();
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for d in &deltas {
                for k in 0..3 {
                    lo[k] = lo[k].min(d[k]);
                    hi[k] = hi[k].max(d[k]);
                }
            }
            let flat: Vec<f32> = deltas.iter().flatten().copied().collect();
            let view = blob.view(&f32_bytes(&flat), Some(TARGET_ARRAY_BUFFER));
            let acc = accessors.len();
            accessors.push(accessor(view, COMP_F32, n, "VEC3", false, Some((lo, hi))));
            alvos.push(json!({ "POSITION": acc }));
        }

        let mut primitiva = Map::new();
        primitiva.insert("attributes".into(), Value::Object(attributes));
        primitiva.insert("indices".into(), json!(idx_acc));
        primitiva.insert("material".into(), json!(material));
        primitiva.insert("mode".into(), json!(4));
        if !alvos.is_empty() {
            primitiva.insert("targets".into(), json!(alvos));
        }
        let mut malha = Map::new();
        malha.insert("name".into(), json!(part.name));
        malha.insert("primitives".into(), json!([Value::Object(primitiva)]));
        if !alvos.is_empty() {
            // Pesos iniciais em zero: o modelo abre na forma base.
            malha.insert("weights".into(), json!(vec![0.0f64; alvos.len()]));
            // `targetNames` em `extras` é convenção, não parte do formato —
            // mas é o que Blender, three.js e os visualizadores leem. Sem
            // isso os alvos aparecem como "Key 0", "Key 1".
            malha.insert(
                "extras".into(),
                json!({ "targetNames": o.morphs.iter().map(|m| &m.name).collect::<Vec<_>>() }),
            );
        }
        meshes.push(Value::Object(malha));
        let mut node = Map::new();
        node.insert("name".into(), json!(part.name));
        node.insert("mesh".into(), json!(meshes.len() - 1));
        if o.skin.is_some() {
            node.insert("skin".into(), json!(0));
        }
        if let Some(p) = part.pivot {
            // O pivô vira a origem do nó: a engine gira a peça em torno dele.
            node.insert("extras".into(), json!({"pivot": [p.x, p.y, p.z]}));
        }
        if let Some(parent) = &part.parent {
            node.insert("extras".into(), json!({"parent": parent}));
        }
        nodes.push(Value::Object(node));
    }

    // Nós de osso. Entram DEPOIS dos nós de malha, então os índices dos nós
    // de malha já emitidos continuam valendo.
    let raizes_malha: Vec<usize> = (0..nodes.len()).collect();
    let mut skins: Vec<Value> = Vec::new();
    let mut animations: Vec<Value> = Vec::new();
    let mut raizes = raizes_malha.clone();
    if let Some(s) = &o.skin {
        let base = nodes.len();
        let mut filhos: Vec<Vec<usize>> = vec![Vec::new(); s.joint_names.len()];
        for (i, pai) in s.parents.iter().enumerate() {
            if let Some(p) = pai {
                filhos[*p].push(base + i);
            }
        }
        for (i, nome) in s.joint_names.iter().enumerate() {
            let mut n = Map::new();
            n.insert("name".into(), json!(nome));
            let tr = s.translations[i];
            n.insert("translation".into(), json!([tr[0], tr[1], tr[2]]));
            if !filhos[i].is_empty() {
                n.insert("children".into(), json!(filhos[i]));
            }
            nodes.push(Value::Object(n));
        }
        for (i, pai) in s.parents.iter().enumerate() {
            if pai.is_none() {
                raizes.push(base + i);
            }
        }

        let mut ibm = Vec::with_capacity(s.inverse_bind.len() * 64);
        for m in &s.inverse_bind {
            for v in m {
                ibm.extend_from_slice(&v.to_le_bytes());
            }
        }
        let view = blob.view(&ibm, None);
        let acc = accessors.len();
        accessors.push(accessor(
            view,
            COMP_F32,
            s.inverse_bind.len(),
            "MAT4",
            false,
            None,
        ));
        let raiz_osso = s.parents.iter().position(|p| p.is_none()).unwrap_or(0);
        skins.push(json!({
            "name": "skin",
            "joints": (base..base + s.joint_names.len()).collect::<Vec<_>>(),
            "inverseBindMatrices": acc,
            "skeleton": base + raiz_osso,
        }));

        for clip in &s.clips {
            if clip.times.is_empty() {
                continue;
            }
            let mut tb = Vec::with_capacity(clip.times.len() * 4);
            for v in &clip.times {
                tb.extend_from_slice(&v.to_le_bytes());
            }
            let view = blob.view(&tb, None);
            let t_acc = accessors.len();
            let (lo, hi) = (clip.times[0], clip.times[clip.times.len() - 1]);
            accessors.push(accessor(
                view,
                COMP_F32,
                clip.times.len(),
                "SCALAR",
                false,
                Some(([lo, 0.0, 0.0], [hi, 0.0, 0.0])),
            ));
            let mut canais: Vec<Value> = Vec::new();
            let mut amostradores: Vec<Value> = Vec::new();
            for (ji, quadros) in clip.rotations.iter().enumerate() {
                if quadros.len() != clip.times.len() {
                    continue;
                }
                let mut rb = Vec::with_capacity(quadros.len() * 16);
                for q in quadros {
                    for v in q {
                        rb.extend_from_slice(&v.to_le_bytes());
                    }
                }
                let view = blob.view(&rb, None);
                let r_acc = accessors.len();
                accessors.push(accessor(view, COMP_F32, quadros.len(), "VEC4", false, None));
                canais.push(json!({
                    "sampler": amostradores.len(),
                    "target": {"node": base + ji, "path": "rotation"},
                }));
                amostradores.push(json!({
                    "input": t_acc, "output": r_acc, "interpolation": "LINEAR",
                }));
            }
            if !canais.is_empty() {
                animations.push(json!({
                    "name": clip.name, "channels": canais, "samplers": amostradores,
                }));
            }
        }
    }

    let mut doc = json!({
        "asset": {"version": "2.0", "generator": o.generator},
        "scene": 0,
        "scenes": [{"nodes": raizes}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": blob.views,
        "buffers": [{"byteLength": blob.data.len()}],
    });
    if !textures.is_empty() {
        doc["images"] = json!(images);
        doc["textures"] = json!(textures);
        // Um amostrador só, linear com repetição: é o que um atlas de cor
        // quer. Filtragem por ponto deixaria o decalque serrilhado, e espelhar
        // não faz sentido num atlas, onde fora do chart não há nada.
        doc["samplers"] = json!([{
            "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497
        }]);
    }
    if !skins.is_empty() {
        doc["skins"] = json!(skins);
    }
    if !animations.is_empty() {
        doc["animations"] = json!(animations);
    }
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
        return Err(bad("not a GLB"));
    }
    if u32_at(4) != VERSION {
        return Err(bad("the GLB is not version 2"));
    }
    let mut doc = None;
    let mut bin = Vec::new();
    let mut at = 12usize;
    while at + 8 <= raw.len() {
        let len = u32_at(at) as usize;
        let kind = u32_at(at + 4);
        let start = at + 8;
        let end = start.checked_add(len).ok_or_else(|| bad("invalid chunk"))?;
        if end > raw.len() {
            return Err(bad("chunk runs past the end of the file"));
        }
        match kind {
            CHUNK_JSON => {
                doc = Some(
                    serde_json::from_slice::<Value>(&raw[start..end])
                        .map_err(|e| bad(&format!("invalid GLB JSON: {e}")))?,
                )
            }
            CHUNK_BIN => bin = raw[start..end].to_vec(),
            _ => {}
        }
        at = end + (4 - end % 4) % 4;
    }
    Ok((doc.ok_or_else(|| bad("GLB sem chunk JSON"))?, bin))
}

#[cfg(test)]
mod skin_tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn dados(n: usize, ossos: usize) -> SkinData {
        SkinData {
            joint_names: (0..ossos).map(|i| format!("osso{i}")).collect(),
            parents: (0..ossos).map(|i| i.checked_sub(1)).collect(),
            translations: (0..ossos).map(|_| [0.0, 0.5, 0.0]).collect(),
            inverse_bind: (0..ossos)
                .map(|i| {
                    let mut m = [0.0f32; 16];
                    m[0] = 1.0;
                    m[5] = 1.0;
                    m[10] = 1.0;
                    m[15] = 1.0;
                    m[13] = -0.5 * i as f32;
                    m
                })
                .collect(),
            joints: (0..n).map(|_| [0, 1, 0, 0]).collect(),
            weights: (0..n).map(|_| [0.6, 0.4, 0.0, 0.0]).collect(),
            clips: vec![Clip {
                name: "acena".into(),
                times: vec![0.0, 0.5, 1.0],
                rotations: vec![
                    Vec::new(),
                    vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.3, 0.954], [0.0, 0.0, 0.0, 1.0]],
                ],
            }],
        }
    }

    /// O GLB com skin tem de trazer as quatro coisas que uma engine procura:
    /// `skins`, os atributos por vértice, as matrizes de bind e os nós de osso.
    #[test]
    fn a_skinned_glb_carries_skin_joints_weights_and_bind_matrices() {
        let m = prims::cube(1.0, 2.0, 1.0, Srgb::WHITE).named("corpo");
        let o = GlbOptions {
            skin: Some(dados(m.vertex_count(), 3)),
            ..Default::default()
        };
        let glb = to_glb(&m, &o).unwrap();
        let (doc, _) = unpack_glb(&glb).unwrap();

        let skins = doc["skins"].as_array().expect("sem skins");
        assert_eq!(skins.len(), 1);
        assert_eq!(skins[0]["joints"].as_array().unwrap().len(), 3);
        assert!(skins[0]["inverseBindMatrices"].is_number());
        assert!(skins[0]["skeleton"].is_number());

        let prim = &doc["meshes"][0]["primitives"][0];
        assert!(prim["attributes"]["JOINTS_0"].is_number(), "{prim}");
        assert!(prim["attributes"]["WEIGHTS_0"].is_number(), "{prim}");
        assert_eq!(doc["nodes"][0]["skin"], json!(0));

        // Os nós de osso existem, com nome e translação, e o encadeamento
        // pai-filho está lá.
        let nodes = doc["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 1 + 3, "one mesh node and three bone nodes");
        assert_eq!(nodes[1]["name"], json!("osso0"));
        assert!(nodes[1]["children"].is_array());
        assert!(nodes[3]["children"].is_null(), "the tip has no child");

        // A cena lista a malha e a RAIZ do esqueleto, não os ossos do meio.
        let cena = doc["scenes"][0]["nodes"].as_array().unwrap();
        assert_eq!(cena.len(), 2, "{cena:?}");
    }

    /// Animação: um canal por osso que se mexe, nenhum pelos parados.
    #[test]
    fn the_animation_only_has_channels_for_joints_that_move() {
        let m = prims::cube(1.0, 2.0, 1.0, Srgb::WHITE).named("corpo");
        let o = GlbOptions {
            skin: Some(dados(m.vertex_count(), 3)),
            ..Default::default()
        };
        let (doc, _) = unpack_glb(&to_glb(&m, &o).unwrap()).unwrap();
        let anim = &doc["animations"][0];
        assert_eq!(anim["name"], json!("acena"));
        assert_eq!(anim["channels"].as_array().unwrap().len(), 1);
        assert_eq!(anim["channels"][0]["target"]["path"], json!("rotation"));
        // Alvo é o nó de osso 1, que vem depois do único nó de malha.
        assert_eq!(anim["channels"][0]["target"]["node"], json!(2));
    }

    /// Com skin, a SOLDA é desligada: os pesos são por vértice, e soldar
    /// trocaria a lista por baixo deles.
    #[test]
    fn welding_is_off_when_there_is_a_skin() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE).named("c");
        let n = m.vertex_count();
        let o = GlbOptions {
            weld_tolerance: Some(0.5),
            skin: Some(dados(n, 2)),
            ..Default::default()
        };
        let (doc, _) = unpack_glb(&to_glb(&m, &o).unwrap()).unwrap();
        let acc = doc["accessors"][0]["count"].as_u64().unwrap() as usize;
        assert_eq!(acc, n, "a malha foi soldada apesar do skin");
    }

    /// Pesos para outro número de vértices é erro, não aviso: exportar assim
    /// daria um personagem com a perna amarrada na orelha.
    #[test]
    fn a_mismatched_weight_count_is_refused() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE).named("c");
        let o = GlbOptions {
            skin: Some(dados(m.vertex_count() + 3, 2)),
            ..Default::default()
        };
        assert!(to_glb(&m, &o).is_err());
    }
}

#[cfg(test)]
mod skin_binary {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    /// Lê um acessor de volta do buffer. Testar o JSON não basta: o que a
    /// engine consome são os BYTES, e um deslocamento errado passa despercebido
    /// numa conferência de estrutura.
    fn read_f32(doc: &Value, bin: &[u8], acc: usize, comps: usize) -> Vec<f32> {
        let a = &doc["accessors"][acc];
        let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize
            + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let n = a["count"].as_u64().unwrap() as usize * comps;
        (0..n)
            .map(|i| {
                let k = off + i * 4;
                f32::from_le_bytes([bin[k], bin[k + 1], bin[k + 2], bin[k + 3]])
            })
            .collect()
    }
    fn read_u16(doc: &Value, bin: &[u8], acc: usize, comps: usize) -> Vec<u16> {
        let a = &doc["accessors"][acc];
        let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize
            + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let n = a["count"].as_u64().unwrap() as usize * comps;
        (0..n)
            .map(|i| {
                let k = off + i * 2;
                u16::from_le_bytes([bin[k], bin[k + 1]])
            })
            .collect()
    }

    /// As três coisas que uma engine recusa: peso que não soma um, índice de
    /// osso fora da faixa, e quatérnio não normalizado.
    #[test]
    fn the_exported_bytes_satisfy_what_an_engine_requires() {
        let m = prims::sphere(0.5, 24, 12, Srgb::WHITE).named("corpo");
        let n = m.vertex_count();
        let ossos: usize = 3;
        let mut d = SkinData {
            joint_names: (0..ossos).map(|i| format!("o{i}")).collect(),
            parents: (0..ossos).map(|i| i.checked_sub(1)).collect(),
            translations: vec![[0.0, 0.4, 0.0]; ossos],
            inverse_bind: (0..ossos)
                .map(|i| {
                    let mut mm = [0.0f32; 16];
                    mm[0] = 1.0;
                    mm[5] = 1.0;
                    mm[10] = 1.0;
                    mm[15] = 1.0;
                    mm[13] = -0.4 * i as f32;
                    mm
                })
                .collect(),
            joints: Vec::new(),
            weights: Vec::new(),
            clips: Vec::new(),
        };
        for i in 0..n {
            let a = (i % 3) as u16;
            let b = ((i + 1) % 3) as u16;
            d.joints.push([a, b, 0, 0]);
            // Pesos que NÃO somam exatamente um em f32, de propósito.
            d.weights.push([0.3333333, 0.3333333, 0.3333333, 0.0]);
        }
        let s = 0.70710677f32;
        d.clips.push(Clip {
            name: "gira".into(),
            times: vec![0.0, 1.0],
            rotations: vec![Vec::new(), vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, s, s]], Vec::new()],
        });

        let o = GlbOptions {
            skin: Some(d),
            ..Default::default()
        };
        let (doc, bin) = unpack_glb(&to_glb(&m, &o).unwrap()).unwrap();

        let at = &doc["meshes"][0]["primitives"][0]["attributes"];
        let w = read_f32(&doc, &bin, at["WEIGHTS_0"].as_u64().unwrap() as usize, 4);
        let j = read_u16(&doc, &bin, at["JOINTS_0"].as_u64().unwrap() as usize, 4);
        // O exportado tem só os vértices REFERENCIADOS por triângulo, que
        // podem ser menos que os da malha: a esfera tem vértice de costura que
        // nenhuma face usa. Conta pelo acessor, não pela malha.
        assert!(w.len() % 4 == 0 && !w.is_empty());
        assert!(w.len() <= n * 4);
        assert_eq!(w.len(), j.len());
        let vertices = w.len() / 4;
        let mut pior = 0.0f32;
        for k in 0..vertices {
            let soma: f32 = w[k * 4..k * 4 + 4].iter().sum();
            pior = pior.max((soma - 1.0).abs());
            for x in &j[k * 4..k * 4 + 4] {
                assert!((*x as usize) < ossos, "bone {x} out of range");
            }
        }
        assert!(pior < 1e-5, "weights do not sum to one: deviation {pior:e}");

        // Matrizes de bind: uma por osso.
        let ibm = read_f32(
            &doc,
            &bin,
            doc["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize,
            16,
        );
        assert_eq!(ibm.len(), ossos * 16);
        // Ordem de COLUNA: a translação mora nos índices 12, 13 e 14.
        assert!((ibm[16 + 13] - -0.4).abs() < 1e-6, "{:?}", &ibm[16..32]);

        // Quatérnios normalizados.
        let anim = &doc["animations"][0];
        let saida = anim["samplers"][0]["output"].as_u64().unwrap() as usize;
        let q = read_f32(&doc, &bin, saida, 4);
        for k in 0..q.len() / 4 {
            let n2: f32 = q[k * 4..k * 4 + 4].iter().map(|v| v * v).sum();
            assert!((n2.sqrt() - 1.0).abs() < 1e-5, "quaternion {k} is not normalized");
        }
        // E os tempos saem em ordem crescente, que é o que o amostrador exige.
        let entrada = anim["samplers"][0]["input"].as_u64().unwrap() as usize;
        let t = read_f32(&doc, &bin, entrada, 1);
        assert!(t.windows(2).all(|p| p[1] > p[0]), "{t:?}");
    }
    #[test]
    fn an_embedded_texture_travels_inside_the_glb() {
        // PNG ao lado do `.glb` chega quebrado em metade dos destinos: quem
        // recebe um arquivo espera um arquivo, e o caminho relativo que valia
        // na máquina de quem exportou não vale na de quem importa.
        let mut m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        m = m.with_material("pele");
        let png = gbx_render::Image::new(4, 4, [255, 0, 0, 255]).to_png();
        let o = GlbOptions {
            textures: vec![TextureData {
                slot: "pele".into(),
                png: png.clone(),
            }],
            ..Default::default()
        };
        let bytes = to_glb(&m, &o).unwrap();
        let (doc, buf) = unpack_glb(&bytes).unwrap();

        let imgs = doc["images"].as_array().expect("sem images");
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0]["mimeType"], "image/png");
        assert!(doc["samplers"].as_array().is_some_and(|s| s.len() == 1));
        assert_eq!(doc["textures"].as_array().unwrap().len(), 1);

        // O material da peça aponta para a textura, e a cor base vira branca:
        // o fator MULTIPLICA a textura, e um fator colorido tingiria o
        // desenho inteiro.
        let mat = doc["materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "pele")
            .expect("sem material `pele`");
        assert_eq!(mat["pbrMetallicRoughness"]["baseColorTexture"]["index"], 0);
        assert_eq!(
            mat["pbrMetallicRoughness"]["baseColorFactor"],
            serde_json::json!([1.0, 1.0, 1.0, 1.0])
        );

        // E os bytes do PNG estão mesmo no buffer.
        let view = &doc["bufferViews"][imgs[0]["bufferView"].as_u64().unwrap() as usize];
        let off = view["byteOffset"].as_u64().unwrap() as usize;
        let len = view["byteLength"].as_u64().unwrap() as usize;
        assert_eq!(&buf[off..off + len], &png[..]);
    }

    #[test]
    fn a_model_without_textures_gains_no_texture_fields() {
        // Documento com `images: []` é documento com ruído, e alguns
        // importadores reclamam de arranjo vazio.
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let bytes = to_glb(&m, &GlbOptions::default()).unwrap();
        let (doc, _) = unpack_glb(&bytes).unwrap();
        assert!(doc.get("images").is_none());
        assert!(doc.get("textures").is_none());
        assert!(doc.get("samplers").is_none());
    }
    #[test]
    fn morph_targets_carry_names_and_start_at_zero() {
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let n = m.vertex_count();
        let o = GlbOptions {
            morphs: vec![
                MorphData {
                    name: "alto".into(),
                    positions: vec![[0.0, 0.5, 0.0]; n],
                },
                MorphData {
                    name: "largo".into(),
                    positions: vec![[0.3, 0.0, 0.0]; n],
                },
            ],
            ..Default::default()
        };
        let (doc, _) = unpack_glb(&to_glb(&m, &o).unwrap()).unwrap();
        let malha = &doc["meshes"][0];
        let alvos = malha["primitives"][0]["targets"].as_array().unwrap();
        assert_eq!(alvos.len(), 2);
        // Pesos em zero: o modelo abre na forma base, não numa mistura.
        assert_eq!(malha["weights"], serde_json::json!([0.0, 0.0]));
        // `targetNames` é convenção e não parte do formato, mas é o que os
        // visualizadores leem. Sem isso os alvos viram "Key 0" e "Key 1".
        assert_eq!(
            malha["extras"]["targetNames"],
            serde_json::json!(["alto", "largo"])
        );
        // E o acessor do alvo traz min/max, que o glTF exige em POSITION.
        let a = &doc["accessors"][alvos[0]["POSITION"].as_u64().unwrap() as usize];
        assert_eq!(a["type"], "VEC3");
        assert!(a["min"].is_array() && a["max"].is_array());
    }

    #[test]
    fn welding_is_off_when_there_are_morphs() {
        // O delta é por vértice, na ordem da malha de entrada. Soldar
        // reordenaria a lista por baixo, e um delta no vértice errado não dá
        // erro em lugar nenhum: o modelo abre e o personagem se contorce.
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let n = m.vertex_count();
        let soldado = to_glb(&m, &GlbOptions::default()).unwrap();
        let com_morph = to_glb(
            &m,
            &GlbOptions {
                morphs: vec![MorphData {
                    name: "x".into(),
                    positions: vec![[0.1, 0.0, 0.0]; n],
                }],
                ..Default::default()
            },
        )
        .unwrap();
        let conta = |b: &[u8]| -> u64 {
            let (doc, _) = unpack_glb(b).unwrap();
            let a = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
                .as_u64()
                .unwrap() as usize;
            doc["accessors"][a]["count"].as_u64().unwrap()
        };
        assert_eq!(conta(&com_morph), n as u64, "a malha com morph foi soldada");
        assert!(
            conta(&soldado) <= conta(&com_morph),
            "a solda normal devia reduzir ou manter"
        );
    }

    #[test]
    fn a_morph_of_the_wrong_length_is_skipped_not_misapplied() {
        // Delta com contagem errada aplicado mesmo assim seria o pior caso:
        // nada reclama e o personagem sai torto.
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let o = GlbOptions {
            morphs: vec![MorphData {
                name: "torto".into(),
                positions: vec![[0.1, 0.0, 0.0]; 3],
            }],
            ..Default::default()
        };
        let (doc, _) = unpack_glb(&to_glb(&m, &o).unwrap()).unwrap();
        assert!(doc["meshes"][0]["primitives"][0].get("targets").is_none());
    }
}
