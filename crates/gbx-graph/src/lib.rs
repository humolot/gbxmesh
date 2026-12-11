//! O modelo é um **grafo de operações**, não uma pilha de malhas.
//!
//! # A ideia
//!
//! Construir geometria direto, chamada por chamada, joga fora a informação mais
//! valiosa que existe: *o que* produziu cada pedaço. Aqui o script não produz
//! malha — produz um grafo acíclico de operações. Avaliar é um segundo passo,
//! separado da descrição.
//!
//! Isso dá quatro coisas que não se consegue de outro jeito:
//!
//! - **Cache endereçado por conteúdo.** O endereço de um nó é o hash dos seus
//!   parâmetros com os hashes das suas entradas. Trocar a mão de um personagem
//!   não muda o endereço do corpo, então o corpo não é recalculado.
//! - **Deduplicação automática.** Nós idênticos são *o mesmo nó*: o grafo é
//!   hash-consed na inserção. Vinte pinheiros iguais avaliam uma vez.
//! - **Paralelismo sem esforço.** Nós no mesmo nível topológico não dependem uns
//!   dos outros, então vão juntos para o `rayon`.
//! - **Proveniência.** Cada malha sabe de que nó veio, o que torna o diagnóstico
//!   por componente exato e abre caminho para um editor de nós depois.
//!
//! # O que não entra aqui
//!
//! Ciclo é impossível por construção: um nó só pode apontar para nós que já
//! existem, e a inserção devolve um identificador sempre maior que os das suas
//! entradas. Logo a ordem dos identificadores *é* uma ordem topológica, e não
//! existe passo de ordenação em nenhum lugar deste crate.

use std::collections::HashMap;

use gbx_core::{ContentHash, Hasher};
use gbx_mesh::Mesh;
use gbx_par::prelude::*;
use serde_json::{json, Value};

pub mod cache;
pub mod op;
pub mod region;
pub mod scatter;

pub use cache::{Cache, CacheStats};
pub use op::{Arity, Op};
pub use region::Region;
pub use scatter::{scatter, ScatterOptions, ScatterReport};

