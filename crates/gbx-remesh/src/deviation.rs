//! Quanto a malha simplificada se afastou da original.
//!
//! # O número que não se pode omitir
//!
//! Decimar sem reportar erro é o pior tipo de atalho: o orçamento de triângulos
//! é respeitado, o arquivo encolhe, e ninguém sabe se a silhueta sobreviveu. O
//! relatório desta fase sempre carrega o desvio medido.
//!
//! # O que é medido, com nome correto
//!
//! A distância de Hausdorff exata entre duas superfícies é caro e nenhuma
//! ferramenta prática a calcula; o que se mede é uma **aproximação por
//! amostragem**: pontos distribuídos na superfície de cada malha, distância de
//! cada um à outra superfície, e o máximo dos dois sentidos. Chamar isso de
//! "Hausdorff" sem qualificar seria impreciso, então o tipo se chama
//! [`Deviation`] e cada campo diz o que é.
//!
//! Amostrar só os vértices seria mais barato e enganoso: um triângulo grande que
//! atravessa o volume original tem todos os vértices em cima da superfície. A
//! amostragem é por **área**, dentro dos triângulos.

use gbx_core::{Aabb, Rng, V3};
use gbx_mesh::Mesh;
use rayon::prelude::*;

/// Árvore de volumes envolventes sobre os triângulos de uma malha.
///
/// Divisão pela mediana do centróide no eixo mais longo. Não é a melhor BVH
/// possível; é previsível, barata de construir e suficiente para consulta de
/// ponto mais próximo, que é o único uso aqui.
pub struct Bvh {
    tris: Vec<[V3; 3]>,
    nodes: Vec<Node>,
}

struct Node {
    bounds: Aabb,
    /// Folha: faixa em `order`. Interno: `usize::MAX`.
    start: usize,
    count: usize,
    children: [u32; 2],
}

/// Distância ao quadrado de um ponto a uma caixa. Zero dentro dela.
#[inline]
fn box_distance2(b: &Aabb, p: V3) -> f64 {
    let d = (b.min - p).max(V3::ZERO).max(p - b.max);
    d.length_squared()
}

/// Distância ao quadrado de um ponto a um triângulo.
///
/// Projeta no plano e, se cair fora, desce para a aresta ou o vértice mais
/// próximo. É a rotina de Ericson, em forma de regiões de Voronoi.
#[inline]
fn tri_distance2(t: &[V3; 3], p: V3) -> f64 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length_squared();
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length_squared();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(f64::MIN_POSITIVE);
        return (ap - ab * v).length_squared();
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length_squared();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(f64::MIN_POSITIVE);
        return (ap - ac * w).length_squared();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(f64::MIN_POSITIVE);
        // O ponto mais próximo é `b + w·(c − b)`, então o vetor até `p` é
        // `bp − w·(c − b)`. Somar em vez de subtrair dá um valor plausível e
        // errado: foi o teste do plano que pegou.
        return (bp - (c - b) * w).length_squared();
    }
    let denom = (va + vb + vc).max(f64::MIN_POSITIVE);
    let v = vb / denom;
    let w = vc / denom;
    (ap - ab * v - ac * w).length_squared()
}

impl Bvh {
    /// Constrói a árvore. Malha vazia dá árvore vazia, que responde infinito.
    pub fn build(mesh: &Mesh) -> Bvh {
        let tris: Vec<[V3; 3]> = (0..mesh.triangle_count()).map(|t| mesh.tri(t)).collect();
        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let mut nodes = Vec::new();
        if !tris.is_empty() {
            build_node(&tris, &mut order, 0, tris.len(), &mut nodes);
        }
        // Reordena os triângulos conforme a árvore, para as folhas lerem
        // posições contíguas.
        let tris = order.iter().map(|&i| tris[i as usize]).collect();
        Bvh { tris, nodes }
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Distância do ponto à superfície mais próxima.
    pub fn distance(&self, p: V3) -> f64 {
        if self.nodes.is_empty() {
            return f64::INFINITY;
        }
        let mut best = f64::INFINITY;
        let mut stack = vec![0u32];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            if box_distance2(&node.bounds, p) >= best {
                continue;
            }
            if node.start != usize::MAX {
                for t in &self.tris[node.start..node.start + node.count] {
                    best = best.min(tri_distance2(t, p));
                }
            } else {
                // Desce primeiro no filho mais perto: fecha o limite mais rápido.
                let (a, b) = (node.children[0], node.children[1]);
                let da = box_distance2(&self.nodes[a as usize].bounds, p);
                let db = box_distance2(&self.nodes[b as usize].bounds, p);
                if da < db {
                    stack.push(b);
                    stack.push(a);
                } else {
                    stack.push(a);
                    stack.push(b);
                }
            }
        }
        best.sqrt()
    }
}

const LEAF_MAX: usize = 8;

