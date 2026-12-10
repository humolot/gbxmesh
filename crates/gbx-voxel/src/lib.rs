//! Voxel: grade de células cheias, com malhagem de fronteira e greedy meshing.
//!
//! # Por que voxel não é campo de distância em resolução grossa
//!
//! A tentação é malhar um campo com célula grande e chamar o resultado de
//! blocado. Não funciona: surface nets e dual contouring põem o vértice no
//! melhor ajuste das interseções, e a quina sai chanfrada — nunca quadrada. Para
//! leitura em blocos a malha precisa emitir **só as faces de fronteira**, com as
//! quinas exatamente nos cantos da célula. É outro malhador, não outro parâmetro.
//!
//! # Duas saídas, escolha consciente
//!
//! - **Por face** (`greedy = false`): uma face por fronteira. Malha estanque,
//!   topologia fechada, mais triângulos.
//! - **Greedy** (`greedy = true`): funde faces coplanares da mesma cor em
//!   retângulos. Corta os triângulos para uma fração, e **cria junta em T**: a
//!   malha passa a contar arestas abertas na contagem de topologia, porque um
//!   retângulo grande encosta no meio da aresta de um pequeno. Serve para render
//!   e exportação; não serve quando a malha precisa ser estanque.
//!
//! A diferença é medida nos testes, não estimada.

use std::collections::BTreeMap;

use gbx_core::{Aabb, Axis, Rgba8, Srgb, V3};
use gbx_mesh::{Builder, Mesh};

/// Grade de voxels. Célula vazia é `None`; cheia carrega a cor.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelGrid {
    dims: [usize; 3],
    cells: Vec<Option<Rgba8>>,
    cell: f64,
    origin: V3,
}

/// Como posicionar a grade no espaço.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Centra em X e Z, apoia em `y = 0`. É a pose de origem de um personagem.
    Standing,
    /// Canto mínimo na origem.
    Corner,
    /// Centro da caixa na origem.
    Center,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("camada {layer}: a linha {row} tem {got} células, as outras têm {want}")]
    RaggedLayer {
        layer: usize,
        row: usize,
        got: usize,
        want: usize,
    },
    #[error("camada {layer}: tem {got} linhas, as outras têm {want}")]
    RaggedStack { layer: usize, got: usize, want: usize },
    #[error("caractere `{c}` na camada {layer}, linha {row}, coluna {col} não está na paleta")]
    UnknownChar {
        c: char,
        layer: usize,
        row: usize,
        col: usize,
    },
    #[error("grade vazia")]
    Empty,
    #[error("célula precisa ser positiva")]
    BadCell,
}

type Result<T> = std::result::Result<T, Error>;

impl VoxelGrid {
    /// Grade vazia de dimensões dadas.
    pub fn new(dims: [usize; 3], cell: f64) -> Result<VoxelGrid> {
        if dims.contains(&0) {
            return Err(Error::Empty);
        }
        if cell <= 0.0 || cell.is_nan() {
            return Err(Error::BadCell);
        }
        Ok(VoxelGrid {
            dims,
            cells: vec![None; dims[0] * dims[1] * dims[2]],
            cell,
            origin: V3::ZERO,
        })
    }

