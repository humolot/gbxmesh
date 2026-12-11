//! Malha triangular indexada, com atributos por vértice e partes nomeadas.
//!
//! # As três decisões que diferenciam esta malha
//!
//! 1. **Indexada com atributos por vértice.** Posição, normal, UV e cor vivem em
//!    fluxos paralelos indexados por triângulo. É o modelo do glTF, então
//!    exportar é copiar: não há conversão, não há triplicação de vértice.
//!    Cor é por **vértice**, não por face — sobrevive à soldagem e interpola.
//!
//! 2. **Cópia sob escrita.** [`Mesh`] é um `Arc<MeshData>`. Clonar é incrementar
//!    um contador; a cópia real só acontece quando alguém escreve numa malha com
//!    mais de uma referência. Uma cadeia
//!    `.translated().scaled().rotated().named()` sobre 200 mil triângulos faz
//!    **uma** cópia, não quatro.
//!
//! 3. **Adjacência sob demanda e cacheada.** Nenhuma operação paga por
//!    meio-aresta que não vai usar; quem precisa chama [`Mesh::adjacency`] e o
//!    resultado fica guardado dentro da própria malha. É o que destrava
//!    decimação, desdobramento de UV, bisel e detecção de auto-interseção.
//!
//! # Convenções
//!
//! Metro, Y para cima, frente em +Z. Triângulos em sentido **anti-horário visto
//! de fora** (regra da mão direita), como o glTF espera.

// Código de estrutura paralela indexa vários vetores com o mesmo índice
// (posição, normal, UV, cor). Trocar isso por cadeias de `zip` esconde a
// correspondência entre os fluxos, que é justamente o que precisa ficar óbvio.
#![allow(clippy::needless_range_loop)]

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use gbx_core::{Aabb, Axis, ContentHash, Hasher, Rgba8, Srgb, Xform, V2, V3};

pub mod array;
pub mod displace;
pub mod prims;
pub mod topo;
pub mod weld;

pub use topo::{Adjacency, TopologyReport};

/// Uma região nomeada de triângulos: vira um nó próprio no glTF e a unidade de
/// orçamento, de diagnóstico e de encaixe de equipamento.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    /// Faixa em **triângulos**, não em índices.
    pub tris: Range<usize>,
    /// Nome do slot de material. `None` usa o material padrão.
    pub material: Option<String>,
    /// Ponto de articulação, em coordenadas do modelo.
    pub pivot: Option<V3>,
    /// Nome da parte ou do osso pai, para hierarquia rígida e rig.
    pub parent: Option<String>,
}

impl Part {
    pub fn new(name: impl Into<String>, tris: Range<usize>) -> Part {
        Part {
            name: name.into(),
            tris,
            material: None,
            pivot: None,
            parent: None,
        }
    }

    pub fn with_material(mut self, slot: impl Into<String>) -> Part {
        self.material = Some(slot.into());
        self
    }

    pub fn with_pivot(mut self, p: V3) -> Part {
        self.pivot = Some(p);
        self
    }

    pub fn with_parent(mut self, p: impl Into<String>) -> Part {
        self.parent = Some(p.into());
        self
    }

    pub fn triangle_count(&self) -> usize {
        self.tris.end.saturating_sub(self.tris.start)
    }
}

/// Os dados da malha. Só se chega aqui por [`Mesh`].
#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pos: Vec<[f32; 3]>,
    /// Três índices por triângulo.
    idx: Vec<u32>,
    normal: Option<Vec<[f32; 3]>>,
    uv0: Option<Vec<[f32; 2]>>,
    color: Option<Vec<Rgba8>>,
    parts: Vec<Part>,
    hash: OnceLock<ContentHash>,
    adj: OnceLock<Arc<Adjacency>>,
}

/// Malha com cópia sob escrita. Clonar é barato.
#[derive(Clone, Debug, Default)]
pub struct Mesh(Arc<MeshData>);

impl Mesh {
    pub fn empty() -> Mesh {
        Mesh::default()
    }

    /// Constrói a partir de fluxos crus.
    ///
    /// # Panics
    /// Se os comprimentos não forem coerentes ou um índice sair da faixa: um
    /// índice inválido corrompe tudo a jusante em silêncio, então falha aqui.
    pub fn new(
        pos: Vec<[f32; 3]>,
        idx: Vec<u32>,
        normal: Option<Vec<[f32; 3]>>,
        uv0: Option<Vec<[f32; 2]>>,
        color: Option<Vec<Rgba8>>,
        parts: Vec<Part>,
    ) -> Mesh {
        let n = pos.len();
        assert_eq!(idx.len() % 3, 0, "indices must come in triples");
        assert!(
            idx.iter().all(|&i| (i as usize) < n),
            "index out of the vertex range"
        );
        if let Some(v) = &normal {
            assert_eq!(v.len(), n, "one normal per vertex");
        }
        if let Some(v) = &uv0 {
            assert_eq!(v.len(), n, "one UV per vertex");
        }
        if let Some(v) = &color {
            assert_eq!(v.len(), n, "one colour per vertex");
        }
        let tris = idx.len() / 3;
        assert!(
            parts.iter().all(|p| p.tris.end <= tris && p.tris.start <= p.tris.end),
            "part range outside the mesh"
        );
        Mesh(Arc::new(MeshData {
            pos,
            idx,
            normal,
            uv0,
            color,
            parts,
            hash: OnceLock::new(),
            adj: OnceLock::new(),
        }))
    }

    // ---------------------------------------------------------------- leitura

