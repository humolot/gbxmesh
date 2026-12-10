//! Proxies de colisão: casco convexo e caixas por parte.
//!
//! # Por que proxy e não a malha visual
//!
//! Nenhuma engine usa a malha visual para colisão de corpo em movimento: o custo
//! por contato cresce com a contagem de triângulos, e uma malha côncava exige
//! malha-malha, que é a consulta mais cara que existe. O que se usa é um proxy
//! convexo — casco ou caixa — que a engine resolve com algoritmo de convexo.
//!
//! # O que existe aqui e o que não existe
//!
//! - **Casco convexo**: exato, por inserção incremental.
//! - **Caixas por parte**: uma caixa alinhada aos eixos por parte nomeada. Para
//!   um asset com peças separadas, é um proxy barato e surpreendentemente bom.
//!
//! **Decomposição convexa aproximada não existe aqui.** É o que faria uma forma
//! côncava — um anel, uma tigela, um corredor — virar um punhado de convexos
//! justos. O algoritmo de referência é o V-HACD e implementá-lo é trabalho de
//! fase própria, não um ajuste. Enquanto isso, a saída honesta para uma forma
//! côncava é **uma caixa por parte**, e é o que o relatório recomenda quando o
//! casco tem volume muito maior que a malha.

use std::collections::HashSet;

use gbx_core::{Aabb, Srgb, V3};
use gbx_mesh::{prims, Builder, Mesh};

/// Resultado de um proxy de colisão.
#[derive(Clone, Debug, PartialEq)]
pub struct CollisionReport {
    pub kind: String,
    pub triangles: usize,
    /// Volume do proxy, em m³.
    pub volume: f64,
    /// Volume da malha original, em m³.
    pub source_volume: f64,
    /// Quanto o proxy é maior que a malha. Acima de ~1,5 a forma é côncava o
    /// bastante para o casco ser um proxy ruim.
    pub inflation: f64,
    /// Quão longe o vértice original mais exposto ficava fora do casco **antes**
    /// da margem de segurança, em metros.
    ///
    /// Não é zero e não pode ser: o casco de um subconjunto de pontos de um
    /// corpo convexo é **inscrito**, e os pontos que não entraram ficam de fora
    /// pela flecha do arco entre as faces. Numa esfera de 1 m medimos 6,7 mm.
    /// Um colisor menor que o objeto deixa coisa atravessar, então o casco é
    /// escalado para fora pelo fator que garante cobertura — veja
    /// [`CollisionReport::safety_scale`].
    /// `None` quando quem montou o relatório não mediu — o proxy pode vir já
    /// pronto de um cache, e um número fabricado é pior que nenhum.
    pub max_outside: Option<f64>,
    /// Fator pelo qual o casco foi escalado em torno do centróide para conter
    /// todos os pontos.
    ///
    /// A garantia é geométrica, não empírica: se o plano de cada face está a
    /// pelo menos `r` do centróide e nenhum ponto estava mais de `e` fora,
    /// escalar por `1 + e/r` move cada plano para fora em pelo menos `e`.
    pub safety_scale: Option<f64>,
    /// Verdadeiro quando o proxy é justo o bastante para servir.
    pub tight: bool,
}

