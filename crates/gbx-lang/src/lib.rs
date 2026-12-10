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

use gbx_core::{Axis, ContentHash, Srgb, Xform, V2, V3};
use gbx_graph::{op, Graph, NodeId, Op};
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

/// O que o arquivo declara além da geometria.
#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub title: Option<String>,
    pub notes: Vec<String>,
    pub expect: Vec<Expect>,
    pub palette: BTreeMap<String, Srgb>,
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
}

struct Builder {
    graph: Graph,
    meta: Meta,
    /// Nome da parte para o nó que a produz.
    parts: BTreeMap<String, NodeId>,
    /// Ordem de declaração, que é a ordem no `join`.
    order: Vec<String>,
    open: Option<Block>,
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
        if let Some(b) = self.open.take() {
            let Some(node) = b.node else {
                return Err(LexError {
                    line: at_line,
                    message: format!("a parte `{}` ficou sem geometria", b.name),
                }
                .into());
            };
            if !self.parts.contains_key(&b.name) {
                self.order.push(b.name.clone());
            }
            self.parts.insert(b.name, node);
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
        if self.parts.contains_key(name) || self.open.as_ref().is_some_and(|b| b.name == name) {
            return Err(line.error(format!("parte `{name}` já existe")).into());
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
    };
    // Operações finais sobre o modelo inteiro, na ordem em que aparecem.
    let mut model_ops: Vec<Op> = Vec::new();

    for line in lex::lines(src) {
        let verb = line.verb();
        let r = line.rest().to_vec();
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
                b.open = Some(Block { name, node: None });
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
                b.open = Some(Block {
                    name,
                    node: Some(node),
                });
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
                // Dentro de um bloco: primitiva (se o bloco ainda não tem fonte)
                // ou modificador.
                let Some(block) = b.open.take() else {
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
                b.open = Some(Block {
                    name: block.name,
                    node: Some(node),
                });
            }
        }
    }
    b.close_block(src.lines().count().max(1))?;

    let nodes: Vec<NodeId> = b.order.iter().map(|n| b.parts[n]).collect();
    let joined = b.graph.join(&nodes)?;
    let out = b.graph.pipeline(joined, model_ops)?;
    b.graph.set_output("model", out)?;

    Ok(Model {
        graph: b.graph,
        meta: b.meta,
        source_hash: ContentHash::of(src.as_bytes()),
        part_names: b.order,
    })
}

/// Lê um arquivo `.gbx`.
pub fn load(path: &Path) -> Result<Model> {
    let src = std::fs::read_to_string(path)?;
    parse(&src)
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

    #[test]
    fn parse_is_deterministic() {
        let a = build(MASCOTE);
        let b = build(MASCOTE);
        assert_eq!(a.hash(), b.hash());
    }
}