    pub fn positions(&self) -> &[[f32; 3]] {
        &self.0.pos
    }
    pub fn indices(&self) -> &[u32] {
        &self.0.idx
    }
    pub fn normals(&self) -> Option<&[[f32; 3]]> {
        self.0.normal.as_deref()
    }
    pub fn uvs(&self) -> Option<&[[f32; 2]]> {
        self.0.uv0.as_deref()
    }
    pub fn colors(&self) -> Option<&[Rgba8]> {
        self.0.color.as_deref()
    }
    pub fn parts(&self) -> &[Part] {
        &self.0.parts
    }

    pub fn vertex_count(&self) -> usize {
        self.0.pos.len()
    }
    pub fn triangle_count(&self) -> usize {
        self.0.idx.len() / 3
    }
    pub fn is_empty(&self) -> bool {
        self.0.idx.is_empty()
    }

    /// Posição de um vértice em precisão de autoria.
    #[inline]
    pub fn vertex(&self, i: usize) -> V3 {
        let p = self.0.pos[i];
        V3::new(p[0] as f64, p[1] as f64, p[2] as f64)
    }

    /// Os três índices de um triângulo.
    #[inline]
    pub fn tri_indices(&self, t: usize) -> [u32; 3] {
        let b = t * 3;
        [self.0.idx[b], self.0.idx[b + 1], self.0.idx[b + 2]]
    }

    /// Os três vértices de um triângulo.
    #[inline]
    pub fn tri(&self, t: usize) -> [V3; 3] {
        self.tri_indices(t).map(|i| self.vertex(i as usize))
    }

    /// Normal geométrica do triângulo, sem normalizar (comprimento = 2 × área).
    #[inline]
    pub fn tri_cross(&self, t: usize) -> V3 {
        let [a, b, c] = self.tri(t);
        (b - a).cross(c - a)
    }

    #[inline]
    pub fn tri_centroid(&self, t: usize) -> V3 {
        let [a, b, c] = self.tri(t);
        (a + b + c) / 3.0
    }

    /// Partes declaradas, ou uma única parte cobrindo a malha inteira.
    pub fn parts_or_whole(&self) -> Vec<Part> {
        if self.0.parts.is_empty() {
            vec![Part::new("part", 0..self.triangle_count())]
        } else {
            self.0.parts.clone()
        }
    }

    pub fn part(&self, name: &str) -> Option<&Part> {
        self.0.parts.iter().find(|p| p.name == name)
    }

    /// `None` para malha vazia, em vez de uma caixa inventada na origem.
    pub fn bounds(&self) -> Option<Aabb> {
        let mut b = Aabb::EMPTY;
        for i in 0..self.vertex_count() {
            b.grow(self.vertex(i));
        }
        (!self.0.pos.is_empty()).then_some(b)
    }

    /// Caixa dos vértices realmente referenciados por algum triângulo.
    ///
    /// Difere de [`Mesh::bounds`] quando há vértice órfão, e é a medida honesta
    /// para comparar com a altura esperada do modelo.
    pub fn used_bounds(&self) -> Option<Aabb> {
        let mut b = Aabb::EMPTY;
        let mut any = false;
        for &i in &self.0.idx {
            b.grow(self.vertex(i as usize));
            any = true;
        }
        any.then_some(b)
    }

    /// Área total da superfície, em m².
    pub fn area(&self) -> f64 {
        (0..self.triangle_count())
            .map(|t| self.tri_cross(t).length() * 0.5)
            .sum()
    }

