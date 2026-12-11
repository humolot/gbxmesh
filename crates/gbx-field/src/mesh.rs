//! Dois malhadores: a referência densa e o rápido esparso.
//!
//! # Por que dois
//!
//! Otimização de malhagem erra de forma que teste de unidade não pega: contagem
//! bate, topologia fecha, volume fica perto, e a forma está errada. Então existe
//! [`reference`] — grade densa, surface nets, escrito para ser óbvio — e toda
//! saída de [`mesh`] é comparada contra ele por IoU de silhueta.
//!
//! # Como o rápido fica rápido
//!
//! 1. **Caixa derivada da tape**, não varrida.
//! 2. **Poda por bola.** O espaço é dividido em blocos de `block³` células. Num
//!    bloco de raio `R` centrado em `m`, se `|f(m)| > R` então nenhum ponto do
//!    bloco está na superfície, porque o campo é 1-Lipschitz. O bloco é
//!    descartado sem uma única amostra de canto. Num humano a 1 cm isso elimina
//!    mais de 95% do volume.
//! 3. **`rayon` por bloco.** Blocos são independentes por construção: cada um
//!    calcula os próprios cantos, inclusive os compartilhados.
//! 4. **Avaliação em lote**, com registradores em vetores paralelos.
//!
//! A poda não abre buraco, e isso não é empírico: se um bloco foi descartado,
//! todos os seus cantos têm o mesmo sinal, então nenhuma célula dele cruza a
//! superfície. E se uma aresta cruza, as quatro células ao redor dela contêm
//! essa aresta, logo todas têm troca de sinal, logo nenhuma delas está num bloco
//! descartado — as quatro têm vértice, e o quadrilátero fecha.
//!
//! # Poda por bola em vez de aritmética intervalar
//!
//! O plano original previa intervalos por operação. A poda por bola faz o mesmo
//! trabalho com uma regra única que vale para toda a tape, sem precisar de uma
//! versão intervalar de cada primitiva e sem risco de uma delas estar frouxa. O
//! preço é depender de 1-Lipschitz em todo nó, que é testado em
//! [`crate::shape`] e é a razão pela qual o elipsoide aqui não usa a
//! aproximação analítica comum.
//!
//! # Resolução adaptativa: fora desta fase, e por quê
//!
//! Célula menor na mão e maior no tronco exigiria octree com células de
//! transição entre níveis, que é um problema de costura de verdade e não um
//! ajuste. Como o portão desta fase é atingido sem isso, fica para quando houver
//! necessidade medida.

use std::collections::HashMap;

use gbx_core::{Aabb, Srgb, V3};
use gbx_mesh::{Mesh, Part};
use glam::DMat3;
use gbx_par::prelude::*;

use crate::tape::Tape;

/// Os doze pares de cantos que formam as arestas de uma célula.
///
/// Canto `c` tem deslocamento `(c & 1, (c >> 1) & 1, (c >> 2) & 1)`, então dois
/// cantos são vizinhos quando diferem em exatamente um bit.
const EDGES: [(usize, usize); 12] = [
    (0, 1), (2, 3), (4, 5), (6, 7), // ao longo de X
    (0, 2), (1, 3), (4, 6), (5, 7), // ao longo de Y
    (0, 4), (1, 5), (2, 6), (3, 7), // ao longo de Z
];

#[inline]
fn corner_offset(c: usize) -> [i64; 3] {
    [(c & 1) as i64, ((c >> 1) & 1) as i64, ((c >> 2) & 1) as i64]
}

/// Opções de malhagem.
#[derive(Clone, Debug)]
pub struct MeshOptions {
    /// Tamanho da célula em metros. 0,01 é 1 cm.
    pub res: f64,
    /// Caixa a malhar. `None` usa a caixa derivada da tape.
    pub bounds: Option<Aabb>,
    /// Posiciona o vértice por mínimos quadrados sobre as normais das
    /// interseções, o que preserva quina viva. Custa seis avaliações por
    /// interseção; desligado, o vértice vai para a média das interseções.
    pub sharp: bool,
    /// Cor fixa. `None` usa a cor da primitiva mais próxima.
    pub color: Option<Srgb>,
    /// Células por aresta de bloco. Bloco grande poda menos e amostra mais;
    /// bloco pequeno poda mais e paga mais testes. Oito é um bom meio.
    pub block: usize,
    /// Nome da parte na malha de saída.
    pub name: String,
}