/// Casco convexo de um conjunto de pontos.
///
/// `None` quando os pontos são menos de quatro ou coplanares: não existe sólido
/// convexo, e devolver um degenerado seria pior que admitir.
pub fn convex_hull(points: &[V3]) -> Option<Vec<[u32; 3]>> {
    let n = points.len();
    if n < 4 {
        return None;
    }
    // Tolerância relativa à extensão: absoluta reprovaria modelos pequenos e
    // aceitaria ruído em modelos grandes.
    let extent = Aabb::of(points.iter())?.extent().max(1e-9);
    let eps = extent * 1e-9;

    // Tetraedro inicial: extremo, mais distante dele, mais distante da reta,
    // mais distante do plano.
    let i0 = (0..n)
        .min_by(|a, b| points[*a].x.total_cmp(&points[*b].x))
        .unwrap();
    let i1 = (0..n)
        .max_by(|a, b| {
            (points[*a] - points[i0])
                .length_squared()
                .total_cmp(&(points[*b] - points[i0]).length_squared())
        })
        .unwrap();
    if (points[i1] - points[i0]).length() <= eps {
        return None; // todos no mesmo ponto
    }
    let dir = (points[i1] - points[i0]).normalize();
    let i2 = (0..n)
        .max_by(|a, b| {
            let d = |i: usize| {
                let v = points[i] - points[i0];
                (v - dir * v.dot(dir)).length_squared()
            };
            d(*a).total_cmp(&d(*b))
        })
        .unwrap();
    let normal = (points[i1] - points[i0])
        .cross(points[i2] - points[i0])
        .normalize_or_zero();
    if normal == V3::ZERO {
        return None; // colineares
    }
    let i3 = (0..n)
        .max_by(|a, b| {
            let d = |i: usize| (points[i] - points[i0]).dot(normal).abs();
            d(*a).total_cmp(&d(*b))
        })
        .unwrap();
    if (points[i3] - points[i0]).dot(normal).abs() <= eps {
        return None; // coplanares
    }

    // Orienta as quatro faces para fora do centróide do tetraedro.
    let seed = [i0, i1, i2, i3];
    let center = seed.iter().map(|&i| points[i]).fold(V3::ZERO, |a, b| a + b) / 4.0;
    let mut faces: Vec<[u32; 3]> = Vec::new();
    for tri in [[i0, i1, i2], [i0, i2, i3], [i0, i3, i1], [i1, i3, i2]] {
        let p = tri.map(|i| points[i]);
        let fnorm = (p[1] - p[0]).cross(p[2] - p[0]);
        let outward = if fnorm.dot(p[0] - center) > 0.0 {
            [tri[0], tri[1], tri[2]]
        } else {
            [tri[0], tri[2], tri[1]]
        };
        faces.push(outward.map(|i| i as u32));
    }

    for (pi, p) in points.iter().enumerate() {
        if seed.contains(&pi) {
            continue;
        }
        // Faces que "veem" o ponto: ele está do lado de fora do plano delas.
        let visible: Vec<usize> = faces
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let v = f.map(|i| points[i as usize]);
                let nrm = (v[1] - v[0]).cross(v[2] - v[0]);
                nrm.dot(*p - v[0]) > eps * nrm.length().max(1.0)
            })
            .map(|(i, _)| i)
            .collect();
        if visible.is_empty() {
            continue; // já está dentro
        }
        // O horizonte é formado pelas arestas das faces visíveis cuja oposta
        // **não** pertence a outra face visível.
        let mut directed: HashSet<(u32, u32)> = HashSet::new();
        for &fi in &visible {
            let f = faces[fi];
            for k in 0..3 {
                directed.insert((f[k], f[(k + 1) % 3]));
            }
        }
        let horizon: Vec<(u32, u32)> = directed
            .iter()
            .copied()
            .filter(|(a, b)| !directed.contains(&(*b, *a)))
            .collect();
        let visible_set: HashSet<usize> = visible.into_iter().collect();
        let mut kept: Vec<[u32; 3]> = faces
            .iter()
            .enumerate()
            .filter(|(i, _)| !visible_set.contains(i))
            .map(|(_, f)| *f)
            .collect();
        // Mantém a orientação da aresta do horizonte: a face nova sai para fora
        // sozinha, sem teste de centróide.
        for (a, b) in horizon {
            kept.push([a, b, pi as u32]);
        }
        faces = kept;
    }
    (faces.len() >= 4).then_some(faces)
}

