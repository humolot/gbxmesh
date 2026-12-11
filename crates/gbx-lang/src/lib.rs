//! `.gbx`: a linguagem declarativa do gbxmesh.
//!
//! # A forma de um arquivo
//!
//! ```text
//! meta title "Mascote"
//! meta expect height 0.60 0.80
//!
//! palette pelo    #7D5A3C
//! palette barriga #F4EDC4
//!
//! part tronco
//!   capsule r=0.16 h=0.14 seg=32 rings=10 color=pelo
//!   scale 1 1 0.85
//!   move 0 0.30 0
//!   paint barriga where ellipsoid 0,0.30,0.05 0.125,0.145,0.15 and above z 0.01
//!
//! part orelha_L
//!   sphere r=0.052 seg=18 rings=10 color=pelo
//!   move 0.085 0.675 -0.01
//!
//! mirror orelha_L as orelha_R
//!
//! model standing
//! ```
//!
//! Uma linha é uma instrução. Não há bloco com chaves, nem continuação de linha,
//! nem expressão aritmética: fórmula, laço e importação são trabalho do `.gbxs`.
//! O recuo é estético e não muda significado algum, e comentário é `//`.
//!
//! # O que o arquivo produz
//!
//! Um [`gbx_graph::Graph`], não uma malha. As partes entram na ordem em que
//! aparecem, `model` aplica as operações finais sobre o conjunto, e a saída
//! `model` é declarada automaticamente.
//!
//! # Duas decisões que valem explicação
//!
//! - **`copy X as Y` reaproveita o nó de `X`.** Como o grafo é deduplicado por
//!   conteúdo, cem pedras copiadas da mesma fonte avaliam uma vez. Isso não é
//!   otimização posterior: é consequência da estrutura.
//! - **Parâmetro desconhecido é erro, não aviso.** Num formato declarativo, um
//!   `seg=32` escrito `segs=32` e ignorado em silêncio produz um modelo
//!   diferente do que o autor leu, e nada aponta para a causa.

use std::collections::BTreeMap;
use std::path::Path;

use std::sync::Arc;

use gbx_core::{Axis, ContentHash, Srgb, Xform, V2, V3};
use gbx_field::{tape::Id as FieldId, TapeBuilder};
use gbx_graph::{op, Graph, NodeId, Op, ScatterOptions};
use gbx_remesh::Collision;
use gbx_voxel::{Anchor, VoxelGrid};
use serde_json::{json, Value};

pub mod lex;
pub mod region;