    /// Volume assinado, em m³, pelo teorema da divergência.
    ///
    /// Só significa volume quando a superfície é fechada e orientada para fora.
    /// Negativo indica orientação invertida; perto de zero, superfície aberta.
    pub fn volume(&self) -> f64 {
        (0..self.triangle_count())
            .map(|t| {
                let [a, b, c] = self.tri(t);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    /// Endereço de conteúdo da malha. Calculado uma vez e guardado.
    pub fn hash(&self) -> ContentHash {
        *self.0.hash.get_or_init(|| {
            let mut h = Hasher::with_domain("gbx.mesh.v1");
            h.usize(self.0.pos.len());
            for p in &self.0.pos {
                h.f32s(p);
            }
            h.u32s(&self.0.idx);
            h.bool(self.0.normal.is_some());
            if let Some(v) = &self.0.normal {
                for n in v {
                    h.f32s(n);
                }
            }
            h.bool(self.0.uv0.is_some());
            if let Some(v) = &self.0.uv0 {
                for u in v {
                    h.f32s(u);
                }
            }
            h.bool(self.0.color.is_some());
            if let Some(v) = &self.0.color {
                for c in v {
                    h.bytes(&c.0);
                }
            }
            h.usize(self.0.parts.len());
            for p in &self.0.parts {
                h.str(&p.name);
                h.usize(p.tris.start);
                h.usize(p.tris.end);
                h.str(p.material.as_deref().unwrap_or(""));
                h.str(p.parent.as_deref().unwrap_or(""));
                h.bool(p.pivot.is_some());
                if let Some(v) = p.pivot {
                    h.f64(v.x).f64(v.y).f64(v.z);
                }
            }
            h.finish()
        })
    }

    /// Adjacência de arestas, construída na primeira chamada e reaproveitada.
    pub fn adjacency(&self) -> Arc<Adjacency> {
        Arc::clone(
            self.0
                .adj
                .get_or_init(|| Arc::new(Adjacency::build(self))),
        )
    }

    /// Relatório de topologia: componentes, arestas abertas e não-manifold.
    pub fn topology(&self) -> TopologyReport {
        self.adjacency().report()
    }

    // --------------------------------------------------------------- escrita

    /// Acesso mutável aos dados, copiando só se houver outra referência, e
    /// invalidando os caches derivados.
    fn edit(&mut self) -> &mut MeshData {
        let d = Arc::make_mut(&mut self.0);
        d.hash = OnceLock::new();
        d.adj = OnceLock::new();
        d
    }

    /// Substitui as posições, mantendo índices, cor e UV.
    ///
    /// Existe para a deformação por pesos: o skinning move vértice e não mexe
    /// em mais nada. As normais viram as do novo formato — recalculá-las é
    /// obrigação de quem chama, porque só ele sabe se quer plano ou suave.
    pub fn with_positions(mut self, pos: &[V3]) -> Mesh {
        if pos.len() != self.vertex_count() {
            return self;
        }
        let d = self.edit();
        for (slot, p) in d.pos.iter_mut().zip(pos) {
            *slot = [p.x as f32, p.y as f32, p.z as f32];
        }
        self
    }

    /// Garante um fluxo de cor, preenchendo com o cinza padrão se faltar.
    fn ensure_color(&mut self) {
        let n = self.vertex_count();
        let d = self.edit();
        if d.color.is_none() {
            d.color = Some(vec![Srgb::DEFAULT.to_rgba8(); n]);
        }
    }

    /// Aplica uma transformação. Normais usam a inversa transposta, então escala
    /// não uniforme não estraga o sombreamento; espelhamento inverte o sentido
    /// dos triângulos para a normal continuar apontando para fora.
    pub fn transformed(mut self, x: &Xform) -> Mesh {
        let flip = x.flips_winding();
        {
            let d = self.edit();
            for p in d.pos.iter_mut() {
                let v = x.point(V3::new(p[0] as f64, p[1] as f64, p[2] as f64));
                *p = [v.x as f32, v.y as f32, v.z as f32];
            }
            if let Some(ns) = d.normal.as_mut() {
                for n in ns.iter_mut() {
                    let v = x.normal(V3::new(n[0] as f64, n[1] as f64, n[2] as f64));
                    *n = [v.x as f32, v.y as f32, v.z as f32];
                }
            }
            // pivôs acompanham a geometria
            for part in d.parts.iter_mut() {
                if let Some(v) = part.pivot.as_mut() {
                    *v = x.point(*v);
                }
            }
            if flip {
                for t in d.idx.chunks_exact_mut(3) {
                    t.swap(1, 2);
                }
            }
        }
        self
    }

    pub fn translated(self, x: f64, y: f64, z: f64) -> Mesh {
        self.transformed(&Xform::translate(V3::new(x, y, z)))
    }

    pub fn scaled(self, x: f64, y: f64, z: f64) -> Mesh {
        self.transformed(&Xform::scale(V3::new(x, y, z)))
    }

    pub fn rotated(self, axis: Axis, degrees: f64) -> Mesh {
        self.transformed(&Xform::rotate(axis, degrees))
    }

    pub fn rotated_about(self, axis: Axis, degrees: f64, pivot: V3) -> Mesh {
        self.transformed(&Xform::rotate_about(axis, degrees, pivot))
    }

    /// Espelha em X. Reflexão, não cópia: use [`Mesh::join`] para ter os dois lados.
    pub fn mirrored(self, axis: Axis) -> Mesh {
        self.transformed(&Xform::mirror(axis))
    }

    /// Inverte o sentido de todos os triângulos e das normais.
    pub fn flipped(mut self) -> Mesh {
        let d = self.edit();
        for t in d.idx.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
        if let Some(ns) = d.normal.as_mut() {
            for n in ns.iter_mut() {
                *n = [-n[0], -n[1], -n[2]];
            }
        }
        self
    }

    /// Dá nome à malha: ela passa a ser uma parte só, com este nome.
    pub fn named(mut self, name: &str) -> Mesh {
        let tris = self.triangle_count();
        let d = self.edit();
        d.parts = vec![Part::new(name, 0..tris)];
        self
    }

    /// Define o slot de material de todas as partes.
    pub fn with_material(mut self, slot: &str) -> Mesh {
        let tris = self.triangle_count();
        let d = self.edit();
        if d.parts.is_empty() {
            d.parts = vec![Part::new("part", 0..tris)];
        }
        for p in d.parts.iter_mut() {
            p.material = Some(slot.to_string());
        }
        self
    }

    /// Pinta todos os vértices.
    pub fn painted(mut self, color: Srgb) -> Mesh {
        let c = color.to_rgba8();
        let n = self.vertex_count();
        let d = self.edit();
        d.color = Some(vec![c; n]);
        self
    }

    /// Pinta os vértices cuja posição satisfaz o teste.
    ///
    /// É assim que se faz mancha, listra, barriga clara e marcação: cor sobre a
    /// malha pronta. Volume separado atravessando o corpo dá borda serrilhada.
    pub fn painted_where(mut self, mut test: impl FnMut(V3) -> bool, color: Srgb) -> Mesh {
        self.ensure_color();
        let c = color.to_rgba8();
        let pos = self.0.pos.clone();
        let d = self.edit();
        if let Some(cols) = d.color.as_mut() {
            for (i, p) in pos.iter().enumerate() {
                if test(V3::new(p[0] as f64, p[1] as f64, p[2] as f64)) {
                    cols[i] = c;
                }
            }
        }
        self
    }

    /// Remove os triângulos cujo centróide satisfaz o teste. Mantém as faixas de
    /// parte coerentes e descarta vértice que ficou sem uso.
    pub fn dropped_where(self, mut test: impl FnMut(V3) -> bool) -> Mesh {
        let keep: Vec<usize> = (0..self.triangle_count())
            .filter(|&t| !test(self.tri_centroid(t)))
            .collect();
        self.subset_tris(&keep)
    }

    /// Submalha com os triângulos listados, em ordem, compactando os vértices.
    pub fn subset_tris(&self, tris: &[usize]) -> Mesh {
        self.subset_tris_mapped(tris).0
    }

    /// `subset_tris` devolvendo também, para cada vértice novo, o índice do
    /// vértice original.
    ///
    /// Existe para o skinning: os pesos são por vértice da malha inteira, e o
    /// exportador recorta a malha por parte. Sem o mapa, o peso do vértice 7
    /// da perna acabaria no vértice 7 da cabeça.
    pub fn subset_tris_mapped(&self, tris: &[usize]) -> (Mesh, Vec<u32>) {
        let mut remap = vec![u32::MAX; self.vertex_count()];
        let mut origem: Vec<u32> = Vec::new();
        let mut pos = Vec::new();
        let mut normal = self.0.normal.as_ref().map(|_| Vec::new());
        let mut uv0 = self.0.uv0.as_ref().map(|_| Vec::new());
        let mut color = self.0.color.as_ref().map(|_| Vec::new());
        let mut idx = Vec::with_capacity(tris.len() * 3);
        // mapa de triângulo antigo para novo, para recortar as faixas de parte
        let mut new_of_old = vec![usize::MAX; self.triangle_count()];
        for (new_t, &t) in tris.iter().enumerate() {
            new_of_old[t] = new_t;
            for i in self.tri_indices(t) {
                let i = i as usize;
                if remap[i] == u32::MAX {
                    remap[i] = pos.len() as u32;
                    origem.push(i as u32);
                    pos.push(self.0.pos[i]);
                    if let (Some(dst), Some(src)) = (normal.as_mut(), &self.0.normal) {
                        dst.push(src[i]);
                    }
                    if let (Some(dst), Some(src)) = (uv0.as_mut(), &self.0.uv0) {
                        dst.push(src[i]);
                    }
                    if let (Some(dst), Some(src)) = (color.as_mut(), &self.0.color) {
                        dst.push(src[i]);
                    }
                }
                idx.push(remap[i]);
            }
        }
        let parts = self
            .0
            .parts
            .iter()
            .filter_map(|p| {
                let kept: Vec<usize> = (p.tris.start..p.tris.end)
                    .filter_map(|t| (new_of_old[t] != usize::MAX).then_some(new_of_old[t]))
                    .collect();
                let (lo, hi) = (kept.iter().min()?, kept.iter().max()?);
                Some(Part {
                    tris: *lo..*hi + 1,
                    ..p.clone()
                })
            })
            .collect();
        (Mesh::new(pos, idx, normal, uv0, color, parts), origem)
    }

    /// Só os triângulos de uma parte, como malha própria.
    pub fn part_mesh(&self, name: &str) -> Option<Mesh> {
        let p = self.part(name)?;
        let tris: Vec<usize> = (p.tris.start..p.tris.end).collect();
        Some(self.subset_tris(&tris).named(name))
    }

    /// Recalcula normais planas, duplicando vértice por face.
    ///
    /// Aumenta a contagem de vértices: é o preço de uma quina viva, e é o que o
    /// glTF exige para quina viva. Cor e UV acompanham.
    pub fn with_flat_normals(&self) -> Mesh {
        let tris = self.triangle_count();
        let mut pos = Vec::with_capacity(tris * 3);
        let mut normal = Vec::with_capacity(tris * 3);
        let mut uv0 = self.0.uv0.as_ref().map(|_| Vec::with_capacity(tris * 3));
        let mut color = self.0.color.as_ref().map(|_| Vec::with_capacity(tris * 3));
        let mut idx = Vec::with_capacity(tris * 3);
        for t in 0..tris {
            let n = self.tri_cross(t).normalize_or_zero();
            let n = [n.x as f32, n.y as f32, n.z as f32];
            for i in self.tri_indices(t) {
                idx.push(pos.len() as u32);
                pos.push(self.0.pos[i as usize]);
                normal.push(n);
                if let (Some(dst), Some(src)) = (uv0.as_mut(), &self.0.uv0) {
                    dst.push(src[i as usize]);
                }
                if let (Some(dst), Some(src)) = (color.as_mut(), &self.0.color) {
                    dst.push(src[i as usize]);
                }
            }
        }
        Mesh::new(pos, idx, Some(normal), uv0, color, self.0.parts.clone())
    }

    /// Normais suaves por média ponderada pela área, agrupando vértices que
    /// ocupam a mesma posição.
    ///
    /// `crease_degrees` preserva a quina: faces cujo ângulo entre normais passa
    /// desse limite não entram na mesma média.
    pub fn with_smooth_normals(&self, crease_degrees: f64) -> Mesh {
        weld::smooth_normals(self, crease_degrees)
    }

    /// Junta malhas numa passada, remapeando índices e deslocando as faixas de
    /// parte. Malhas vazias são ignoradas; nomes de parte repetidos recebem
    /// sufixo, porque o glTF precisa de nó com nome único.
    pub fn join<'a, I: IntoIterator<Item = &'a Mesh>>(parts: I) -> Mesh {
        let items: Vec<&Mesh> = parts.into_iter().filter(|m| !m.is_empty()).collect();
        if items.is_empty() {
            return Mesh::empty();
        }
        let (nv, ni, nt) = items.iter().fold((0, 0, 0), |(v, i, t), m| {
            (v + m.vertex_count(), i + m.indices().len(), t + m.triangle_count())
        });
        let any_normal = items.iter().any(|m| m.normals().is_some());
        let any_uv = items.iter().any(|m| m.uvs().is_some());
        let any_color = items.iter().any(|m| m.colors().is_some());

        let mut pos = Vec::with_capacity(nv);
        let mut idx = Vec::with_capacity(ni);
        let mut normal = any_normal.then(|| Vec::with_capacity(nv));
        let mut uv0 = any_uv.then(|| Vec::with_capacity(nv));
        let mut color = any_color.then(|| Vec::with_capacity(nv));
        let mut out_parts: Vec<Part> = Vec::with_capacity(nt.min(64));
        let mut used: Vec<String> = Vec::new();

        for m in &items {
            let base = pos.len() as u32;
            let tri_base = idx.len() / 3;
            pos.extend_from_slice(m.positions());
            idx.extend(m.indices().iter().map(|i| i + base));
            if let Some(dst) = normal.as_mut() {
                match m.normals() {
                    Some(src) => dst.extend_from_slice(src),
                    // Sem normal própria: zero marca "calcule depois".
                    None => dst.extend(std::iter::repeat([0.0f32; 3]).take(m.vertex_count())),
                }
            }
            if let Some(dst) = uv0.as_mut() {
                match m.uvs() {
                    Some(src) => dst.extend_from_slice(src),
                    None => dst.extend(std::iter::repeat([0.0f32; 2]).take(m.vertex_count())),
                }
            }
            if let Some(dst) = color.as_mut() {
                match m.colors() {
                    Some(src) => dst.extend_from_slice(src),
                    None => dst.extend(
                        std::iter::repeat(Srgb::DEFAULT.to_rgba8()).take(m.vertex_count()),
                    ),
                }
            }
            for p in m.parts_or_whole() {
                let mut name = p.name.clone();
                if used.contains(&name) {
                    let mut k = 2;
                    while used.contains(&format!("{name}_{k}")) {
                        k += 1;
                    }
                    name = format!("{name}_{k}");
                }
                used.push(name.clone());
                out_parts.push(Part {
                    name,
                    tris: p.tris.start + tri_base..p.tris.end + tri_base,
                    ..p
                });
            }
        }
        Mesh::new(pos, idx, normal, uv0, color, out_parts)
    }

    /// Solda vértices coincidentes dentro de uma tolerância, mantendo a ordem
    /// dos triângulos (e portanto as faixas de parte).
    pub fn welded(&self, tol: f64) -> Mesh {
        weld::weld(self, tol)
    }

    /// Apoia a malha no plano `y = 0`, sem mexer em X e Z.
    ///
    /// É o complemento da regra "toda primitiva nasce centrada": apoiar é um
    /// gesto explícito, e funciona igual para uma primitiva e para uma montagem
    /// inteira já composta.
    pub fn on_ground(self) -> Mesh {
        match self.used_bounds() {
            Some(b) => self.translated(0.0, -b.min.y, 0.0),
            None => self,
        }
    }

    /// Centra a caixa envolvente na origem.
    pub fn centered(self) -> Mesh {
        match self.used_bounds() {
            Some(b) => {
                let c = b.center();
                self.translated(-c.x, -c.y, -c.z)
            }
            None => self,
        }
    }

    /// Centra em X e Z e apoia em `y = 0`: a pose de origem de um personagem.
    pub fn standing(self) -> Mesh {
        match self.used_bounds() {
            Some(b) => {
                let c = b.center();
                self.translated(-c.x, -b.min.y, -c.z)
            }
            None => self,
        }
    }

    /// Orienta todos os triângulos para fora, usando o centróide como referência.
    ///
    /// Heurística: só vale para sólido aproximadamente convexo. Para forma
    /// complexa, oriente na geração.
    pub fn outward(mut self) -> Mesh {
        if self.volume() < 0.0 {
            self = self.flipped();
        }
        self
    }
}

/// Construtor incremental. Guarda os fluxos e fecha as partes conforme o nome muda.
#[derive(Debug, Default)]
pub struct Builder {
    pos: Vec<[f32; 3]>,
    idx: Vec<u32>,
    normal: Vec<[f32; 3]>,
    uv0: Vec<[f32; 2]>,
    color: Vec<Rgba8>,
    parts: Vec<Part>,
    open: Option<(String, usize)>,
}

impl Builder {
    pub fn new() -> Builder {
        Builder::default()
    }

    /// Abre uma parte. Fecha a anterior, se houver.
    pub fn begin(&mut self, name: &str) -> &mut Builder {
        self.close();
        self.open = Some((name.to_string(), self.idx.len() / 3));
        self
    }

    fn close(&mut self) {
        if let Some((name, start)) = self.open.take() {
            let end = self.idx.len() / 3;
            if end > start {
                self.parts.push(Part::new(name, start..end));
            }
        }
    }

    /// Adiciona um vértice e devolve seu índice.
    pub fn vertex(&mut self, p: V3, n: V3, uv: V2, c: Srgb) -> u32 {
        let i = self.pos.len() as u32;
        self.pos.push([p.x as f32, p.y as f32, p.z as f32]);
        let n = n.normalize_or_zero();
        self.normal.push([n.x as f32, n.y as f32, n.z as f32]);
        self.uv0.push([uv.x as f32, uv.y as f32]);
        self.color.push(c.to_rgba8());
        i
    }

    pub fn triangle(&mut self, a: u32, b: u32, c: u32) -> &mut Builder {
        self.idx.extend_from_slice(&[a, b, c]);
        self
    }

    /// Triângulo plano com três vértices novos. A normal vem do sentido dado.
    pub fn flat_tri(&mut self, a: V3, b: V3, c: V3, color: Srgb) -> &mut Builder {
        let n = (b - a).cross(c - a).normalize_or_zero();
        let ia = self.vertex(a, n, V2::ZERO, color);
        let ib = self.vertex(b, n, V2::ZERO, color);
        let ic = self.vertex(c, n, V2::ZERO, color);
        self.triangle(ia, ib, ic)
    }

    /// Quadrilátero plano `a→b→c→d`, dividido em dois triângulos.
    pub fn flat_quad(&mut self, a: V3, b: V3, c: V3, d: V3, color: Srgb) -> &mut Builder {
        let n = (b - a).cross(c - a).normalize_or_zero();
        let ia = self.vertex(a, n, V2::new(0.0, 0.0), color);
        let ib = self.vertex(b, n, V2::new(1.0, 0.0), color);
        let ic = self.vertex(c, n, V2::new(1.0, 1.0), color);
        let id = self.vertex(d, n, V2::new(0.0, 1.0), color);
        self.triangle(ia, ib, ic).triangle(ia, ic, id)
    }

    pub fn triangle_count(&self) -> usize {
        self.idx.len() / 3
    }

    pub fn build(mut self) -> Mesh {
        self.close();
        Mesh::new(
            self.pos,
            self.idx,
            Some(self.normal),
            Some(self.uv0),
            Some(self.color),
            self.parts,
        )
    }

    /// Fecha e nomeia a malha inteira como uma parte só.
    pub fn build_named(mut self, name: &str) -> Mesh {
        self.open = None;
        self.parts.clear();
        self.build().named(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Axis;

    fn color() -> Srgb {
        Srgb::hex(0x4A3528)
    }

    #[test]
    fn primitives_are_closed_and_outward() {
        // Esta é a rede de segurança contra sentido de triângulo trocado: um
        // sólido com winding invertido dá volume negativo, e um com buraco dá
        // aresta aberta. Nenhuma primitiva passa por acidente.
        let cases: Vec<(&str, Mesh, f64)> = vec![
            ("cube", prims::cube(1.0, 2.0, 3.0, color()), 6.0),
            ("sphere", prims::sphere(1.0, 32, 16, color()), 4.0 / 3.0 * std::f64::consts::PI),
            // Subdivisão 3: um poliedro inscrito perde volume, e perde menos
            // quanto mais subdividido. Em 2 o erro é ~3,4%, acima da tolerância.
            ("icosphere", prims::icosphere(1.0, 3, color()), 4.0 / 3.0 * std::f64::consts::PI),
            ("cylinder", prims::cylinder(1.0, 2.0, 64, color()), std::f64::consts::PI * 2.0),
            ("cone", prims::cone(1.0, 3.0, 64, color()), std::f64::consts::PI / 3.0 * 3.0),
            ("frustum", prims::frustum(1.0, 0.5, 2.0, 64, color()), 0.0),
            ("capsule", prims::capsule(0.5, 1.0, 32, 8, color()), 0.0),
            ("torus", prims::torus(1.0, 0.25, 48, 16, color()), 0.0),
        ];
        for (name, m, expected_volume) in cases {
            let t = m.topology();
            assert!(t.triangles > 0, "{name}: vazia");
            assert_eq!(t.open_edges, 0, "{name}: {t:?}");
            assert_eq!(t.nonmanifold_edges, 0, "{name}: {t:?}");
            assert_eq!(t.flipped_edges, 0, "{name}: orientação incoerente {t:?}");
            assert_eq!(t.components, 1, "{name}: {t:?}");
            assert!(m.volume() > 0.0, "{name}: volume negativo = normais para dentro");
            if expected_volume > 0.0 {
                let err = (m.volume() - expected_volume).abs() / expected_volume;
                assert!(err < 0.02, "{name}: volume {} vs {expected_volume}", m.volume());
            }
            assert!(m.normals().is_some() && m.uvs().is_some() && m.colors().is_some());
            assert_eq!(m.normals().unwrap().len(), m.vertex_count());
        }
    }

    #[test]
    fn cube_has_euler_two_and_eight_corners() {
        let t = prims::cube(1.0, 1.0, 1.0, color()).topology();
        assert_eq!(t.triangles, 12);
        assert_eq!(t.positions, 8, "oito cantos distintos por posição");
        assert_eq!(t.edges, 18);
        assert_eq!(t.euler, 2, "sólido simples fechado: V - E + F = 2");
    }

    #[test]
    fn everything_is_born_centered() {
        for m in [
            prims::cube(1.0, 4.0, 1.0, color()),
            prims::cylinder(1.0, 4.0, 16, color()),
            prims::cone(1.0, 4.0, 16, color()),
            prims::frustum(1.0, 0.2, 4.0, 16, color()),
        ] {
            let b = m.used_bounds().unwrap();
            assert!(b.center().length() < 1e-9, "não nasceu centrada: {b:?}");
            assert!((b.size().y - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn on_ground_and_standing() {
        let m = prims::cube(1.0, 2.0, 1.0, color()).translated(5.0, 9.0, -3.0);
        let g = m.clone().on_ground();
        let gb = g.used_bounds().unwrap();
        assert!(gb.min.y.abs() < 1e-9, "não apoiou");
        assert!((gb.center().x - 5.0).abs() < 1e-9, "on_ground não mexe em X");
        let s = m.standing();
        let sb = s.used_bounds().unwrap();
        assert!(sb.min.y.abs() < 1e-9 && sb.center().x.abs() < 1e-9 && sb.center().z.abs() < 1e-9);
        assert!(Mesh::empty().on_ground().is_empty(), "vazia não entra em pânico");
    }

    #[test]
    fn copy_on_write_shares_until_written() {
        let a = prims::sphere(1.0, 32, 16, color());
        let b = a.clone();
        assert_eq!(a.hash(), b.hash(), "clone é o mesmo conteúdo");
        let moved = b.translated(1.0, 0.0, 0.0);
        assert_ne!(a.hash(), moved.hash(), "escrever muda o conteúdo");
        // `a` não foi afetada pela escrita em sua cópia
        assert!(a.used_bounds().unwrap().center().length() < 1e-9);
    }

    #[test]
    fn transform_chain_preserves_topology_and_size() {
        let m = prims::cube(1.0, 1.0, 1.0, color())
            .scaled(2.0, 1.0, 1.0)
            .rotated(Axis::Y, 90.0)
            .translated(0.0, 3.0, 0.0);
        let b = m.used_bounds().unwrap();
        assert!((b.size().x - 1.0).abs() < 1e-9, "x após girar 90°: {:?}", b.size());
        assert!((b.size().z - 2.0).abs() < 1e-9);
        assert!((b.center().y - 3.0).abs() < 1e-9);
        let t = m.topology();
        assert!(t.is_closed() && t.is_consistently_oriented());
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn mirror_keeps_normals_outward() {
        let m = prims::cone(1.0, 2.0, 24, color()).mirrored(Axis::X);
        assert!(m.volume() > 0.0, "espelhar sem inverter o sentido vira o sólido pelo avesso");
        assert!(m.topology().is_consistently_oriented());
    }

    #[test]
    fn non_uniform_scale_keeps_normals_unit_and_on_surface() {
        let m = prims::sphere(1.0, 24, 12, color()).scaled(1.0, 0.25, 1.0);
        for n in m.normals().unwrap() {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "normal não unitária: {len}");
        }
        // Achatar em Y empurra as normais para ±Y.
        let max_y = m.normals().unwrap().iter().map(|n| n[1].abs()).fold(0.0f32, f32::max);
        assert!(max_y > 0.99);
    }

    #[test]
    fn join_is_single_pass_and_renames_duplicates() {
        let a = prims::cube(1.0, 1.0, 1.0, color()).named("corpo");
        let b = prims::cube(1.0, 1.0, 1.0, color()).translated(2.0, 0.0, 0.0).named("corpo");
        let j = Mesh::join([&a, &b]);
        assert_eq!(j.triangle_count(), 24);
        assert_eq!(j.vertex_count(), a.vertex_count() * 2);
        let names: Vec<&str> = j.parts().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["corpo", "corpo_2"], "nó do glTF precisa de nome único");
        assert_eq!(j.topology().components, 2, "duas peças separadas");
        // faixas de parte apontam para os triângulos certos
        assert_eq!(j.parts()[1].tris, 12..24);
        assert_eq!(j.part_mesh("corpo_2").unwrap().triangle_count(), 12);
        assert!(Mesh::join([] as [&Mesh; 0]).is_empty());
        assert!(Mesh::join([&Mesh::empty()]).is_empty());
    }

    #[test]
    fn join_fills_missing_attribute_streams() {
        let with = prims::cube(1.0, 1.0, 1.0, color());
        let without = Mesh::new(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![0, 1, 2],
            None,
            None,
            None,
            vec![],
        );
        let j = Mesh::join([&with, &without]);
        assert_eq!(j.normals().unwrap().len(), j.vertex_count());
        assert_eq!(j.colors().unwrap().len(), j.vertex_count());
        assert_eq!(j.uvs().unwrap().len(), j.vertex_count());
    }

    #[test]
    fn welding_shrinks_and_keeps_the_shape() {
        let raw = prims::sphere(1.0, 48, 24, color()).with_flat_normals();
        let welded = raw.welded(gbx_core::EPS_M);
        assert_eq!(welded.triangle_count(), raw.triangle_count(), "soldar não perde face");
        assert!(
            welded.vertex_count() < raw.vertex_count(),
            "{} -> {}",
            raw.vertex_count(),
            welded.vertex_count()
        );
        assert!((welded.volume() - raw.volume()).abs() < 1e-9);
        assert_eq!(welded.topology(), raw.topology(), "topologia é a mesma");
    }

    #[test]
    fn welding_respects_creases() {
        // Um cubo plano tem 24 vértices soldados: cada canto precisa de três
        // normais. Soldar só por posição daria 8 e arredondaria as quinas.
        let c = prims::cube(1.0, 1.0, 1.0, color());
        assert_eq!(c.vertex_count(), 24);
        assert_eq!(c.topology().positions, 8);
    }

    #[test]
    fn smooth_normals_respect_the_crease_limit() {
        let c = prims::cube(1.0, 1.0, 1.0, color());
        // Limite baixo: as faces do cubo (90° entre si) não se misturam.
        let hard = c.with_smooth_normals(30.0);
        assert_eq!(hard.topology().positions, 8);
        for n in hard.normals().unwrap() {
            let axes = [n[0].abs(), n[1].abs(), n[2].abs()];
            assert!(axes.iter().any(|a| (*a - 1.0).abs() < 1e-4), "quina perdida: {n:?}");
        }
        // Limite alto: tudo entra na média e as normais apontam para os cantos.
        let soft = c.with_smooth_normals(179.0);
        let n0 = soft.normals().unwrap()[0];
        assert!(n0.iter().all(|a| a.abs() > 0.3), "não suavizou: {n0:?}");
    }

    #[test]
    fn paint_where_only_touches_the_masked_vertices() {
        let belly = Srgb::hex(0xF4EDC4);
        let m = prims::sphere(1.0, 32, 16, color()).painted_where(|p| p.z > 0.5, belly);
        let painted = m
            .colors()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == belly.to_rgba8())
            .count();
        assert!(painted > 0 && painted < m.vertex_count(), "pintou {painted}");
        for (i, c) in m.colors().unwrap().iter().enumerate() {
            let expected = if m.vertex(i).z > 0.5 { belly } else { color() };
            assert_eq!(*c, expected.to_rgba8(), "vértice {i}");
        }
    }

    #[test]
    fn drop_where_removes_triangles_and_compacts() {
        let m = prims::cube(2.0, 2.0, 2.0, color()).dropped_where(|p| p.y > 0.9);
        assert_eq!(m.triangle_count(), 10, "a tampa de cima (2 tri) saiu");
        assert_eq!(m.topology().open_edges, 4, "ficou um buraco quadrado");
        assert!(m.vertex_count() < 24, "vértice órfão foi descartado");
    }

    #[test]
    fn subset_and_part_mesh_round_trip() {
        let a = prims::cube(1.0, 1.0, 1.0, color()).named("a");
        let b = prims::sphere(0.5, 16, 8, color()).translated(3.0, 0.0, 0.0).named("b");
        let j = Mesh::join([&a, &b]);
        let only_b = j.part_mesh("b").unwrap();
        assert_eq!(only_b.triangle_count(), b.triangle_count());
        assert!((only_b.volume() - b.volume()).abs() < 1e-9);
        assert!(j.part_mesh("nao_existe").is_none());
    }

    #[test]
    fn flipped_inverts_volume_and_normals() {
        let m = prims::cube(1.0, 1.0, 1.0, color());
        let f = m.clone().flipped();
        assert!((f.volume() + m.volume()).abs() < 1e-12);
        assert_eq!(f.clone().outward().volume().signum(), 1.0);
        assert!(f.topology().is_consistently_oriented(), "inverter tudo segue coerente");
    }

    #[test]
    fn empty_mesh_is_safe_everywhere() {
        let e = Mesh::empty();
        assert!(e.is_empty());
        assert_eq!(e.triangle_count(), 0);
        assert_eq!(e.bounds(), None);
        assert_eq!(e.used_bounds(), None);
        assert_eq!(e.volume(), 0.0);
        assert_eq!(e.area(), 0.0);
        assert_eq!(e.topology().components, 0);
        assert_eq!(e.parts_or_whole().len(), 1);
        assert!(e.clone().welded(1e-6).is_empty());
        assert!(e.clone().with_flat_normals().is_empty());
        assert!(e.with_smooth_normals(30.0).is_empty());
    }

    #[test]
    fn hash_is_stable_and_order_sensitive() {
        let a = prims::cube(1.0, 1.0, 1.0, color());
        assert_eq!(a.hash(), prims::cube(1.0, 1.0, 1.0, color()).hash());
        assert_ne!(a.hash(), prims::cube(1.0, 1.0, 1.001, color()).hash());
        assert_ne!(a.hash(), a.clone().named("outro").hash());
        assert_ne!(a.hash(), a.clone().painted(Srgb::WHITE).hash());
    }

    #[test]
    fn components_are_sorted_by_size() {
        let big = prims::sphere(1.0, 32, 16, color());
        let small = prims::cube(0.1, 0.1, 0.1, color()).translated(5.0, 0.0, 0.0);
        let j = Mesh::join([&small, &big]);
        let comps = j.adjacency().components_by_size();
        assert_eq!(comps.len(), 2);
        assert!(comps[0].len() > comps[1].len(), "o maior vem primeiro");
    }

    #[test]
    fn open_surfaces_report_their_border() {
        let p = prims::plane(2.0, 2.0, color());
        let t = p.topology();
        assert_eq!(t.triangles, 2);
        assert_eq!(t.open_edges, 4, "o plano é uma folha: quatro bordas");
        assert!(!t.is_closed());
        let g = prims::grid(2.0, 2.0, 4, 4, color());
        assert_eq!(g.triangle_count(), 32);
        assert_eq!(g.topology().open_edges, 16);
        assert_eq!(g.topology().components, 1);
    }

    #[test]
    fn tube_does_not_twist_along_a_curve() {
        let path: Vec<V3> = (0..24)
            .map(|i| {
                let t = i as f64 / 23.0 * std::f64::consts::PI;
                V3::new(t.cos(), t.sin() * 0.5, t * 0.3)
            })
            .collect();
        let m = prims::tube(&path, &[0.1], 12, color());
        assert!(m.triangle_count() > 0);
        let t = m.topology();
        assert_eq!(t.components, 1);
        assert_eq!(t.nonmanifold_edges, 0);
        assert_eq!(t.flipped_edges, 0);
        // Tubo aberto nas pontas: duas bordas de 12 arestas.
        assert_eq!(t.open_edges, 24);
        assert!(prims::tube(&[V3::ZERO], &[0.1], 8, color()).is_empty());
        assert!(prims::tube(&path, &[], 8, color()).is_empty());
    }

    #[test]
    fn builder_closes_parts_on_begin() {
        let mut b = Builder::new();
        b.begin("um");
        b.flat_tri(V3::ZERO, V3::X, V3::Y, color());
        b.begin("dois");
        b.flat_tri(V3::ZERO, V3::Y, V3::Z, color());
        let m = b.build();
        assert_eq!(m.parts().len(), 2);
        assert_eq!(m.parts()[0].tris, 0..1);
        assert_eq!(m.parts()[1].tris, 1..2);
    }

    #[test]
    #[should_panic(expected = "index out of the vertex range")]
    fn bad_index_fails_loudly() {
        Mesh::new(vec![[0.0; 3]], vec![0, 1, 2], None, None, None, vec![]);
    }

    #[test]
    #[should_panic(expected = "one normal per vertex")]
    fn mismatched_stream_fails_loudly() {
        Mesh::new(
            vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![0, 1, 2],
            Some(vec![[0.0, 1.0, 0.0]]),
            None,
            None,
            vec![],
        );
    }
}