/// Pontos extremos em direções espalhadas, mais os extremos dos eixos.
///
/// O casco só depende de extremos, e alimentar dezenas de milhares de pontos
/// quase coplanares é o caminho mais curto para o casco sair malformado: é o
/// problema de robustez clássico do quickhull, e foi um bug real aqui — o casco
/// de uma figura de 18 mil vértices saía com volume errado, e o seletor
/// automático de proxy escolhia uma caixa pior por causa disso.
fn direction_extremes(points: &[V3], directions: usize) -> Vec<usize> {
    let mut keep: Vec<usize> = Vec::with_capacity(directions + 6);
    let push = |i: usize, keep: &mut Vec<usize>| {
        if !keep.contains(&i) {
            keep.push(i);
        }
    };
    // Espiral de Fibonacci na esfera: direções espalhadas sem agrupamento nos
    // polos, que é o defeito de varrer latitude e longitude.
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    for k in 0..directions.max(8) {
        let y = 1.0 - 2.0 * (k as f64 + 0.5) / directions.max(8) as f64;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let a = golden * k as f64;
        let d = V3::new(a.cos() * r, y, a.sin() * r);
        if let Some(i) = (0..points.len()).max_by(|x, z| {
            points[*x].dot(d).total_cmp(&points[*z].dot(d))
        }) {
            push(i, &mut keep);
        }
    }
    keep
}