/// Identificador de um nó dentro de um [`Graph`].
///
/// Opaco de propósito: o valor numérico é a posição no vetor, e a garantia de
/// que entrada tem identificador menor que consumidor é invariante do grafo, não
/// contrato público.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("`{op}` não aceita entrada, recebeu {got}")]
    SourceWithInputs { op: &'static str, got: usize },
    #[error("`{op}` precisa de exatamente uma entrada, recebeu {got}")]
    UnaryArity { op: &'static str, got: usize },
    #[error("`{op}` precisa de duas entradas, a peça e o alvo; recebeu {got}")]
    BinaryArity { op: &'static str, got: usize },
    #[error("identificador de nó inválido")]
    BadNode,
    #[error("o grafo não tem saída definida")]
    NoOutput,
    #[error("saída desconhecida: {0}")]
    UnknownOutput(String),
}

type Result<T> = std::result::Result<T, GraphError>;

/// Um nó: a operação e de onde vêm suas entradas.
#[derive(Clone, Debug)]
pub struct Node {
    pub op: Op,
    pub inputs: Vec<NodeId>,
    /// Endereço de conteúdo: parâmetros da operação mais os endereços das entradas.
    pub hash: ContentHash,
    /// Distância máxima até uma fonte. Nós de mesma profundidade são independentes.
    pub depth: u32,
}

/// Cronômetro que não existe no navegador.
///
/// `Instant::now` em `wasm32-unknown-unknown` entra em PÂNICO: a plataforma
/// não tem relógio e o alvo não finge que tem. O sintoma do outro lado é um
/// `unreachable` sem pista nenhuma, e foi o primeiro erro do playground —
/// o módulo carregava, dizia a versão, e trapava na primeira construção.
#[cfg(not(target_arch = "wasm32"))]
struct Relogio(std::time::Instant);

#[cfg(not(target_arch = "wasm32"))]
impl Relogio {
    fn comecar() -> Self {
        Self(std::time::Instant::now())
    }
    fn millis(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

#[cfg(target_arch = "wasm32")]
struct Relogio;

#[cfg(target_arch = "wasm32")]
impl Relogio {
    fn comecar() -> Self {
        Self
    }
    fn millis(&self) -> f64 {
        0.0
    }
}

/// Grafo de operações, com nós deduplicados por conteúdo.
#[derive(Debug, Default)]
pub struct Graph {
    nodes: Vec<Node>,
    interned: HashMap<ContentHash, NodeId>,
    outputs: Vec<(String, NodeId)>,
    /// Quantas inserções foram absorvidas por um nó que já existia.
    deduped: usize,
}

impl Graph {
    pub fn new() -> Graph {
        Graph::default()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.index())
    }
    /// Quantas inserções caíram em nó já existente.
    pub fn deduped(&self) -> usize {
        self.deduped
    }
    pub fn outputs(&self) -> &[(String, NodeId)] {
        &self.outputs
    }

    /// Insere uma operação. Se um nó idêntico já existe, devolve o existente.
    pub fn add(&mut self, op: Op, inputs: &[NodeId]) -> Result<NodeId> {
        match op.arity() {
            Arity::Source if !inputs.is_empty() => {
                return Err(GraphError::SourceWithInputs {
                    op: op.kind(),
                    got: inputs.len(),
                })
            }
            Arity::Binary if inputs.len() != 2 => {
                return Err(GraphError::BinaryArity {
                    op: op.kind(),
                    got: inputs.len(),
                })
            }
            Arity::Unary if inputs.len() != 1 => {
                return Err(GraphError::UnaryArity {
                    op: op.kind(),
                    got: inputs.len(),
                })
            }
            _ => {}
        }
        if inputs.iter().any(|i| i.index() >= self.nodes.len()) {
            return Err(GraphError::BadNode);
        }

        let mut h = Hasher::with_domain("gbx.graph.node.v1");
        op.hash_into(&mut h);
        h.usize(inputs.len());
        for i in inputs {
            h.hash(&self.nodes[i.index()].hash);
        }
        let hash = h.finish();

        if let Some(&existing) = self.interned.get(&hash) {
            self.deduped += 1;
            return Ok(existing);
        }
        let depth = inputs
            .iter()
            .map(|i| self.nodes[i.index()].depth + 1)
            .max()
            .unwrap_or(0);
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            op,
            inputs: inputs.to_vec(),
            hash,
            depth,
        });
        self.interned.insert(hash, id);
        Ok(id)
    }

    /// Insere uma fonte.
    pub fn source(&mut self, op: Op) -> Result<NodeId> {
        self.add(op, &[])
    }

    /// Insere um modificador sobre um nó.
    pub fn modify(&mut self, input: NodeId, op: Op) -> Result<NodeId> {
        self.add(op, &[input])
    }

    /// Aplica uma sequência de modificadores, um sobre o resultado do outro.
    pub fn pipeline(&mut self, input: NodeId, ops: impl IntoIterator<Item = Op>) -> Result<NodeId> {
        let mut at = input;
        for op in ops {
            at = self.modify(at, op)?;
        }
        Ok(at)
    }

    /// Junta vários nós num só.
    pub fn join(&mut self, inputs: &[NodeId]) -> Result<NodeId> {
        self.add(Op::Join, inputs)
    }

    /// Declara um nó como saída nomeada do grafo.
    pub fn set_output(&mut self, name: &str, id: NodeId) -> Result<()> {
        if id.index() >= self.nodes.len() {
            return Err(GraphError::BadNode);
        }
        match self.outputs.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = id,
            None => self.outputs.push((name.to_string(), id)),
        }
        Ok(())
    }

    /// A saída principal: a primeira declarada.
    pub fn main_output(&self) -> Result<NodeId> {
        self.outputs
            .first()
            .map(|(_, id)| *id)
            .ok_or(GraphError::NoOutput)
    }

    pub fn output(&self, name: &str) -> Result<NodeId> {
        self.outputs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, id)| *id)
            .ok_or_else(|| GraphError::UnknownOutput(name.to_string()))
    }

    /// Nós alcançáveis a partir de uma saída, em ordem topológica crescente.
    pub fn reachable(&self, target: NodeId) -> Vec<NodeId> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = vec![target];
        while let Some(id) = stack.pop() {
            if seen[id.index()] {
                continue;
            }
            seen[id.index()] = true;
            stack.extend(self.nodes[id.index()].inputs.iter().copied());
        }
        // A posição no vetor já é ordem topológica, então basta filtrar.
        (0..self.nodes.len())
            .filter(|&i| seen[i])
            .map(|i| NodeId(i as u32))
            .collect()
    }

    /// Níveis topológicos do subgrafo que alimenta `target`.
    ///
    /// Dentro de um nível nenhum nó depende de outro, então o nível inteiro pode
    /// ser avaliado de uma vez.
    pub fn levels(&self, target: NodeId) -> Vec<Vec<NodeId>> {
        let reach = self.reachable(target);
        let max = reach
            .iter()
            .map(|id| self.nodes[id.index()].depth)
            .max()
            .unwrap_or(0);
        let mut levels = vec![Vec::new(); max as usize + 1];
        for id in reach {
            levels[self.nodes[id.index()].depth as usize].push(id);
        }
        levels
    }

    /// Avalia uma saída, usando e alimentando o cache.
    pub fn eval(&self, target: NodeId, cache: &Cache) -> Result<Evaluated> {
        if target.index() >= self.nodes.len() {
            return Err(GraphError::BadNode);
        }
        let started = Relogio::comecar();
        let levels = self.levels(target);
        let mut done: HashMap<NodeId, Mesh> = HashMap::new();
        let mut reports: Vec<Value> = Vec::new();
        let mut evaluated = 0usize;
        let total: usize = levels.iter().map(|l| l.len()).sum();

        for level in &levels {
            // Cada nó do nível é independente: as entradas estão todas em níveis
            // anteriores, portanto já em `done`.
            let produced: Vec<(NodeId, Mesh, bool, Option<Value>)> = level
                .par_iter()
                .map(|&id| {
                    let node = &self.nodes[id.index()];
                    if let Some(hit) = cache.get(&node.hash) {
                        // Nó servido do disco não recalcula, e o relatório dele
                        // não está guardado junto da malha. Dizer isso é melhor
                        // que uma seção vazia que parece "nada a relatar".
                        let note = node.op.reports().then(|| {
                            json!({
                                "kind": node.op.kind(),
                                "from_cache": true,
                                "note": "veio do cache; o relatório não é guardado junto da \
malha. Rode com --no-cache para vê-lo",
                            })
                        });
                        return (id, hit, false, note);
                    }
                    cache.record_miss();
                    let inputs: Vec<Mesh> = node
                        .inputs
                        .iter()
                        .map(|i| {
                            done.get(i)
                                .cloned()
                                .expect("entrada em nível anterior já foi avaliada")
                        })
                        .collect();
                    let (mesh, report) = node.op.eval_reporting(&inputs);
                    cache.put(node.hash, &mesh, node.op.is_expensive());
                    (id, mesh, true, report)
                })
                .collect();
            for (id, mesh, fresh, report) in produced {
                if fresh {
                    evaluated += 1;
                }
                if let Some(r) = report {
                    reports.push(r);
                }
                done.insert(id, mesh);
            }
        }

        let mesh = done
            .remove(&target)
            .expect("a saída está no último nível avaliado");
        Ok(Evaluated {
            mesh,
            nodes_total: total,
            nodes_evaluated: evaluated,
            levels: levels.len(),
            widest_level: levels.iter().map(|l| l.len()).max().unwrap_or(0),
            millis: started.millis(),
            cache: cache.stats(),
            reports,
        })
    }

    /// Avalia a saída principal.
    pub fn eval_main(&self, cache: &Cache) -> Result<Evaluated> {
        self.eval(self.main_output()?, cache)
    }

    /// Dump do grafo. Formato `.gbxg`: legível, para inspeção e ferramenta.
    ///
    /// É um dump de mão única nesta fase — nada lê `.gbxg` de volta ainda, e o
    /// documento não finge o contrário.
    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut v = n.op.to_json();
                v["id"] = json!(i);
                v["hash"] = json!(n.hash.short());
                v["depth"] = json!(n.depth);
                v["inputs"] = json!(n.inputs.iter().map(|x| x.index()).collect::<Vec<_>>());
                v
            })
            .collect();
        json!({
            "format": "gbxg",
            "version": 1,
            "nodes": nodes,
            "outputs": self.outputs.iter().map(|(n, id)| json!({"name": n, "node": id.index()})).collect::<Vec<_>>(),
            "deduped_inserts": self.deduped,
        })
    }
}