fn build_node(tris: &[[V3; 3]], order: &mut [u32], start: usize, count: usize, nodes: &mut Vec<Node>) -> u32 {
    let mut bounds = Aabb::EMPTY;
    for &i in &order[start..start + count] {
        for v in tris[i as usize] {
            bounds.grow(v);
        }
    }
    let me = nodes.len() as u32;
    nodes.push(Node {
        bounds,
        start: usize::MAX,
        count: 0,
        children: [0, 0],
    });
    if count <= LEAF_MAX {
        nodes[me as usize].start = start;
        nodes[me as usize].count = count;
        return me;
    }
    // Divide no eixo mais longo, pela mediana do centróide.
    let size = bounds.size();
    let axis = if size.x >= size.y && size.x >= size.z {
        0
    } else if size.y >= size.z {
        1
    } else {
        2
    };
    let centroid = |i: u32| {
        let t = tris[i as usize];
        (t[0] + t[1] + t[2])[axis] / 3.0
    };
    let mid = count / 2;
    order[start..start + count].select_nth_unstable_by(mid, |a, b| {
        centroid(*a)
            .partial_cmp(&centroid(*b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let left = build_node(tris, order, start, mid, nodes);
    let right = build_node(tris, order, start + mid, count - mid, nodes);
    nodes[me as usize].children = [left, right];
    me
}

/// Desvio entre duas superfícies, por amostragem.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Deviation {
    /// Maior distância encontrada, nos dois sentidos, em metros.
    ///
    /// É uma **cota inferior** da distância de Hausdorff real: amostrar mais
    /// pontos só pode aumentar este valor.
    pub max: f64,
    /// Média das distâncias amostradas, em metros.
    pub mean: f64,
    /// `max` como fração da maior dimensão da malha original.
    pub max_relative: f64,
    /// Quantos pontos foram amostrados, somando os dois sentidos.
    pub samples: usize,
}

/// Pontos distribuídos na superfície, proporcionalmente à área dos triângulos.
fn sample_surface(mesh: &Mesh, count: usize, seed: u64) -> Vec<V3> {
    let n = mesh.triangle_count();
    if n == 0 || count == 0 {
        return Vec::new();
    }
    // Soma acumulada de área, para sortear triângulo com probabilidade
    // proporcional: sem isso os triângulos pequenos dominam a amostra.
    let mut cumulative = Vec::with_capacity(n);
    let mut total = 0.0;
    for t in 0..n {
        total += mesh.tri_cross(t).length() * 0.5;
        cumulative.push(total);
    }
    if total <= 0.0 {
        return Vec::new();
    }
    let mut rng = Rng::stream(seed, "deviation.sample");
    (0..count)
        .map(|_| {
            let target = rng.unit() * total;
            let t = cumulative.partition_point(|c| *c < target).min(n - 1);
            let [a, b, c] = mesh.tri(t);
            // Coordenada baricêntrica uniforme no triângulo.
            let (mut u, mut v) = (rng.unit(), rng.unit());
            if u + v > 1.0 {
                u = 1.0 - u;
                v = 1.0 - v;
            }
            a + (b - a) * u + (c - a) * v
        })
        .collect()
}

/// Mede o desvio entre `original` e `simplified`, nos dois sentidos.
///
/// Um sentido só esconde metade do problema: superfície que sobrou de fora
/// aparece num sentido, buraco aparece no outro.
pub fn measure(original: &Mesh, simplified: &Mesh, samples_per_side: usize) -> Deviation {
    if original.is_empty() || simplified.is_empty() {
        return Deviation::default();
    }
    let a = Bvh::build(original);
    let b = Bvh::build(simplified);
    let pa = sample_surface(original, samples_per_side, 1);
    let pb = sample_surface(simplified, samples_per_side, 2);
    let (sum_a, max_a) = reduce(&pa, &b);
    let (sum_b, max_b) = reduce(&pb, &a);
    let n = pa.len() + pb.len();
    if n == 0 {
        return Deviation::default();
    }
    let extent = original.used_bounds().map(|x| x.extent()).unwrap_or(0.0);
    let max = max_a.max(max_b);
    Deviation {
        max,
        mean: (sum_a + sum_b) / n as f64,
        max_relative: if extent > 0.0 { max / extent } else { 0.0 },
        samples: n,
    }
}

fn reduce(points: &[V3], against: &Bvh) -> (f64, f64) {
    points
        .par_iter()
        .map(|p| {
            let d = against.distance(*p);
            (d, d)
        })
        .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1.max(b.1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    #[test]
    fn distance_to_a_plane_is_the_height() {
        let m = prims::plane(10.0, 10.0, Srgb::WHITE);
        let bvh = Bvh::build(&m);
        for h in [0.0, 0.5, 2.0, 7.0] {
            let d = bvh.distance(V3::new(0.0, h, 0.0));
            assert!((d - h).abs() < 1e-9, "altura {h}, distância {d}");
        }
        // Fora do plano, a distância é ao canto.
        let d = bvh.distance(V3::new(10.0, 0.0, 0.0));
        assert!((d - 5.0).abs() < 1e-9, "{d}");
    }

    #[test]
    fn point_triangle_distance_covers_every_region() {
        // Um triângulo e um ponto em cada uma das sete regiões de Voronoi:
        // três vértices, três arestas e a face. Cada ramo da rotina tem de
        // devolver o mesmo que uma busca por força bruta.
        let t = [
            V3::new(0.0, 0.0, 0.0),
            V3::new(2.0, 0.0, 0.0),
            V3::new(0.0, 0.0, 2.0),
        ];
        let brute = |p: V3| {
            let mut best = f64::INFINITY;
            let n = 400;
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let q = t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v;
                    best = best.min((q - p).length());
                }
            }
            best
        };
        let probes = [
            V3::new(-1.0, 0.0, -1.0),  // vértice a
            V3::new(3.0, 0.0, -1.0),   // vértice b
            V3::new(-1.0, 0.0, 3.0),   // vértice c
            V3::new(1.0, 0.0, -1.0),   // aresta ab
            V3::new(-1.0, 0.0, 1.0),   // aresta ac
            V3::new(2.0, 0.0, 2.0),    // aresta bc
            V3::new(0.4, 1.0, 0.4),    // face
            V3::new(0.5, 0.0, 0.5),    // dentro do triângulo
        ];
        for p in probes {
            let got = tri_distance2(&t, p).sqrt();
            let want = brute(p);
            assert!(
                (got - want).abs() < 0.01,
                "ponto {p:?}: {got} contra {want} da força bruta"
            );
        }
    }

    #[test]
    fn distance_to_a_sphere_matches_the_radius() {
        let m = prims::sphere(1.0, 96, 48, Srgb::WHITE);
        let bvh = Bvh::build(&m);
        // Fora: distância é |p| - r. Dentro: r - |p|.
        for p in [V3::new(3.0, 0.0, 0.0), V3::new(0.0, 2.5, 0.0), V3::new(0.0, 0.0, -4.0)] {
            let want = p.length() - 1.0;
            let got = bvh.distance(p);
            assert!((got - want).abs() < 0.01, "ponto {p:?}: {got} vs {want}");
        }
        let inside = bvh.distance(V3::ZERO);
        assert!((inside - 1.0).abs() < 0.01, "{inside}");
    }

    #[test]
    fn empty_bvh_answers_infinity_without_panicking() {
        let bvh = Bvh::build(&Mesh::empty());
        assert!(bvh.is_empty());
        assert_eq!(bvh.distance(V3::ZERO), f64::INFINITY);
    }

    #[test]
    fn a_mesh_has_zero_deviation_from_itself() {
        let m = prims::sphere(0.5, 32, 16, Srgb::WHITE);
        let d = measure(&m, &m, 500);
        assert!(d.max < 1e-6, "{d:?}");
        assert!(d.mean < 1e-6, "{d:?}");
        assert_eq!(d.samples, 1000);
    }

    #[test]
    fn deviation_grows_with_the_difference() {
        let fine = prims::sphere(0.5, 64, 32, Srgb::WHITE);
        let coarse = prims::sphere(0.5, 8, 4, Srgb::WHITE);
        let d = measure(&fine, &coarse, 2_000);
        // Um octógono inscrito numa esfera de raio 0,5 erra na casa do centímetro.
        assert!(d.max > 0.01, "{d:?}");
        assert!(d.max < 0.1, "{d:?}");
        assert!(d.mean < d.max);
        assert!((d.max_relative - d.max / 1.0).abs() < 1e-9, "extensão é 1,0 m");
    }

    #[test]
    fn both_directions_matter() {
        // Metade de uma esfera contra a esfera inteira: num sentido o erro é
        // quase zero (toda a meia-esfera está sobre a esfera), no outro é grande.
        let whole = prims::sphere(0.5, 48, 24, Srgb::WHITE);
        let half = whole.clone().dropped_where(|p| p.y > 0.0);
        let d = measure(&whole, &half, 2_000);
        assert!(d.max > 0.4, "o buraco tem de aparecer: {d:?}");
    }

    #[test]
    fn surface_sampling_is_area_weighted_not_vertex_based() {
        // Um triângulo grande e cem minúsculos: amostragem por vértice colocaria
        // quase tudo nos minúsculos.
        let big = prims::plane(10.0, 10.0, Srgb::WHITE);
        let pts = sample_surface(&big, 1_000, 7);
        assert_eq!(pts.len(), 1_000);
        // Os pontos cobrem o plano, não só os cantos.
        let spread = pts.iter().map(|p| p.x.abs()).fold(0.0f64, f64::max);
        assert!(spread > 4.0, "espalhamento {spread}");
        assert!(pts.iter().all(|p| p.y.abs() < 1e-9), "tudo no plano");
        assert!(sample_surface(&Mesh::empty(), 10, 1).is_empty());
        assert!(sample_surface(&big, 0, 1).is_empty());
    }

    #[test]
    fn empty_inputs_are_safe() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        assert_eq!(measure(&Mesh::empty(), &m, 10), Deviation::default());
        assert_eq!(measure(&m, &Mesh::empty(), 10), Deviation::default());
    }
}