    /// Lê a grade de camadas de texto.
    ///
    /// Uma camada por andar, de baixo para cima. Dentro da camada, uma linha por
    /// fatia em Z, de trás (−Z) para a frente (+Z). Cada caractere é uma célula
    /// em X. `.` e espaço são vazio; os outros vêm da paleta.
    ///
    /// Linha torta é erro, não preenchimento com vazio: numa arte em texto, uma
    /// linha curta por acidente muda o modelo e ninguém vê.
    pub fn from_layers(
        layers: &[Vec<String>],
        cell: f64,
        palette: &BTreeMap<char, Srgb>,
    ) -> Result<VoxelGrid> {
        if layers.is_empty() || layers[0].is_empty() {
            return Err(Error::Empty);
        }
        let nz = layers[0].len();
        let nx = layers[0][0].chars().count();
        if nx == 0 {
            return Err(Error::Empty);
        }
        for (ly, layer) in layers.iter().enumerate() {
            if layer.len() != nz {
                return Err(Error::RaggedStack {
                    layer: ly,
                    got: layer.len(),
                    want: nz,
                });
            }
            for (rz, row) in layer.iter().enumerate() {
                let got = row.chars().count();
                if got != nx {
                    return Err(Error::RaggedLayer {
                        layer: ly,
                        row: rz,
                        got,
                        want: nx,
                    });
                }
            }
        }
        let mut g = VoxelGrid::new([nx, layers.len(), nz], cell)?;
        for (y, layer) in layers.iter().enumerate() {
            for (z, row) in layer.iter().enumerate() {
                for (x, c) in row.chars().enumerate() {
                    if c == '.' || c == ' ' {
                        continue;
                    }
                    let color = palette.get(&c).ok_or(Error::UnknownChar {
                        c,
                        layer: y,
                        row: z,
                        col: x,
                    })?;
                    g.set([x, y, z], Some(color.to_rgba8()));
                }
            }
        }
        Ok(g)
    }

    pub fn dims(&self) -> [usize; 3] {
        self.dims
    }
    pub fn cell_size(&self) -> f64 {
        self.cell
    }
    pub fn origin(&self) -> V3 {
        self.origin
    }

    #[inline]
    fn index(&self, c: [usize; 3]) -> usize {
        (c[0] * self.dims[1] + c[1]) * self.dims[2] + c[2]
    }

    #[inline]
    pub fn get(&self, c: [usize; 3]) -> Option<Rgba8> {
        if (0..3).any(|a| c[a] >= self.dims[a]) {
            return None;
        }
        self.cells[self.index(c)]
    }

    pub fn set(&mut self, c: [usize; 3], value: Option<Rgba8>) {
        if (0..3).any(|a| c[a] >= self.dims[a]) {
            return;
        }
        let i = self.index(c);
        self.cells[i] = value;
    }

    /// Célula fora da grade conta como vazia, que é o que faz a casca externa
    /// aparecer sem tratamento especial de borda.
    #[inline]
    fn solid_at(&self, c: [i64; 3]) -> Option<Rgba8> {
        if (0..3).any(|a| c[a] < 0 || c[a] as usize >= self.dims[a]) {
            return None;
        }
        self.get([c[0] as usize, c[1] as usize, c[2] as usize])
    }

    /// Alimenta o hash, para o grafo poder endereçar o resultado.
    pub fn hash_into(&self, h: &mut gbx_core::Hasher) {
        h.str("voxelgrid.v1");
        for d in self.dims {
            h.usize(d);
        }
        h.f64(self.cell);
        h.f64(self.origin.x).f64(self.origin.y).f64(self.origin.z);
        h.usize(self.cells.len());
        for c in &self.cells {
            match c {
                Some(v) => {
                    h.u8(1);
                    h.bytes(&v.0);
                }
                None => {
                    h.u8(0);
                }
            }
        }
    }

    pub fn filled(&self) -> usize {
        self.cells.iter().filter(|c| c.is_some()).count()
    }

    /// Reposiciona a grade conforme a âncora.
    pub fn anchored(mut self, anchor: Anchor) -> VoxelGrid {
        let size = V3::new(
            self.dims[0] as f64,
            self.dims[1] as f64,
            self.dims[2] as f64,
        ) * self.cell;
        self.origin = match anchor {
            Anchor::Corner => V3::ZERO,
            Anchor::Center => -size * 0.5,
            Anchor::Standing => V3::new(-size.x * 0.5, 0.0, -size.z * 0.5),
        };
        self
    }

    pub fn with_origin(mut self, origin: V3) -> VoxelGrid {
        self.origin = origin;
        self
    }

