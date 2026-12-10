//! Adjacência de arestas e relatório de topologia.
//!
//! Tudo aqui trabalha sobre **grupos de posição**, não sobre índices de vértice:
//! uma malha com normais planas tem vários vértices na mesma posição, e analisar
//! topologia pelos índices crus reportaria todo cubo como 36 arestas abertas.
//!
//! O que os números significam:
//!
//! - **aresta aberta**: pertence a uma face só. A superfície tem borda — correto
//!   num pano ou numa folha, buraco num sólido.
//! - **aresta não-manifold**: pertence a três ou mais faces. Quase sempre erro
//!   de geração; nenhum motor de jogo lida bem com isso.
//! - **aresta invertida**: duas faces a compartilham no mesmo sentido, então
//!   suas normais se opõem. Aparece como face preta no render.
//! - **componente**: pedaço conexo. Um a mais que o esperado é a mão que
//!   descolou do braço.

use std::collections::HashMap;

use crate::{weld, Mesh};

/// Aresta canônica entre dois grupos de posição, sempre do menor para o maior.
type Edge = (u32, u32);

/// Adjacência de uma malha, construída uma vez e guardada dentro dela.
#[derive(Debug)]
pub struct Adjacency {
    /// Grupo de posição de cada vértice.
    groups: Vec<u32>,
    group_count: usize,
    /// Para cada aresta: quantas faces a usam e quantas a usam em cada sentido.
    edges: HashMap<Edge, EdgeUse>,
    /// Faces vizinhas por face, via arestas compartilhadas.
    neighbors: Vec<Vec<u32>>,
    triangles: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct EdgeUse {
    /// Usos no sentido (a→b) com a < b.
    forward: u32,
    /// Usos no sentido (b→a).
    backward: u32,
}

impl EdgeUse {
    fn total(&self) -> u32 {
        self.forward + self.backward
    }
}

/// Números de topologia de uma malha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopologyReport {
    pub triangles: usize,
    /// Vértices distintos por posição.
    pub positions: usize,
    pub edges: usize,
    pub open_edges: usize,
    pub nonmanifold_edges: usize,
    /// Arestas compartilhadas por duas faces de sentidos incompatíveis.
    pub flipped_edges: usize,
    pub components: usize,
    /// Característica de Euler `V − E + F`. Um sólido simples fechado dá 2.
    pub euler: i64,
}

impl TopologyReport {
    /// Fechada e manifold: nenhuma borda, nenhuma aresta com três faces.
    pub fn is_closed(&self) -> bool {
        self.open_edges == 0 && self.nonmanifold_edges == 0 && self.triangles > 0
    }

    /// Orientação coerente em toda a superfície.
    pub fn is_consistently_oriented(&self) -> bool {
        self.flipped_edges == 0
    }
}

impl Adjacency {
    pub fn build(m: &Mesh) -> Adjacency {
        let (groups, group_count) = weld::position_groups(m, gbx_core::EPS_M);
        let tris = m.triangle_count();
        let mut edges: HashMap<Edge, EdgeUse> = HashMap::with_capacity(tris * 2);
        // Primeira passada: contagem e sentido por aresta.
        let mut edge_faces: HashMap<Edge, Vec<u32>> = HashMap::with_capacity(tris * 2);
        for t in 0..tris {
            let g = m.tri_indices(t).map(|i| groups[i as usize]);
            for k in 0..3 {
                let (a, b) = (g[k], g[(k + 1) % 3]);
                if a == b {
                    continue; // aresta degenerada
                }
                let key = if a < b { (a, b) } else { (b, a) };
                let e = edges.entry(key).or_default();
                if a < b {
                    e.forward += 1;
                } else {
                    e.backward += 1;
                }
                edge_faces.entry(key).or_default().push(t as u32);
            }
        }
        // Vizinhança por face.
        let mut neighbors = vec![Vec::new(); tris];
        for faces in edge_faces.values() {
            for (i, &a) in faces.iter().enumerate() {
                for &b in &faces[i + 1..] {
                    neighbors[a as usize].push(b);
                    neighbors[b as usize].push(a);
                }
            }
        }
        Adjacency {
            groups,
            group_count,
            edges,
            neighbors,
            triangles: tris,
        }
    }

    /// Grupo de posição de um vértice.
    #[inline]
    pub fn group_of(&self, vertex: usize) -> u32 {
        self.groups[vertex]
    }

    pub fn group_count(&self) -> usize {
        self.group_count
    }

    /// Faces vizinhas de uma face.
    pub fn neighbors(&self, face: usize) -> &[u32] {
        &self.neighbors[face]
    }

    /// Índice do componente conexo de cada face.
    pub fn face_components(&self) -> (Vec<u32>, usize) {
        let mut comp = vec![u32::MAX; self.triangles];
        let mut next = 0u32;
        let mut stack = Vec::new();
        for start in 0..self.triangles {
            if comp[start] != u32::MAX {
                continue;
            }
            comp[start] = next;
            stack.push(start as u32);
            while let Some(f) = stack.pop() {
                for &n in &self.neighbors[f as usize] {
                    if comp[n as usize] == u32::MAX {
                        comp[n as usize] = next;
                        stack.push(n);
                    }
                }
            }
            next += 1;
        }
        (comp, next as usize)
    }

    pub fn report(&self) -> TopologyReport {
        let mut open = 0;
        let mut nonmanifold = 0;
        let mut flipped = 0;
        for e in self.edges.values() {
            match e.total() {
                1 => open += 1,
                2 => {
                    // Duas faces coerentes usam a aresta uma vez em cada sentido.
                    if e.forward != 1 || e.backward != 1 {
                        flipped += 1;
                    }
                }
                _ => nonmanifold += 1,
            }
        }
        let (_, components) = self.face_components();
        let v = self.group_count as i64;
        let e = self.edges.len() as i64;
        let f = self.triangles as i64;
        TopologyReport {
            triangles: self.triangles,
            positions: self.group_count,
            edges: self.edges.len(),
            open_edges: open,
            nonmanifold_edges: nonmanifold,
            flipped_edges: flipped,
            components,
            euler: v - e + f,
        }
    }

    /// Componentes conexos como listas de triângulos, do maior para o menor.
    ///
    /// Ordenar por tamanho é o que torna o relatório útil: o primeiro é o corpo,
    /// os seguintes são o que se descolou.
    pub fn components_by_size(&self) -> Vec<Vec<usize>> {
        let (comp, n) = self.face_components();
        let mut buckets = vec![Vec::new(); n];
        for (t, &c) in comp.iter().enumerate() {
            buckets[c as usize].push(t);
        }
        buckets.sort_by_key(|b| std::cmp::Reverse(b.len()));
        buckets
    }
}