use lex::{Line, LexError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Syntax(#[from] LexError),
    #[error("{0}")]
    Graph(#[from] gbx_graph::GraphError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Export(#[from] gbx_io::Error),
    /// Algo que o modelo declarou não pôde ser montado.
    #[error("{0}")]
    Pipeline(String),
    #[error("linha {line}: {source}")]
    Voxel {
        line: usize,
        #[source]
        source: gbx_voxel::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Dimensão medida, para o contrato `expect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Width,
    Height,
    Depth,
}

impl Dim {
    pub fn parse(s: &str) -> Option<Dim> {
        match s.to_ascii_lowercase().as_str() {
            "width" | "largura" | "x" => Some(Dim::Width),
            "height" | "altura" | "y" => Some(Dim::Height),
            "depth" | "profundidade" | "z" => Some(Dim::Depth),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Dim::Width => "width",
            Dim::Height => "height",
            Dim::Depth => "depth",
        }
    }
    /// Valor medido desta dimensão, em metros.
    pub fn of(self, size: V3) -> f64 {
        match self {
            Dim::Width => size.x,
            Dim::Height => size.y,
            Dim::Depth => size.z,
        }
    }
}

/// Faixa esperada de uma dimensão: o contrato numérico do modelo.
#[derive(Clone, Copy, Debug)]
pub struct Expect {
    pub dim: Dim,
    pub min: f64,
    pub max: f64,
}

pub mod pipeline;
pub use pipeline::Assembled;

/// O que o arquivo declara além da geometria.
#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub title: Option<String>,
    pub notes: Vec<String>,
    pub expect: Vec<Expect>,
    pub palette: BTreeMap<String, Srgb>,
    /// Orçamentos dos níveis de detalhe, em triângulos, do mais caro ao mais barato.
    ///
    /// São **absolutos e escritos**, não frações deduzidas da contagem final.
    /// Fração exigiria avaliar o grafo para saber o orçamento, e um número que o
    /// autor não escreveu é um número que ele não controla.
    pub lod: Vec<usize>,
    /// Proxy de colisão pedido.
    pub collision: Option<Collision>,
    /// Textura autoral do modelo.
    pub texture: Option<TextureSpec>,
}

/// Um atlas de cor desenhado pelo autor.
///
/// É do MODELO, não da peça: um personagem tem um atlas, não um por parte.
/// Vários atlas significariam vários materiais, vários desenhos e a mesma
/// decisão repetida — e o motivo de existir textura aqui é justamente juntar
/// o que a cor de vértice não consegue separar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextureSpec {
    /// Nome do slot de material.
    pub slot: String,
    /// Lado do atlas, em texels.
    pub size: usize,
    /// Dilatação da borda dos charts, em texels.
    pub padding: usize,
    pub decals: Vec<gbx_bake::Decal>,
}

impl Meta {
    pub fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "notes": self.notes,
            "expect": self.expect.iter().map(|e| json!({
                "dim": e.dim.name(), "min": e.min, "max": e.max
            })).collect::<Vec<_>>(),
            "palette": self.palette.iter().map(|(k, c)| {
                let b = c.to_rgba8().0;
                (k.clone(), json!(format!("#{:02X}{:02X}{:02X}", b[0], b[1], b[2])))
            }).collect::<serde_json::Map<_, _>>(),
            "lod": self.lod,
            "collision": self.collision.map(|c| format!("{c:?}").to_lowercase()),
        })
    }
}

/// Um modelo lido de um arquivo: o grafo e o que foi declarado sobre ele.
#[derive(Debug)]
pub struct Model {
    pub graph: Graph,
    pub meta: Meta,
    /// Endereço do texto-fonte. Muda a cada edição, inclusive de comentário.
    pub source_hash: ContentHash,
    /// Nomes das partes, na ordem de declaração.
    pub part_names: Vec<String>,
    /// O rig, quando o modelo declara um.
    pub rig: Option<Rig>,
    /// Alvos de morph declarados num bloco `body`.
    ///
    /// Guardados como ESPECIFICAÇÃO, não como malha: o delta só pode ser
    /// calculado na hora de exportar, contra a malha que de fato saiu.
    pub morphs: Option<MorphSet>,
}

/// Um corpo base e as variantes dele.
#[derive(Clone, Debug, PartialEq)]
pub struct MorphSet {
    pub base: gbx_body::Body,
    pub variants: Vec<(String, gbx_body::Body)>,
}

/// Esqueleto, parâmetros de pesagem e animações de um modelo.
#[derive(Clone, Debug)]
pub struct Rig {
    pub skeleton: gbx_rig::Skeleton,
    pub bind: gbx_rig::BindOptions,
    pub clips: Vec<gbx_rig::Clip>,
}

impl Model {
    /// Confere as faixas declaradas em `expect` contra o tamanho medido.
    pub fn check_expect(&self, size: V3) -> Vec<Value> {
        self.meta
            .expect
            .iter()
            .map(|e| {
                let got = e.dim.of(size);
                json!({
                    "dim": e.dim.name(),
                    "min": e.min,
                    "max": e.max,
                    "measured": (got * 10_000.0).round() / 10_000.0,
                    "ok": got >= e.min && got <= e.max,
                })
            })
            .collect()
    }
}

/// Bloco em construção: uma parte e o nó onde ela está.
///
/// `node` é `None` entre o `part <nome>` e a primitiva que lhe dá geometria.
/// Um `NodeId` sentinela seria mais curto e abriria a porta para um índice
/// inválido escapar para o grafo; `Option` fecha essa porta no tipo.
struct Block {
    name: String,
    node: Option<NodeId>,
    /// Entra no modelo final? Um `prop` existe só para ser espalhado.
    exported: bool,
}

/// Bloco `field`: acumula formas num campo de distância.
///
/// A acumulação é da esquerda para a direita, como alguém desenha: a primeira
/// forma é o começo, cada `add` funde na anterior pelo raio de `blend`, `cut`
/// subtrai e `isect` interseciona.
struct FieldBlock {
    name: String,
    builder: TapeBuilder,
    current: Option<FieldId>,
    blend: f64,
    res: f64,
    sharp: bool,
    block: usize,
}

/// Bloco `voxel`: paleta de caracteres e camadas de arte em texto.
struct VoxelBlock {
    name: String,
    cell: f64,
    greedy: bool,
    anchor: Anchor,
    palette: std::collections::BTreeMap<char, Srgb>,
    layers: Vec<Vec<String>>,
}

/// O bloco aberto no momento.
enum Open {
    Part(Block),
    Field(FieldBlock),
    Voxel(VoxelBlock),
    Scatter(ScatterBlock),
    Terrain(TerrainBlock),
    Skeleton(SkeletonBlock),
    Clip(ClipBlock),
    Sweep(SweepBlock),
    Plant(PlantBlock),
    Cloth(ClothBlock),
    Texture(TextureSpec),
    Body(BodyBlock),
    Tiles(TilesBlock),
    City(CityBlock),
}

/// Bloco `city`.
struct CityBlock {
    name: String,
    spec: gbx_city::City,
}

const CITY_VERBS: &[&str] = &[
    "avenue", "alley", "block", "lot", "setback", "floor", "floors", "downtown", "empty", "landmark",
    "road", "pavement", "wall", "roof",
];

/// Bloco `tiles`.
struct TilesBlock {
    name: String,
    spec: gbx_wfc::Grid,
    /// A malha de cada peça, na MESMA ordem das peças.
    ///
    /// A operação é variádica e casa peça com entrada pelo índice: as duas
    /// listas crescem juntas ou o kit monta a geometria errada calada.
    nodes: Vec<gbx_graph::NodeId>,
}

const TILES_VERBS: &[&str] = &["tile", "edge", "fix"];
const TEXTURE_VERBS: &[&str] = &["decal"];

/// Bloco `body`.
struct BodyBlock {
    name: String,
    spec: gbx_body::Body,
    /// Nome e proporções de cada variante, na ordem declarada.
    morphs: Vec<(String, gbx_body::Proportions)>,
}

const BODY_VERBS: &[&str] = &[
    "head", "neck", "shoulders", "chest", "waist", "hips", "arm", "leg", "depth", "sleeve",
    "trouser", "skin", "hair", "shirt", "trousers", "shoes", "naming", "morph",
];

/// Bloco `cloth`.
struct ClothBlock {
    name: String,
    spec: gbx_cloth::Cloth,
}

const CLOTH_VERBS: &[&str] = &[
    "pin", "gravity", "wind", "gust", "steps", "relax", "stiffness", "damping", "friction",
    "sphere", "floor", "height", "upright", "gather",
];

/// Bloco `sweep`: perfil, caminho e parâmetros.
struct SweepBlock {
    name: String,
    path: Vec<V3>,
    profile: Option<gbx_curve::Profile>,
    to: Option<gbx_curve::Profile>,
    options: gbx_curve::SweepOptions,
    color: Srgb,
}

/// Bloco `plant`: a gramática e a tartaruga.
struct PlantBlock {
    name: String,
    system: gbx_grammar::LSystem,
    turtle: gbx_grammar::TurtleOptions,
    mesh: gbx_grammar::PlantMesh,
}

const SWEEP_VERBS: &[&str] = &["profile", "to", "at", "smooth", "rings", "scale", "twist", "caps", "close"];
const PLANT_VERBS: &[&str] = &[
    "axiom", "rule", "iterations", "angle", "step", "radius", "thin", "shorten", "gravity",
    "sides", "leaf", "smooth",
];

/// Bloco `skeleton`: acumula ossos.
struct SkeletonBlock {
    name: String,
    skel: gbx_rig::Skeleton,
}

/// Animação antes de virar índices: nome, e por quadro o tempo e os giros por
/// nome de osso.
type ClipCru = (String, Vec<(f64, Vec<(String, V3)>)>);

/// Bloco `clip`: acumula quadros de animação.
struct ClipBlock {
    name: String,
    frames: Vec<(f64, Vec<(String, V3)>)>,
}

/// Bloco `terrain`: acumula a receita do campo de altura.
struct TerrainBlock {
    name: String,
    spec: gbx_terrain::Terrain,
}

/// Verbos do bloco `terrain`. `tint` e não `paint` de propósito: `paint` é
/// modificador de malha, e dois significados para a mesma palavra dentro e
/// fora do bloco seria armadilha.
const TERRAIN_VERBS: &[&str] = &[
    "add", "noise", "scale", "flatten", "terrace", "clip", "skirt", "tint", "erode",
];

/// Bloco `scatter`: acumula os parâmetros do espalhamento.
struct ScatterBlock {
    name: String,
    prop: NodeId,
    target: NodeId,
    options: ScatterOptions,
}

/// Verbos que pertencem ao bloco `scatter`. Qualquer outro encerra o bloco,
/// como em `field` e `voxel`.
const SCATTER_VERBS: &[&str] = &[
    "count", "seed", "spacing", "size", "yaw", "sink", "slope", "tilt", "area", "at",
];

impl Open {
    fn name(&self) -> &str {
        match self {
            Open::Part(b) => &b.name,
            Open::Field(f) => &f.name,
            Open::Voxel(v) => &v.name,
            Open::Scatter(s) => &s.name,
            Open::Terrain(t) => &t.name,
            Open::Skeleton(s) => &s.name,
            Open::Clip(c) => &c.name,
            Open::Sweep(s) => &s.name,
            Open::Plant(p) => &p.name,
            Open::Cloth(c) => &c.name,
            Open::Tiles(t) => &t.name,
            Open::Texture(t) => &t.slot,
            Open::Body(b) => &b.name,
            Open::City(c) => &c.name,
        }
    }
}

/// Verbos que só existem dentro de um bloco `field`.
const FIELD_VERBS: &[&str] = &[
    "sphere", "ellipsoid", "cube", "capsule", "tapered", "cone", "torus", "below_y", "cut",
    "isect", "shell", "offset",
];

/// Verbos que só existem dentro de um bloco `voxel`.
const VOXEL_VERBS: &[&str] = &["pal", "layer", "row"];

/// Modificadores de malha.
///
/// Esta lista existe para decidir quando um bloco `field` ou `voxel` termina.
/// A regra ingênua — "qualquer verbo que não é meu fecha o bloco" — transforma
/// todo erro de digitação dentro do bloco na mensagem errada: `spehre` viraria
/// "o campo ficou sem forma alguma", apontando para o lugar errado. Com a lista,
/// só um modificador de verdade fecha o bloco, e o resto é erro do bloco.
const MODIFIER_VERBS: &[&str] = &[
    "move", "scale", "rotate", "mirror", "material", "paint", "drop", "ground", "center",
    "standing", "flip", "outward", "weld", "flat", "smooth", "pivot", "budget", "displace",
    "array",
];

struct Builder {
    graph: Graph,
    meta: Meta,
    /// Nome da parte para o nó que a produz.
    parts: BTreeMap<String, NodeId>,
    /// Ordem de declaração, que é a ordem no `join`.
    order: Vec<String>,
    open: Option<Open>,
    /// Nomes marcados com `hidden`: existem como peça, não entram no modelo.
    ///
    /// É o que `prop` é para `part`, só que para os blocos geradores. Sem
    /// isto, uma varredura usada como folha de uma copa aparece DUAS vezes:
    /// dentro da copa e sozinha na origem. Um conjunto à parte, em vez de um
    /// campo em cada tipo de bloco, porque a regra é uma só e vale para todos.
    hidden: std::collections::BTreeSet<String>,
    skeletons: BTreeMap<String, gbx_rig::Skeleton>,
    clips: Vec<ClipCru>,
    morphs: Option<MorphSet>,
    rig: Option<(String, gbx_rig::BindOptions)>,
}

impl Builder {
    fn color(&self, line: &Line, text: &str) -> Result<Srgb> {
        if let Some(c) = self.meta.palette.get(text) {
            return Ok(*c);
        }
        if let Some(c) = Srgb::parse(text) {
            return Ok(c);
        }
        let known: Vec<&str> = self.meta.palette.keys().map(|s| s.as_str()).collect();
        Err(line
            .error(format!(
                "cor `{text}` não é #RRGGBB nem nome da paleta{}",
                if known.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", known.join(", "))
                }
            ))
            .into())
    }

    /// Cor de um par `color=`, com o cinza padrão quando ausente.
    fn color_pair(&self, line: &Line) -> Result<Srgb> {
        match line.pair("color") {
            Some(t) => self.color(line, t),
            None => Ok(Srgb::DEFAULT),
        }
    }

    fn check_pairs(&self, line: &Line, known: &[&str]) -> Result<()> {
        let unknown = line.unknown_pairs(known);
        if !unknown.is_empty() {
            return Err(line
                .error(format!(
                    "parâmetro desconhecido: {}; `{}` aceita {}",
                    unknown.join(", "),
                    line.verb(),
                    known.join(", ")
                ))
                .into());
        }
        Ok(())
    }

    /// Lê uma primitiva. `None` quando o verbo não é primitiva.
    fn primitive(&self, line: &Line) -> Result<Option<Op>> {
        let v = line.verb();
        let color = self.color_pair(line)?;
        let op = match v.as_str() {
            "cube" => {
                self.check_pairs(line, &["w", "h", "d", "color"])?;
                Op::Cube {
                    w: line.num_or("w", 1.0)?,
                    h: line.num_or("h", 1.0)?,
                    d: line.num_or("d", 1.0)?,
                    color,
                }
            }
            "plane" => {
                self.check_pairs(line, &["w", "d", "color"])?;
                Op::Plane {
                    w: line.num_or("w", 1.0)?,
                    d: line.num_or("d", 1.0)?,
                    color,
                }
            }
            "grid" => {
                self.check_pairs(line, &["w", "d", "nx", "nz", "color"])?;
                Op::Grid {
                    w: line.num_or("w", 1.0)?,
                    d: line.num_or("d", 1.0)?,
                    nx: line.count_or("nx", 8)?,
                    nz: line.count_or("nz", 8)?,
                    color,
                }
            }
            "sphere" => {
                self.check_pairs(line, &["r", "seg", "rings", "color"])?;
                Op::Sphere {
                    r: line.num_or("r", 0.5)?,
                    segments: line.count_or("seg", 32)?,
                    rings: line.count_or("rings", 16)?,
                    color,
                }
            }
            "icosphere" => {
                self.check_pairs(line, &["r", "sub", "color"])?;
                Op::Icosphere {
                    r: line.num_or("r", 0.5)?,
                    subdivisions: line.count_or("sub", 2)?,
                    color,
                }
            }
            "cylinder" => {
                self.check_pairs(line, &["r", "h", "seg", "color"])?;
                Op::Cylinder {
                    r: line.num_or("r", 0.5)?,
                    h: line.num_or("h", 1.0)?,
                    segments: line.count_or("seg", 32)?,
                    color,
                }
            }
            "cone" => {
                self.check_pairs(line, &["r", "h", "seg", "color"])?;
                Op::Cone {
                    r: line.num_or("r", 0.5)?,
                    h: line.num_or("h", 1.0)?,
                    segments: line.count_or("seg", 32)?,
                    color,
                }
            }
            "frustum" => {
                self.check_pairs(line, &["r0", "r1", "h", "seg", "color"])?;
                Op::Frustum {
                    r0: line.num_or("r0", 0.5)?,
                    r1: line.num_or("r1", 0.3)?,
                    h: line.num_or("h", 1.0)?,
                    segments: line.count_or("seg", 32)?,
                    color,
                }
            }
            "capsule" => {
                self.check_pairs(line, &["r", "h", "seg", "rings", "color"])?;
                Op::Capsule {
                    r: line.num_or("r", 0.2)?,
                    h: line.num_or("h", 0.5)?,
                    segments: line.count_or("seg", 24)?,
                    rings: line.count_or("rings", 8)?,
                    color,
                }
            }
            "torus" => {
                self.check_pairs(line, &["major", "minor", "seg", "sides", "color"])?;
                Op::Torus {
                    major: line.num_or("major", 0.5)?,
                    minor: line.num_or("minor", 0.15)?,
                    segments: line.count_or("seg", 32)?,
                    sides: line.count_or("sides", 12)?,
                    color,
                }
            }
            "lathe" => {
                self.check_pairs(line, &["seg", "cap", "color"])?;
                let mut profile: Vec<V2> = Vec::new();
                for w in line.rest() {
                    profile.push(line.vec2(w)?);
                }
                if profile.len() < 2 {
                    return Err(line
                        .error("`lathe` precisa de pelo menos dois pontos raio,altura")
                        .into());
                }
                Op::Lathe {
                    profile,
                    segments: line.count_or("seg", 32)?,
                    color,
                    cap: line.pair("cap").unwrap_or("true") != "false",
                }
            }
            "roof" => {
                self.check_pairs(
                    line,
                    &[
                        "w", "d", "h", "curve", "lift", "flare", "tip", "thickness", "along", "rings",
                        "color",
                    ],
                )?;
                Op::Roof {
                    options: Box::new(gbx_mesh::prims::RoofOptions {
                        width: line.num_or("w", 1.0)?,
                        depth: line.num_or("d", 1.0)?,
                        height: line.num_or("h", 0.6)?,
                        curve: line.num_or("curve", 2.0)?,
                        lift: line.num_or("lift", 0.12)?,
                        flare: line.num_or("flare", 0.10)?,
                        tip: line.num_or("tip", 4.0)?,
                        thickness: line.num_or("thickness", 0.03)?,
                        along: line.count_or("along", 6)?,
                        rings: line.count_or("rings", 5)?,
                    }),
                    color,
                }
            }
            "tube" => {
                self.check_pairs(line, &["r", "sides", "color"])?;
                let mut path: Vec<V3> = Vec::new();
                for w in line.rest() {
                    path.push(line.vec3(w)?);
                }
                if path.len() < 2 {
                    return Err(line.error("`tube` precisa de pelo menos dois pontos").into());
                }
                Op::Tube {
                    path,
                    radius: vec![line.num_or("r", 0.05)?],
                    sides: line.count_or("sides", 12)?,
                    color,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(op))
    }

    /// Lê um modificador. `None` quando o verbo não é modificador.
    fn modifier(&self, line: &Line) -> Result<Option<Op>> {
        let v = line.verb();
        let r = line.rest();
        let n = |i: usize| -> Result<f64> {
            let t = r
                .get(i)
                .ok_or_else(|| line.error(format!("`{v}` precisa de mais um número")))?;
            Ok(line.number(t)?)
        };
        let op = match v.as_str() {
            "move" => op::translate(n(0)?, n(1)?, n(2)?),
            "scale" => match r.len() {
                1 => op::scale(n(0)?, n(0)?, n(0)?),
                3 => op::scale(n(0)?, n(1)?, n(2)?),
                _ => return Err(line.error("`scale` recebe 1 ou 3 números").into()),
            },
            "rotate" => {
                let axis = line.axis(r.first().map(|s| s.as_str()).unwrap_or(""))?;
                let deg = n(1)?;
                match r.get(2).map(|s| s.as_str()) {
                    None => op::rotate(axis, deg),
                    Some("about") => {
                        let pivot = line.vec3(
                            r.get(3)
                                .ok_or_else(|| line.error("`about` precisa de x,y,z"))?,
                        )?;
                        Op::Transform(Xform::rotate_about(axis, deg, pivot))
                    }
                    Some(other) => {
                        return Err(line
                            .error(format!("esperava `about` depois do ângulo, veio `{other}`"))
                            .into())
                    }
                }
            }
            "mirror" if r.len() == 1 => op::mirror(line.axis(&r[0])?),

            // `displace amp freq` mais pares.
            "displace" => {
                self.check_pairs(
                    line,
                    &["amp", "freq", "oct", "gain", "seed", "along", "bias"],
                )?;
                let along = match line.pair("along") {
                    None => gbx_mesh::displace::Along::Normal,
                    Some("normal") => gbx_mesh::displace::Along::Normal,
                    Some("radial") => gbx_mesh::displace::Along::Radial,
                    Some(outro) => gbx_mesh::displace::Along::Axis(line.axis(outro)?),
                };
                Op::Displace {
                    options: Box::new(gbx_mesh::displace::DisplaceOptions {
                        amplitude: line.num_or("amp", 0.1)?,
                        frequency: line.num_or("freq", 1.0)?.max(1e-6),
                        octaves: line.count_or("oct", 3)?.clamp(1, 8) as u32,
                        gain: line.num_or("gain", 0.5)?.clamp(0.05, 0.95),
                        lacunarity: 2.0,
                        seed: line.num_or("seed", 1.0)? as i64,
                        along,
                        bias: line.num_or("bias", 0.0)?.clamp(-1.0, 1.0),
                    }),
                }
            }

            // `array radial n=12 ...` ou `array line n=7 step=0,0.2,0`.
            "array" => {
                let modo = r
                    .first()
                    .map(|s| s.to_ascii_lowercase())
                    .ok_or_else(|| line.error("`array` precisa de `radial` ou `line`"))?;
                self.check_pairs(
                    line,
                    &["n", "axis", "radius", "tilt", "start", "step", "scale", "twist"],
                )?;
                let n = line.count_or("n", 6)?.clamp(1, 4096);
                let pattern = match modo.as_str() {
                    "radial" => gbx_mesh::array::Pattern::Radial {
                        count: n,
                        axis: match line.pair("axis") {
                            None => Axis::Y,
                            Some(a) => line.axis(a)?,
                        },
                        radius: line.num_or("radius", 0.0)?,
                        tilt: line.num_or("tilt", 0.0)?,
                        start: line.num_or("start", 0.0)?,
                    },
                    "line" => gbx_mesh::array::Pattern::Line {
                        count: n,
                        step: match line.pair("step") {
                            None => {
                                return Err(line
                                    .error("`array line` precisa de `step=x,y,z`")
                                    .into())
                            }
                            Some(s) => line.vec3(s)?,
                        },
                    },
                    outro => {
                        return Err(line
                            .error(format!("`array {outro}`: use `radial` ou `line`"))
                            .into())
                    }
                };
                Op::ArrayOp {
                    options: Box::new(gbx_mesh::array::ArrayOptions {
                        pattern,
                        scale: line.num_or("scale", 1.0)?.max(1e-4),
                        twist: line.num_or("twist", 0.0)?,
                    }),
                }
            }
            "material" => Op::Material(
                r.first()
                    .ok_or_else(|| line.error("`material` precisa do nome do slot"))?
                    .clone(),
            ),
            "paint" => {
                let color = self.color(
                    line,
                    r.first()
                        .ok_or_else(|| line.error("`paint` precisa de uma cor"))?,
                )?;
                match r.get(1).map(|s| s.to_ascii_lowercase()) {
                    None => Op::Paint(color),
                    Some(w) if w == "where" => Op::PaintRegion {
                        region: region::parse(line, &r[2..])?,
                        color,
                    },
                    Some(w) => {
                        return Err(line
                            .error(format!("esperava `where` depois da cor, veio `{w}`"))
                            .into())
                    }
                }
            }
            "drop" => {
                if r.first().map(|s| s.to_ascii_lowercase()).as_deref() != Some("where") {
                    return Err(line.error("`drop` precisa de `where <região>`").into());
                }
                Op::DropRegion {
                    region: region::parse(line, &r[1..])?,
                }
            }
            "ground" => Op::OnGround,
            "center" => Op::Centered,
            "standing" => Op::Standing,
            "flip" => Op::Flip,
            "outward" => Op::Outward,
            "weld" => Op::Weld {
                tolerance: match r.first() {
                    Some(t) => line.number(t)?,
                    None => gbx_core::EPS_M,
                },
            },
            "flat" => Op::FlatNormals,
            "smooth" => Op::SmoothNormals {
                crease_degrees: match r.first() {
                    Some(t) => line.number(t)?,
                    None => 45.0,
                },
            },
            "budget" => {
                let budget = line.count(
                    r.first()
                        .ok_or_else(|| line.error("`budget` precisa de um número de triângulos"))?,
                    "budget",
                )?;
                self.check_pairs(line, &["crease"])?;
                Op::Decimate {
                    budget,
                    crease_degrees: line.num_or("crease", 45.0)?,
                }
            }
            "pivot" => {
                let pivot = line.vec3(
                    r.first()
                        .ok_or_else(|| line.error("`pivot` precisa de x,y,z"))?,
                )?;
                let parent = match r.get(1).map(|s| s.to_ascii_lowercase()) {
                    None => None,
                    Some(w) if w == "parent" => Some(
                        r.get(2)
                            .ok_or_else(|| line.error("`parent` precisa de um nome"))?
                            .clone(),
                    ),
                    Some(w) => {
                        return Err(line
                            .error(format!("esperava `parent`, veio `{w}`"))
                            .into())
                    }
                };
                Op::Pivot { pivot, parent }
            }
            _ => return Ok(None),
        };
        Ok(Some(op))
    }

    /// Fecha o bloco aberto. Uma parte declarada e nunca preenchida é erro: o
    /// autor escreveu `part` e esqueceu a geometria, e um modelo com uma peça
    /// faltando em silêncio é pior que um erro de sintaxe.
    fn close_block(&mut self, at_line: usize) -> Result<()> {
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let fail = |message: String| -> Error {
            LexError {
                line: at_line,
                message,
            }
            .into()
        };
        // Esqueleto e animação não são peças: eles não entram na lista de
        // partes, e fechá-los é só guardá-los no modelo.
        match open {
            Open::Skeleton(s) => {
                if s.skel.is_empty() {
                    return Err(fail(format!("o esqueleto `{}` ficou sem osso", s.name)));
                }
                self.skeletons.insert(s.name, s.skel);
                return Ok(());
            }
            Open::Clip(c) => {
                if c.frames.is_empty() {
                    return Err(fail(format!("a animação `{}` ficou sem quadro", c.name)));
                }
                self.clips.push((c.name, c.frames));
                return Ok(());
            }
            Open::Texture(t) => {
                // Textura não é peça: não entra no grafo nem na lista de
                // partes. Ela é uma instrução sobre o modelo inteiro.
                self.meta.texture = Some(t);
                return Ok(());
            }
            outro => self.open = Some(outro),
        }
        let open = self.open.take().expect("acabou de ser devolvido");
        let exported = match &open {
            Open::Part(b) => b.exported,
            outro => !self.hidden.contains(outro.name()),
        };
        let (name, node) = match open {
            // Tratada acima, com retorno: textura não vira nó.
            Open::Texture(_) => unreachable!("textura sai antes de virar peça"),
            Open::Part(b) => {
                let Some(node) = b.node else {
                    return Err(fail(format!("a parte `{}` ficou sem geometria", b.name)));
                };
                (b.name, node)
            }
            Open::Field(f) => {
                let Some(root) = f.current else {
                    return Err(fail(format!("o campo `{}` ficou sem forma alguma", f.name)));
                };
                let name = f.name;
                let tape = f.builder.build(root);
                let node = self.graph.source(Op::Field {
                    tape: Arc::new(tape),
                    res: f.res,
                    sharp: f.sharp,
                    block: f.block,
                    color: None,
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Voxel(v) => {
                if v.layers.is_empty() {
                    return Err(fail(format!("o voxel `{}` ficou sem camada", v.name)));
                }
                let grid = VoxelGrid::from_layers(&v.layers, v.cell, &v.palette)
                    .map_err(|source| Error::Voxel {
                        line: at_line,
                        source,
                    })?
                    .anchored(v.anchor);
                let name = v.name;
                let node = self.graph.source(Op::Voxels {
                    grid: Arc::new(grid),
                    greedy: v.greedy,
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Terrain(t) => {
                if t.spec.layers.is_empty() {
                    return Err(fail(format!(
                        "o terreno `{}` ficou sem camada alguma: ele seria um plano",
                        t.name
                    )));
                }
                let name = t.name;
                let node = self.graph.source(Op::Terrain {
                    spec: Arc::new(t.spec),
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Skeleton(_) | Open::Clip(_) => {
                unreachable!("esqueleto e animação saem antes, no ramo acima")
            }
            Open::Sweep(s) => {
                let Some(profile) = s.profile else {
                    return Err(fail(format!(
                        "a varredura `{}` ficou sem `profile`",
                        s.name
                    )));
                };
                if s.path.len() < 2 {
                    return Err(fail(format!(
                        "a varredura `{}` precisa de pelo menos dois `at`",
                        s.name
                    )));
                }
                let name = s.name;
                let node = self.graph.source(Op::Sweep {
                    path: s.path,
                    profile: Box::new(profile),
                    to: s.to.map(Box::new),
                    options: Box::new(s.options),
                    color: s.color,
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Body(bb) => {
                let name = bb.name;
                if !bb.morphs.is_empty() {
                    if self.morphs.is_some() {
                        return Err(fail(format!(
                            "`{name}` declara morph e outro corpo já declarou: o glTF liga os \
                             alvos a UMA malha, então só um corpo do modelo pode tê-los"
                        )));
                    }
                    self.morphs = Some(MorphSet {
                        base: bb.spec.clone(),
                        variants: bb
                            .morphs
                            .iter()
                            .map(|(n, p)| {
                                (
                                    n.clone(),
                                    gbx_body::Body {
                                        proportions: *p,
                                        ..bb.spec.clone()
                                    },
                                )
                            })
                            .collect(),
                    });
                }
                // O esqueleto do corpo entra na lista: um corpo paramétrico
                // sem esqueleto obrigaria o autor a escrever à mão um que já
                // existe e que tem de combinar com as proporções.
                self.skeletons
                    .insert(name.clone(), bb.spec.skeleton());
                let node = self.graph.source(Op::Body {
                    spec: Box::new(bb.spec),
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::City(c) => {
                let name = c.name;
                let node = self.graph.source(Op::City {
                    spec: Box::new(c.spec),
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Tiles(t) => {
                if t.spec.tiles.is_empty() {
                    return Err(fail(format!(
                        "o kit `{}` não declarou peça nenhuma",
                        t.name
                    )));
                }
                let name = t.name;
                let node = self.graph.add(
                    Op::Tiles {
                        spec: Box::new(t.spec),
                    },
                    &t.nodes,
                )?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Cloth(c) => {
                let name = c.name;
                let node = self.graph.source(Op::Cloth {
                    spec: Box::new(c.spec),
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Plant(p) => {
                if p.system.rules.is_empty() {
                    return Err(fail(format!(
                        "a planta `{}` ficou sem regra: ela seria só o axioma",
                        p.name
                    )));
                }
                let name = p.name;
                let node = self.graph.source(Op::Plant {
                    system: Box::new(p.system),
                    turtle: Box::new(p.turtle),
                    mesh: Box::new(p.mesh),
                })?;
                let node = self.graph.modify(node, Op::Name(name.clone()))?;
                (name, node)
            }
            Open::Scatter(s) => {
                let name = s.name;
                let node = self.graph.add(
                    Op::Scatter {
                        options: Box::new(s.options),
                        name: name.clone(),
                    },
                    &[s.prop, s.target],
                )?;
                (name, node)
            }
        };
        if !self.parts.contains_key(&name) && exported {
            self.order.push(name.clone());
        }
        self.parts.insert(name, node);
        Ok(())
    }

    /// Lê uma forma de campo e a acumula no bloco.
    fn field_line(&mut self, line: &Line, f: &mut FieldBlock) -> Result<()> {
        let mut verb = line.verb();
        let mut words = line.rest().to_vec();
        // `cut` e `isect` são prefixos: `cut sphere 0,1,0 0.1`.
        let mode = match verb.as_str() {
            "cut" | "isect" => {
                let m = verb.clone();
                verb = words
                    .first()
                    .ok_or_else(|| line.error(format!("`{m}` precisa de uma forma")))?
                    .to_ascii_lowercase();
                words.remove(0);
                m
            }
            _ => "add".to_string(),
        };

        let n = |i: usize| -> Result<f64> {
            let w = words
                .get(i)
                .ok_or_else(|| line.error(format!("`{verb}` precisa de mais um número")))?;
            Ok(line.number(w)?)
        };
        let v = |i: usize| -> Result<V3> {
            let w = words
                .get(i)
                .ok_or_else(|| line.error(format!("`{verb}` precisa de um ponto x,y,z")))?;
            Ok(line.vec3(w)?)
        };

        // Operações unárias agem sobre o acumulado, não criam forma.
        if verb == "shell" || verb == "offset" {
            let current = f
                .current
                .ok_or_else(|| line.error(format!("`{verb}` precisa de uma forma antes")))?;
            let d = n(0)?;
            f.current = Some(if verb == "shell" {
                f.builder.shell(current, d)
            } else {
                f.builder.offset(current, d)
            });
            return Ok(());
        }

        self.check_pairs(line, &["color", "round"])?;
        let shape = match verb.as_str() {
            "sphere" => f.builder.sphere(v(0)?, n(1)?),
            "ellipsoid" => f.builder.ellipsoid(v(0)?, v(1)?),
            "cube" => f.builder.cube(v(0)?, v(1)?, line.num_or("round", 0.0)?),
            "capsule" => f.builder.capsule(v(0)?, v(1)?, n(2)?),
            "tapered" => f.builder.tapered(v(0)?, v(1)?, n(2)?, n(3)?),
            "cone" => f.builder.cone(v(0)?, n(1)?, n(2)?, n(3)?),
            "torus" => f.builder.torus(v(0)?, n(1)?, n(2)?),
            "below_y" => f.builder.below_y(n(0)?),
            other => {
                return Err(line
                    .error(format!(
                        "`{other}` não é forma de campo; use {}",
                        FIELD_VERBS.join(", ")
                    ))
                    .into())
            }
        };
        if let Some(text) = line.pair("color") {
            let c = self.color(line, text)?;
            f.builder.paint(shape, c);
        }
        f.current = Some(match (f.current, mode.as_str()) {
            (None, "add") => shape,
            (None, m) => {
                return Err(line
                    .error(format!("`{m}` precisa de uma forma antes para operar"))
                    .into())
            }
            (Some(cur), "add") if f.blend > 0.0 => f.builder.smooth_union(cur, shape, f.blend),
            (Some(cur), "add") => f.builder.union(cur, shape),
            (Some(cur), "cut") => f.builder.cut(cur, shape),
            (Some(cur), _) => f.builder.intersect(cur, shape),
        });
        Ok(())
    }

    /// Lê uma linha de bloco `voxel`.
    fn voxel_line(&mut self, line: &Line, v: &mut VoxelBlock) -> Result<()> {
        let r = line.rest();
        match line.verb().as_str() {
            "pal" => {
                let ch = r
                    .first()
                    .and_then(|s| s.chars().next())
                    .ok_or_else(|| line.error("`pal` precisa de um caractere e uma cor"))?;
                if r[0].chars().count() != 1 {
                    return Err(line
                        .error(format!("`pal {}`: use um caractere só", r[0]))
                        .into());
                }
                let text = r
                    .get(1)
                    .ok_or_else(|| line.error("`pal` precisa de uma cor #RRGGBB"))?;
                let c = self.color(line, text)?;
                v.palette.insert(ch, c);
            }
            "layer" => v.layers.push(r.to_vec()),
            "row" => {
                let text = r
                    .first()
                    .ok_or_else(|| line.error("`row` precisa do texto da fatia"))?;
                if v.layers.is_empty() {
                    v.layers.push(Vec::new());
                }
                v.layers.last_mut().expect("acabou de ser criada").push(text.clone());
            }
            other => {
                return Err(line
                    .error(format!(
                        "`{other}` não vale dentro de `voxel`; use {}",
                        VOXEL_VERBS.join(", ")
                    ))
                    .into())
            }
        }
        Ok(())
    }

    /// Nome de parte válido: o glTF precisa de nó com nome usável.
    fn check_name(&self, line: &Line, name: &str) -> Result<()> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        {
            return Err(line
                .error(format!(
                    "nome de parte `{name}`: use letras, números, `_`, `-` ou `.`"
                ))
                .into());
        }
        if self.parts.contains_key(name) || self.open.as_ref().is_some_and(|b| b.name() == name) {
            return Err(line.error(format!("parte `{name}` já existe")).into());
        }
        Ok(())
    }

    /// Uma linha dentro de um bloco `body`.
    fn body_line(&mut self, line: &Line, bb: &mut BodyBlock) -> Result<()> {
        let verb = line.verb();
        let w = line.rest().to_vec();
        let n = |i: usize| -> Result<f64> {
            let s = w
                .get(i)
                .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
            Ok(line.number(s)?)
        };
        let p = &mut bb.spec.proportions;
        match verb.as_str() {
            // Os multiplicadores têm teto generoso de propósito: caricatura é
            // uso legítimo, e um elenco de desenho vive fora da faixa humana.
            "head" => p.head = n(0)?.clamp(0.2, 4.0),
            "neck" => p.neck = n(0)?.clamp(0.2, 4.0),
            "shoulders" => p.shoulders = n(0)?.clamp(0.3, 3.0),
            "chest" => p.chest = n(0)?.clamp(0.3, 3.0),
            "waist" => p.waist = n(0)?.clamp(0.3, 3.0),
            "hips" => p.hips = n(0)?.clamp(0.3, 3.0),
            "arm" => p.arm = n(0)?.clamp(0.2, 4.0),
            "leg" => p.leg = n(0)?.clamp(0.2, 4.0),
            "depth" => p.depth = n(0)?.clamp(0.2, 2.0),
            "sleeve" => p.sleeve = n(0)?.clamp(0.0, 1.0),
            "trouser" => p.trouser = n(0)?.clamp(0.0, 1.0),
            "skin" => bb.spec.palette.skin = self.color(line, &w[0])?,
            "hair" => bb.spec.palette.hair = self.color(line, &w[0])?,
            "shirt" => bb.spec.palette.shirt = self.color(line, &w[0])?,
            "trousers" => bb.spec.palette.trousers = self.color(line, &w[0])?,
            "shoes" => bb.spec.palette.shoes = self.color(line, &w[0])?,
            // `morph <nome> <par>=<valor> ...`: uma variante da ficha base.
            //
            // O que entra no glTF é a DIFERENÇA entre esta malha e a base,
            // vértice a vértice — e isso só funciona porque a ordem dos
            // vértices do corpo depende das contagens e nunca das medidas.
            "morph" => {
                let nome = w
                    .first()
                    .ok_or_else(|| line.error("`morph` precisa de um nome"))?
                    .clone();
                if bb.morphs.iter().any(|(n, _)| *n == nome) {
                    return Err(line
                        .error(format!("o morph `{nome}` já foi declarado"))
                        .into());
                }
                self.check_pairs(line, &[
                    "h", "head", "neck", "shoulders", "chest", "waist", "hips", "arm", "leg",
                    "depth", "sleeve", "trouser",
                ])?;
                let mut v = bb.spec.proportions;
                let num = |k: &str, atual: f64| -> Result<f64> {
                    Ok(match line.pair(k) {
                        None => atual,
                        Some(s) => line.number(s)?,
                    })
                };
                v.height = num("h", v.height)?.clamp(0.2, 20.0);
                v.head = num("head", v.head)?.clamp(0.2, 4.0);
                v.neck = num("neck", v.neck)?.clamp(0.2, 4.0);
                v.shoulders = num("shoulders", v.shoulders)?.clamp(0.3, 3.0);
                v.chest = num("chest", v.chest)?.clamp(0.3, 3.0);
                v.waist = num("waist", v.waist)?.clamp(0.3, 3.0);
                v.hips = num("hips", v.hips)?.clamp(0.3, 3.0);
                v.arm = num("arm", v.arm)?.clamp(0.2, 4.0);
                v.leg = num("leg", v.leg)?.clamp(0.2, 4.0);
                v.depth = num("depth", v.depth)?.clamp(0.2, 2.0);
                v.sleeve = num("sleeve", v.sleeve)?.clamp(0.0, 1.0);
                v.trouser = num("trouser", v.trouser)?.clamp(0.0, 1.0);
                bb.morphs.push((nome, v));
            }
            "naming" => {
                bb.spec.naming = gbx_rig::Naming::parse(&w[0]).ok_or_else(|| {
                    line.error(format!(
                        "convenção desconhecida: `{}`. Use unity, rigify ou mixamo",
                        w[0]
                    ))
                })?
            }
            outro => {
                return Err(line
                    .error(format!("`{outro}` não é parâmetro de `body`"))
                    .into())
            }
        }
        Ok(())
    }

    /// Uma linha dentro de um bloco `city`.
    fn city_line(&mut self, line: &Line, cb: &mut CityBlock) -> Result<()> {
        let verb = line.verb();
        let w = line.rest().to_vec();
        let n = |i: usize| -> Result<f64> {
            let s = w
                .get(i)
                .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
            Ok(line.number(s)?)
        };
        match verb.as_str() {
            "avenue" => cb.spec.avenue = n(0)?.clamp(2.0, 80.0),
            "alley" => cb.spec.alley = n(0)?.clamp(1.0, 80.0),
            "block" => cb.spec.block_max = n(0)?.clamp(6.0, 500.0),
            "lot" => cb.spec.lot_max = n(0)?.clamp(3.0, 300.0),
            "setback" => cb.spec.setback = n(0)?.clamp(0.0, 20.0),
            "floor" => cb.spec.floor = n(0)?.clamp(1.5, 12.0),
            "floors" => {
                let lo = n(0)?.max(1.0) as usize;
                let hi = n(1)?.max(lo as f64) as usize;
                cb.spec.floors = (lo, hi);
            }
            "downtown" => cb.spec.downtown = n(0)?.clamp(1.0, 12.0),
            "empty" => cb.spec.empty = n(0)?.clamp(0.0, 0.9),
            "landmark" => cb.spec.landmark = n(0)?.clamp(0.0, 0.5),
            "road" => cb.spec.palette.road = self.color(line, &w[0])?,
            "pavement" => cb.spec.palette.pavement = self.color(line, &w[0])?,
            "roof" => cb.spec.palette.roof = self.color(line, &w[0])?,
            "wall" => {
                cb.spec.palette.wall_a = self.color(line, &w[0])?;
                // Duas cores de parede: uma só faz quadra inteira virar bloco
                // único visto de cima. A segunda é opcional.
                cb.spec.palette.wall_b = match w.get(1) {
                    None => cb.spec.palette.wall_a,
                    Some(c) => self.color(line, c)?,
                };
            }
            outro => {
                return Err(line
                    .error(format!("`{outro}` não é parâmetro de `city`"))
                    .into())
            }
        }
        Ok(())
    }

    /// Uma linha `decal` dentro de um bloco `texture`.
    fn decal_line(&mut self, line: &Line, tx: &mut TextureSpec) -> Result<()> {
        let w = line.rest().to_vec();
        let nome = w
            .first()
            .ok_or_else(|| line.error("`decal` precisa de um nome"))?
            .clone();
        self.check_pairs(
            line,
            &[
                "at", "dir", "up", "size", "rot", "shape", "color", "soft", "facing", "depth",
                "round", "inner",
            ],
        )?;
        let at = line.vec3(
            line.pair("at")
                .ok_or_else(|| line.error("`decal` precisa de `at=x,y,z`"))?,
        )?;
        let dir = match line.pair("dir") {
            None => V3::Z,
            Some(d) => line.vec3(d)?,
        };
        let size = match line.pair("size") {
            None => (0.05, 0.05),
            Some(s) => match s.split_once(',') {
                Some((a, b)) => (line.number(a)?, line.number(b)?),
                None => {
                    let v = line.number(s)?;
                    (v, v)
                }
            },
        };
        let shape = match line.pair("shape") {
            None | Some("ellipse") => gbx_bake::Shape::Ellipse,
            Some("rect") => gbx_bake::Shape::Rect {
                round: line.num_or("round", 0.0)?.clamp(0.0, 1.0),
            },
            Some("ring") => gbx_bake::Shape::Ring {
                inner: line.num_or("inner", 0.6)?.clamp(0.0, 0.98),
            },
            Some(outro) => {
                return Err(line
                    .error(format!("forma `{outro}`: use ellipse, rect ou ring"))
                    .into())
            }
        };
        tx.decals.push(gbx_bake::Decal {
            name: nome,
            at,
            dir,
            up: match line.pair("up") {
                None => V3::ZERO,
                Some(u) => line.vec3(u)?,
            },
            size,
            rotation: line.num_or("rot", 0.0)?,
            shape,
            color: match line.pair("color") {
                None => Srgb::hex(0x202020),
                Some(c) => self.color(line, c)?,
            },
            softness: line.num_or("soft", 0.15)?.clamp(0.0, 1.0),
            facing: line.num_or("facing", 0.5)?.clamp(-1.0, 1.0),
            depth: line.num_or("depth", 0.08)?.max(1e-4),
        });
        Ok(())
    }

    /// Uma linha dentro de um bloco `tiles`.
    fn tiles_line(&mut self, line: &Line, tb: &mut TilesBlock) -> Result<()> {
        let verb = line.verb();
        let w = line.rest().to_vec();
        match verb.as_str() {
            "tile" => {
                let nome = w
                    .first()
                    .ok_or_else(|| line.error("`tile` precisa de um nome"))?
                    .clone();
                if tb.spec.tiles.iter().any(|t| t.name == nome) {
                    return Err(line
                        .error(format!("a peça `{nome}` já foi declarada neste kit"))
                        .into());
                }
                // `tile <nome> from <parte>` ou `tile <nome> empty`.
                let node = match w.get(1).map(|s| s.as_str()) {
                    Some("empty") => {
                        // Espaço aberto é peça como qualquer outra: tem
                        // encaixe e peso, só não tem geometria. Sem ela o kit
                        // preencheria o mapa inteiro de parede.
                        self.graph.add(Op::Join, &[])?
                    }
                    Some("from") => {
                        let parte = w.get(2).ok_or_else(|| {
                            line.error("`tile <nome> from <parte>` precisa da parte")
                        })?;
                        self.existing(line, parte)?
                    }
                    _ => {
                        return Err(line
                            .error("escreva `tile <nome> from <parte>` ou `tile <nome> empty`")
                            .into())
                    }
                };
                let encaixes = line.pair("sockets").ok_or_else(|| {
                    line.error("`tile` precisa de `sockets=<-x>,<+x>,<-z>,<+z>`")
                })?;
                let partes: Vec<&str> = encaixes.split(',').map(|s| s.trim()).collect();
                if partes.len() != 4 || partes.iter().any(|s| s.is_empty()) {
                    return Err(line
                        .error(format!(
                            "`sockets={encaixes}`: são quatro encaixes, na ordem -x,+x,-z,+z"
                        ))
                        .into());
                }
                let peso = match line.pair("weight") {
                    None => 1.0,
                    Some(p) => line.number(p)?.max(1e-6),
                };
                // `rotate=false` é para a peça que tem frente: um trono virado
                // para a parede é pior que um trono a menos.
                let gira = line.pair("rotate").map(|v| v != "false").unwrap_or(true);
                tb.spec.tiles.push(gbx_wfc::Tile {
                    name: nome,
                    weight: peso,
                    sockets: [
                        partes[0].into(),
                        partes[1].into(),
                        partes[2].into(),
                        partes[3].into(),
                    ],
                    rotate: gira,
                });
                tb.nodes.push(node);
            }
            "edge" => {
                let nome = w
                    .first()
                    .ok_or_else(|| line.error("`edge` precisa do nome de uma peça"))?;
                tb.spec.fixos.push(gbx_wfc::Fixo::Borda {
                    tile: nome.clone(),
                });
            }
            "fix" => {
                let pos = w
                    .first()
                    .ok_or_else(|| line.error("`fix` precisa de `x,z` e de uma peça"))?;
                let (x, z) = pos
                    .split_once(',')
                    .ok_or_else(|| line.error(format!("`fix {pos}`: escreva a célula como `x,z`")))?;
                let nome = w
                    .get(1)
                    .ok_or_else(|| line.error("`fix x,z <peça>` precisa da peça"))?;
                tb.spec.fixos.push(gbx_wfc::Fixo::Celula {
                    x: line.number(x)?.max(0.0) as usize,
                    z: line.number(z)?.max(0.0) as usize,
                    tile: nome.clone(),
                });
            }
            outro => {
                return Err(line
                    .error(format!("`{outro}` não é parâmetro de `tiles`"))
                    .into())
            }
        }
        Ok(())
    }

    fn existing(&self, line: &Line, name: &str) -> Result<NodeId> {
        self.parts.get(name).copied().ok_or_else(|| {
            line.error(format!(
                "parte `{name}` não existe ainda; declare-a antes de referenciá-la"
            ))
            .into()
        })
    }
}

/// Lê um texto `.gbx` e devolve o modelo.
pub fn parse(src: &str) -> Result<Model> {
    let mut b = Builder {
        graph: Graph::new(),
        meta: Meta::default(),
        parts: BTreeMap::new(),
        order: Vec::new(),
        open: None,
        hidden: Default::default(),
        skeletons: BTreeMap::new(),
        clips: Vec::new(),
        rig: None,
        morphs: None,
    };
    // Operações finais sobre o modelo inteiro, na ordem em que aparecem.
    let mut model_ops: Vec<Op> = Vec::new();

    /// Blocos que criam uma peça e aceitam `hidden`.
    const GERADORES: &[&str] = &[
        "field", "voxel", "terrain", "sweep", "plant", "cloth", "tiles", "city", "body",
    ];

    for line in lex::lines(src) {
        let verb = line.verb();
        let mut r = line.rest().to_vec();
        // `hidden` num cabeçalho de gerador: a peça existe e não entra no
        // modelo. Tratado aqui, num lugar só, porque a regra é a mesma para os
        // oito blocos — repetida em cada um, um deles ficaria de fora.
        if GERADORES.contains(&verb.as_str()) {
            if let Some(i) = r.iter().skip(1).position(|w| w == "hidden") {
                r.remove(i + 1);
                if let Some(nome) = r.first() {
                    b.hidden.insert(nome.clone());
                }
            }
        }
        let r = r;
        match verb.as_str() {
            "meta" => {
                b.close_block(line.number)?;
                match r.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("title") => {
                        b.meta.title = Some(
                            r.get(1)
                                .ok_or_else(|| line.error("`meta title` precisa de um texto"))?
                                .clone(),
                        )
                    }
                    Some("note") => b.meta.notes.push(
                        r.get(1)
                            .ok_or_else(|| line.error("`meta note` precisa de um texto"))?
                            .clone(),
                    ),
                    Some("expect") => {
                        let dim = Dim::parse(r.get(1).map(|s| s.as_str()).unwrap_or(""))
                            .ok_or_else(|| {
                                line.error("`meta expect` precisa de width, height ou depth")
                            })?;
                        let min = line.number(
                            r.get(2)
                                .ok_or_else(|| line.error("`meta expect` precisa de min e max"))?,
                        )?;
                        let max = line.number(
                            r.get(3)
                                .ok_or_else(|| line.error("`meta expect` precisa de min e max"))?,
                        )?;
                        if min > max {
                            return Err(line
                                .error(format!("faixa invertida: {min} a {max}"))
                                .into());
                        }
                        b.meta.expect.push(Expect { dim, min, max });
                    }
                    other => {
                        return Err(line
                            .error(format!(
                                "`meta {}`: use title, note ou expect",
                                other.unwrap_or("")
                            ))
                            .into())
                    }
                }
            }

            "palette" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`palette` precisa de um nome"))?;
                let text = r
                    .get(1)
                    .ok_or_else(|| line.error("`palette` precisa de uma cor #RRGGBB"))?;
                let color = Srgb::parse(text)
                    .ok_or_else(|| line.error(format!("`{text}` não é uma cor #RRGGBB")))?;
                b.meta.palette.insert(name.clone(), color);
            }

            "part" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`part` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                // O nó fica pendente: a próxima linha precisa ser uma primitiva.
                b.open = Some(Open::Part(Block {
                    name,
                    node: None,
                    exported: true,
                }));
            }

            // `group X from a b c` junta partes já escritas numa só.
            // `prop X from a b c` faz o mesmo, mas a peça não entra no modelo.
            //
            // Sem isto não dá para espalhar uma árvore: `part` começa por UMA
            // primitiva, e árvore é tronco mais copa. O espalhamento recebe um
            // nó, então a peça composta precisa ser um nó.
            "group" | "prop" if r.len() >= 3 && r[1].eq_ignore_ascii_case("from") => {
                b.close_block(line.number)?;
                let name = r[0].clone();
                b.check_name(&line, &name)?;
                let mut inputs = Vec::with_capacity(r.len() - 2);
                for w in &r[2..] {
                    if *w == name {
                        return Err(line
                            .error(format!("`{name}` não pode entrar em si mesma"))
                            .into());
                    }
                    inputs.push(b.existing(&line, w)?);
                }
                let node = b.graph.join(&inputs)?;
                let node = b.graph.modify(node, Op::Name(name.clone()))?;
                b.open = Some(Open::Part(Block {
                    name,
                    node: Some(node),
                    exported: verb == "group",
                }));
            }

            // `prop` é uma parte que NÃO entra no modelo: existe só como peça
            // a ser espalhada. Sem ela, a árvore-molde apareceria plantada na
            // origem, no meio da ilha, e seria preciso escondê-la à mão.
            "prop" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`prop` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.open = Some(Open::Part(Block {
                    name,
                    node: None,
                    exported: false,
                }));
            }

            // `place` é `scatter` com pontos escolhidos: mesmo bloco, mesmo
            // pouso por raio, sem sorteio.
            "place" | "scatter" => {
                b.close_block(line.number)?;
                // `scatter <nome> from <peça> on <alvo>`
                if r.len() < 5
                    || !r[1].eq_ignore_ascii_case("from")
                    || !r[3].eq_ignore_ascii_case("on")
                {
                    return Err(line
                        .error(
                            format!("escreva `{verb} <nome> from <peça> on <alvo>`, e os parâmetros nas linhas seguintes"),
                        )
                        .into());
                }
                let name = r[0].clone();
                b.check_name(&line, &name)?;
                let prop = b.existing(&line, &r[2])?;
                let target = b.existing(&line, &r[4])?;
                if r[2] == r[4] {
                    return Err(line
                        .error("a peça e o alvo são a mesma parte: ela seria espalhada sobre si mesma")
                        .into());
                }
                b.open = Some(Open::Scatter(ScatterBlock {
                    name,
                    prop,
                    target,
                    options: ScatterOptions::default(),
                }));
            }

            "skeleton" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`skeleton` precisa de um nome"))?
                    .clone();
                b.check_pairs(&line, &["humanoid", "naming"])?;
                // `naming` só faz sentido com `humanoid`: num esqueleto escrito
                // à mão os nomes são os que o autor escreveu.
                if line.pair("naming").is_some() && line.pair("humanoid").is_none() {
                    return Err(line
                        .error("`naming` precisa de `humanoid=<altura>`; num esqueleto escrito à mão os nomes são os seus")
                        .into());
                }
                let naming = match line.pair("naming") {
                    None => gbx_rig::Naming::Unity,
                    Some(n) => gbx_rig::Naming::parse(n).ok_or_else(|| {
                        line.error(format!(
                            "convenção desconhecida: `{n}`. Use unity, rigify ou mixamo"
                        ))
                    })?,
                };
                let skel = match line.pair("humanoid") {
                    None => gbx_rig::Skeleton::default(),
                    Some(h) => gbx_rig::humanoid_named(line.number(h)?, naming),
                };
                b.open = Some(Open::Skeleton(SkeletonBlock { name, skel }));
            }

            // `clip` é a ÚNICA palavra que abre bloco e também é verbo de um
            // bloco: no terreno ela corta a borda, no esqueleto ela abre uma
            // animação. Sem esta guarda, `clip disc 0,0 42 0` dentro de um
            // terreno abria uma animação chamada `disc`, e a linha seguinte
            // virava "abra um `frame` antes de girar um osso" — erro a duas
            // linhas de distância da causa. A ilha e a montanha ficaram
            // quebradas assim desde que a fase 7 trouxe animação, porque eu
            // não as reconstruí depois.
            "clip" if !matches!(b.open, Some(Open::Terrain(_))) => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`clip` precisa de um nome"))?
                    .clone();
                b.open = Some(Open::Clip(ClipBlock {
                    name,
                    frames: Vec::new(),
                }));
            }

            // `rig <esqueleto>`: calcula os pesos sobre a malha final.
            //
            // Não é operação do grafo porque não transforma malha: é dado AO
            // LADO dela. Pôr no grafo faria o cache guardar uma malha idêntica
            // só porque o `falloff` mudou.
            "rig" => {
                b.close_block(line.number)?;
                let nome = r
                    .first()
                    .ok_or_else(|| line.error("`rig` precisa do nome de um esqueleto"))?
                    .clone();
                b.check_pairs(
                    &line,
                    &["influences", "falloff", "reach", "sight", "smooth", "self", "ratio"],
                )?;
                let o = gbx_rig::BindOptions {
                    influences: line.count_or("influences", 4)?.clamp(1, 4),
                    falloff: line.num_or("falloff", 4.0)?,
                    reach: line.num_or("reach", 0.0)?,
                    // Zero DESLIGA o corte por razão. Passar por `max(1.0)`
                    // transformava `ratio=0` em "só o osso mais próximo", que
                    // é skinning rígido — um modo legítimo, mas não o que a
                    // palavra zero promete.
                    max_ratio: match line.num_or("ratio", 3.0)? {
                        r if r <= 0.0 => 0.0,
                        r => r.max(1.0),
                    },
                    // Desligada por padrão, e o motivo está medido no crate:
                    // o teste de "dentro da carne" exige volume fechado único,
                    // e personagem de verdade não é isso.
                    line_of_sight: line.pair("sight").unwrap_or("false") == "true",
                    smooth: line.count_or("smooth", 1)?.min(8),
                    smooth_self: line.num_or("self", 0.6)?.clamp(0.0, 1.0),
                    rigid: Vec::new(),
                };
                b.rig = Some((nome, o));
            }

            "rigid" if r.len() >= 2 => {
                b.close_block(line.number)?;
                let Some((_, o)) = b.rig.as_mut() else {
                    return Err(line
                        .error("`rigid` precisa vir depois de `rig <esqueleto>`")
                        .into());
                };
                o.rigid.push((r[0].clone(), r[1].clone()));
            }

            "sweep" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`sweep` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["color"])?;
                let color = match line.pair("color") {
                    None => Srgb::hex(0x9AA0A6),
                    Some(c) => b.color(&line, c)?,
                };
                b.open = Some(Open::Sweep(SweepBlock {
                    name,
                    path: Vec::new(),
                    profile: None,
                    to: None,
                    options: gbx_curve::SweepOptions::default(),
                    color,
                }));
            }

            "body" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`body` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["h", "sides"])?;
                b.open = Some(Open::Body(BodyBlock {
                    name,
                    spec: gbx_body::Body {
                        proportions: gbx_body::Proportions {
                            height: line.num_or("h", 1.75)?.clamp(0.2, 20.0),
                            sides: line.count_or("sides", 10)?.clamp(4, 64),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    morphs: Vec::new(),
                }));
            }

            "city" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`city` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["w", "d", "seed"])?;
                b.open = Some(Open::City(CityBlock {
                    name,
                    spec: gbx_city::City {
                        width: line.num_or("w", 200.0)?.max(10.0),
                        depth: line.num_or("d", 200.0)?.max(10.0),
                        seed: line.num_or("seed", 1.0)?.max(0.0) as u64,
                        ..Default::default()
                    },
                }));
            }

            "texture" => {
                b.close_block(line.number)?;
                b.check_pairs(&line, &["res", "padding"])?;
                let slot = r.first().cloned().unwrap_or_else(|| "cor".into());
                b.open = Some(Open::Texture(TextureSpec {
                    slot,
                    size: line.count_or("res", 512)?.clamp(32, 4096),
                    padding: line.count_or("padding", 4)?.clamp(0, 64),
                    decals: Vec::new(),
                }));
            }

            "tiles" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`tiles` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["w", "d", "cell", "seed", "attempts"])?;
                b.open = Some(Open::Tiles(TilesBlock {
                    name,
                    spec: gbx_wfc::Grid {
                        width: line.count_or("w", 8)?,
                        depth: line.count_or("d", 8)?,
                        cell: line.num_or("cell", 1.0)?.max(1e-3),
                        seed: line.num_or("seed", 1.0)?.max(0.0) as u64,
                        attempts: line.count_or("attempts", 24)?.clamp(1, 500),
                        ..Default::default()
                    },
                    nodes: Vec::new(),
                }));
            }

            "cloth" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`cloth` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["w", "d", "nx", "nz", "seed", "color"])?;
                let color = match line.pair("color") {
                    None => Srgb::hex(0xC9C4B8),
                    Some(c) => b.color(&line, c)?,
                };
                b.open = Some(Open::Cloth(ClothBlock {
                    name,
                    spec: gbx_cloth::Cloth {
                        width: line.num_or("w", 1.0)?,
                        depth: line.num_or("d", 1.0)?,
                        nx: line.count_or("nx", 20)?,
                        nz: line.count_or("nz", 20)?,
                        seed: line.num_or("seed", 1.0)?.max(0.0) as u64,
                        color,
                        ..Default::default()
                    },
                }));
            }

            "plant" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`plant` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["seed", "color"])?;
                let bark = match line.pair("color") {
                    None => Srgb::hex(0x7A5230),
                    Some(c) => b.color(&line, c)?,
                };
                b.open = Some(Open::Plant(PlantBlock {
                    name,
                    system: gbx_grammar::LSystem {
                        seed: line.num_or("seed", 1.0)?.max(0.0) as u64,
                        rules: Vec::new(),
                        ..Default::default()
                    },
                    turtle: gbx_grammar::TurtleOptions::default(),
                    mesh: gbx_grammar::PlantMesh {
                        bark,
                        ..Default::default()
                    },
                }));
            }

            "terrain" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`terrain` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["w", "d", "res", "seed", "color"])?;
                let base = match line.pair("color") {
                    None => Srgb::hex(0x9AA0A6),
                    Some(c) => b.color(&line, c)?,
                };
                b.open = Some(Open::Terrain(TerrainBlock {
                    name,
                    spec: gbx_terrain::Terrain {
                        width: line.num_or("w", 20.0)?,
                        depth: line.num_or("d", 20.0)?,
                        res: line.num_or("res", 0.5)?,
                        seed: line.num_or("seed", 1.0)? as i64,
                        base,
                        ..Default::default()
                    },
                }));
            }

            "field" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`field` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["res", "blend", "sharp", "block"])?;
                b.open = Some(Open::Field(FieldBlock {
                    name,
                    builder: TapeBuilder::new(),
                    current: None,
                    blend: line.num_or("blend", 0.0)?,
                    res: line.num_or("res", 0.012)?,
                    sharp: line.pair("sharp").unwrap_or("true") != "false",
                    block: line.count_or("block", 8)?,
                }));
            }

            "voxel" => {
                b.close_block(line.number)?;
                let name = r
                    .first()
                    .ok_or_else(|| line.error("`voxel` precisa de um nome"))?
                    .clone();
                b.check_name(&line, &name)?;
                b.check_pairs(&line, &["cell", "greedy", "anchor"])?;
                let anchor = match line.pair("anchor").unwrap_or("standing") {
                    "standing" => Anchor::Standing,
                    "center" => Anchor::Center,
                    "corner" => Anchor::Corner,
                    other => {
                        return Err(line
                            .error(format!(
                                "anchor `{other}`: use standing, center ou corner"
                            ))
                            .into())
                    }
                };
                b.open = Some(Open::Voxel(VoxelBlock {
                    name,
                    cell: line.num_or("cell", 0.0625)?,
                    greedy: line.pair("greedy").unwrap_or("false") == "true",
                    anchor,
                    palette: std::collections::BTreeMap::new(),
                    layers: Vec::new(),
                }));
            }

            "copy" | "mirror" if r.len() >= 3 && r[1].eq_ignore_ascii_case("as") => {
                b.close_block(line.number)?;
                let source = b.existing(&line, &r[0])?;
                let name = r[2].clone();
                b.check_name(&line, &name)?;
                let node = if verb == "mirror" {
                    let axis = match r.get(3) {
                        None => Axis::X,
                        Some(a) => line.axis(a)?,
                    };
                    b.graph.modify(source, op::mirror(axis))?
                } else {
                    // Mesmo nó: o grafo deduplica, então copiar é grátis.
                    source
                };
                let node = b.graph.modify(node, Op::Name(name.clone()))?;
                b.open = Some(Open::Part(Block {
                    name,
                    node: Some(node),
                    exported: true,
                }));
            }

            "lod" => {
                b.close_block(line.number)?;
                if r.is_empty() {
                    return Err(line
                        .error(
                            "`lod` precisa de um orçamento por nível, do mais caro ao mais \
barato: `lod 8000 3000 1000`",
                        )
                        .into());
                }
                let mut budgets = Vec::with_capacity(r.len());
                for w in &r {
                    budgets.push(line.count(w, "orçamento de LOD")?);
                }
                if budgets.windows(2).any(|w| w[1] >= w[0]) {
                    return Err(line
                        .error("os orçamentos de LOD têm de cair a cada nível")
                        .into());
                }
                b.meta.lod = budgets;
            }

            "collision" => {
                b.close_block(line.number)?;
                let kind = r
                    .first()
                    .ok_or_else(|| line.error("`collision` precisa de hull, boxes ou auto"))?;
                b.meta.collision = Some(Collision::parse(kind).ok_or_else(|| {
                    line.error(format!("`{kind}`: use hull, boxes ou auto"))
                })?);
            }

            "model" => {
                b.close_block(line.number)?;
                if r.is_empty() {
                    return Err(line.error("`model` precisa de uma operação").into());
                }
                // Reusa o leitor de modificadores sobre as palavras depois de `model`.
                let sub = Line {
                    number: line.number,
                    words: r.clone(),
                    pairs: line.pairs.clone(),
                    indent: line.indent,
                };
                match b.modifier(&sub)? {
                    Some(op) => model_ops.push(op),
                    None => {
                        return Err(line
                            .error(format!("`model {}`: operação desconhecida", sub.verb()))
                            .into())
                    }
                }
            }

            _ => {
                // Bloco de campo ou de voxel recebendo um verbo próprio: segue
                // acumulando.
                // Dentro de um bloco de campo ou voxel, só um modificador de
                // malha encerra o bloco. Qualquer outro verbo é erro do bloco, e
                // a mensagem sai de quem sabe o que era esperado ali.
                let own = match &b.open {
                    Some(Open::Field(_)) | Some(Open::Voxel(_)) => {
                        !MODIFIER_VERBS.contains(&verb.as_str())
                    }
                    // O bloco `scatter` tem lista FECHADA de verbos, ao
                    // contrário de campo e voxel. Com lista aberta, `coutn 80`
                    // escrito errado viraria "fim do bloco, modificador
                    // desconhecido", e a mensagem apontaria para o lugar
                    // errado.
                    Some(Open::Scatter(_)) => SCATTER_VERBS.contains(&verb.as_str()),
                    Some(Open::Terrain(_)) => TERRAIN_VERBS.contains(&verb.as_str()),
                    // Esqueleto e animação aceitam só os verbos deles: dentro
                    // de um `clip`, qualquer palavra é nome de osso, e aí um
                    // erro de digitação viraria "osso desconhecido" na hora
                    // certa em vez de "modificador desconhecido" no lugar
                    // errado.
                    Some(Open::Sweep(_)) => SWEEP_VERBS.contains(&verb.as_str()),
                    Some(Open::Plant(_)) => PLANT_VERBS.contains(&verb.as_str()),
                    Some(Open::Cloth(_)) => CLOTH_VERBS.contains(&verb.as_str()),
                    Some(Open::Tiles(_)) => TILES_VERBS.contains(&verb.as_str()),
                    Some(Open::Texture(_)) => TEXTURE_VERBS.contains(&verb.as_str()),
                    Some(Open::City(_)) => CITY_VERBS.contains(&verb.as_str()),
                    Some(Open::Body(_)) => BODY_VERBS.contains(&verb.as_str()),
                    Some(Open::Skeleton(_)) => verb == "joint",
                    Some(Open::Clip(_)) => true,
                    _ => false,
                };
                if own {
                    match b.open.take() {
                        Some(Open::Field(mut f)) => {
                            b.field_line(&line, &mut f)?;
                            b.open = Some(Open::Field(f));
                        }
                        Some(Open::Voxel(mut v)) => {
                            b.voxel_line(&line, &mut v)?;
                            b.open = Some(Open::Voxel(v));
                        }
                        Some(Open::Scatter(mut s)) => {
                            scatter_line(&line, &mut s)?;
                            b.open = Some(Open::Scatter(s));
                        }
                        Some(Open::Terrain(mut tb)) => {
                            terrain_line(&line, &mut tb, &b.meta.palette)?;
                            b.open = Some(Open::Terrain(tb));
                        }
                        Some(Open::Sweep(mut sb)) => {
                            sweep_line(&line, &mut sb, &b.meta.palette)?;
                            b.open = Some(Open::Sweep(sb));
                        }
                        Some(Open::Body(mut bb)) => {
                            b.body_line(&line, &mut bb)?;
                            b.open = Some(Open::Body(bb));
                        }
                        Some(Open::City(mut cb)) => {
                            b.city_line(&line, &mut cb)?;
                            b.open = Some(Open::City(cb));
                        }
                        Some(Open::Texture(mut tx)) => {
                            b.decal_line(&line, &mut tx)?;
                            b.open = Some(Open::Texture(tx));
                        }
                        Some(Open::Tiles(mut tb)) => {
                            b.tiles_line(&line, &mut tb)?;
                            b.open = Some(Open::Tiles(tb));
                        }
                        Some(Open::Cloth(mut cb)) => {
                            cloth_line(&line, &mut cb)?;
                            b.open = Some(Open::Cloth(cb));
                        }
                        Some(Open::Plant(mut pb)) => {
                            plant_line(&line, &mut pb, &b.meta.palette)?;
                            b.open = Some(Open::Plant(pb));
                        }
                        Some(Open::Skeleton(mut sb)) => {
                            joint_line(&line, &mut sb)?;
                            b.open = Some(Open::Skeleton(sb));
                        }
                        Some(Open::Clip(mut cb)) => {
                            clip_line(&line, &mut cb)?;
                            b.open = Some(Open::Clip(cb));
                        }
                        _ => unreachable!("`own` só vale para campo, voxel, scatter ou terreno"),
                    }
                    continue;
                }
                // Verbo que não é do bloco: fecha o campo ou o voxel e segue
                // tratando a linha como modificador da malha que saiu dele. É o
                // que permite `smooth 55` depois de um bloco `field` sem
                // precisar de palavra nova para encerrar o bloco.
                if matches!(
                    b.open,
                    Some(Open::Field(_))
                        | Some(Open::Voxel(_))
                        | Some(Open::Scatter(_))
                        | Some(Open::Terrain(_))
                        | Some(Open::Skeleton(_))
                        | Some(Open::Clip(_))
                        | Some(Open::Sweep(_))
                        | Some(Open::Plant(_))
                        | Some(Open::Cloth(_))
                        | Some(Open::Tiles(_))
                        | Some(Open::City(_))
                        | Some(Open::Texture(_))
                        | Some(Open::Body(_))
                ) {
                    let name = b.open.as_ref().expect("acabou de ser testado").name().to_string();
                    b.close_block(line.number)?;
                    let node = b.parts[&name];
                    b.open = Some(Open::Part(Block {
                        name,
                        node: Some(node),
                        exported: true,
                    }));
                }
                // Dentro de um bloco: primitiva (se o bloco ainda não tem fonte)
                // ou modificador.
                let Some(Open::Part(block)) = b.open.take() else {
                    return Err(line
                        .error(format!(
                            "`{verb}` fora de uma parte; abra com `part <nome>` antes"
                        ))
                        .into());
                };
                let node = match block.node {
                    None => {
                        let Some(op) = b.primitive(&line)? else {
                            return Err(line
                                .error(format!(
                                    "a parte `{}` precisa começar por uma primitiva; \
`{verb}` não é uma",
                                    block.name
                                ))
                                .into());
                        };
                        let node = b.graph.source(op)?;
                        b.graph.modify(node, Op::Name(block.name.clone()))?
                    }
                    Some(current) => {
                        if b.primitive(&line)?.is_some() {
                            return Err(line
                                .error(format!(
                                    "a parte `{}` já tem geometria; `{verb}` criaria uma \
segunda — abra outra `part`",
                                    block.name
                                ))
                                .into());
                        }
                        let Some(op) = b.modifier(&line)? else {
                            return Err(line
                                .error(format!("`{verb}` não é uma operação conhecida"))
                                .into());
                        };
                        b.graph.modify(current, op)?
                    }
                };
                b.open = Some(Open::Part(Block {
                    name: block.name,
                    node: Some(node),
                    exported: block.exported,
                }));
            }
        }
    }
    b.close_block(src.lines().count().max(1))?;

    let nodes: Vec<NodeId> = b.order.iter().map(|n| b.parts[n]).collect();
    let joined = b.graph.join(&nodes)?;
    let out = b.graph.pipeline(joined, model_ops)?;
    b.graph.set_output("model", out)?;

    // LOD e colisão são saídas nomeadas do mesmo grafo, não um passo separado:
    // assim cada nível entra no cache por conteúdo como qualquer outro nó.
    for (i, budget) in b.meta.lod.clone().into_iter().enumerate() {
        let node = b.graph.modify(
            out,
            Op::Decimate {
                budget,
                crease_degrees: 45.0,
            },
        )?;
        b.graph.set_output(&format!("lod{}", i + 1), node)?;
    }
    if let Some(kind) = b.meta.collision {
        let node = b.graph.modify(out, Op::Collide { kind })?;
        b.graph.set_output("collision", node)?;
    }

    // Monta o rig: o esqueleto por nome, os pesos e as animações traduzidas
    // de nome de osso para índice.
    let rig = match b.rig.take() {
        None => None,
        Some((nome, bind)) => {
            let skeleton = b.skeletons.get(&nome).cloned().ok_or_else(|| {
                LexError {
                    line: src.lines().count().max(1),
                    message: format!("`rig {nome}`: esqueleto desconhecido"),
                }
            })?;
            for (parte, osso) in &bind.rigid {
                if skeleton.index_of(osso).is_none() {
                    return Err(LexError {
                        line: src.lines().count().max(1),
                        message: format!("`rigid {parte} {osso}`: osso desconhecido"),
                    }
                    .into());
                }
            }
            let mut clips = Vec::with_capacity(b.clips.len());
            for (nome_clip, quadros) in &b.clips {
                let mut c = gbx_rig::Clip::new(nome_clip);
                for (t, giros) in quadros {
                    let mut pose = gbx_rig::Pose::rest(skeleton.len());
                    for (osso, giro) in giros {
                        let i = skeleton.index_of(osso).ok_or_else(|| LexError {
                            line: src.lines().count().max(1),
                            message: format!("`clip {nome_clip}`: osso desconhecido `{osso}`"),
                        })?;
                        pose.set(i, *giro);
                    }
                    c = c.at(*t, pose);
                }
                clips.push(c);
            }
            Some(Rig {
                skeleton,
                bind,
                clips,
            })
        }
    };

    Ok(Model {
        graph: b.graph,
        meta: b.meta,
        source_hash: ContentHash::of(src.as_bytes()),
        part_names: b.order,
        rig,
        morphs: b.morphs,
    })
}

/// Lê um arquivo `.gbx`.
pub fn load(path: &Path) -> Result<Model> {
    let src = std::fs::read_to_string(path)?;
    parse(&src)
}

/// Uma máscara 2D, da palavra em diante.
///
/// Gramática igual à das regiões: `or` liga mais fraco que `and`, e `not` vale
/// para o termo seguinte. A diferença é o `macio`, obrigatório em toda forma —
/// é ele que faz do recorte uma rampa em vez de um degrau, e deixá-lo opcional
/// convidaria a esquecê-lo justo onde ele importa.
fn mask_parse(line: &Line, words: &[String]) -> Result<gbx_terrain::Mask> {
    let mut i = 0usize;
    let m = mask_or(line, words, &mut i)?;
    if i < words.len() {
        return Err(line
            .error(format!("sobrou `{}` depois da máscara", words[i]))
            .into());
    }
    Ok(m)
}

fn mask_or(line: &Line, w: &[String], i: &mut usize) -> Result<gbx_terrain::Mask> {
    let mut parts = vec![mask_and(line, w, i)?];
    while w.get(*i).map(|s| s.eq_ignore_ascii_case("or")) == Some(true) {
        *i += 1;
        parts.push(mask_and(line, w, i)?);
    }
    Ok(if parts.len() == 1 {
        parts.pop().expect("acabou de ser testado")
    } else {
        gbx_terrain::Mask::Or(parts)
    })
}

fn mask_and(line: &Line, w: &[String], i: &mut usize) -> Result<gbx_terrain::Mask> {
    let mut parts = vec![mask_unary(line, w, i)?];
    while w.get(*i).map(|s| s.eq_ignore_ascii_case("and")) == Some(true) {
        *i += 1;
        parts.push(mask_unary(line, w, i)?);
    }
    Ok(if parts.len() == 1 {
        parts.pop().expect("acabou de ser testado")
    } else {
        gbx_terrain::Mask::And(parts)
    })
}

fn mask_unary(line: &Line, w: &[String], i: &mut usize) -> Result<gbx_terrain::Mask> {
    if w.get(*i).map(|s| s.eq_ignore_ascii_case("not")) == Some(true) {
        *i += 1;
        return Ok(gbx_terrain::Mask::Not(Box::new(mask_unary(line, w, i)?)));
    }
    mask_atom(line, w, i)
}

fn mask_atom(line: &Line, w: &[String], i: &mut usize) -> Result<gbx_terrain::Mask> {
    use gbx_terrain::Mask;
    let head = w
        .get(*i)
        .ok_or_else(|| line.error("faltou a máscara: use all, disc, ring ou rect"))?
        .to_ascii_lowercase();
    *i += 1;
    let num = |i: &mut usize| -> Result<f64> {
        let s = w
            .get(*i)
            .ok_or_else(|| line.error(format!("`{head}` precisa de mais um número")))?;
        *i += 1;
        Ok(line.number(s)?)
    };
    let ponto = |i: &mut usize| -> Result<V2> {
        let s = w
            .get(*i)
            .ok_or_else(|| line.error(format!("`{head}` precisa de um ponto `x,z`")))?;
        *i += 1;
        let (a, b) = s
            .split_once(',')
            .ok_or_else(|| line.error(format!("`{s}` não é um ponto `x,z`")))?;
        Ok(V2::new(line.number(a)?, line.number(b)?))
    };
    match head.as_str() {
        "all" => Ok(Mask::All),
        "disc" => {
            let center = ponto(i)?;
            let radius = num(i)?;
            let soft = num(i)?;
            Ok(Mask::Disc {
                center,
                radius,
                soft,
            })
        }
        "ring" => {
            let center = ponto(i)?;
            let inner = num(i)?;
            let outer = num(i)?;
            let soft = num(i)?;
            if outer < inner {
                return Err(line
                    .error(format!("anel invertido: interno {inner}, externo {outer}"))
                    .into());
            }
            Ok(Mask::Ring {
                center,
                inner,
                outer,
                soft,
            })
        }
        "rect" => {
            let a = ponto(i)?;
            let b = ponto(i)?;
            let soft = num(i)?;
            Ok(Mask::Rect {
                min: V2::new(a.x.min(b.x), a.y.min(b.y)),
                max: V2::new(a.x.max(b.x), a.y.max(b.y)),
                soft,
            })
        }
        other => Err(line
            .error(format!(
                "`{other}` não é uma máscara; use all, disc, ring ou rect"
            ))
            .into()),
    }
}

/// Uma linha dentro de um bloco `terrain`.
fn terrain_line(
    line: &Line,
    tb: &mut TerrainBlock,
    palette: &BTreeMap<String, Srgb>,
) -> Result<()> {
    use gbx_terrain::{Layer, Mask, Paint};
    let verb = line.verb();
    let w = line.rest().to_vec();
    let n = |i: usize| -> Result<f64> {
        let s = w
            .get(i)
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
        Ok(line.number(s)?)
    };
    // Máscara a partir da palavra `i`; sem palavra nenhuma, vale tudo.
    let mask_from = |i: usize| -> Result<Mask> {
        if w.len() <= i {
            return Ok(Mask::All);
        }
        mask_parse(line, &w[i..])
    };
    match verb.as_str() {
        "add" => tb.spec.layers.push(Layer::Add {
            height: n(0)?,
            mask: mask_from(1)?,
        }),
        "noise" => {
            let desconhecidos = line.unknown_pairs(&[
                "amp", "freq", "oct", "gain", "lac", "damp", "ridge", "warp", "warpfreq",
            ]);
            if !desconhecidos.is_empty() {
                return Err(line
                    .error(format!(
                        "parâmetro desconhecido em `noise`: {}; use amp, freq, oct, gain, \
lac, damp, ridge, warp, warpfreq",
                        desconhecidos.join(", ")
                    ))
                    .into());
            }
            let fbm = gbx_core::noise::Fbm::default()
                .octaves(line.num_or("oct", 4.0)?.clamp(1.0, 8.0) as u32)
                .frequency(line.num_or("freq", 0.05)?)
                .gain(line.num_or("gain", 0.5)?)
                .lacunarity(line.num_or("lac", 2.0)?);
            // `ridged` e `eroded` são palavras soltas, não pares: ou estão lá
            // ou não estão.
            let kind = if w.iter().any(|s| s.eq_ignore_ascii_case("eroded")) {
                gbx_terrain::NoiseKind::Eroded
            } else if w.iter().any(|s| s.eq_ignore_ascii_case("ridged")) {
                gbx_terrain::NoiseKind::Ridged
            } else {
                gbx_terrain::NoiseKind::Hills
            };
            let resto: Vec<String> = w
                .iter()
                .filter(|s| !s.eq_ignore_ascii_case("ridged") && !s.eq_ignore_ascii_case("eroded"))
                .cloned()
                .collect();
            let mask = if resto.is_empty() {
                Mask::All
            } else {
                mask_parse(line, &resto)?
            };
            tb.spec.layers.push(Layer::Noise {
                amp: line.num_or("amp", 1.0)?,
                fbm,
                kind,
                mask,
            });
        }
        "scale" => tb.spec.layers.push(Layer::Scale {
            factor: n(0)?,
            mask: mask_from(1)?,
        }),
        // `flatten auto <máscara>` mede a cota que já existe no centro. É o
        // que se quer quase sempre: quem põe um templo num morro não sabe de
        // cabeça a cota do morro.
        "flatten" => {
            let auto = w
                .first()
                .map(|s| s.eq_ignore_ascii_case("auto"))
                .unwrap_or(false);
            tb.spec.layers.push(Layer::Flatten {
                height: if auto { None } else { Some(n(0)?) },
                mask: mask_from(1)?,
            });
        }
        "terrace" => {
            let step = n(0)?;
            if step <= 0.0 {
                return Err(line.error("`terrace` precisa de um degrau positivo").into());
            }
            tb.spec.layers.push(Layer::Terrace { step });
        }
        "erode" => {
            let desconhecidos = line.unknown_pairs(&[
                "droplets", "seed", "steps", "radius", "inertia", "capacity", "slope",
                "deposit", "rate", "gravity", "evaporate", "maxcut",
            ]);
            if !desconhecidos.is_empty() {
                return Err(line
                    .error(format!(
                        "parâmetro desconhecido em `erode`: {}",
                        desconhecidos.join(", ")
                    ))
                    .into());
            }
            tb.spec.layers.push(Layer::Erode(Box::new(gbx_terrain::ErodeOptions {
                droplets: line.num_or("droplets", 60000.0)?.clamp(0.0, 5e6) as usize,
                seed: line.num_or("seed", 1.0)?.max(0.0) as u64,
                steps: line.num_or("steps", 44.0)?.clamp(1.0, 500.0) as usize,
                radius: line.num_or("radius", 3.0)?.clamp(1.0, 16.0) as usize,
                inertia: line.num_or("inertia", 0.05)?.clamp(0.0, 0.99),
                capacity: line.num_or("capacity", 4.0)?.max(0.0),
                min_slope: line.num_or("slope", 0.01)?.max(0.0),
                deposit: line.num_or("deposit", 0.3)?.clamp(0.0, 1.0),
                erode: line.num_or("rate", 0.3)?.clamp(0.0, 1.0),
                gravity: line.num_or("gravity", 4.0)?.max(0.0),
                evaporate: line.num_or("evaporate", 0.02)?.clamp(0.0, 1.0),
                max_cut_fraction: line.num_or("maxcut", 0.25)?.clamp(0.0, 10.0),
            })));
        }
        "clip" => tb.spec.clip = Some(mask_from(0)?),
        "skirt" => tb.spec.skirt = Some(n(0)?),
        "tint" => {
            let texto = w
                .first()
                .ok_or_else(|| line.error("`tint` precisa de uma cor"))?;
            let color = match palette.get(texto) {
                Some(c) => *c,
                None => Srgb::parse(texto)
                    .ok_or_else(|| line.error(format!("cor desconhecida: `{texto}`")))?,
            };
            let mut p = Paint {
                color,
                ..Default::default()
            };
            let mut i = 1usize;
            while i < w.len() {
                match w[i].to_ascii_lowercase().as_str() {
                    "below" => {
                        p.height.1 = line.number(&w[i + 1])?;
                        i += 2;
                    }
                    "above" => {
                        p.height.0 = line.number(&w[i + 1])?;
                        i += 2;
                    }
                    "slope" => {
                        p.slope = (line.number(&w[i + 1])?, line.number(&w[i + 2])?);
                        i += 3;
                    }
                    "where" => {
                        p.mask = mask_parse(line, &w[i + 1..])?;
                        i = w.len();
                    }
                    other => {
                        return Err(line
                            .error(format!(
                                "`{other}` não é filtro de `tint`; use below, above, slope ou where"
                            ))
                            .into())
                    }
                }
            }
            tb.spec.paints.push(p);
        }
        other => {
            return Err(line
                .error(format!(
                    "`{other}` não é camada de `terrain`; use add, noise, scale, flatten, \
terrace, erode, clip, skirt ou tint"
                ))
                .into())
        }
    }
    Ok(())
}

/// Uma linha dentro de um bloco `scatter`.
fn scatter_line(line: &Line, s: &mut ScatterBlock) -> Result<()> {
    let verb = line.verb();
    let words = line.rest().to_vec();
    let n = |i: usize| -> Result<f64> {
        let w = words
            .get(i)
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
        Ok(line.number(w)?)
    };
    match verb.as_str() {
        "count" => {
            let v = n(0)?;
            if v < 0.0 || v > 2e6 {
                return Err(line.error("`count` fora de 0 a 2.000.000").into());
            }
            s.options.count = v as usize;
        }
        "seed" => s.options.seed = n(0)?.max(0.0) as u64,
        "spacing" => s.options.spacing = n(0)?.max(0.0),
        "size" => {
            let lo = n(0)?;
            let hi = match words.get(1) {
                None => lo,
                Some(w) => line.number(w).map_err(Error::from)?,
            };
            if lo <= 0.0 || hi < lo {
                return Err(line
                    .error(format!("faixa de tamanho inválida: {lo} a {hi}"))
                    .into());
            }
            s.options.scale = (lo, hi);
        }
        "yaw" => {
            s.options.yaw = match words.first().map(|w| w.as_str()) {
                None | Some("true") => true,
                Some("false") => false,
                Some(other) => {
                    return Err(line.error(format!("`yaw {other}`: use true ou false")).into())
                }
            }
        }
        "sink" => s.options.sink = n(0)?,
        "slope" => {
            let v = n(0)?;
            if !(0.0..=90.0).contains(&v) {
                return Err(line.error("`slope` é em graus, de 0 a 90").into());
            }
            s.options.slope_max = v;
        }
        "tilt" => {
            let v = n(0)?;
            if !(0.0..=45.0).contains(&v) {
                return Err(line.error("`tilt` é em graus, de 0 a 45").into());
            }
            s.options.tilt = v;
        }
        // `at x,z [giro]`: ponto escolhido à mão. Uma linha por ponto.
        //
        // É o mesmo pouso por raio do espalhamento, sem sorteio. Num terreno
        // com relevo a cota sai do ruído e muda com a semente; escrever a
        // altura à mão seria um número que para de valer na primeira mexida.
        "at" => {
            let w = words
                .first()
                .ok_or_else(|| line.error("`at` precisa de um ponto `x,z`"))?;
            let (a, b) = w
                .split_once(',')
                .ok_or_else(|| line.error(format!("`{w}` não é um ponto `x,z`")))?;
            s.options
                .points
                .push(V2::new(line.number(a)?, line.number(b)?));
            let giro = match words.get(1) {
                None => 0.0,
                Some(g) => line.number(g)?,
            };
            s.options.yaws.push(giro);
        }
        "area" => s.options.area = Some(region::parse(line, &words)?),
        other => {
            return Err(line
                .error(format!(
                    "`{other}` não é parâmetro de `scatter`; use count, seed, spacing, \
size, yaw, sink, slope, tilt ou area"
                ))
                .into())
        }
    }
    Ok(())
}

/// Uma linha dentro de um bloco `cloth`.
fn cloth_line(line: &Line, cb: &mut ClothBlock) -> Result<()> {
    let verb = line.verb();
    let w = line.rest().to_vec();
    let n = |i: usize| -> Result<f64> {
        let s = w
            .get(i)
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
        Ok(line.number(s)?)
    };
    match verb.as_str() {
        "pin" => {
            let s = w
                .first()
                .ok_or_else(|| line.error("`pin` precisa de uma borda"))?;
            cb.spec.pin = gbx_cloth::Pin::parse(s).ok_or_else(|| {
                line.error(format!(
                    "`pin {s}`: use -x, +x, -z, +z, corners-x, corners-z ou none"
                ))
            })?;
        }
        "gravity" => {
            cb.spec.gravity = line.vec3(
                w.first()
                    .ok_or_else(|| line.error("`gravity` precisa de `x,y,z`"))?,
            )?
        }
        "wind" => {
            cb.spec.wind = line.vec3(
                w.first()
                    .ok_or_else(|| line.error("`wind` precisa de `x,y,z`"))?,
            )?
        }
        "gust" => cb.spec.gust = n(0)?.clamp(0.0, 4.0),
        "steps" => cb.spec.steps = n(0)?.clamp(1.0, 20_000.0) as usize,
        "relax" => cb.spec.relax = n(0)?.clamp(1.0, 64.0) as usize,
        "stiffness" => cb.spec.stiffness = n(0)?.clamp(0.05, 1.0),
        "damping" => cb.spec.damping = n(0)?.clamp(0.0, 0.5),
        "friction" => cb.spec.friction = n(0)?.clamp(0.0, 1.0),
        "gather" => cb.spec.gather = n(0)?.clamp(0.05, 1.0),
        "height" => cb.spec.height = n(0)?,
        "upright" => cb.spec.upright = w.first().map(|s| s != "false").unwrap_or(true),
        "floor" => cb.spec.floor = Some(n(0)?),
        "sphere" => {
            let c = line.vec3(
                w.first()
                    .ok_or_else(|| line.error("`sphere` precisa de centro `x,y,z` e raio"))?,
            )?;
            cb.spec.spheres.push(gbx_cloth::Sphere {
                center: c,
                radius: n(1)?.max(1e-4),
            });
        }
        outro => {
            return Err(line
                .error(format!("`{outro}` não é parâmetro de `cloth`"))
                .into())
        }
    }
    Ok(())
}

/// Uma linha dentro de um bloco `sweep`.
fn sweep_line(
    line: &Line,
    sb: &mut SweepBlock,
    palette: &BTreeMap<String, Srgb>,
) -> Result<()> {
    let _ = palette;
    let verb = line.verb();
    let w = line.rest().to_vec();
    let n = |i: usize| -> Result<f64> {
        let s = w
            .get(i)
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
        Ok(line.number(s)?)
    };
    let perfil = |line: &Line, w: &[String]| -> Result<gbx_curve::Profile> {
        let forma = w
            .first()
            .ok_or_else(|| line.error("`profile` precisa de uma forma"))?
            .to_ascii_lowercase();
        let num = |i: usize, padrao: f64| -> Result<f64> {
            match w.get(i) {
                None => Ok(padrao),
                Some(s) => Ok(line.number(s)?),
            }
        };
        Ok(match forma.as_str() {
            "circle" => gbx_curve::Profile::Circle {
                radius: num(1, 0.1)?,
                sides: num(2, 12.0)? as usize,
            },
            "polygon" => gbx_curve::Profile::Polygon {
                radius: num(1, 0.1)?,
                sides: num(2, 4.0)? as usize,
            },
            "star" => gbx_curve::Profile::Star {
                outer: num(1, 0.1)?,
                inner: num(2, 0.05)?,
                points: num(3, 5.0)? as usize,
            },
            "ribbon" => gbx_curve::Profile::Ribbon {
                width: num(1, 0.2)?,
                thickness: num(2, 0.02)?,
            },
            outro => {
                return Err(line
                    .error(format!(
                        "perfil `{outro}`: use circle, polygon, star ou ribbon"
                    ))
                    .into())
            }
        })
    };
    match verb.as_str() {
        "profile" => sb.profile = Some(perfil(line, &w)?),
        "to" => sb.to = Some(perfil(line, &w)?),
        "at" => {
            let p = w
                .first()
                .ok_or_else(|| line.error("`at` precisa de um ponto `x,y,z`"))?;
            sb.path.push(line.vec3(p)?);
        }
        "smooth" => sb.options.smooth = n(0)?.clamp(0.0, 64.0) as usize,
        "rings" => sb.options.rings = n(0)?.clamp(0.0, 4096.0) as usize,
        "scale" => {
            let a = n(0)?;
            let z = match w.get(1) {
                None => a,
                Some(s) => line.number(s)?,
            };
            sb.options.scale = (a, z);
        }
        "twist" => sb.options.twist = n(0)?,
        "caps" => sb.options.caps = w.first().map(|s| s != "false").unwrap_or(true),
        "close" => sb.options.closed = w.first().map(|s| s != "false").unwrap_or(true),
        outro => {
            return Err(line
                .error(format!("`{outro}` não é parâmetro de `sweep`"))
                .into())
        }
    }
    Ok(())
}

/// Uma linha dentro de um bloco `plant`.
fn plant_line(
    line: &Line,
    pb: &mut PlantBlock,
    palette: &BTreeMap<String, Srgb>,
) -> Result<()> {
    let verb = line.verb();
    let w = line.rest().to_vec();
    let n = |i: usize| -> Result<f64> {
        let s = w
            .get(i)
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um número")))?;
        Ok(line.number(s)?)
    };
    match verb.as_str() {
        "axiom" => {
            pb.system.axiom = w
                .first()
                .ok_or_else(|| line.error("`axiom` precisa de uma cadeia"))?
                .clone()
        }
        // `rule F -> FF[+F][-F]`, e `|` separa alternativas com peso igual.
        "rule" => {
            let simbolo = w
                .first()
                .ok_or_else(|| line.error("`rule` precisa do símbolo"))?;
            let c = simbolo.chars().next().unwrap_or(' ');
            if simbolo.chars().count() != 1 {
                return Err(line
                    .error(format!("`{simbolo}` não é um símbolo só"))
                    .into());
            }
            let seta = w
                .get(1)
                .map(|s| s == "->" || s == "=>")
                .unwrap_or(false);
            if !seta {
                return Err(line.error("escreva `rule <símbolo> -> <corpo>`").into());
            }
            let corpo = w[2..].join(" ");
            let partes: Vec<&str> = corpo.split('|').map(|s| s.trim()).collect();
            if partes.is_empty() || partes[0].is_empty() {
                return Err(line.error("a regra ficou sem corpo").into());
            }
            let mut regra = gbx_grammar::Rule::new(c, partes[0]);
            for p in &partes[1..] {
                regra = regra.or(1.0, p);
            }
            pb.system.rules.push(regra);
        }
        "iterations" => pb.system.iterations = n(0)?.clamp(0.0, 16.0) as usize,
        "angle" => pb.turtle.angle = n(0)?,
        "step" => pb.turtle.step = n(0)?,
        "radius" => pb.turtle.radius = n(0)?,
        "thin" => pb.turtle.thin = n(0)?,
        "shorten" => pb.turtle.shorten = n(0)?,
        "gravity" => pb.turtle.gravity = n(0)?.clamp(0.0, 1.0),
        "sides" => pb.mesh.sides = n(0)?.clamp(3.0, 32.0) as usize,
        "smooth" => pb.mesh.smooth = n(0)?.clamp(0.0, 16.0) as usize,
        "leaf" => {
            pb.mesh.leaf_size = n(0)?.max(0.0);
            if let Some(c) = line.pair("color") {
                pb.mesh.leaf = match palette.get(c) {
                    Some(v) => *v,
                    None => Srgb::parse(c)
                        .ok_or_else(|| line.error(format!("cor desconhecida: `{c}`")))?,
                };
            }
            if let Some(d) = w.get(1) {
                pb.mesh.leaf_from_depth = line.number(d)?.max(0.0) as usize;
            }
            pb.mesh.leaf_shape = match line.pair("shape") {
                None | Some("cross") => gbx_grammar::mesh::LeafShape::Cross,
                Some("blade") => gbx_grammar::mesh::LeafShape::Blade,
                Some(outro) => {
                    return Err(line
                        .error(format!("folha `{outro}`: use cross ou blade"))
                        .into())
                }
            };
        }
        outro => {
            return Err(line
                .error(format!("`{outro}` não é parâmetro de `plant`"))
                .into())
        }
    }
    Ok(())
}

/// Uma linha `joint` dentro de um bloco `skeleton`.
///
/// `joint <nome> <cabeça> <ponta> [<pai>]`. O pai vem por último e é opcional
/// — o primeiro osso não tem, e exigir `none` ali seria ruído.
fn joint_line(line: &Line, sb: &mut SkeletonBlock) -> Result<()> {
    let w = line.rest().to_vec();
    let nome = w
        .first()
        .ok_or_else(|| line.error("`joint` precisa de um nome"))?;
    if sb.skel.index_of(nome).is_some() {
        return Err(line.error(format!("osso repetido: `{nome}`")).into());
    }
    let cabeca = line.vec3(
        w.get(1)
            .ok_or_else(|| line.error("`joint` precisa da cabeça `x,y,z`"))?,
    )?;
    let ponta = line.vec3(
        w.get(2)
            .ok_or_else(|| line.error("`joint` precisa da ponta `x,y,z`"))?,
    )?;
    let pai = match w.get(3) {
        None => None,
        Some(p) => Some(sb.skel.index_of(p).ok_or_else(|| {
            line.error(format!(
                "osso pai desconhecido: `{p}`. Declare o pai ANTES do filho"
            ))
        })?),
    };
    if pai.is_none() && !sb.skel.is_empty() {
        return Err(line
            .error(format!(
                "`{nome}` ficaria sem pai, e o esqueleto já tem raiz: dois \
esqueletos soltos no mesmo bloco"
            ))
            .into());
    }
    sb.skel.add(nome, pai, cabeca, ponta);
    Ok(())
}

/// Uma linha dentro de um bloco `clip`: `frame <t>` ou `<osso> x,y,z`.
fn clip_line(line: &Line, cb: &mut ClipBlock) -> Result<()> {
    let verb = line.verb();
    let w = line.rest().to_vec();
    if verb == "frame" {
        let t = line.number(
            w.first()
                .ok_or_else(|| line.error("`frame` precisa de um tempo em segundos"))?,
        )?;
        if let Some((anterior, _)) = cb.frames.last() {
            if t <= *anterior {
                return Err(line
                    .error(format!(
                        "o tempo tem de crescer: {t} vem depois de {anterior}"
                    ))
                    .into());
            }
        }
        cb.frames.push((t, Vec::new()));
        return Ok(());
    }
    let Some((_, ossos)) = cb.frames.last_mut() else {
        return Err(line
            .error("abra um `frame <tempo>` antes de girar um osso")
            .into());
    };
    let giro = line.vec3(
        w.first()
            .ok_or_else(|| line.error(format!("`{verb}` precisa de um giro `x,y,z` em graus")))?,
    )?;
    ossos.push((line.head(), giro));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_graph::Cache;

    fn build(src: &str) -> gbx_mesh::Mesh {
        let m = parse(src).expect("devia compilar");
        m.graph.eval_main(&Cache::memory_only()).unwrap().mesh
    }

    fn fails(src: &str) -> String {
        match parse(src) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("devia falhar:\n{src}"),
        }
    }

    const MASCOTE: &str = r#"
meta title "Mascote"
meta note "iteração 1: blockout"
meta expect height 0.60 0.80

palette pelo    #7D5A3C
palette barriga #F4EDC4

part tronco
  capsule r=0.16 h=0.14 seg=32 rings=10 color=pelo
  scale 1 1 0.85
  move 0 0.30 0
  paint barriga where ellipsoid 0,0.30,0.05 0.125,0.145,0.15 and above z 0.01

part cabeca
  sphere r=0.135 seg=32 rings=18 color=pelo
  move 0 0.58 0.01

part orelha_L
  sphere r=0.052 seg=18 rings=10 color=pelo
  scale 1 1 0.45
  move 0.085 0.675 -0.01

mirror orelha_L as orelha_R

model standing
"#;

    #[test]
    fn a_whole_model_parses_and_builds() {
        let model = parse(MASCOTE).unwrap();
        assert_eq!(model.meta.title.as_deref(), Some("Mascote"));
        assert_eq!(model.meta.notes.len(), 1);
        assert_eq!(model.meta.palette.len(), 2);
        assert_eq!(model.part_names, ["tronco", "cabeca", "orelha_L", "orelha_R"]);

        let mesh = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        let names: Vec<&str> = mesh.parts().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["tronco", "cabeca", "orelha_L", "orelha_R"]);
        let b = mesh.used_bounds().unwrap();
        assert!(b.min.y.abs() < 1e-9, "`model standing` apoia em y=0");
        let t = mesh.topology();
        assert_eq!(t.components, 4);
        assert_eq!(t.nonmanifold_edges, 0);
    }

    #[test]
    fn expect_is_checked_against_the_measurement() {
        let model = parse(MASCOTE).unwrap();
        let mesh = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        let checks = model.check_expect(mesh.used_bounds().unwrap().size());
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0]["dim"], "height");
        assert_eq!(checks[0]["ok"], true, "{:?}", checks[0]);
    }

    #[test]
    fn the_language_matches_the_direct_api() {
        let src = "
palette c #4A3528
part corpo
  capsule r=0.16 h=0.14 seg=32 rings=10 color=c
  scale 1 1 0.85
  move 0 0.3 0
";
        let got = build(src);
        let want = gbx_mesh::prims::capsule(0.16, 0.14, 32, 10, Srgb::hex(0x4A3528))
            .named("corpo")
            .scaled(1.0, 1.0, 0.85)
            .translated(0.0, 0.3, 0.0);
        let want = gbx_mesh::Mesh::join([&want]);
        assert_eq!(got.hash(), want.hash());
    }

    #[test]
    fn copy_reuses_the_node_and_mirror_does_not() {
        let src = "
part pedra
  icosphere r=0.3 sub=1
copy pedra as pedra_2
  move 2 0 0
mirror pedra as pedra_L
";
        let model = parse(src).unwrap();
        let mesh = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert_eq!(mesh.parts().len(), 3);
        // A fonte `icosphere` existe uma vez só no grafo.
        let sources = model
            .graph
            .nodes()
            .iter()
            .filter(|n| n.op.kind() == "icosphere")
            .count();
        assert_eq!(sources, 1, "copiar não duplica a fonte");
        // E o espelho é de volume positivo: não virou pelo avesso.
        let left = mesh.part_mesh("pedra_L").unwrap();
        assert!(left.volume() > 0.0);
    }

    #[test]
    fn identical_parts_share_work_in_the_graph() {
        let mut src = String::from("part base\n  sphere r=0.2 seg=24 rings=12\n");
        for i in 1..=10 {
            src.push_str(&format!("copy base as c{i}\n  move {i} 0 0\n"));
        }
        let model = parse(&src).unwrap();
        let r = model.graph.eval_main(&Cache::memory_only()).unwrap();
        let spheres = model
            .graph
            .nodes()
            .iter()
            .filter(|n| n.op.kind() == "sphere")
            .count();
        assert_eq!(spheres, 1);
        assert_eq!(r.mesh.parts().len(), 11);
    }

    #[test]
    fn all_primitives_are_reachable_from_the_language() {
        let src = "
part a
  cube w=1 h=2 d=3
part b
  plane w=2 d=2
part c
  grid w=2 d=2 nx=4 nz=4
part d
  sphere r=0.5 seg=16 rings=8
part e
  icosphere r=0.5 sub=1
part f
  cylinder r=0.3 h=1 seg=16
part g
  cone r=0.3 h=1 seg=16
part h
  frustum r0=0.4 r1=0.2 h=1 seg=16
part i
  capsule r=0.2 h=0.4 seg=16 rings=6
part j
  torus major=0.5 minor=0.1 seg=16 sides=8
part k
  lathe 0.1,0 0.3,0.3 0.05,0.6 seg=16
part l
  tube 0,0,0 0,1,0 0,1,1 r=0.05 sides=8
";
        let model = parse(src).unwrap();
        assert_eq!(model.part_names.len(), 12);
        let mesh = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert_eq!(mesh.parts().len(), 12);
        assert!(mesh.triangle_count() > 0);
    }

    #[test]
    fn all_modifiers_are_reachable_from_the_language() {
        let src = "
palette c #808080
part a
  cube w=1 h=1 d=1 color=c
  move 1 2 3
  scale 2
  scale 1 2 1
  rotate y 45
  rotate z 10 about 0,1,0
  mirror x
  material metal
  paint #FF0000
  paint c where sphere 0,0,0 10
  drop where above y 100
  weld 0.000001
  flat
  smooth 60
  pivot 0,0.5,0 parent base
  outward
  flip
  ground
  center
  standing
";
        let mesh = build(src);
        assert!(mesh.triangle_count() > 0);
        assert_eq!(mesh.parts()[0].parent.as_deref(), Some("base"));
    }

    #[test]
    fn model_ops_apply_to_the_whole_assembly() {
        let src = "
part a
  cube w=1 h=1 d=1
  move 0 5 0
part b
  cube w=1 h=1 d=1
  move 0 9 0
model ground
";
        let mesh = build(src);
        let b = mesh.used_bounds().unwrap();
        assert!(b.min.y.abs() < 1e-9);
        assert!((b.size().y - 5.0).abs() < 1e-9, "as duas peças desceram juntas");
    }

    #[test]
    fn colors_come_from_the_palette_or_from_hex() {
        let src = "
palette pelo #7D5A3C
part a
  cube color=pelo
part b
  cube color=#FF8800
";
        let mesh = build(src);
        let colors: std::collections::BTreeSet<_> =
            mesh.colors().unwrap().iter().copied().collect();
        assert!(colors.contains(&Srgb::hex(0x7D5A3C).to_rgba8()));
        assert!(colors.contains(&Srgb::hex(0xFF8800).to_rgba8()));
    }

    #[test]
    fn a_typo_in_a_parameter_is_an_error_not_a_silent_default() {
        // O erro mais perigoso de linguagem declarativa: `segs` em vez de `seg`,
        // ignorado em silêncio, deixando o modelo diferente do que o autor leu.
        let e = fails("part a\n  sphere r=1 segs=64");
        assert!(e.contains("parâmetro desconhecido"), "{e}");
        assert!(e.contains("segs"), "{e}");
        assert!(e.contains("seg"), "a mensagem lista o que é aceito: {e}");
    }

    #[test]
    fn errors_point_at_the_line() {
        for (src, needle) in [
            ("part a\n  cube\n  banana 1", "linha 3"),
            ("move 1 2 3", "fora de uma parte"),
            ("part a\n  move 1 2 3", "precisa começar por uma primitiva"),
            ("part a\n  cube\n  cube", "já tem geometria"),
            ("part a\n  cube\npart a\n  cube", "já existe"),
            ("part a\npart b\n  cube", "ficou sem geometria"),
            ("part a!\n  cube", "nome de parte"),
            ("copy fantasma as x", "não existe ainda"),
            ("part a\n  cube\n  move 1 2", "mais um número"),
            ("part a\n  cube\n  scale 1 2", "1 ou 3 números"),
            ("part a\n  cube\n  rotate w 10", "eixo é x, y ou z"),
            ("part a\n  cube\n  rotate y 10 perto 0,0,0", "esperava `about`"),
            ("part a\n  cube\n  paint naoexiste", "não é #RRGGBB nem nome da paleta"),
            ("part a\n  cube\n  paint #fff onde all", "esperava `where`"),
            ("part a\n  cube\n  drop all", "precisa de `where"),
            ("meta expect height 2 1", "faixa invertida"),
            ("meta expect volume 1 2", "width, height ou depth"),
            ("meta banana", "use title, note ou expect"),
            ("palette c naoecor", "não é uma cor"),
            ("model", "precisa de uma operação"),
            ("model banana", "operação desconhecida"),
            ("part a\n  lathe 0.1,0", "pelo menos dois pontos"),
            ("part a\n  tube 0,0,0", "pelo menos dois pontos"),
        ] {
            let e = fails(src);
            assert!(e.contains(needle), "esperava `{needle}` em `{e}` para:\n{src}");
        }
    }

    #[test]
    fn an_empty_file_is_an_empty_model_not_an_error() {
        let m = parse("// nada aqui\n").unwrap();
        assert!(m.part_names.is_empty());
        let mesh = m.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert!(mesh.is_empty());
    }

    #[test]
    fn source_hash_changes_with_any_edit() {
        let a = parse(MASCOTE).unwrap().source_hash;
        let b = parse(MASCOTE).unwrap().source_hash;
        assert_eq!(a, b);
        let c = parse(&MASCOTE.replace("0.135", "0.140")).unwrap().source_hash;
        assert_ne!(a, c);
    }

    #[test]
    fn changing_one_part_only_rebuilds_that_part() {
        // O motivo de existir da fase: o cache de nó atravessa duas leituras do
        // arquivo, e trocar uma peça não recalcula as outras.
        let cache = Cache::memory_only();
        let first = parse(MASCOTE).unwrap();
        let r1 = first.graph.eval_main(&cache).unwrap();
        assert_eq!(r1.nodes_evaluated, r1.nodes_total);

        let edited = MASCOTE.replace("r=0.135", "r=0.140"); // só a cabeça
        let second = parse(&edited).unwrap();
        let r2 = second.graph.eval_main(&cache).unwrap();
        assert!(
            r2.nodes_evaluated < r2.nodes_total / 2,
            "recalculou {} de {} nós",
            r2.nodes_evaluated,
            r2.nodes_total
        );
        assert!(r2.cache.memory_hits > 0);
    }

    const CRIATURA: &str = r#"
palette pele #C98B6B
palette pano #3B4A6B

field corpo res=0.03 blend=0.04
  ellipsoid 0,1.05,0    0.17,0.26,0.12  color=pano
  ellipsoid 0,1.30,0.01 0.19,0.18,0.13  color=pano
  capsule   0,1.44,0 0,1.52,0    0.055  color=pele
  ellipsoid 0,1.62,0.01 0.095,0.115,0.1 color=pele
  smooth 55

model standing
"#;

    #[test]
    fn a_field_block_builds_one_fused_mesh() {
        let model = parse(CRIATURA).unwrap();
        assert_eq!(model.part_names, ["corpo"]);
        let mesh = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        let t = mesh.topology();
        assert_eq!(t.components, 1, "o campo fundido é uma malha só: {t:?}");
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.nonmanifold_edges, 0, "{t:?}");
        assert!(mesh.volume() > 0.0);
        // As duas cores do campo chegam na malha.
        let colors: std::collections::BTreeSet<_> =
            mesh.colors().unwrap().iter().copied().collect();
        assert_eq!(colors.len(), 2, "{colors:?}");
        // `smooth 55` depois do bloco é modificador de malha, e fecha o campo
        // sem precisar de palavra de encerramento.
        assert!(mesh.normals().is_some());
    }

    #[test]
    fn blend_changes_the_shape_but_not_the_part_count() {
        let hard = parse(&CRIATURA.replace("blend=0.04", "blend=0")).unwrap();
        let soft = parse(&CRIATURA.replace("blend=0.04", "blend=0.09")).unwrap();
        let a = hard.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        let b = soft.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert_ne!(a.hash(), b.hash(), "o raio de fusão tem de mudar a malha");
        // Fusão maior engorda o volume: é o estufamento da mistura suave.
        assert!(b.volume() > a.volume(), "{} contra {}", b.volume(), a.volume());
        assert_eq!(a.parts().len(), 1);
        assert_eq!(b.parts().len(), 1);
    }

    #[test]
    fn cut_and_unary_ops_work_in_a_field() {
        let src = "
field pedra res=0.04
  sphere 0,0,0 0.5
  cut sphere 0,0.45,0 0.25
  offset 0.02
";
        let m = build(src);
        assert!(m.triangle_count() > 0);
        assert_eq!(m.topology().open_edges, 0);
        // O corte abriu uma cratera, então o volume é menor que a esfera inteira
        // dilatada por 0,02.
        let full = 4.0 / 3.0 * std::f64::consts::PI * 0.52f64.powi(3);
        assert!(m.volume() < full, "{} contra {full}", m.volume());
    }

    #[test]
    fn a_voxel_block_builds_a_blocky_mesh() {
        let src = "
voxel boneco cell=0.1 anchor=standing
  pal b #4A3528
  pal c #33406B
  layer .bb. bbbb bbbb .bb.
  layer .cc. .cc. .cc. .cc.
";
        let model = parse(src).unwrap();
        assert_eq!(model.part_names, ["boneco"]);
        let m = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "por face é estanque: {t:?}");
        assert!(m.volume() > 0.0);
        let b = m.used_bounds().unwrap();
        assert!(b.min.y.abs() < 1e-6, "anchor=standing apoia em y=0");
        assert!((b.size().y - 0.2).abs() < 1e-6, "duas camadas de 0,1");
    }

    #[test]
    fn row_and_layer_are_interchangeable() {
        let one_line = "
voxel a cell=0.1
  pal b #FFFFFF
  layer bb bb
";
        let many_lines = "
voxel a cell=0.1
  pal b #FFFFFF
  layer
  row bb
  row bb
";
        assert_eq!(build(one_line).hash(), build(many_lines).hash());
    }

    #[test]
    fn greedy_is_opt_in_and_changes_the_triangle_count() {
        let base = "
voxel a cell=0.1
  pal b #FFFFFF
  layer bbbb bbbb bbbb bbbb
";
        let plain = build(base);
        let merged = build(&base.replace("voxel a cell=0.1", "voxel a cell=0.1 greedy=true"));
        assert!(
            merged.triangle_count() < plain.triangle_count(),
            "{} contra {}",
            merged.triangle_count(),
            plain.triangle_count()
        );
    }

    #[test]
    fn field_and_voxel_errors_are_specific() {
        let cases: Vec<(&str, &str)> = vec![
            // Erro de digitação dentro do bloco aponta o bloco, não o
            // modificador seguinte: é por isso que só modificador fecha o bloco.
            ("field a res=0.1\n  spehre 0,0,0 1", "não é forma de campo"),
            ("field a\n  banana 0,0,0 1", "não é forma de campo"),
            ("field a\n  cut sphere 0,0,0 1", "precisa de uma forma antes para operar"),
            ("field a\n  shell 0.1", "precisa de uma forma antes"),
            ("field a\n  sphere 0,0,0", "precisa de mais um número"),
            ("field a\n  sphere 0,0 1", "x,y,z"),
            ("field a\nmodel ground", "ficou sem forma alguma"),
            ("field a res=0.1\n  move 1 2 3", "ficou sem forma alguma"),
            ("field a\n  sphere 0,0,0 1 segs=4", "parâmetro desconhecido"),
            ("field", "precisa de um nome"),
            ("voxel a\nmodel ground", "ficou sem camada"),
            ("voxel a\n  pal bb #FFFFFF\n  layer b", "use um caractere só"),
            ("voxel a\n  pal b naoecor\n  layer b", "não é #RRGGBB"),
            ("voxel a\n  layer bb\n  banana", "não vale dentro de `voxel`"),
            ("voxel a anchor=torto\n  layer b", "use standing, center ou corner"),
            ("voxel a cell=0.1\n  pal b #FFF\n  layer bb b", "células"),
            ("voxel a cell=0.1\n  pal b #FFF\n  layer bb\n  layer bb bb", "linhas"),
            ("voxel a cell=0.1\n  layer bb", "não está na paleta"),
        ];
        for (src, needle) in cases {
            let e = fails(src);
            assert!(e.contains(needle), "esperava `{needle}` em `{e}` para:\n{src}");
        }
    }

    #[test]
    fn a_field_node_is_deduplicated_like_any_other() {
        // Dois campos idênticos têm de virar o mesmo nó: a tape entra no hash.
        let src = "
field a res=0.05
  sphere 0,0,0 0.3
field b res=0.05
  sphere 0,0,0 0.3
";
        let model = parse(src).unwrap();
        let fields = model
            .graph
            .nodes()
            .iter()
            .filter(|n| n.op.kind() == "field")
            .count();
        assert_eq!(fields, 1, "a mesma tape é o mesmo nó");
        // Mas são duas partes, com nomes diferentes.
        let m = model.graph.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert_eq!(m.parts().len(), 2);
    }

    #[test]
    fn budget_decimates_a_part() {
        let src = "
part bola
  sphere r=0.5 seg=48 rings=24
  budget 400
";
        let m = build(src);
        assert!(m.triangle_count() <= 400, "{}", m.triangle_count());
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.components, 1, "{t:?}");
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn model_budget_spreads_across_parts() {
        let src = "
part a
  sphere r=0.5 seg=48 rings=24
part b
  sphere r=0.2 seg=24 rings=12
  move 2 0 0
model budget 600
";
        let m = build(src);
        assert!(m.triangle_count() <= 600, "{}", m.triangle_count());
        assert_eq!(m.parts().len(), 2, "as partes continuam separadas");
        assert_eq!(m.topology().components, 2);
        // A parte maior ficou com a maior fatia.
        let a = m.part("a").unwrap().triangle_count();
        let b = m.part("b").unwrap().triangle_count();
        assert!(a > b, "a={a}, b={b}");
    }

    #[test]
    fn lod_and_collision_become_named_outputs() {
        let src = "
part bola
  sphere r=0.5 seg=48 rings=24
lod 800 300 100
collision hull
";
        let model = parse(src).unwrap();
        assert_eq!(model.meta.lod, vec![800, 300, 100]);
        assert_eq!(model.meta.collision, Some(Collision::Hull));
        let names: Vec<&str> = model
            .graph
            .outputs()
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(names, vec!["model", "lod1", "lod2", "lod3", "collision"]);

        // Cada saída avalia pelo mesmo cache do grafo.
        let cache = Cache::memory_only();
        let base = model.graph.eval_main(&cache).unwrap().mesh;
        let mut last = base.triangle_count();
        for (i, budget) in [800usize, 300, 100].into_iter().enumerate() {
            let node = model.graph.output(&format!("lod{}", i + 1)).unwrap();
            let m = model.graph.eval(node, &cache).unwrap().mesh;
            assert!(m.triangle_count() <= budget, "lod{}: {}", i + 1, m.triangle_count());
            assert!(m.triangle_count() < last);
            last = m.triangle_count();
        }
        let col = model
            .graph
            .eval(model.graph.output("collision").unwrap(), &cache)
            .unwrap()
            .mesh;
        assert!(!col.is_empty());
        assert_eq!(col.parts()[0].name, "collision_hull", "o nome diz o tipo");
    }

    #[test]
    fn lod_budgets_must_fall() {
        let e = fails("part a\n  sphere r=1\nlod 100 300");
        assert!(e.contains("têm de cair"), "{e}");
        let e = fails("part a\n  sphere r=1\nlod 100 100");
        assert!(e.contains("têm de cair"), "{e}");
        assert!(fails("part a\n  sphere r=1\nlod").contains("orçamento por nível"));
        assert!(fails("part a\n  sphere r=1\nlod dez").contains("inteiro"));
    }

    #[test]
    fn collision_kinds_and_errors() {
        for (kind, want) in [
            ("hull", Collision::Hull),
            ("boxes", Collision::Boxes),
            ("auto", Collision::Auto),
        ] {
            let src = format!("part a\n  sphere r=1\ncollision {kind}");
            assert_eq!(parse(&src).unwrap().meta.collision, Some(want));
        }
        assert!(fails("part a\n  sphere r=1\ncollision vhacd").contains("hull, boxes ou auto"));
        assert!(fails("part a\n  sphere r=1\ncollision").contains("precisa de hull"));
    }

    #[test]
    fn budget_errors_are_specific() {
        assert!(fails("part a\n  cube\n  budget").contains("número de triângulos"));
        assert!(fails("part a\n  cube\n  budget dez").contains("inteiro"));
        assert!(fails("part a\n  cube\n  budget 10 creas=60").contains("parâmetro desconhecido"));
    }

    #[test]
    fn parse_is_deterministic() {
        let a = build(MASCOTE);
        let b = build(MASCOTE);
        assert_eq!(a.hash(), b.hash());
    }
    #[test]
    fn terrain_clip_is_not_mistaken_for_an_animation_clip() {
        // `clip` abre animação no topo e corta borda dentro de um terreno. A
        // ilha e a montanha ficaram quebradas por isso desde que a fase 7
        // trouxe animação, e o erro aparecia DUAS linhas depois da causa.
        let fonte = "\
terrain chao w=20 d=20 res=48 seed=1
  add 1.2 disc 0,0 7 3
  clip disc 0,0 8 0
  skirt -2
model weld
";
        let m = build(fonte);
        assert!(m.triangle_count() > 0, "o terreno saiu vazio");
    }

    #[test]
    fn no_other_block_verb_shadows_a_block_keyword() {
        // A colisão de `clip` passou despercebida porque nada a procurava.
        // Esta lista é a guarda: quem acrescentar um verbo de bloco com nome
        // de abridor descobre aqui, e não num modelo que quebra calado meses
        // depois.
        const ABRIDORES: &[&str] = &[
            "field", "voxel", "terrain", "prop", "place", "skeleton", "clip", "rig", "sweep",
            "plant", "cloth", "tiles", "city", "texture", "body", "part", "model", "meta", "palette", "lod", "collision",
        ];
        // `clip` do terreno é a exceção conhecida, resolvida por guarda.
        let perdoado = |lista: &str, verbo: &str| lista == "terreno" && verbo == "clip";
        for (nome, lista) in [
            ("terreno", TERRAIN_VERBS),
            ("scatter", SCATTER_VERBS),
            ("sweep", SWEEP_VERBS),
            ("plant", PLANT_VERBS),
            ("cloth", CLOTH_VERBS),
            ("tiles", TILES_VERBS),
            ("city", CITY_VERBS),
            ("texture", TEXTURE_VERBS),
            ("body", BODY_VERBS),
        ] {
            for v in lista {
                assert!(
                    !ABRIDORES.contains(v) || perdoado(nome, v),
                    "o verbo `{v}` do bloco `{nome}` tem nome de abridor de bloco: \
                     ou renomeie o verbo, ou ponha uma guarda como a de `clip`"
                );
            }
        }
    }
    #[test]
    fn a_tile_kit_builds_and_every_piece_keeps_its_own_mesh() {
        let m = build(
            "\
prop caixa
  cube w=1.9 d=1.9 h=1 color=#888888
prop chao
  cube w=1.9 d=1.9 h=0.2 color=#aaaaaa
tiles kit w=6 d=6 cell=2 seed=3
  tile cheio from caixa sockets=f,f,f,f
  tile piso  from chao  sockets=a,a,a,a weight=3
  edge cheio
model weld
",
        );
        // 36 células, todas com geometria: nenhuma peça do kit é vazia aqui.
        assert!(m.triangle_count() > 0, "o kit saiu vazio");
        let b = m.bounds().unwrap();
        // Grade de 6×6 com célula de 2 m, centrada na origem: 12 m de lado.
        assert!(
            (b.max.x - b.min.x - 12.0).abs() < 0.2,
            "a grade não ficou com 12 m: {b:?}"
        );
        assert!(
            (b.max.x + b.min.x).abs() < 0.2,
            "a grade não nasceu centrada na origem: {b:?}"
        );
    }

    #[test]
    fn an_empty_tile_is_a_tile_with_no_geometry() {
        // Espaço aberto precisa ser peça: tem encaixe e peso, só não tem
        // malha. Sem ele o kit preencheria o mapa inteiro de parede.
        let m = build(
            "\
prop caixa
  cube w=1.9 d=1.9 h=1 color=#888888
tiles kit w=4 d=4 cell=2 seed=1
  tile nada  empty      sockets=f,f,f,f weight=9
  tile cheio from caixa sockets=f,f,f,f weight=0.01
model weld
",
        );
        // Com peso 900 vezes maior, quase tudo é vazio: a malha sai muito
        // menor que 16 caixas.
        assert!(
            m.triangle_count() < 16 * 12,
            "o vazio não esvaziou nada: {} triângulos",
            m.triangle_count()
        );
    }

    #[test]
    fn a_kit_that_cannot_close_says_why_instead_of_dying_quietly() {
        // Encaixe direcional que não casa consigo: não existe grade possível.
        // O build não pode cair, mas também não pode fingir que deu certo.
        let m = build(
            "\
prop caixa
  cube w=1.9 d=1.9 h=1 color=#888888
tiles kit w=4 d=4 cell=2 seed=1 attempts=2
  tile unica from caixa sockets=x>,x>,x>,x>
model weld
",
        );
        assert_eq!(
            m.triangle_count(),
            0,
            "a grade impossível devolveu geometria"
        );
    }

    #[test]
    fn a_tile_naming_a_part_that_does_not_exist_is_caught() {
        let e = fails(
            "\
tiles kit w=4 d=4
  tile piso from inexistente sockets=a,a,a,a
model weld
",
        );
        assert!(e.contains("inexistente"), "a mensagem não nomeia a parte: {e}");
    }

    #[test]
    fn four_sockets_are_required_and_counted() {
        let e = fails(
            "\
prop caixa
  cube w=1 d=1 h=1 color=#888888
tiles kit w=4 d=4
  tile piso from caixa sockets=a,a
model weld
",
        );
        assert!(
            e.contains("quatro encaixes"),
            "a mensagem não explica a ordem: {e}"
        );
    }
    #[test]
    fn a_city_builds_and_stays_inside_its_plot() {
        let m = build(
            "\
city nova w=120 d=120 seed=4
  block 40
  lot 16
  floors 1 3
  downtown 3
model weld
",
        );
        assert!(m.triangle_count() > 0, "a cidade saiu vazia");
        let b = m.bounds().unwrap();
        assert!(
            b.max.x <= 60.1 && b.min.x >= -60.1 && b.max.z <= 60.1 && b.min.z >= -60.1,
            "a cidade vazou do terreno: {b:?}"
        );
        assert!(b.max.y > 3.0, "não subiu nada: {b:?}");
    }

    #[test]
    fn city_and_tiles_are_deterministic_through_the_language() {
        // O motor inteiro depende disto: mesma fonte, mesma malha. Sem isso o
        // cache serviria geometria de outra rodada.
        for fonte in [
            "city a w=90 d=90 seed=2\n  block 30\nmodel weld\n",
            "\
prop caixa
  cube w=1.9 d=1.9 h=1 color=#888888
tiles k w=6 d=6 cell=2 seed=2
  tile cheio from caixa sockets=f,f,f,f
model weld
",
        ] {
            let a = build(fonte);
            let b = build(fonte);
            assert_eq!(
                a.triangle_count(),
                b.triangle_count(),
                "duas leituras da mesma fonte deram malhas diferentes"
            );
            assert_eq!(a.bounds(), b.bounds());
        }
    }
    #[test]
    fn displace_roughens_without_opening_the_mesh() {
        let m = build(
            "\
part pedra
  icosphere r=0.5 sub=2 color=#cccccc
  displace amp=0.1 freq=2 seed=3 along=radial
  flat
model weld
",
        );
        let topo = m.topology();
        assert!(
            topo.is_closed(),
            "a pedra rachou: {} bordas abertas",
            topo.open_edges
        );
    }

    #[test]
    fn an_array_multiplies_the_piece() {
        let um = build(
            "\
part folha
  cube w=0.1 d=0.1 h=0.1 color=#00ff00
  move 0.4 0 0
model weld
",
        );
        let doze = build(
            "\
part folha
  cube w=0.1 d=0.1 h=0.1 color=#00ff00
  move 0.4 0 0
  array radial n=12
model weld
",
        );
        assert_eq!(doze.triangle_count(), um.triangle_count() * 12);
        let b = doze.bounds().unwrap();
        assert!(
            (b.max.x + b.min.x).abs() < 1e-5,
            "a roda não ficou simétrica: {b:?}"
        );
    }

    #[test]
    fn a_negative_tilt_leans_the_copies_down() {
        // A convenção tem que valer pela linguagem também: a peça é construída
        // no raio, e `tilt` negativo a deita contra o eixo. A primeira versão
        // punha o raio em -Z com `axis=y`, a peça ficava em cima do eixo de
        // inclinação e `tilt` não fazia nada.
        let reto = build(
            "\
part f
  cube w=0.4 d=0.05 h=0.05 color=#00ff00
  move 0.5 0 0
  array radial n=6
model weld
",
        );
        let caido = build(
            "\
part f
  cube w=0.4 d=0.05 h=0.05 color=#00ff00
  move 0.5 0 0
  array radial n=6 tilt=-50
model weld
",
        );
        let (a, b) = (reto.bounds().unwrap(), caido.bounds().unwrap());
        assert!(
            b.min.y < a.min.y - 0.1,
            "a inclinação não baixou nada: {} contra {}",
            b.min.y,
            a.min.y
        );
    }

    #[test]
    fn hidden_keeps_a_generator_out_of_the_model() {
        // Uma varredura usada como folha de uma copa aparecia DUAS vezes:
        // dentro da copa e sozinha na origem, porque todo bloco gerador nascia
        // exportado. `hidden` é o que `prop` é para `part`.
        let visivel = build(
            "\
sweep haste color=#00ff00
  profile circle 0.05 6
  at 0,0,0
  at 0,1,0
prop copa
  sphere r=0.3 seg=8 rings=6 color=#00ff00
  move 0 1.2 0
model weld
",
        );
        let escondida = build(
            "\
sweep haste hidden color=#00ff00
  profile circle 0.05 6
  at 0,0,0
  at 0,1,0
prop copa
  sphere r=0.3 seg=8 rings=6 color=#00ff00
  move 0 1.2 0
model weld
",
        );
        assert!(visivel.triangle_count() > 0);
        assert_eq!(
            escondida.triangle_count(),
            0,
            "com tudo escondido o modelo tinha que ficar vazio"
        );
    }

    #[test]
    fn a_hidden_generator_can_still_be_used_by_name() {
        let m = build(
            "\
sweep haste hidden color=#00ff00
  profile circle 0.05 6
  at 0,0,0
  at 0,1,0
group tronco from haste
model weld
",
        );
        assert!(
            m.triangle_count() > 0,
            "a peça escondida não pôde ser reaproveitada"
        );
    }
    #[test]
    fn a_body_registers_a_skeleton_under_its_own_name() {
        // Um corpo paramétrico sem esqueleto obrigaria o autor a escrever à
        // mão um que já existe e que tem de combinar com as proporções.
        let m = parse(
            "\
body atleta h=1.8 sides=10
rig atleta
model weld
",
        )
        .expect("devia compilar");
        let rig = m.rig.expect("o corpo não registrou esqueleto");
        assert!(rig.skeleton.len() > 10);
    }

    #[test]
    fn morph_variants_inherit_the_base_and_override_only_what_they_name() {
        let m = parse(
            "\
body figura h=1.8 sides=10
  shoulders 1.3
  morph pesado waist=1.6
model weld
",
        )
        .expect("devia compilar");
        let set = m.morphs.expect("sem morphs");
        assert_eq!(set.variants.len(), 1);
        let (nome, corpo) = &set.variants[0];
        assert_eq!(nome, "pesado");
        // Herdou os ombros largos da base...
        assert_eq!(corpo.proportions.shoulders, set.base.proportions.shoulders);
        // ...e mudou só a cintura.
        assert_eq!(corpo.proportions.waist, 1.6);
        assert_ne!(corpo.proportions.waist, set.base.proportions.waist);
    }

    #[test]
    fn two_bodies_with_morphs_are_refused_with_the_reason() {
        // O glTF liga os alvos a UMA malha. Aceitar dois e usar um só seria
        // silêncio no lugar de erro.
        let e = fails(
            "\
body a h=1.8
  morph x waist=1.4
body b h=1.6
  morph y waist=0.7
model weld
",
        );
        assert!(e.contains("UMA malha"), "a mensagem não explica: {e}");
    }

    #[test]
    fn a_duplicate_morph_name_is_caught() {
        let e = fails(
            "\
body a h=1.8
  morph x waist=1.4
  morph x waist=0.7
model weld
",
        );
        assert!(e.contains("já foi declarado"), "{e}");
    }
}
