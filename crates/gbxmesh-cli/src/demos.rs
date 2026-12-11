//! Modelos embutidos: o que a linguagem `.gbx` ainda não expressa.
//!
//! `cube`, `robot`, `mascote` e `torre` migraram para `models/*.gbx` na fase 1.
//! O que sobra aqui é o terreno, que precisa de ruído por vértice e de laço — e
//! portanto de `.gbxs`, na fase seguinte. Deixar este modelo em Rust é a medida
//! honesta do que falta à linguagem, e não um atalho escondido.

use gbx_core::{noise::Fbm, Axis, Rng, Srgb, V2};
use gbx_mesh::{prims, Mesh};

/// Nome e descrição de cada modelo embutido.
pub const CATALOG: &[(&str, &str)] = &[(
    "terreno",
    "a seeded terrain: a grid displaced by fBm, coloured by height and slope",
)];

/// Constrói um modelo embutido pelo nome.
pub fn build(name: &str) -> Option<Mesh> {
    Some(match name {
        "terreno" => terreno(),
        _ => return None,
    })
}

/// Terreno semeado: grade deslocada por fBm, cor por altura, praia e água.
fn terreno() -> Mesh {
    let seed: i64 = 7;
    let f = Fbm::default().octaves(5).frequency(0.045);
    let ridge = Fbm::default().octaves(4).frequency(0.02);

    let areia = Srgb::hex(0xD9C48F);
    let grama = Srgb::hex(0x5E8C45);
    let grama_seca = Srgb::hex(0x8A9B4E);
    let rocha = Srgb::hex(0x6E6A63);
    let neve = Srgb::hex(0xE8EAEC);
    let agua = Srgb::hex(0x2F6E8F);

    let size = 60.0;
    let cells = 96;
    let base = prims::grid(size, size, cells, cells, grama);

    // Altura por posição: cúpula da ilha vezes ruído, mais cristas.
    let height = |x: f64, z: f64| {
        let d = (x * x + z * z).sqrt() / (size * 0.5);
        let dome = (1.0 - d * d).max(0.0);
        let n = f.at2(x, z, seed);
        let cr = ridge.ridged2(x, z, seed + 31);
        (dome * (1.6 + 5.4 * n) + dome * dome * 3.2 * cr) - 0.7
    };

    let mut pos = base.positions().to_vec();
    let mut col = base.colors().unwrap().to_vec();
    for i in 0..pos.len() {
        let (x, z) = (pos[i][0] as f64, pos[i][2] as f64);
        let h = height(x, z);
        pos[i][1] = h as f32;
        // Cor por altura e por inclinação aproximada.
        let slope = ((height(x + 0.6, z) - h).abs() + (height(x, z + 0.6) - h).abs()) / 1.2;
        let c = if h < 0.25 {
            areia
        } else if slope > 0.75 {
            rocha
        } else if h > 3.6 {
            neve.mix(rocha, ((4.4 - h) / 0.8).clamp(0.0, 1.0))
        } else if h > 2.0 {
            grama_seca.mix(rocha, ((h - 2.0) / 1.6).clamp(0.0, 1.0))
        } else {
            grama.mix(grama_seca, (h / 2.0).clamp(0.0, 1.0))
        };
        col[i] = c.to_rgba8();
    }
    let ilha = Mesh::new(
        pos,
        base.indices().to_vec(),
        None,
        base.uvs().map(|v| v.to_vec()),
        Some(col),
        vec![],
    )
    // Normais pela geometria deslocada; o limite de quina mantém o penhasco vivo.
    .with_smooth_normals(55.0)
    .named("ilha");

    let mar = prims::plane(size * 1.3, size * 1.3, agua)
        .translated(0.0, 0.12, 0.0)
        .named("agua")
        .with_material("agua");

    // Pedras espalhadas, cada uma com fluxo nomeado próprio: inserir uma pedra
    // nova no meio da lista não desloca as outras.
    let mut pedras = Vec::new();
    let mut place = Rng::stream(seed as u64, "pedras");
    for i in 0..18 {
        let mut r = Rng::stream(seed as u64, &format!("pedra_{i}"));
        let a = place.range(0.0, std::f64::consts::TAU);
        let d = place.range(4.0, size * 0.40);
        let (x, z) = (a.cos() * d, a.sin() * d);
        let h = height(x, z);
        if h < 0.35 {
            continue;
        }
        let s = r.range(0.35, 1.1);
        pedras.push(
            prims::icosphere(s * 0.5, 1, rocha.mix(grama, r.range(0.0, 0.25)))
                .scaled(1.0, r.range(0.5, 0.9), r.range(0.8, 1.2))
                .rotated(Axis::Y, r.range(0.0, 360.0))
                .translated(x, h + s * 0.14, z)
                .named(&format!("pedra_{i}")),
        );
    }
    let mut all = vec![ilha, mar];
    all.extend(pedras);
    Mesh::join(all.iter())
}

/// Perfil de exemplo para `lathe`: um vaso. Usado pelo comando `prim`.
pub fn vase_profile() -> Vec<V2> {
    (0..24)
        .map(|i| {
            let t = i as f64 / 23.0;
            let r = 0.10 + 0.16 * (t * std::f64::consts::PI).sin() - 0.05 * t;
            V2::new(r.max(0.02), t * 0.55)
        })
        .collect()
}