impl Default for MeshOptions {
    fn default() -> Self {
        MeshOptions {
            res: 0.01,
            bounds: None,
            sharp: true,
            color: None,
            block: 8,
            name: "field".to_string(),
        }
    }
}

impl MeshOptions {
    pub fn res(mut self, r: f64) -> Self {
        self.res = r;
        self
    }
    pub fn sharp(mut self, s: bool) -> Self {
        self.sharp = s;
        self
    }
    pub fn named(mut self, n: &str) -> Self {
        self.name = n.to_string();
        self
    }
    pub fn color(mut self, c: Srgb) -> Self {
        self.color = Some(c);
        self
    }
}

/// O que a malhagem custou. Serve ao relatório e ao portão de fase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshStats {
    pub blocks_total: usize,
    pub blocks_kept: usize,
    /// Amostras de campo realmente avaliadas, cantos e testes de bloco somados.
    pub samples: usize,
    /// Quantas uma grade densa teria pedido. A razão entre os dois é a poda.
    pub dense_samples: usize,
    pub cells_with_surface: usize,
    /// Avaliações gastas em gradiente, quando `sharp` está ligado.
    pub gradient_samples: usize,
}

impl MeshStats {
    /// Fração do volume que a poda descartou.
    pub fn pruned_fraction(&self) -> f64 {
        if self.blocks_total == 0 {
            return 0.0;
        }
        1.0 - self.blocks_kept as f64 / self.blocks_total as f64
    }

    /// Quantas vezes menos amostras que a grade densa.
    pub fn sample_ratio(&self) -> f64 {
        if self.samples == 0 {
            return 0.0;
        }
        self.dense_samples as f64 / self.samples as f64
    }
}

/// Geometria da grade de células.
#[derive(Clone, Copy, Debug)]
struct Grid {
    origin: V3,
    res: f64,
    /// Células por eixo.
    n: [usize; 3],
}

impl Grid {
    fn of(bounds: Aabb, res: f64) -> Option<Grid> {
        if res <= 0.0 || bounds.is_empty() {
            return None;
        }
        // Uma célula de folga em cada lado, para a superfície nunca tocar a borda
        // da grade: uma aresta cortada na borda deixaria a malha aberta.
        let b = bounds.padded(res * 1.5);
        let size = b.size();
        let n = [
            (size.x / res).ceil() as usize + 1,
            (size.y / res).ceil() as usize + 1,
            (size.z / res).ceil() as usize + 1,
        ];
        if n.iter().any(|&c| c < 2) {
            return None;
        }
        // Limite de segurança: 2 bilhões de células é muito além do útil e
        // significa resolução errada, não um modelo grande.
        if n[0].saturating_mul(n[1]).saturating_mul(n[2]) > 2_000_000_000 {
            return None;
        }
        Some(Grid { origin: b.min, res, n })
    }

    #[inline]
    fn corner_pos(&self, c: [i64; 3]) -> V3 {
        self.origin + V3::new(c[0] as f64, c[1] as f64, c[2] as f64) * self.res
    }

    fn dense_corner_count(&self) -> usize {
        (self.n[0] + 1) * (self.n[1] + 1) * (self.n[2] + 1)
    }
}

/// Posição do vértice de uma célula, e a normal média, a partir dos 8 cantos.
struct Cell {
    position: V3,
    normal: V3,
}

/// Interseções nas arestas de uma célula, por interpolação linear do sinal.
fn crossings(values: &[f64; 8], cell_min: V3, res: f64) -> Vec<V3> {
    let mut out = Vec::with_capacity(6);
    for (a, b) in EDGES {
        let (va, vb) = (values[a], values[b]);
        if (va < 0.0) == (vb < 0.0) {
            continue;
        }
        let t = (va / (va - vb)).clamp(0.0, 1.0);
        let (oa, ob) = (corner_offset(a), corner_offset(b));
        let pa = V3::new(oa[0] as f64, oa[1] as f64, oa[2] as f64);
        let pb = V3::new(ob[0] as f64, ob[1] as f64, ob[2] as f64);
        out.push(cell_min + (pa + (pb - pa) * t) * res);
    }
    out
}

