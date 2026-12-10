//! Modelos embutidos: a semente da suíte própria de regressão.
//!
//! Enquanto a linguagem `.gbx` não existe (fase 1), estes modelos são escritos
//! em Rust contra a mesma API pública que a linguagem vai expor. Servem a três
//! coisas: provar que a API monta um asset de verdade, dar número de orçamento
//! para comparar entre fases, e cobrir uma família de forma cada.

use gbx_core::{noise::Fbm, Axis, Rng, Srgb, V2, V3};
use gbx_mesh::{prims, Mesh};

/// Nome e descrição de cada modelo.
pub const CATALOG: &[(&str, &str)] = &[
    ("cube", "um cubo de 1 m: o menor caso possível"),
    ("robot", "prop mecânico: partes nomeadas, slots de material, pivôs"),
    ("mascote", "criatura: cápsulas e esferas, barriga pintada, simetria por espelho"),
    ("torre", "arquitetura: repetição vertical com estreitamento e telhado"),
    ("terreno", "terreno semeado: grade deslocada por fBm, cor por altura"),
];

/// Constrói um modelo pelo nome.
pub fn build(name: &str) -> Option<Mesh> {
    Some(match name {
        "cube" => cube(),
        "robot" => robot(),
        "mascote" => mascote(),
        "torre" => torre(),
        "terreno" => terreno(),
        _ => return None,
    })
}

fn cube() -> Mesh {
    prims::cube(1.0, 1.0, 1.0, Srgb::hex(0x9AA0A6))
        .named("cube")
        .on_ground()
}

/// Braço mecânico: três elos, cada um com nome, material e pivô próprios.
fn robot() -> Mesh {
    let metal = Srgb::hex(0x8A8F98);
    let dark = Srgb::hex(0x3B3F45);
    let accent = Srgb::hex(0xE8A33D);

    let base = prims::cylinder(0.22, 0.10, 32, dark)
        .on_ground()
        .named("base")
        .with_material("metal_escuro");

    let ombro = prims::sphere(0.09, 24, 12, accent)
        .translated(0.0, 0.14, 0.0)
        .named("ombro")
        .with_material("destaque");

    let elo1 = prims::capsule(0.055, 0.34, 24, 6, metal)
        .translated(0.0, 0.14 + 0.225, 0.0)
        .named("elo_1")
        .with_material("metal");

    let cotovelo = prims::sphere(0.07, 24, 12, accent)
        .translated(0.0, 0.14 + 0.45, 0.0)
        .named("cotovelo")
        .with_material("destaque");

    let elo2 = prims::capsule(0.045, 0.28, 24, 6, metal)
        .translated(0.0, 0.14 + 0.45 + 0.19, 0.0)
        .named("elo_2")
        .with_material("metal");

    // Garra: dois dedos, um modelado e o outro espelhado.
    let dedo = prims::cube(0.03, 0.12, 0.05, dark)
        .translated(0.05, 0.14 + 0.45 + 0.40, 0.0)
        .rotated_about(Axis::Z, -12.0, V3::new(0.0, 0.14 + 0.45 + 0.34, 0.0))
        .named("dedo_L")
        .with_material("metal_escuro");
    let dedo_r = dedo.clone().mirrored(Axis::X).named("dedo_R");

    let mut m = Mesh::join([&base, &ombro, &elo1, &cotovelo, &elo2, &dedo, &dedo_r]);
    // Pivôs para articulação rígida: cada elo gira no centro da junta anterior.
    m = with_pivots(
        m,
        &[
            ("ombro", V3::new(0.0, 0.14, 0.0), None),
            ("elo_1", V3::new(0.0, 0.14, 0.0), Some("base")),
            ("cotovelo", V3::new(0.0, 0.59, 0.0), Some("elo_1")),
            ("elo_2", V3::new(0.0, 0.59, 0.0), Some("elo_1")),
            ("dedo_L", V3::new(0.0, 0.93, 0.0), Some("elo_2")),
            ("dedo_R", V3::new(0.0, 0.93, 0.0), Some("elo_2")),
        ],
    );
    m
}

/// Define pivô e pai de partes nomeadas.
fn with_pivots(m: Mesh, spec: &[(&str, V3, Option<&str>)]) -> Mesh {
    let mut parts = m.parts_or_whole();
    for p in parts.iter_mut() {
        if let Some((_, pivot, parent)) = spec.iter().find(|(n, _, _)| *n == p.name) {
            p.pivot = Some(*pivot);
            p.parent = parent.map(|s| s.to_string());
        }
    }
    Mesh::new(
        m.positions().to_vec(),
        m.indices().to_vec(),
        m.normals().map(|v| v.to_vec()),
        m.uvs().map(|v| v.to_vec()),
        m.colors().map(|v| v.to_vec()),
        parts,
    )
}