/// Resultado de uma avaliação, com o que custou.
#[derive(Clone, Debug)]
pub struct Evaluated {
    pub mesh: Mesh,
    /// Nós no subgrafo da saída.
    pub nodes_total: usize,
    /// Quantos foram realmente calculados (o resto veio do cache).
    pub nodes_evaluated: usize,
    pub levels: usize,
    /// Maior nível: o teto do paralelismo disponível.
    pub widest_level: usize,
    /// Tempo de avaliação. **Zero no navegador**, e não por ser rápido:
    /// `wasm32-unknown-unknown` não tem relógio, e `Instant::now` ali entra
    /// em pânico. Zero declarado é melhor que um número inventado.
    pub millis: f64,
    pub cache: CacheStats,
    /// O que as operações têm a contar: espalhamento e orçamento.
    pub reports: Vec<Value>,
}

impl Evaluated {
    pub fn to_json(&self) -> Value {
        json!({
            "nodes_total": self.nodes_total,
            "nodes_evaluated": self.nodes_evaluated,
            "nodes_from_cache": self.nodes_total.saturating_sub(self.nodes_evaluated),
            "levels": self.levels,
            "widest_level": self.widest_level,
            "millis": (self.millis * 100.0).round() / 100.0,
            "cache": {
                "memory_hits": self.cache.memory_hits,
                "disk_hits": self.cache.disk_hits,
                "misses": self.cache.misses,
                "disk_writes": self.cache.disk_writes,
                "disk_rejects": self.cache.disk_rejects,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::{Axis, Srgb, V3};

    fn col() -> Srgb {
        Srgb::hex(0x4A3528)
    }

    fn cube(g: &mut Graph) -> NodeId {
        g.source(Op::Cube {
            w: 1.0,
            h: 1.0,
            d: 1.0,
            color: col(),
        })
        .unwrap()
    }

    #[test]
    fn identical_nodes_are_the_same_node() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let b = cube(&mut g);
        assert_eq!(a, b, "hash-consing devolve o nó existente");
        assert_eq!(g.len(), 1);
        assert_eq!(g.deduped(), 1);

        // Mesma operação, entradas diferentes: nós diferentes.
        let moved = g.modify(a, op::translate(1.0, 0.0, 0.0)).unwrap();
        let moved2 = g.modify(a, op::translate(1.0, 0.0, 0.0)).unwrap();
        assert_eq!(moved, moved2);
        let other = g
            .source(Op::Cube { w: 2.0, h: 1.0, d: 1.0, color: col() })
            .unwrap();
        let moved3 = g.modify(other, op::translate(1.0, 0.0, 0.0)).unwrap();
        assert_ne!(moved, moved3, "entrada diferente, nó diferente");
    }

    #[test]
    fn arity_is_enforced() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let err = g
            .add(Op::Cube { w: 1.0, h: 1.0, d: 1.0, color: col() }, &[a])
            .unwrap_err();
        assert!(matches!(err, GraphError::SourceWithInputs { .. }), "{err}");
        let err = g.add(Op::OnGround, &[]).unwrap_err();
        assert!(matches!(err, GraphError::UnaryArity { .. }), "{err}");
        let err = g.add(Op::OnGround, &[a, a]).unwrap_err();
        assert!(matches!(err, GraphError::UnaryArity { .. }), "{err}");
        // Join aceita qualquer número, zero incluído.
        assert!(g.join(&[]).is_ok());
        assert!(g.join(&[a]).is_ok());
    }

    #[test]
    fn inputs_always_come_before_consumers() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let b = g.modify(a, Op::OnGround).unwrap();
        let c = g.join(&[a, b]).unwrap();
        // É a invariante que dispensa ordenação topológica.
        for n in g.nodes() {
            for i in &n.inputs {
                assert!(i.index() < g.nodes().iter().position(|x| x.hash == n.hash).unwrap());
            }
        }
        assert_eq!(g.node(c).unwrap().depth, 2);
        assert_eq!(g.node(b).unwrap().depth, 1);
        assert_eq!(g.node(a).unwrap().depth, 0);
    }

    #[test]
    fn levels_group_independent_nodes() {
        let mut g = Graph::new();
        let a = g.source(Op::Cube { w: 1.0, h: 1.0, d: 1.0, color: col() }).unwrap();
        let b = g.source(Op::Sphere { r: 0.5, segments: 8, rings: 4, color: col() }).unwrap();
        let am = g.modify(a, op::translate(1.0, 0.0, 0.0)).unwrap();
        let bm = g.modify(b, op::translate(-1.0, 0.0, 0.0)).unwrap();
        let j = g.join(&[am, bm]).unwrap();
        let levels = g.levels(j);
        assert_eq!(levels.len(), 3);
        assert_eq!(levels[0].len(), 2, "duas fontes independentes");
        assert_eq!(levels[1].len(), 2);
        assert_eq!(levels[2], vec![j]);
    }

    #[test]
    fn reachable_ignores_unrelated_branches() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let used = g.modify(a, Op::OnGround).unwrap();
        let _unused = g
            .source(Op::Torus { major: 1.0, minor: 0.2, segments: 8, sides: 6, color: col() })
            .unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g.reachable(used).len(), 2, "o toro não alimenta a saída");
    }

    #[test]
    fn evaluation_matches_the_direct_api() {
        let mut g = Graph::new();
        let body = g
            .source(Op::Capsule { r: 0.16, h: 0.14, segments: 32, rings: 10, color: col() })
            .unwrap();
        let body = g
            .pipeline(
                body,
                [
                    op::scale(1.0, 1.0, 0.85),
                    op::translate(0.0, 0.30, 0.0),
                    Op::Name("tronco".into()),
                ],
            )
            .unwrap();
        let head = g
            .source(Op::Sphere { r: 0.135, segments: 32, rings: 18, color: col() })
            .unwrap();
        let head = g
            .pipeline(head, [op::translate(0.0, 0.58, 0.01), Op::Name("cabeca".into())])
            .unwrap();
        let out = g.join(&[body, head]).unwrap();
        let out = g.modify(out, Op::Standing).unwrap();
        g.set_output("model", out).unwrap();

        let got = g.eval_main(&Cache::memory_only()).unwrap();

        // O mesmo modelo pela API direta.
        let b = gbx_mesh::prims::capsule(0.16, 0.14, 32, 10, col())
            .scaled(1.0, 1.0, 0.85)
            .translated(0.0, 0.30, 0.0)
            .named("tronco");
        let h = gbx_mesh::prims::sphere(0.135, 32, 18, col())
            .translated(0.0, 0.58, 0.01)
            .named("cabeca");
        let want = Mesh::join([&b, &h]).standing();
        assert_eq!(got.mesh.hash(), want.hash(), "o grafo tem de dar o mesmo resultado");
    }

    #[test]
    fn repeated_subgraphs_evaluate_once() {
        let mut g = Graph::new();
        let tree = g
            .source(Op::Icosphere { r: 0.4, subdivisions: 2, color: col() })
            .unwrap();
        // Vinte árvores iguais, cada uma em lugar diferente.
        let mut placed = Vec::new();
        for i in 0..20 {
            placed.push(g.modify(tree, op::translate(i as f64, 0.0, 0.0)).unwrap());
        }
        // Mais vinte exatamente iguais às primeiras.
        for (i, first) in placed.iter().enumerate() {
            let again = g.modify(tree, op::translate(i as f64, 0.0, 0.0)).unwrap();
            assert_eq!(&again, first, "deduplicado na inserção");
        }
        let out = g.join(&placed).unwrap();
        g.set_output("model", out).unwrap();
        let r = g.eval_main(&Cache::memory_only()).unwrap();
        assert_eq!(r.nodes_total, 22, "1 fonte + 20 posições + 1 join");
        assert_eq!(g.deduped(), 20);
        assert_eq!(r.mesh.parts().len(), 20);
    }

    #[test]
    fn cache_turns_the_second_build_into_hits() {
        let mut g = Graph::new();
        let s = g
            .source(Op::Sphere { r: 1.0, segments: 64, rings: 32, color: col() })
            .unwrap();
        let s = g.modify(s, Op::SmoothNormals { crease_degrees: 60.0 }).unwrap();
        g.set_output("model", s).unwrap();

        let cache = Cache::memory_only();
        let first = g.eval_main(&cache).unwrap();
        assert_eq!(first.nodes_evaluated, first.nodes_total);
        let second = g.eval_main(&cache).unwrap();
        assert_eq!(second.nodes_evaluated, 0, "tudo veio do cache");
        assert_eq!(second.mesh.hash(), first.mesh.hash());
    }

    #[test]
    fn changing_one_part_reuses_the_others() {
        // Esta é a razão de existir do crate: trocar uma peça não recalcula o resto.
        let build = |head_radius: f64| {
            let mut g = Graph::new();
            let body = g
                .source(Op::Capsule { r: 0.2, h: 0.5, segments: 48, rings: 12, color: col() })
                .unwrap();
            let body = g.pipeline(body, [Op::Name("corpo".into())]).unwrap();
            let head = g
                .source(Op::Sphere { r: head_radius, segments: 48, rings: 24, color: col() })
                .unwrap();
            let head = g
                .pipeline(head, [op::translate(0.0, 0.6, 0.0), Op::Name("cabeca".into())])
                .unwrap();
            let out = g.join(&[body, head]).unwrap();
            g.set_output("model", out).unwrap();
            g
        };

        let cache = Cache::memory_only();
        let a = build(0.15);
        let first = a.eval_main(&cache).unwrap();
        assert_eq!(first.nodes_evaluated, first.nodes_total);

        let b = build(0.18); // só a cabeça mudou
        let second = b.eval_main(&cache).unwrap();
        // capsule, name, sphere, translate, name, join
        assert_eq!(second.nodes_total, 6);
        // corpo e seu `name` vêm do cache; cabeça, posição, nome e join recalculam
        assert_eq!(second.nodes_evaluated, 4);
        assert!(second.cache.memory_hits >= 2, "{:?}", second.cache);
        assert_ne!(second.mesh.hash(), first.mesh.hash());
    }

    #[test]
    fn the_disk_cache_survives_a_new_process() {
        // Regressão: a chave do arquivo é a do **nó** (operação + entradas), e
        // não o hash da malha resultante. Validar um pelo outro fazia o cache de
        // disco gravar certo e recusar tudo na leitura — zero acertos, sempre.
        let dir = std::env::temp_dir().join(format!(
            "gbxmesh-graph-disk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut g = Graph::new();
        // Nó caro e grande o bastante para ir ao disco.
        let s = g.source(Op::Grid { w: 10.0, d: 10.0, nx: 80, nz: 80, color: col() }).unwrap();
        let s = g.modify(s, Op::SmoothNormals { crease_degrees: 55.0 }).unwrap();
        g.set_output("model", s).unwrap();

        let first = {
            let c = Cache::with_dir(&dir);
            let r = g.eval_main(&c).unwrap();
            assert_eq!(r.nodes_evaluated, r.nodes_total, "primeiro build calcula tudo");
            assert!(r.cache.disk_writes > 0, "nada foi gravado: {:?}", r.cache);
            r.mesh.hash()
        };
        // Cache novo na mesma pasta: é o que acontece num segundo processo.
        {
            let c = Cache::with_dir(&dir);
            let r = g.eval_main(&c).unwrap();
            assert!(r.cache.disk_hits > 0, "nenhum acerto de disco: {:?}", r.cache);
            assert_eq!(r.cache.disk_rejects, 0, "blob recusado: {:?}", r.cache);
            assert!(
                r.nodes_evaluated < r.nodes_total,
                "recalculou tudo: {}/{}",
                r.nodes_evaluated,
                r.nodes_total
            );
            assert_eq!(r.mesh.hash(), first, "o cache devolve a mesma malha");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outputs_are_named_and_replaceable() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let b = g.modify(a, Op::OnGround).unwrap();
        g.set_output("model", a).unwrap();
        g.set_output("collision", b).unwrap();
        assert_eq!(g.main_output().unwrap(), a);
        assert_eq!(g.output("collision").unwrap(), b);
        g.set_output("model", b).unwrap();
        assert_eq!(g.main_output().unwrap(), b, "redeclarar substitui");
        assert_eq!(g.outputs().len(), 2);
        assert!(matches!(g.output("nada"), Err(GraphError::UnknownOutput(_))));
        assert!(matches!(Graph::new().main_output(), Err(GraphError::NoOutput)));
    }

    #[test]
    fn paint_region_is_data_and_survives_hashing() {
        let mut g = Graph::new();
        let s = g.source(Op::Sphere { r: 1.0, segments: 16, rings: 8, color: col() }).unwrap();
        let region = Region::Above { axis: Axis::Z, value: 0.5 };
        let p1 = g
            .modify(s, Op::PaintRegion { region: region.clone(), color: Srgb::WHITE })
            .unwrap();
        let p2 = g
            .modify(s, Op::PaintRegion { region, color: Srgb::WHITE })
            .unwrap();
        assert_eq!(p1, p2, "a mesma máscara é o mesmo nó");
        let p3 = g
            .modify(
                s,
                Op::PaintRegion {
                    region: Region::Above { axis: Axis::Z, value: 0.6 },
                    color: Srgb::WHITE,
                },
            )
            .unwrap();
        assert_ne!(p1, p3);
        g.set_output("model", p1).unwrap();
        let m = g.eval_main(&Cache::memory_only()).unwrap().mesh;
        let painted = m
            .colors()
            .unwrap()
            .iter()
            .filter(|c| **c == Srgb::WHITE.to_rgba8())
            .count();
        assert!(painted > 0 && painted < m.vertex_count());
    }

    #[test]
    fn pivot_op_sets_pivot_and_parent() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let a = g.modify(a, Op::Name("elo".into())).unwrap();
        let a = g
            .modify(
                a,
                Op::Pivot { pivot: V3::new(0.0, 0.5, 0.0), parent: Some("base".into()) },
            )
            .unwrap();
        g.set_output("model", a).unwrap();
        let m = g.eval_main(&Cache::memory_only()).unwrap().mesh;
        assert_eq!(m.parts()[0].pivot, Some(V3::new(0.0, 0.5, 0.0)));
        assert_eq!(m.parts()[0].parent.as_deref(), Some("base"));
    }

    #[test]
    fn bad_node_ids_are_rejected() {
        let mut g = Graph::new();
        let fake = NodeId(99);
        assert!(matches!(g.add(Op::OnGround, &[fake]), Err(GraphError::BadNode)));
        assert!(matches!(g.set_output("x", fake), Err(GraphError::BadNode)));
        assert!(matches!(g.eval(fake, &Cache::memory_only()), Err(GraphError::BadNode)));
        assert!(g.node(fake).is_none());
    }

    #[test]
    fn empty_join_evaluates_to_an_empty_mesh() {
        let mut g = Graph::new();
        let j = g.join(&[]).unwrap();
        g.set_output("model", j).unwrap();
        let r = g.eval_main(&Cache::memory_only()).unwrap();
        assert!(r.mesh.is_empty());
        assert_eq!(r.nodes_total, 1);
    }

    #[test]
    fn json_dump_describes_every_node() {
        let mut g = Graph::new();
        let a = cube(&mut g);
        let a = g.modify(a, op::rotate(Axis::Y, 45.0)).unwrap();
        g.set_output("model", a).unwrap();
        let j = g.to_json();
        assert_eq!(j["format"], "gbxg");
        let nodes = j["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0]["op"], "cube");
        assert_eq!(nodes[1]["op"], "transform");
        assert_eq!(nodes[1]["inputs"], json!([0]));
        assert!(nodes[1]["hash"].as_str().unwrap().len() == 12);
        assert_eq!(j["outputs"][0]["name"], "model");
    }
}