/// Gradiente estimado dos 8 cantos. Barato: nenhuma avaliação extra.
fn corner_gradient(values: &[f64; 8]) -> V3 {
    let axis = |bit: usize| {
        let (mut hi, mut lo) = (0.0, 0.0);
        for (c, v) in values.iter().enumerate() {
            if c & (1 << bit) != 0 {
                hi += v;
            } else {
                lo += v;
            }
        }
        (hi - lo) / 4.0
    };
    V3::new(axis(0), axis(1), axis(2)).normalize_or_zero()
}

/// Posiciona o vértice da célula minimizando o erro às normais das interseções.
///
/// A regularização em direção ao centróide não é enfeite: sem ela o sistema é
/// singular numa superfície plana (todas as normais iguais) e o vértice voa.
fn solve_qef(points: &[V3], normals: &[V3], cell_min: V3, res: f64) -> V3 {
    let centroid = points.iter().copied().fold(V3::ZERO, |a, b| a + b) / points.len() as f64;
    const LAMBDA: f64 = 0.05;
    let mut ata = DMat3::ZERO;
    let mut atb = V3::ZERO;
    for (p, n) in points.iter().zip(normals) {
        ata += DMat3::from_cols(*n * n.x, *n * n.y, *n * n.z);
        atb += *n * n.dot(*p);
    }
    ata += DMat3::IDENTITY * LAMBDA;
    atb += centroid * LAMBDA;
    let x = ata.inverse() * atb;
    if !x.is_finite() {
        return centroid;
    }
    // Trava DENTRO da célula, sem folga.
    //
    // A primeira versão dava meia célula de folga para cada lado, e numa
    // superfície plana duas células vizinhas escorregavam em sentidos opostos:
    // o quadrilátero entre elas saía torto, a normal saía errada, e aparecia um
    // traço escuro na madeira lisa. Com `--fast` o traço continuava lá, então
    // não era o renderizador — era a malha.
    //
    // A folga existia para a quina viva chegar mais perto do canto verdadeiro.
    // O preço de tirá-la é a quina ficar no máximo meia célula mais redonda; o
    // preço de mantê-la era risco visível em toda superfície plana.
    let lo = cell_min;
    let hi = cell_min + V3::splat(res);
    x.max(lo).min(hi)
}

/// Decide a posição e a normal do vértice de uma célula.
fn place_vertex(
    tape: &Tape,
    values: &[f64; 8],
    cell_min: V3,
    res: f64,
    sharp: bool,
    gradient_calls: &mut usize,
) -> Option<Cell> {
    let pts = crossings(values, cell_min, res);
    if pts.is_empty() {
        return None;
    }
    if !sharp {
        let position = pts.iter().copied().fold(V3::ZERO, |a, b| a + b) / pts.len() as f64;
        return Some(Cell {
            position,
            normal: corner_gradient(values),
        });
    }
    let h = res * 0.25;
    let normals: Vec<V3> = pts
        .iter()
        .map(|p| tape.gradient(*p, h).normalize_or_zero())
        .collect();
    *gradient_calls += pts.len() * 6;
    let mean = normals
        .iter()
        .copied()
        .fold(V3::ZERO, |a, b| a + b)
        .normalize_or_zero();
    Some(Cell {
        position: solve_qef(&pts, &normals, cell_min, res),
        normal: if mean == V3::ZERO {
            corner_gradient(values)
        } else {
            mean
        },
    })
}