/// Mascote: volume por cápsula e esfera, barriga **pintada** e não modelada.
///
/// A barriga clara entra por `painted_where` de propósito. Uma esfera clara
/// atravessando o corpo daria borda serrilhada e assimétrica — é cor, não volume.
fn mascote() -> Mesh {
    let pelo = Srgb::hex(0x7D5A3C);
    let barriga = Srgb::hex(0xF4EDC4);
    let escuro = Srgb::hex(0x2E2419);
    let nariz = Srgb::hex(0xD98B7A);

    let tronco = prims::capsule(0.16, 0.14, 32, 10, pelo)
        .scaled(1.0, 1.0, 0.85)
        .translated(0.0, 0.30, 0.0)
        // Mancha clara: elipsoide em espaço de teste, não em geometria.
        .painted_where(
            |p| {
                let d = V3::new(p.x / 0.125, (p.y - 0.30) / 0.145, (p.z - 0.05) / 0.15);
                p.z > 0.01 && d.length_squared() < 1.0
            },
            barriga,
        )
        .named("tronco");

    let cabeca = prims::sphere(0.135, 32, 18, pelo)
        .scaled(1.0, 0.95, 0.95)
        .translated(0.0, 0.58, 0.01)
        .named("cabeca");

    let focinho = prims::sphere(0.055, 20, 12, barriga)
        .scaled(1.0, 0.8, 1.1)
        .translated(0.0, 0.545, 0.12)
        .named("focinho");

    let narizinho = prims::sphere(0.018, 14, 8, nariz)
        .translated(0.0, 0.558, 0.168)
        .named("nariz");

    let orelha = prims::sphere(0.052, 18, 10, pelo)
        .scaled(1.0, 1.0, 0.45)
        .translated(0.085, 0.675, -0.01)
        .named("orelha_L");
    let orelha_r = orelha.clone().mirrored(Axis::X).named("orelha_R");

    let olho = prims::sphere(0.019, 14, 10, escuro)
        .translated(0.048, 0.60, 0.112)
        .named("olho_L");
    let olho_r = olho.clone().mirrored(Axis::X).named("olho_R");

    let braco = prims::capsule(0.035, 0.07, 18, 6, pelo)
        .rotated(Axis::Z, -18.0)
        .translated(0.155, 0.32, 0.0)
        .named("braco_L");
    let braco_r = braco.clone().mirrored(Axis::X).named("braco_R");

    let perna = prims::capsule(0.042, 0.05, 18, 6, pelo)
        .translated(0.072, 0.105, 0.005)
        .named("perna_L");
    let perna_r = perna.clone().mirrored(Axis::X).named("perna_R");

    let cauda = prims::capsule(0.028, 0.04, 14, 6, pelo)
        .rotated(Axis::X, 35.0)
        .translated(0.0, 0.26, -0.155)
        .named("cauda");

    Mesh::join([
        &tronco, &cabeca, &focinho, &narizinho, &orelha, &orelha_r, &olho, &olho_r, &braco,
        &braco_r, &perna, &perna_r, &cauda,
    ])
    .standing()
}

/// Torre de cinco andares com estreitamento, varanda e telhado cônico.
fn torre() -> Mesh {
    let pedra = Srgb::hex(0x7E7568);
    let pedra_escura = Srgb::hex(0x5C564D);
    let telha = Srgb::hex(0x7A3B32);
    let madeira = Srgb::hex(0x4A3528);

    let andares = 5;
    let mut pecas = Vec::new();
    let mut r = Rng::stream(1, "torre");
    let mut y = 0.0;
    for i in 0..andares {
        let t = i as f64 / (andares - 1) as f64;
        let raio = 1.5 - 0.45 * t;
        let alt = 1.1 + r.range(-0.06, 0.06);
        // Alterna a cor por andar: volumes vizinhos têm de se separar por cor.
        let cor = if i % 2 == 0 { pedra } else { pedra_escura };
        pecas.push(
            prims::frustum(raio, raio - 0.09, alt, 24, cor)
                .translated(0.0, y + alt * 0.5, 0.0)
                .named(&format!("andar_{}", i + 1))
                .with_material("pedra"),
        );
        // Friso de madeira entre andares.
        pecas.push(
            prims::torus(raio - 0.02, 0.055, 24, 8, madeira)
                .translated(0.0, y + alt, 0.0)
                .named(&format!("friso_{}", i + 1))
                .with_material("madeira"),
        );
        y += alt;
    }
    let topo_r = 1.5 - 0.45 - 0.09;
    pecas.push(
        prims::cone(topo_r + 0.35, 1.3, 24, telha)
            .translated(0.0, y + 0.65, 0.0)
            .named("telhado")
            .with_material("telha"),
    );
    Mesh::join(pecas.iter()).on_ground()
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

    // Pedras espalhadas, cada uma com fluxo nomeado próprio.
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