    pub fn bounds(&self) -> Aabb {
        let size = V3::new(
            self.dims[0] as f64,
            self.dims[1] as f64,
            self.dims[2] as f64,
        ) * self.cell;
        Aabb::new(self.origin, self.origin + size)
    }

    /// Amostra um campo de distância: célula cheia onde o campo é negativo no
    /// centro dela.
    ///
    /// É o caminho para converter um modelo orgânico já pronto em blocado, e a
    /// cor vem da primitiva mais próxima do centro da célula.
    pub fn from_field(tape: &gbx_field::Tape, cell: f64, fallback: Srgb) -> Result<VoxelGrid> {
        if cell <= 0.0 || cell.is_nan() {
            return Err(Error::BadCell);
        }
        let b = tape.bounds();
        if b.is_empty() {
            return Err(Error::Empty);
        }
        let size = b.size();
        let dims = [
            (size.x / cell).ceil() as usize + 1,
            (size.y / cell).ceil() as usize + 1,
            (size.z / cell).ceil() as usize + 1,
        ];
        let mut g = VoxelGrid::new(dims, cell)?;
        g.origin = b.min;
        for x in 0..dims[0] {
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    let p = b.min
                        + V3::new(x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5) * cell;
                    if tape.eval(p) < 0.0 {
                        let c = tape.nearest_color(p).unwrap_or(fallback);
                        g.set([x, y, z], Some(c.to_rgba8()));
                    }
                }
            }
        }
        Ok(g)
    }

    /// Malha as faces de fronteira.
    ///
    /// Com `greedy`, funde faces coplanares da mesma cor. Veja a nota do módulo
    /// sobre junta em T.
    pub fn to_mesh(&self, greedy: bool, name: &str) -> Mesh {
        let mut b = Builder::new();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for positive in [false, true] {
                self.sweep(&mut b, axis, positive, greedy);
            }
        }
        b.build_named(name).welded(gbx_core::EPS_M)
    }

    /// Emite as faces de uma direção.
    fn sweep(&self, b: &mut Builder, axis: Axis, positive: bool, greedy: bool) {
        let a = axis.index();
        let [u, w] = axis.others().map(|x| x.index());
        let step: i64 = if positive { 1 } else { -1 };
        let (nu, nw) = (self.dims[u], self.dims[w]);

        for i in 0..self.dims[a] {
            // Máscara da fatia: cor onde há face exposta nesta direção.
            let mut mask: Vec<Option<Rgba8>> = vec![None; nu * nw];
            for cu in 0..nu {
                for cw in 0..nw {
                    let mut c = [0i64; 3];
                    c[a] = i as i64;
                    c[u] = cu as i64;
                    c[w] = cw as i64;
                    let Some(color) = self.solid_at(c) else { continue };
                    let mut n = c;
                    n[a] += step;
                    if self.solid_at(n).is_none() {
                        mask[cu * nw + cw] = Some(color);
                    }
                }
            }
            if greedy {
                self.emit_greedy(b, &mut mask, axis, positive, i, nu, nw);
            } else {
                for cu in 0..nu {
                    for cw in 0..nw {
                        if let Some(color) = mask[cu * nw + cw] {
                            self.emit_face(b, axis, positive, i, cu, cu + 1, cw, cw + 1, color);
                        }
                    }
                }
            }
        }
    }

    /// Funde retângulos maximais de cor igual, consumindo a máscara.
    #[allow(clippy::too_many_arguments)]
    fn emit_greedy(
        &self,
        b: &mut Builder,
        mask: &mut [Option<Rgba8>],
        axis: Axis,
        positive: bool,
        slab: usize,
        nu: usize,
        nw: usize,
    ) {
        for cu in 0..nu {
            let mut cw = 0;
            while cw < nw {
                let Some(color) = mask[cu * nw + cw] else {
                    cw += 1;
                    continue;
                };
                // Estende em W enquanto a cor for a mesma.
                let mut w_end = cw + 1;
                while w_end < nw && mask[cu * nw + w_end] == Some(color) {
                    w_end += 1;
                }
                // Estende em U enquanto a faixa inteira casar.
                let mut u_end = cu + 1;
                while u_end < nu
                    && (cw..w_end).all(|k| mask[u_end * nw + k] == Some(color))
                {
                    u_end += 1;
                }
                for ui in cu..u_end {
                    for wi in cw..w_end {
                        mask[ui * nw + wi] = None;
                    }
                }
                self.emit_face(b, axis, positive, slab, cu, u_end, cw, w_end, color);
                cw = w_end;
            }
        }
    }

    /// Um retângulo de face, com o sentido correto para a normal apontar para fora.
    #[allow(clippy::too_many_arguments)]
    fn emit_face(
        &self,
        b: &mut Builder,
        axis: Axis,
        positive: bool,
        slab: usize,
        u0: usize,
        u1: usize,
        w0: usize,
        w1: usize,
        color: Rgba8,
    ) {
        let a = axis.index();
        let [u, w] = axis.others().map(|x| x.index());
        let plane = self.origin[a] + (slab + usize::from(positive)) as f64 * self.cell;
        let at = |cu: usize, cw: usize| {
            let mut p = V3::ZERO;
            p[a] = plane;
            p[u] = self.origin[u] + cu as f64 * self.cell;
            p[w] = self.origin[w] + cw as f64 * self.cell;
            p
        };
        let (p00, p10, p11, p01) = (at(u0, w0), at(u1, w0), at(u1, w1), at(u0, w1));
        let srgb = color.to_srgb();
        // A tripla (a, u, w) é destra, então este ciclo tem normal em +a; para a
        // face negativa, inverte.
        if positive {
            b.flat_quad(p00, p10, p11, p01, srgb);
        } else {
            b.flat_quad(p00, p01, p11, p10, srgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Erro relativo. Posição é `f32`, então comparar volume por diferença
    /// absoluta reprova por motivo errado.
    fn rel(got: f64, want: f64) -> f64 {
        (got - want).abs() / want.abs().max(1e-12)
    }

    fn palette() -> BTreeMap<char, Srgb> {
        BTreeMap::from([
            ('b', Srgb::hex(0x4A3528)),
            ('c', Srgb::hex(0x33406B)),
            ('t', Srgb::hex(0x3F8F5A)),
        ])
    }

    fn single() -> VoxelGrid {
        let mut g = VoxelGrid::new([1, 1, 1], 0.1).unwrap();
        g.set([0, 0, 0], Some(Srgb::WHITE.to_rgba8()));
        g
    }

    #[test]
    fn one_voxel_is_a_closed_cube() {
        let m = single().to_mesh(false, "v");
        let t = m.topology();
        assert_eq!(t.triangles, 12, "seis faces");
        assert_eq!(t.positions, 8);
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.nonmanifold_edges, 0, "{t:?}");
        assert_eq!(t.components, 1);
        assert!(m.volume() > 0.0, "normais para dentro");
        // Tolerância relativa, não absoluta: posição é guardada em `f32`, então
        // 0,1 vira 0,100000001 e o volume carrega esse erro ao cubo.
        assert!(rel(m.volume(), 0.001) < 1e-6, "volume {}", m.volume());
    }

    #[test]
    fn interior_faces_are_not_emitted() {
        // 2x2x2 maciço: 24 faces externas, nenhuma interna.
        let mut g = VoxelGrid::new([2, 2, 2], 0.1).unwrap();
        for x in 0..2 {
            for y in 0..2 {
                for z in 0..2 {
                    g.set([x, y, z], Some(Srgb::WHITE.to_rgba8()));
                }
            }
        }
        let m = g.to_mesh(false, "v");
        assert_eq!(m.triangle_count(), 48, "6 lados x 4 faces x 2 triângulos");
        assert_eq!(m.topology().open_edges, 0);
        assert!(rel(m.volume(), 0.008) < 1e-6, "volume {}", m.volume());
    }

    #[test]
    fn greedy_cuts_triangles_and_admits_the_t_junction() {
        // Uma figura de 16 andares, como a do caderno de ofício.
        let mut g = VoxelGrid::new([4, 16, 4], 0.0625).unwrap();
        for y in 0..16 {
            for x in 1..3 {
                for z in 1..3 {
                    g.set([x, y, z], Some(Srgb::hex(0x4A3528).to_rgba8()));
                }
            }
        }
        let plain = g.to_mesh(false, "v");
        let merged = g.to_mesh(true, "v");
        assert!(
            merged.triangle_count() * 3 < plain.triangle_count(),
            "greedy não compensou: {} contra {}",
            merged.triangle_count(),
            plain.triangle_count()
        );
        // Volume não muda: é a mesma superfície.
        assert!(rel(merged.volume(), plain.volume()) < 1e-9);
        assert_eq!(plain.topology().open_edges, 0, "por face é estanque");
        // Esta coluna é um prisma: greedy ainda fecha. A junta em T aparece com
        // degrau, testado abaixo.
        assert_eq!(merged.topology().open_edges, 0);
    }

    #[test]
    fn greedy_on_a_step_creates_the_documented_t_junction() {
        // Degrau: um retângulo grande encosta no meio da aresta de um pequeno.
        let mut g = VoxelGrid::new([3, 2, 1], 0.1).unwrap();
        for x in 0..3 {
            g.set([x, 0, 0], Some(Srgb::WHITE.to_rgba8()));
        }
        g.set([1, 1, 0], Some(Srgb::WHITE.to_rgba8()));
        let merged = g.to_mesh(true, "v");
        let plain = g.to_mesh(false, "v");
        assert_eq!(plain.topology().open_edges, 0, "por face é estanque");
        assert!(
            merged.topology().open_edges > 0,
            "a junta em T do greedy tem de aparecer na contagem, não ficar escondida"
        );
        assert!((merged.volume() - plain.volume()).abs() < 1e-9, "mesma superfície");
    }

    #[test]
    fn different_colors_block_the_merge() {
        let mut g = VoxelGrid::new([2, 1, 1], 0.1).unwrap();
        g.set([0, 0, 0], Some(Srgb::hex(0xFF0000).to_rgba8()));
        g.set([1, 0, 0], Some(Srgb::hex(0x00FF00).to_rgba8()));
        let m = g.to_mesh(true, "v");
        let colors: std::collections::BTreeSet<_> = m.colors().unwrap().iter().copied().collect();
        assert_eq!(colors.len(), 2, "as duas cores têm de sobreviver");
        // A face de cima não pode virar um retângulo só.
        assert!(m.triangle_count() >= 20);
    }

    #[test]
    fn layers_follow_the_documented_order() {
        // y de baixo para cima; dentro da camada, z de trás para a frente; cada
        // caractere é um X.
        let layers = vec![
            vec!["b.".to_string(), "..".to_string()],
            vec!["..".to_string(), ".c".to_string()],
        ];
        let g = VoxelGrid::from_layers(&layers, 0.1, &palette()).unwrap();
        assert_eq!(g.dims(), [2, 2, 2]);
        assert_eq!(g.filled(), 2);
        assert_eq!(g.get([0, 0, 0]), Some(Srgb::hex(0x4A3528).to_rgba8()));
        assert_eq!(g.get([1, 1, 1]), Some(Srgb::hex(0x33406B).to_rgba8()));
        assert_eq!(g.get([1, 0, 0]), None);
    }

    #[test]
    fn ragged_art_is_an_error() {
        let p = palette();
        let short = vec![vec!["bb".to_string(), "b".to_string()]];
        assert!(matches!(
            VoxelGrid::from_layers(&short, 0.1, &p).unwrap_err(),
            Error::RaggedLayer { row: 1, got: 1, want: 2, .. }
        ));
        let uneven = vec![
            vec!["bb".to_string(), "bb".to_string()],
            vec!["bb".to_string()],
        ];
        assert!(matches!(
            VoxelGrid::from_layers(&uneven, 0.1, &p).unwrap_err(),
            Error::RaggedStack { layer: 1, got: 1, want: 2 }
        ));
        let unknown = vec![vec!["bz".to_string()]];
        assert!(matches!(
            VoxelGrid::from_layers(&unknown, 0.1, &p).unwrap_err(),
            Error::UnknownChar { c: 'z', .. }
        ));
        assert!(VoxelGrid::from_layers(&[], 0.1, &p).is_err());
        assert!(VoxelGrid::from_layers(&[vec![]], 0.1, &p).is_err());
        assert!(VoxelGrid::new([0, 1, 1], 0.1).is_err());
        assert!(VoxelGrid::new([1, 1, 1], 0.0).is_err());
    }

    #[test]
    fn anchors_place_the_grid() {
        let g = VoxelGrid::new([4, 16, 4], 0.0625).unwrap();
        let standing = g.clone().anchored(Anchor::Standing).bounds();
        assert!(standing.min.y.abs() < 1e-12, "os pés ficam em y=0");
        assert!(standing.center().x.abs() < 1e-12 && standing.center().z.abs() < 1e-12);
        let centered = g.clone().anchored(Anchor::Center).bounds();
        assert!(centered.center().length() < 1e-12);
        let corner = g.anchored(Anchor::Corner).bounds();
        assert!(corner.min.length() < 1e-12);
    }

    #[test]
    fn empty_grid_meshes_to_nothing() {
        let g = VoxelGrid::new([4, 4, 4], 0.1).unwrap();
        assert_eq!(g.filled(), 0);
        assert!(g.to_mesh(false, "v").is_empty());
        assert!(g.to_mesh(true, "v").is_empty());
    }

    #[test]
    fn out_of_range_access_is_silent_and_safe() {
        let mut g = VoxelGrid::new([2, 2, 2], 0.1).unwrap();
        assert_eq!(g.get([9, 0, 0]), None);
        g.set([9, 9, 9], Some(Srgb::WHITE.to_rgba8()));
        assert_eq!(g.filled(), 0, "escrita fora da grade não cria célula");
    }

    #[test]
    fn voxelizing_a_sphere_gives_a_blocky_sphere() {
        let mut b = gbx_field::TapeBuilder::new();
        let s = b.sphere(V3::ZERO, 0.5);
        b.paint(s, Srgb::hex(0x33406B));
        let tape = b.build(s);
        let g = VoxelGrid::from_field(&tape, 0.1, Srgb::WHITE).unwrap();
        assert!(g.filled() > 300, "esfera de raio 0,5 em células de 0,1: {}", g.filled());
        let m = g.to_mesh(false, "bola");
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.components, 1, "{t:?}");
        assert!(m.volume() > 0.0);
        // Volume blocado fica perto do da esfera, com erro de quantização.
        let exact = 4.0 / 3.0 * std::f64::consts::PI * 0.125;
        assert!((m.volume() / exact - 1.0).abs() < 0.15, "volume {}", m.volume());
        assert_eq!(
            m.colors().unwrap()[0],
            Srgb::hex(0x33406B).to_rgba8(),
            "a cor vem da primitiva mais próxima"
        );
    }

    #[test]
    fn voxel_output_is_deterministic() {
        let mut g = VoxelGrid::new([5, 5, 5], 0.1).unwrap();
        for i in 0..5 {
            g.set([i, i, i], Some(Srgb::WHITE.to_rgba8()));
        }
        let a = g.to_mesh(true, "v");
        let b = g.to_mesh(true, "v");
        assert_eq!(a.hash(), b.hash());
    }
}