/// Emite os triângulos a partir das arestas com troca de sinal.
///
/// Uma aresta que cruza a superfície é cercada por quatro células, e as quatro
/// têm vértice. O quadrilátero entre eles é a superfície; o sentido vem do sinal
/// do canto inicial, para a normal apontar para fora.
fn emit_quads(
    corner_sign: &dyn Fn([i64; 3]) -> Option<bool>,
    corner_keys: &[[i64; 3]],
    cells: &HashMap<[i64; 3], u32>,
) -> Vec<[u32; 3]> {
    let mut tris = Vec::with_capacity(corner_keys.len() * 2);
    // Para a aresta no eixo `a`, os outros dois eixos em ordem cíclica.
    const OTHERS: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    for &c in corner_keys {
        let Some(inside) = corner_sign(c) else { continue };
        for a in 0..3 {
            let mut d = c;
            d[a] += 1;
            let Some(next) = corner_sign(d) else { continue };
            if inside == next {
                continue;
            }
            let [u, w] = OTHERS[a];
            // As quatro células ao redor da aresta, em ciclo.
            let mut quad = [0u32; 4];
            let mut ok = true;
            for (slot, (du, dw)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
                let mut key = c;
                key[u] -= du;
                key[w] -= dw;
                match cells.get(&key) {
                    Some(&v) => quad[slot] = v,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            if inside {
                tris.push([quad[0], quad[1], quad[2]]);
                tris.push([quad[0], quad[2], quad[3]]);
            } else {
                tris.push([quad[0], quad[2], quad[1]]);
                tris.push([quad[0], quad[3], quad[2]]);
            }
        }
    }
    tris
}

/// Monta a malha a partir dos vértices e triângulos coletados.
fn assemble(
    tape: &Tape,
    o: &MeshOptions,
    positions: Vec<V3>,
    normals: Vec<V3>,
    tris: Vec<[u32; 3]>,
) -> Mesh {
    if tris.is_empty() {
        return Mesh::empty();
    }
    let pos: Vec<[f32; 3]> = positions
        .iter()
        .map(|p| [p.x as f32, p.y as f32, p.z as f32])
        .collect();
    let nrm: Vec<[f32; 3]> = normals
        .iter()
        .map(|n| [n.x as f32, n.y as f32, n.z as f32])
        .collect();
    let col: Vec<gbx_core::Rgba8> = positions
        .iter()
        .map(|p| {
            o.color
                .or_else(|| tape.nearest_color(*p))
                .unwrap_or(Srgb::DEFAULT)
                .to_rgba8()
        })
        .collect();
    let idx: Vec<u32> = tris.into_iter().flatten().collect();
    let count = idx.len() / 3;
    Mesh::new(
        pos,
        idx,
        Some(nrm),
        None,
        Some(col),
        vec![Part::new(o.name.clone(), 0..count)],
    )
}

/// Malhador de **referência**: grade densa e surface nets.
///
/// Lento de propósito e simples de propósito. É contra ele que [`mesh`] é
/// medido; se os dois discordarem, o errado é o rápido.
pub fn reference(tape: &Tape, o: &MeshOptions) -> (Mesh, MeshStats) {
    let bounds = o.bounds.unwrap_or_else(|| tape.bounds());
    let Some(g) = Grid::of(bounds, o.res) else {
        return (Mesh::empty(), MeshStats::default());
    };
    let (cx, cy, cz) = (g.n[0], g.n[1], g.n[2]);
    let dims = [cx + 1, cy + 1, cz + 1];
    let at = |i: usize, j: usize, k: usize| (i * dims[1] + j) * dims[2] + k;

    // Amostra tudo, linha por linha, sem poda nenhuma.
    let mut values = vec![0.0f64; dims[0] * dims[1] * dims[2]];
    let (mut scratch, mut out, mut pts) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..dims[0] {
        for j in 0..dims[1] {
            pts.clear();
            for k in 0..dims[2] {
                pts.push(g.corner_pos([i as i64, j as i64, k as i64]));
            }
            tape.eval_into(&pts, &mut scratch, &mut out);
            values[at(i, j, 0)..at(i, j, 0) + dims[2]].copy_from_slice(&out);
        }
    }

    let mut cells: HashMap<[i64; 3], u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut gradient_calls = 0usize;
    for i in 0..cx {
        for j in 0..cy {
            for k in 0..cz {
                let v: [f64; 8] = std::array::from_fn(|c| {
                    let d = corner_offset(c);
                    values[at(i + d[0] as usize, j + d[1] as usize, k + d[2] as usize)]
                });
                let cell_min = g.corner_pos([i as i64, j as i64, k as i64]);
                if let Some(cell) =
                    place_vertex(tape, &v, cell_min, g.res, o.sharp, &mut gradient_calls)
                {
                    cells.insert([i as i64, j as i64, k as i64], positions.len() as u32);
                    positions.push(cell.position);
                    normals.push(cell.normal);
                }
            }
        }
    }

    let keys: Vec<[i64; 3]> = (0..dims[0])
        .flat_map(|i| {
            (0..dims[1]).flat_map(move |j| (0..dims[2]).map(move |k| [i as i64, j as i64, k as i64]))
        })
        .collect();
    let sign = |c: [i64; 3]| {
        let ok = (0..3).all(|a| c[a] >= 0 && (c[a] as usize) < dims[a]);
        ok.then(|| values[at(c[0] as usize, c[1] as usize, c[2] as usize)] < 0.0)
    };
    let tris = emit_quads(&sign, &keys, &cells);

    let stats = MeshStats {
        blocks_total: 1,
        blocks_kept: 1,
        samples: values.len() + gradient_calls,
        dense_samples: g.dense_corner_count(),
        cells_with_surface: cells.len(),
        gradient_samples: gradient_calls,
    };
    (assemble(tape, o, positions, normals, tris), stats)
}

/// O que um bloco produziu.
struct BlockResult {
    corners: Vec<([i64; 3], f64)>,
    /// Chave da célula, posição do vértice e normal.
    cells: Vec<([i64; 3], V3, V3)>,
    samples: usize,
    gradient_calls: usize,
    kept: bool,
}

/// Malhador rápido: banda estreita, `rayon` e dual contouring com QEF.
pub fn mesh(tape: &Tape, o: &MeshOptions) -> (Mesh, MeshStats) {
    let bounds = o.bounds.unwrap_or_else(|| tape.bounds());
    let Some(g) = Grid::of(bounds, o.res) else {
        return (Mesh::empty(), MeshStats::default());
    };
    let b = o.block.clamp(2, 64);
    let blocks: [usize; 3] = std::array::from_fn(|a| g.n[a].div_ceil(b));
    let total = blocks[0] * blocks[1] * blocks[2];

    // Raio da bola que contém o bloco, com meia célula de folga para o caso de
    // o campo tocar a superfície exatamente num canto.
    let block_radius = (V3::splat(b as f64 * g.res).length() * 0.5) + g.res * 0.5;

    let results: Vec<BlockResult> = (0..total)
        .into_par_iter()
        .map(|flat| {
            let bz = flat % blocks[2];
            let by = (flat / blocks[2]) % blocks[1];
            let bx = flat / (blocks[2] * blocks[1]);
            let lo = [bx * b, by * b, bz * b];
            let hi: [usize; 3] = std::array::from_fn(|a| (lo[a] + b).min(g.n[a]));

            let center = g.corner_pos([lo[0] as i64, lo[1] as i64, lo[2] as i64])
                + V3::splat(b as f64 * g.res * 0.5);
            let mut samples = 1usize;
            if tape.eval(center).abs() > block_radius {
                return BlockResult {
                    corners: Vec::new(),
                    cells: Vec::new(),
                    samples,
                    gradient_calls: 0,
                    kept: false,
                };
            }

            // Cantos do bloco, inclusive os da face final: cantos de borda são
            // calculados por mais de um bloco, e essa redundância é o preço de
            // cada bloco ser independente para o `rayon`.
            let dims: [usize; 3] = std::array::from_fn(|a| hi[a] - lo[a] + 1);
            let mut pts = Vec::with_capacity(dims[0] * dims[1] * dims[2]);
            for i in 0..dims[0] {
                for j in 0..dims[1] {
                    for k in 0..dims[2] {
                        pts.push(g.corner_pos([
                            (lo[0] + i) as i64,
                            (lo[1] + j) as i64,
                            (lo[2] + k) as i64,
                        ]));
                    }
                }
            }
            let (mut scratch, mut vals) = (Vec::new(), Vec::new());
            tape.eval_into(&pts, &mut scratch, &mut vals);
            samples += vals.len();
            let at = |i: usize, j: usize, k: usize| (i * dims[1] + j) * dims[2] + k;

            let mut corners = Vec::with_capacity(vals.len());
            for i in 0..dims[0] {
                for j in 0..dims[1] {
                    for k in 0..dims[2] {
                        corners.push((
                            [(lo[0] + i) as i64, (lo[1] + j) as i64, (lo[2] + k) as i64],
                            vals[at(i, j, k)],
                        ));
                    }
                }
            }

            let mut cells = Vec::new();
            let mut gradient_calls = 0usize;
            for i in 0..dims[0] - 1 {
                for j in 0..dims[1] - 1 {
                    for k in 0..dims[2] - 1 {
                        let v: [f64; 8] = std::array::from_fn(|c| {
                            let d = corner_offset(c);
                            vals[at(i + d[0] as usize, j + d[1] as usize, k + d[2] as usize)]
                        });
                        let key = [(lo[0] + i) as i64, (lo[1] + j) as i64, (lo[2] + k) as i64];
                        let cell_min = g.corner_pos(key);
                        if let Some(cell) =
                            place_vertex(tape, &v, cell_min, g.res, o.sharp, &mut gradient_calls)
                        {
                            cells.push((key, cell.position, cell.normal));
                        }
                    }
                }
            }
            BlockResult {
                corners,
                cells,
                samples,
                gradient_calls,
                kept: true,
            }
        })
        .collect();

    let mut corner_values: HashMap<[i64; 3], f64> = HashMap::new();
    let mut cells: HashMap<[i64; 3], u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut stats = MeshStats {
        blocks_total: total,
        blocks_kept: 0,
        samples: 0,
        dense_samples: g.dense_corner_count(),
        cells_with_surface: 0,
        gradient_samples: 0,
    };
    // Junta as células numa lista e **ordena pela chave** antes de numerar os
    // vértices. Sem isso a saída depende da decomposição em blocos e da ordem em
    // que o `rayon` devolve: a geometria seria a mesma, o arquivo não. Ordenado,
    // a malha é função apenas do campo e da resolução — o que torna o endereço
    // de conteúdo estável e o cache do grafo útil.
    let mut all_cells: Vec<([i64; 3], V3, V3)> = Vec::new();
    for r in &results {
        stats.samples += r.samples;
        stats.gradient_samples += r.gradient_calls;
        if r.kept {
            stats.blocks_kept += 1;
        }
        for (k, v) in &r.corners {
            corner_values.insert(*k, *v);
        }
        all_cells.extend(r.cells.iter().copied());
    }
    all_cells.sort_unstable_by_key(|(k, _, _)| *k);
    all_cells.dedup_by_key(|(k, _, _)| *k);
    for (k, p, n) in all_cells {
        cells.insert(k, positions.len() as u32);
        positions.push(p);
        normals.push(n);
    }
    stats.cells_with_surface = cells.len();

    // A ordem das arestas também precisa ser estável, pela mesma razão.
    let mut keys: Vec<[i64; 3]> = corner_values.keys().copied().collect();
    keys.sort_unstable();
    let sign = |c: [i64; 3]| corner_values.get(&c).map(|v| *v < 0.0);
    let tris = emit_quads(&sign, &keys, &cells);

    (assemble(tape, o, positions, normals, tris), stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::silhouette;
    use crate::tape::TapeBuilder;

    fn sphere_tape(r: f64) -> Tape {
        let mut b = TapeBuilder::new();
        let s = b.sphere(V3::ZERO, r);
        b.build(s)
    }

    fn body_tape() -> Tape {
        // Figura orgânica: tronco, cabeça e quatro membros fundidos.
        let mut b = TapeBuilder::new();
        let mut parts = Vec::new();
        parts.push(b.ellipsoid(V3::new(0.0, 1.05, 0.0), V3::new(0.17, 0.26, 0.12)));
        parts.push(b.sphere(V3::new(0.0, 1.46, 0.02), 0.12));
        parts.push(b.capsule(V3::new(0.0, 1.30, 0.0), V3::new(0.0, 1.40, 0.0), 0.06));
        for s in [-1.0, 1.0] {
            parts.push(b.tapered(
                V3::new(s * 0.17, 1.22, 0.0),
                V3::new(s * 0.30, 0.80, 0.02),
                0.055,
                0.04,
            ));
            parts.push(b.tapered(
                V3::new(s * 0.09, 0.82, 0.0),
                V3::new(s * 0.10, 0.08, 0.0),
                0.08,
                0.05,
            ));
        }
        let all = b.smooth_union_all(&parts, 0.04).unwrap();
        b.build(all)
    }

    fn opts(res: f64) -> MeshOptions {
        MeshOptions::default().res(res)
    }

    #[test]
    fn a_sphere_meshes_closed_and_outward() {
        let t = sphere_tape(0.5);
        for sharp in [true, false] {
            let (m, st) = mesh(&t, &opts(0.025).sharp(sharp));
            let topo = m.topology();
            assert!(topo.triangles > 0, "sharp={sharp}: malha vazia");
            assert_eq!(topo.open_edges, 0, "sharp={sharp}: {topo:?}");
            assert_eq!(topo.nonmanifold_edges, 0, "sharp={sharp}: {topo:?}");
            assert_eq!(topo.components, 1, "sharp={sharp}: {topo:?}");
            assert!(m.volume() > 0.0, "sharp={sharp}: normais para dentro");
            let want = 4.0 / 3.0 * std::f64::consts::PI * 0.125;
            let err = (m.volume() - want).abs() / want;
            assert!(err < 0.05, "sharp={sharp}: volume {} vs {want}", m.volume());
            assert!(st.blocks_kept > 0 && st.blocks_kept <= st.blocks_total);
        }
    }

    #[test]
    fn pruning_discards_most_of_the_volume() {
        // Um corpo oco de superfície fina é o caso em que a poda mais rende.
        let t = body_tape();
        let (_, st) = mesh(&t, &opts(0.012));
        assert!(
            st.pruned_fraction() > 0.5,
            "poda de apenas {:.1}% dos blocos",
            st.pruned_fraction() * 100.0
        );
        assert!(
            st.sample_ratio() > 2.0,
            "só {:.2}x menos amostras que a grade densa",
            st.sample_ratio()
        );
    }

    #[test]
    fn the_fast_mesher_agrees_with_the_reference() {
        // O teste que justifica existirem dois malhadores.
        for (name, t) in [("sphere", sphere_tape(0.5)), ("body", body_tape())] {
            let o = opts(if name == "body" { 0.02 } else { 0.03 });
            let (fast, _) = mesh(&t, &o);
            let (slow, _) = reference(&t, &o);
            let worst = silhouette::worst_iou(&fast, &slow, 192);
            assert!(
                worst > 0.98,
                "{name}: IoU {worst} entre o rápido e a referência"
            );
            let vol = (fast.volume() - slow.volume()).abs() / slow.volume().abs().max(1e-9);
            assert!(vol < 0.02, "{name}: volume difere {:.3}%", vol * 100.0);
        }
    }

    #[test]
    fn pruning_does_not_open_holes() {
        // A garantia é estrutural, mas é a que custa mais caro se estiver errada:
        // bloco pequeno força muitas fronteiras de bloco atravessando a superfície.
        let t = body_tape();
        for block in [2usize, 3, 5, 8, 16] {
            let mut o = opts(0.02);
            o.block = block;
            let (m, _) = mesh(&t, &o);
            let topo = m.topology();
            assert_eq!(topo.open_edges, 0, "block={block}: {topo:?}");
            assert_eq!(topo.nonmanifold_edges, 0, "block={block}: {topo:?}");
            assert_eq!(topo.components, 1, "block={block}: {topo:?}");
        }
    }

    #[test]
    fn block_size_does_not_change_the_shape() {
        let t = body_tape();
        let base = {
            let mut o = opts(0.02);
            o.block = 8;
            mesh(&t, &o).0
        };
        for block in [3usize, 16] {
            let mut o = opts(0.02);
            o.block = block;
            let other = mesh(&t, &o).0;
            assert_eq!(
                other.hash(),
                base.hash(),
                "block={block} mudou a malha; o tamanho de bloco é só estratégia de poda"
            );
        }
    }

    #[test]
    fn sharp_mode_keeps_an_edge_that_smooth_rounds_off() {
        // Um cubo é o caso-limite: surface nets põe o vértice na média e chanfra
        // a quina; o QEF resolve para o canto.
        let mut b = TapeBuilder::new();
        let c = b.cube(V3::ZERO, V3::splat(0.3), 0.0);
        let t = b.build(c);
        let exact = 0.6f64.powi(3);
        let (sharp, _) = mesh(&t, &opts(0.05).sharp(true));
        let (soft, _) = mesh(&t, &opts(0.05).sharp(false));
        let e_sharp = (sharp.volume() - exact).abs() / exact;
        let e_soft = (soft.volume() - exact).abs() / exact;
        assert!(
            e_sharp < e_soft,
            "QEF devia chegar mais perto do cubo: {e_sharp:.4} contra {e_soft:.4}"
        );
        assert!(e_sharp < 0.06, "erro de volume com QEF: {e_sharp:.4}");
    }

    #[test]
    fn colors_come_from_the_nearest_primitive() {
        let pele = Srgb::hex(0xE8B58A);
        let pano = Srgb::hex(0x33406B);
        let mut b = TapeBuilder::new();
        let head = b.sphere(V3::new(0.0, 0.6, 0.0), 0.2);
        b.paint(head, pele);
        let body = b.capsule(V3::new(0.0, 0.0, 0.0), V3::new(0.0, 0.35, 0.0), 0.2);
        b.paint(body, pano);
        let u = b.smooth_union(head, body, 0.05);
        let t = b.build(u);
        let (m, _) = mesh(&t, &opts(0.03));
        let colors = m.colors().unwrap();
        let n_pele = colors.iter().filter(|c| **c == pele.to_rgba8()).count();
        let n_pano = colors.iter().filter(|c| **c == pano.to_rgba8()).count();
        assert!(n_pele > 0 && n_pano > 0, "pele {n_pele}, pano {n_pano}");
        assert_eq!(n_pele + n_pano, colors.len(), "nenhum vértice ficou sem cor");
        // A cor da cabeça fica em cima, a do corpo embaixo.
        let top = (0..m.vertex_count())
            .filter(|i| m.vertex(*i).y > 0.6)
            .all(|i| colors[i] == pele.to_rgba8());
        assert!(top, "o topo devia ser todo da cor da cabeça");
    }

    #[test]
    fn cut_and_shell_change_the_shape_as_expected() {
        let mut b = TapeBuilder::new();
        let outer = b.sphere(V3::ZERO, 0.5);
        let hole = b.cube(V3::new(0.0, 0.5, 0.0), V3::splat(0.3), 0.0);
        let cut = b.cut(outer, hole);
        let t = b.build(cut);
        let (m, _) = mesh(&t, &opts(0.025));
        let full = 4.0 / 3.0 * std::f64::consts::PI * 0.125;
        assert!(m.volume() < full * 0.95, "o corte devia remover volume");
        assert!(m.volume() > 0.0);
        assert_eq!(m.topology().open_edges, 0, "corte não pode abrir a malha");

        let mut b = TapeBuilder::new();
        let s = b.sphere(V3::ZERO, 0.5);
        let sh = b.shell(s, 0.04);
        let t = b.build(sh);
        let (m, _) = mesh(&t, &opts(0.02));
        // Casca é duas superfícies: dois componentes fechados.
        let topo = m.topology();
        assert_eq!(topo.components, 2, "{topo:?}");
        assert_eq!(topo.open_edges, 0, "{topo:?}");
    }

    #[test]
    fn an_empty_or_impossible_field_gives_an_empty_mesh() {
        // Interseção de duas esferas distantes: caixa vazia, nenhuma varredura.
        let mut b = TapeBuilder::new();
        let a = b.sphere(V3::new(-5.0, 0.0, 0.0), 0.2);
        let c = b.sphere(V3::new(5.0, 0.0, 0.0), 0.2);
        let i = b.intersect(a, c);
        let t = b.build(i);
        let (m, st) = mesh(&t, &opts(0.05));
        assert!(m.is_empty(), "{} triângulos", m.triangle_count());
        assert!(st.samples < 10_000, "varreu demais: {} amostras", st.samples);

        // Resolução impossível não entra em pânico.
        let s = sphere_tape(0.5);
        assert!(mesh(&s, &opts(0.0)).0.is_empty());
        assert!(mesh(&s, &opts(-1.0)).0.is_empty());
        assert!(mesh(&s, &opts(1000.0)).0.is_empty());
    }

    #[test]
    fn resolution_refines_toward_the_true_volume() {
        let t = sphere_tape(0.5);
        let exact = 4.0 / 3.0 * std::f64::consts::PI * 0.125;
        let mut last = f64::INFINITY;
        for res in [0.06, 0.03, 0.015] {
            let (m, _) = mesh(&t, &opts(res));
            let err = (m.volume() - exact).abs() / exact;
            assert!(err < last, "res={res}: erro {err} não melhorou de {last}");
            last = err;
        }
        assert!(last < 0.01, "erro final {last}");
    }

    #[test]
    fn meshing_is_deterministic_under_parallelism() {
        // O `rayon` reordena blocos entre execuções; a saída não pode depender
        // dessa ordem.
        let t = body_tape();
        let first = mesh(&t, &opts(0.02)).0;
        for _ in 0..3 {
            assert_eq!(mesh(&t, &opts(0.02)).0.hash(), first.hash());
        }
    }
}