/// Casco convexo de uma malha, como malha.
///
/// Trabalha com os pontos extremos e **verifica** que o resultado cobre todos os
/// vértices originais, acrescentando os que ficaram de fora e repetindo. A
/// verificação é a garantia: um proxy de colisão menor que o objeto deixa coisa
/// atravessar, e é um defeito que só aparece no jogo.
pub fn hull_mesh(mesh: &Mesh, color: Srgb, name: &str) -> Option<(Mesh, CollisionReport)> {
    if mesh.is_empty() {
        return None;
    }
    let all: Vec<V3> = (0..mesh.vertex_count()).map(|i| mesh.vertex(i)).collect();
    let extent = Aabb::of(all.iter())?.extent().max(1e-9);
    // Um décimo de milímetro por metro de modelo. Alvo alcançável: exigir zero
    // obrigaria a tomar todos os vértices de um corpo liso, pelo argumento da
    // flecha do arco documentado em `max_outside`.
    let tol = extent * 1e-4;

    let mut chosen = direction_extremes(&all, 192);
    let mut points: Vec<V3>;
    let mut faces;
    let mut max_outside;
    let mut rounds = 0;
    loop {
        points = chosen.iter().map(|&i| all[i]).collect();
        faces = convex_hull(&points)?;
        // Quem ficou para fora do casco, e quanto.
        let mut outside: Vec<(usize, f64)> = Vec::new();
        max_outside = 0.0f64;
        for (i, p) in all.iter().enumerate() {
            let mut worst = 0.0f64;
            for f in &faces {
                let v = f.map(|k| points[k as usize]);
                let n = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
                worst = worst.max(n.dot(*p - v[0]));
            }
            max_outside = max_outside.max(worst);
            if worst > tol {
                outside.push((i, worst));
            }
        }
        rounds += 1;
        if outside.is_empty() || rounds >= 8 {
            break;
        }
        // Os piores primeiro: cada um que entra pode cobrir muitos outros.
        outside.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (i, _) in outside.into_iter().take(64) {
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
    }
    // Margem de segurança: escala em torno do centróide pelo fator que prova
    // cobertura. Centróide dos vértices do casco, que está dentro dele por
    // convexidade.
    let used: Vec<usize> = {
        let mut v: Vec<usize> = faces.iter().flatten().map(|i| *i as usize).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let centroid = used.iter().map(|&i| points[i]).fold(V3::ZERO, |a, b| a + b)
        / used.len().max(1) as f64;
    let r_min = faces
        .iter()
        .map(|f| {
            let v = f.map(|i| points[i as usize]);
            let n = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
            (v[0] - centroid).dot(n).abs()
        })
        .fold(f64::INFINITY, f64::min);
    let safety_scale = if max_outside > 0.0 && r_min.is_finite() && r_min > 1e-9 {
        1.0 + max_outside / r_min
    } else {
        1.0
    };
    let scaled: Vec<V3> = points
        .iter()
        .map(|p| centroid + (*p - centroid) * safety_scale)
        .collect();

    let mut b = Builder::new();
    for f in &faces {
        let p = f.map(|i| scaled[i as usize]);
        b.flat_tri(p[0], p[1], p[2], color);
    }
    let hull = b.build_named(name).welded(gbx_core::EPS_M);
    let source_volume = mesh.volume().abs();
    let volume = hull.volume().abs();
    let inflation = if source_volume > 0.0 {
        volume / source_volume
    } else {
        f64::INFINITY
    };
    let report = CollisionReport {
        kind: "convex_hull".to_string(),
        triangles: hull.triangle_count(),
        volume,
        source_volume,
        inflation,
        max_outside: Some(max_outside),
        safety_scale: Some(safety_scale),
        tight: inflation.is_finite() && inflation <= 1.5,
    };
    Some((hull, report))
}

/// Verdadeiro quando todos os pontos estão dentro (ou na borda) do casco.
///
/// A invariante que define casco convexo, escrita como função para o teste e
/// para quem precisar conferir uma saída.
pub fn hull_covers(points: &[V3], hull_points: &[V3], faces: &[[u32; 3]], tol: f64) -> bool {
    points.iter().all(|p| {
        faces.iter().all(|f| {
            let v = f.map(|i| hull_points[i as usize]);
            let n = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
            n.dot(*p - v[0]) <= tol
        })
    })
}

/// Uma caixa alinhada aos eixos por parte nomeada.
///
/// Proxy barato para asset de peças separadas, e a saída recomendada quando o
/// casco infla demais.
pub fn part_boxes(mesh: &Mesh, color: Srgb) -> Option<(Mesh, CollisionReport)> {
    if mesh.is_empty() {
        return None;
    }
    let mut pieces = Vec::new();
    for p in mesh.parts_or_whole() {
        let tris: Vec<usize> = (p.tris.start..p.tris.end).collect();
        if tris.is_empty() {
            continue;
        }
        let Some(b) = mesh.subset_tris(&tris).used_bounds() else {
            continue;
        };
        let s = b.size();
        if s.x <= 0.0 || s.y <= 0.0 || s.z <= 0.0 {
            continue; // parte plana: caixa de volume zero não serve de colisor
        }
        let c = b.center();
        pieces.push(
            prims::cube(s.x, s.y, s.z, color)
                .translated(c.x, c.y, c.z)
                .named(&format!("{}_box", p.name)),
        );
    }
    if pieces.is_empty() {
        return None;
    }
    // Nome da parte carrega o tipo: é assim que o manifesto e o nó do glTF
    // dizem o que o proxy é, sem o leitor adivinhar pela contagem de partes.
    let boxes = Mesh::join(pieces.iter()).named("collision_boxes");
    let source_volume = mesh.volume().abs();
    let volume = boxes.volume().abs();
    let inflation = if source_volume > 0.0 {
        volume / source_volume
    } else {
        f64::INFINITY
    };
    let report = CollisionReport {
        kind: "part_boxes".to_string(),
        triangles: boxes.triangle_count(),
        volume,
        source_volume,
        // Caixa alinhada aos eixos contém a parte por construção.
        max_outside: Some(0.0),
        safety_scale: Some(1.0),
        inflation,
        tight: inflation.is_finite() && inflation <= 2.5,
    };
    Some((boxes, report))
}

/// Qual proxy usar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collision {
    /// Casco convexo da malha inteira.
    Hull,
    /// Uma caixa por parte.
    Boxes,
    /// Casco quando ele fica justo; caixas por parte quando infla demais.
    Auto,
}

impl Collision {
    pub fn parse(s: &str) -> Option<Collision> {
        match s.to_ascii_lowercase().as_str() {
            "hull" | "casco" => Some(Collision::Hull),
            "boxes" | "box" | "caixas" => Some(Collision::Boxes),
            "auto" => Some(Collision::Auto),
            _ => None,
        }
    }
}

/// Gera o proxy pedido.
///
/// `Auto` **compara as duas opções e escolhe a de menor inflação**. A regra
/// anterior — casco se justo, caixas se não — era pior que inútil num
/// personagem: o casco de uma figura em pé infla cerca de 2,5x, reprova o teste
/// de folga, e a regra então escolhia uma caixa única que infla 6x. Escolher o
/// pior dos dois é o tipo de erro que nenhum teste de unidade pega, porque as
/// duas saídas são válidas.
pub fn collision(mesh: &Mesh, kind: Collision, color: Srgb) -> Option<(Mesh, CollisionReport)> {
    match kind {
        Collision::Hull => hull_mesh(mesh, color, "collision_hull"),
        Collision::Boxes => part_boxes(mesh, color),
        Collision::Auto => {
            let hull = hull_mesh(mesh, color, "collision_hull");
            let boxes = part_boxes(mesh, color);
            match (hull, boxes) {
                (Some(h), Some(b)) => {
                    if h.1.inflation <= b.1.inflation {
                        Some(h)
                    } else {
                        Some(b)
                    }
                }
                (some, None) | (None, some) => some,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Rng;

    fn white() -> Srgb {
        Srgb::WHITE
    }

    #[test]
    fn the_hull_of_a_cube_is_the_cube() {
        let m = prims::cube(1.0, 2.0, 3.0, white());
        let (hull, r) = hull_mesh(&m, white(), "c").unwrap();
        assert_eq!(r.kind, "convex_hull");
        assert_eq!(hull.topology().open_edges, 0, "{:?}", hull.topology());
        assert_eq!(hull.topology().nonmanifold_edges, 0);
        assert!((r.volume - 6.0).abs() < 1e-6, "volume {}", r.volume);
        assert!((r.inflation - 1.0).abs() < 1e-6, "inflação {}", r.inflation);
        assert!(r.tight);
        // Um cubo precisa de 12 triângulos; mais que isso é face coplanar
        // dividida, que não é erro mas é desperdício.
        assert!(hull.triangle_count() >= 12 && hull.triangle_count() <= 24, "{}", hull.triangle_count());
    }

    #[test]
    fn the_hull_contains_every_input_point() {
        // A propriedade que define casco convexo: nenhum ponto fica de fora.
        let mut rng = Rng::stream(3, "hull");
        let points: Vec<V3> = (0..400)
            .map(|_| V3::new(rng.gauss(), rng.gauss() * 0.4, rng.gauss() * 2.0))
            .collect();
        let faces = convex_hull(&points).expect("nuvem genérica tem casco");
        for p in &points {
            for f in &faces {
                let v = f.map(|i| points[i as usize]);
                let n = (v[1] - v[0]).cross(v[2] - v[0]);
                let d = n.normalize_or_zero().dot(*p - v[0]);
                assert!(d < 1e-6, "ponto {p:?} fora da face por {d}");
            }
        }
    }

    #[test]
    fn a_dense_mesh_still_gets_a_hull_that_covers_it() {
        // Regressão: com dezenas de milhares de pontos quase coplanares o casco
        // saía malformado e com volume errado, e o seletor automático escolhia
        // a caixa por causa disso. A verificação de cobertura é a garantia.
        let m = prims::sphere(0.5, 128, 64, white());
        assert!(m.vertex_count() > 8_000, "{}", m.vertex_count());
        let (hull, r) = hull_mesh(&m, white(), "c").unwrap();
        assert!(r.inflation < 1.1, "casco de esfera densa inflou {}", r.inflation);
        assert!(r.tight, "{r:?}");
        // E cobre de fato todos os vértices da malha.
        let all: Vec<V3> = (0..m.vertex_count()).map(|i| m.vertex(i)).collect();
        let hp: Vec<V3> = (0..hull.vertex_count()).map(|i| hull.vertex(i)).collect();
        let faces: Vec<[u32; 3]> = (0..hull.triangle_count())
            .map(|t| hull.tri_indices(t))
            .collect();
        // Depois da margem de segurança, o casco contém TODOS os vértices da
        // malha. A garantia é geométrica, e este teste é o que a verifica.
        assert!(r.safety_scale.unwrap() >= 1.0, "{r:?}");
        assert!(
            hull_covers(&all, &hp, &faces, 1e-5),
            "o casco escalado tem de cobrir a malha; folga medida antes: {} m, escala {}",
            r.max_outside.unwrap(),
            r.safety_scale.unwrap()
        );
        assert!(r.inflation > 0.99, "escalado, não pode ficar menor: {r:?}");
        assert!(r.tight, "{r:?}");
    }

    #[test]
    fn a_dense_figure_prefers_the_hull_over_one_big_box() {
        // Uma figura em pé: o casco infla ~2,5x, uma caixa única ~6x. O casco
        // tem de ganhar, e com malha densa também.
        let torso = prims::capsule(0.12, 0.5, 32, 12, white()).translated(0.0, 1.0, 0.0);
        let leg_l = prims::capsule(0.06, 0.6, 24, 8, white()).translated(0.09, 0.4, 0.0);
        let leg_r = prims::capsule(0.06, 0.6, 24, 8, white()).translated(-0.09, 0.4, 0.0);
        let figure = Mesh::join([&torso, &leg_l, &leg_r]).named("figura");
        let (_, hull) = collision(&figure, Collision::Hull, white()).unwrap();
        assert!(hull.inflation < 4.0, "casco da figura inflou {}", hull.inflation);
        let (proxy, auto) = collision(&figure, Collision::Auto, white()).unwrap();
        assert_eq!(auto.kind, "convex_hull", "{auto:?}");
        assert_eq!(proxy.parts()[0].name, "collision_hull");
    }

    #[test]
    fn the_hull_of_a_sphere_is_tight() {
        let m = prims::icosphere(0.5, 3, white());
        let (_, r) = hull_mesh(&m, white(), "c").unwrap();
        // Uma esfera é convexa: o casco é ela mesma, a menos da tesselação.
        assert!(r.inflation < 1.05, "inflação {}", r.inflation);
        assert!(r.tight);
    }

    #[test]
    fn a_concave_shape_inflates_and_is_flagged() {
        // Um toro é o caso-escola: o casco engole o buraco. Quanto mais fino o
        // anel, mais o casco infla — um toro gordo infla só ~1,9, o que ainda
        // reprova o teste de folga mas não ilustra bem.
        let gordo = prims::torus(0.6, 0.15, 48, 16, white());
        let (_, r) = hull_mesh(&gordo, white(), "c").unwrap();
        assert!(r.inflation > 1.5, "{}", r.inflation);
        assert!(!r.tight, "{r:?}");

        let fino = prims::torus(0.6, 0.08, 48, 16, white());
        let (_, r) = hull_mesh(&fino, white(), "c").unwrap();
        assert!(r.inflation > 2.0, "o casco devia inflar muito: {}", r.inflation);
        assert!(!r.tight, "e o relatório tem de dizer que não serve: {r:?}");
    }

    #[test]
    fn degenerate_inputs_have_no_hull() {
        assert!(convex_hull(&[]).is_none());
        assert!(convex_hull(&[V3::ZERO, V3::X, V3::Y]).is_none(), "três pontos");
        // Todos iguais.
        assert!(convex_hull(&[V3::ZERO; 8]).is_none());
        // Colineares.
        let line: Vec<V3> = (0..10).map(|i| V3::X * i as f64).collect();
        assert!(convex_hull(&line).is_none());
        // Coplanares: um quadrado subdividido não tem volume.
        let plane: Vec<V3> = (0..6)
            .flat_map(|i| (0..6).map(move |j| V3::new(i as f64, 0.0, j as f64)))
            .collect();
        assert!(convex_hull(&plane).is_none(), "coplanares não têm sólido");
        assert!(hull_mesh(&Mesh::empty(), white(), "c").is_none());
    }

    #[test]
    fn part_boxes_give_one_box_per_part() {
        let a = prims::sphere(0.3, 16, 8, white()).named("a");
        let b = prims::sphere(0.3, 16, 8, white())
            .translated(2.0, 0.0, 0.0)
            .named("b");
        let m = Mesh::join([&a, &b]);
        let (boxes, r) = part_boxes(&m, white()).unwrap();
        assert_eq!(r.kind, "part_boxes");
        assert_eq!(boxes.triangle_count(), 24, "duas caixas de 12");
        assert_eq!(
            boxes.parts()[0].name, "collision_boxes",
            "o nome da parte diz o tipo do proxy"
        );
        // Caixa em volta de esfera infla por fator ~1,9 (6/π).
        assert!(r.inflation > 1.5 && r.inflation < 2.2, "{}", r.inflation);
        assert_eq!(boxes.topology().components, 2);
    }

    #[test]
    fn a_flat_part_gets_no_box() {
        // Caixa de volume zero não serve de colisor.
        let flat = prims::plane(1.0, 1.0, white()).named("chao");
        assert!(part_boxes(&flat, white()).is_none());
        assert!(part_boxes(&Mesh::empty(), white()).is_none());
    }

    #[test]
    fn auto_picks_whichever_inflates_less() {
        let convex = prims::icosphere(0.5, 3, white()).named("bola");
        let (_, r) = collision(&convex, Collision::Auto, white()).unwrap();
        assert_eq!(r.kind, "convex_hull", "forma convexa: casco é exato");

        // Duas bolas afastadas: um casco único engole o vão, duas caixas não.
        let a = prims::icosphere(0.3, 2, white()).named("a");
        let b = prims::icosphere(0.3, 2, white())
            .translated(3.0, 0.0, 0.0)
            .named("b");
        let spread = Mesh::join([&a, &b]);
        let (_, auto) = collision(&spread, Collision::Auto, white()).unwrap();
        let (_, hull) = collision(&spread, Collision::Hull, white()).unwrap();
        let (_, boxes) = collision(&spread, Collision::Boxes, white()).unwrap();
        assert_eq!(auto.kind, "part_boxes", "vão grande: caixas por parte");
        assert!(boxes.inflation < hull.inflation, "{boxes:?} contra {hull:?}");
        // E a escolha é sempre a de menor inflação, não uma regra de limiar.
        assert!(auto.inflation <= hull.inflation.min(boxes.inflation) + 1e-9);
    }

    #[test]
    fn auto_does_not_pick_the_worse_option_for_a_figure() {
        // Regressão: uma figura em pé tem casco inflando ~2,5x, que reprova o
        // teste de folga; a regra antiga caía então numa caixa única de ~6x.
        let torso = prims::capsule(0.12, 0.5, 24, 8, white()).translated(0.0, 1.0, 0.0);
        let leg_l = prims::capsule(0.06, 0.6, 16, 6, white()).translated(0.09, 0.4, 0.0);
        let leg_r = prims::capsule(0.06, 0.6, 16, 6, white()).translated(-0.09, 0.4, 0.0);
        let figure = Mesh::join([&torso, &leg_l, &leg_r]).named("figura");
        let (_, auto) = collision(&figure, Collision::Auto, white()).unwrap();
        let (_, hull) = collision(&figure, Collision::Hull, white()).unwrap();
        let (_, boxes) = collision(&figure, Collision::Boxes, white()).unwrap();
        assert!(
            auto.inflation <= hull.inflation.min(boxes.inflation) + 1e-9,
            "auto {auto:?} é pior que casco {hull:?} ou caixas {boxes:?}"
        );
    }

    #[test]
    fn kinds_parse_and_round_trip() {
        assert_eq!(Collision::parse("hull"), Some(Collision::Hull));
        assert_eq!(Collision::parse("CAIXAS"), Some(Collision::Boxes));
        assert_eq!(Collision::parse("auto"), Some(Collision::Auto));
        assert_eq!(Collision::parse("vhacd"), None);
    }

    #[test]
    fn the_part_name_announces_the_proxy_kind() {
        let m = prims::icosphere(0.5, 2, white()).named("qualquer");
        let (hull, _) = collision(&m, Collision::Hull, white()).unwrap();
        assert_eq!(hull.parts()[0].name, "collision_hull");
        let (boxes, _) = collision(&m, Collision::Boxes, white()).unwrap();
        assert_eq!(boxes.parts()[0].name, "collision_boxes");
    }
}
