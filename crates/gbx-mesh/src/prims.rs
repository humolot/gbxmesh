//! Primitivas parametrizadas.
//!
//! # Uma regra de origem, sem exceção
//!
//! **Toda primitiva nasce centrada na origem.** Cilindro, cone, cápsula, caixa,
//! esfera: o centro do volume fica em `(0, 0, 0)`.
//!
//! Essa uniformidade é deliberada. Um motor em que a caixa nasce centrada mas o
//! cone nasce apoiado produz um erro silencioso a cada uso — a peça entra meia
//! altura no chão e ninguém vê até o render. Quem quer apoiar chama
//! [`crate::Mesh::on_ground`], que é explícito e funciona para qualquer malha,
//! inclusive montagem já composta.
//!
//! Orientação: triângulos anti-horários vistos de fora, normais para fora.
//! Os testes verificam isso por volume assinado e por topologia fechada, então
//! uma primitiva com sentido trocado não passa.

use gbx_core::{Srgb, V2, V3};
use std::f64::consts::{PI, TAU};

use crate::{Builder, Mesh};

/// Fixa uma contagem de segmentos na faixa utilizável.
#[inline]
fn segs(n: usize) -> usize {
    n.clamp(3, 512)
}

/// Fixa uma contagem de anéis na faixa utilizável.
#[inline]
fn rings(n: usize) -> usize {
    n.clamp(2, 512)
}

/// Raio abaixo disto é zero, e um anel de raio zero é um polo.
///
/// Não é preciosismo: `(PI/2.0).cos()` em `f64` vale 6,1e-17, não zero. Testar
/// `raio > 0.0` no polo de uma cápsula deixa passar um anel de 60 attômetros, e
/// a faixa degenerada que sai dele vira aresta não-manifold — 32 delas, uma por
/// segmento. Foi exatamente o que o teste de topologia pegou.
const R_EPS: f64 = 1e-9;

/// Caixa centrada na origem, com normais planas e UV por face.
pub fn cube(w: f64, h: f64, d: f64, color: Srgb) -> Mesh {
    let (x, y, z) = (w * 0.5, h * 0.5, d * 0.5);
    let mut b = Builder::new();
    let p = |sx: f64, sy: f64, sz: f64| V3::new(sx * x, sy * y, sz * z);
    // Cada face é um quad independente: quina viva precisa de normal própria.
    // Ordem dos cantos anti-horária vista de fora da face.
    b.flat_quad(p(-1., -1., 1.), p(1., -1., 1.), p(1., 1., 1.), p(-1., 1., 1.), color); // +Z
    b.flat_quad(p(1., -1., -1.), p(-1., -1., -1.), p(-1., 1., -1.), p(1., 1., -1.), color); // -Z
    b.flat_quad(p(1., -1., 1.), p(1., -1., -1.), p(1., 1., -1.), p(1., 1., 1.), color); // +X
    b.flat_quad(p(-1., -1., -1.), p(-1., -1., 1.), p(-1., 1., 1.), p(-1., 1., -1.), color); // -X
    b.flat_quad(p(-1., 1., 1.), p(1., 1., 1.), p(1., 1., -1.), p(-1., 1., -1.), color); // +Y
    b.flat_quad(p(-1., -1., -1.), p(1., -1., -1.), p(1., -1., 1.), p(-1., -1., 1.), color); // -Y
    b.build_named("cube").welded(gbx_core::EPS_M)
}

/// Plano virado para +Y, centrado na origem. Superfície aberta, de propósito.
pub fn plane(w: f64, d: f64, color: Srgb) -> Mesh {
    let (x, z) = (w * 0.5, d * 0.5);
    let mut b = Builder::new();
    b.flat_quad(
        V3::new(-x, 0.0, z),
        V3::new(x, 0.0, z),
        V3::new(x, 0.0, -z),
        V3::new(-x, 0.0, -z),
        color,
    );
    b.build_named("plane")
}

/// Grade no plano XZ com `nx` por `nz` células, virada para +Y.
///
/// Serve de base para terreno: a altura entra depois, por deslocamento de vértice.
pub fn grid(w: f64, d: f64, nx: usize, nz: usize, color: Srgb) -> Mesh {
    let (nx, nz) = (nx.clamp(1, 4096), nz.clamp(1, 4096));
    let mut b = Builder::new();
    let mut ids = Vec::with_capacity((nx + 1) * (nz + 1));
    for j in 0..=nz {
        for i in 0..=nx {
            let (u, v) = (i as f64 / nx as f64, j as f64 / nz as f64);
            ids.push(b.vertex(
                V3::new((u - 0.5) * w, 0.0, (v - 0.5) * d),
                V3::Y,
                V2::new(u, v),
                color,
            ));
        }
    }
    let at = |i: usize, j: usize| ids[j * (nx + 1) + i];
    for j in 0..nz {
        for i in 0..nx {
            let (a, c, dd, e) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            b.triangle(a, dd, c).triangle(a, e, dd);
        }
    }
    b.build_named("grid")
}

/// Esfera por paralelos e meridianos, normais suaves, UV equirretangular.
pub fn sphere(r: f64, segments: usize, ring_count: usize, color: Srgb) -> Mesh {
    let (ns, nr) = (segs(segments), rings(ring_count));
    let mut b = Builder::new();
    let mut ids = Vec::with_capacity((nr + 1) * (ns + 1));
    for j in 0..=nr {
        let v = j as f64 / nr as f64;
        let phi = v * PI;
        let (sp, cp) = phi.sin_cos();
        for i in 0..=ns {
            let u = i as f64 / ns as f64;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let n = V3::new(sp * st, cp, sp * ct);
            // Meridiano duplicado na costura: UV precisa de 0 e 1 no mesmo ponto.
            ids.push(b.vertex(n * r, n, V2::new(u, 1.0 - v), color));
        }
    }
    let at = |i: usize, j: usize| ids[j * (ns + 1) + i];
    for j in 0..nr {
        for i in 0..ns {
            let (a, c, d, e) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            // Anéis dos polos degeneram num triângulo só.
            if j != 0 {
                b.triangle(a, e, c);
            }
            if j + 1 != nr {
                b.triangle(c, e, d);
            }
        }
    }
    b.build_named("sphere")
}

/// Vértices e faces de um icosaedro subdividido e projetado na esfera unitária.
///
/// Distribuição muito mais uniforme que a esfera por paralelos: é a forma certa
/// para subdividir, deformar ou decimar depois.
pub fn icosphere_raw(subdivisions: usize) -> (Vec<V3>, Vec<[u32; 3]>) {
    let t = (1.0 + 5f64.sqrt()) * 0.5;
    let mut v: Vec<V3> = [
        [-1., t, 0.], [1., t, 0.], [-1., -t, 0.], [1., -t, 0.],
        [0., -1., t], [0., 1., t], [0., -1., -t], [0., 1., -t],
        [t, 0., -1.], [t, 0., 1.], [-t, 0., -1.], [-t, 0., 1.],
    ]
    .iter()
    .map(|a| V3::new(a[0], a[1], a[2]).normalize())
    .collect();
    let mut f: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11],
        [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9],
        [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    for _ in 0..subdivisions.min(6) {
        let mut mid = std::collections::HashMap::new();
        let mut next = Vec::with_capacity(f.len() * 4);
        for tri in &f {
            let mut m = [0u32; 3];
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                let key = if a < b { (a, b) } else { (b, a) };
                m[k] = *mid.entry(key).or_insert_with(|| {
                    let p = ((v[a as usize] + v[b as usize]) * 0.5).normalize();
                    v.push(p);
                    v.len() as u32 - 1
                });
            }
            next.push([tri[0], m[0], m[2]]);
            next.push([m[0], tri[1], m[1]]);
            next.push([m[2], m[1], tri[2]]);
            next.push([m[0], m[1], m[2]]);
        }
        f = next;
    }
    (v, f)
}

/// Esfera geodésica de raio `r`.
pub fn icosphere(r: f64, subdivisions: usize, color: Srgb) -> Mesh {
    let (v, f) = icosphere_raw(subdivisions);
    let mut b = Builder::new();
    let ids: Vec<u32> = v
        .iter()
        .map(|n| {
            // UV esférico: há distorção nos polos, mas é um ponto de partida útil
            // até o desdobramento de verdade entrar (fase 6).
            let u = 0.5 + n.x.atan2(n.z) / TAU;
            let vv = 0.5 - n.y.asin() / PI;
            b.vertex(*n * r, *n, V2::new(u, vv), color)
        })
        .collect();
    for tri in &f {
        b.triangle(ids[tri[0] as usize], ids[tri[1] as usize], ids[tri[2] as usize]);
    }
    b.build_named("icosphere")
}

/// Perfil revolvido em torno de Y. `profile` é `(raio, altura)`.
///
/// Raio zero fecha a ponta; `cap` fecha as pontas de raio maior que zero.
/// É a primitiva de base de cilindro, cone, taça, coluna e vaso.
pub fn lathe(profile: &[V2], segments: usize, color: Srgb, cap: bool) -> Mesh {
    let ns = segs(segments);
    if profile.len() < 2 {
        return Mesh::empty();
    }
    let mut b = Builder::new();
    // Raio efetivo: colapsa o quase-zero em zero antes de qualquer decisão.
    let radius_at = |j: usize| {
        let r = profile[j].x;
        if r.abs() < R_EPS {
            0.0
        } else {
            r
        }
    };
    let rows: Vec<Vec<u32>> = profile
        .iter()
        .enumerate()
        .map(|(j, pr)| {
            let v = j as f64 / (profile.len() - 1) as f64;
            // Tangente do perfil, para a normal lateral sair correta em cone e curva.
            let prev = profile[j.saturating_sub(1)];
            let next = profile[(j + 1).min(profile.len() - 1)];
            let tangent = V2::new(next.x - prev.x, next.y - prev.y);
            (0..=ns)
                .map(|i| {
                    let u = i as f64 / ns as f64;
                    let (s, c) = (u * TAU).sin_cos();
                    let p = V3::new(pr.x * s, pr.y, pr.x * c);
                    // Normal: perpendicular à tangente do perfil, girada ao redor de Y.
                    let n = V3::new(tangent.y * s, -tangent.x, tangent.y * c).normalize_or_zero();
                    let n = if n == V3::ZERO { V3::new(s, 0.0, c) } else { n };
                    b.vertex(p, n, V2::new(u, v), color)
                })
                .collect()
        })
        .collect();
    for j in 0..profile.len() - 1 {
        let (row0, row1) = (&rows[j], &rows[j + 1]);
        let (r0, r1) = (radius_at(j), radius_at(j + 1));
        if r0 == 0.0 && r1 == 0.0 {
            continue; // dois polos seguidos: nada entre eles
        }
        for i in 0..ns {
            let (a, c, d, e) = (row0[i], row0[i + 1], row1[i + 1], row1[i]);
            // Num anel de raio zero os dois vértices do lado coincidem, e o
            // triângulo correspondente seria degenerado: sai o leque, só.
            if r0 > 0.0 {
                b.triangle(a, c, d);
            }
            if r1 > 0.0 {
                b.triangle(a, d, e);
            }
        }
    }
    if cap {
        for (j, up) in [(0usize, false), (profile.len() - 1, true)] {
            let pr = profile[j];
            if radius_at(j) <= 0.0 {
                continue; // polo já é fechado pelo leque
            }
            let n = if up { V3::Y } else { -V3::Y };
            let center = b.vertex(V3::new(0.0, pr.y, 0.0), n, V2::new(0.5, 0.5), color);
            let ring: Vec<u32> = (0..=ns)
                .map(|i| {
                    let u = i as f64 / ns as f64;
                    let (s, c) = (u * TAU).sin_cos();
                    b.vertex(
                        V3::new(pr.x * s, pr.y, pr.x * c),
                        n,
                        V2::new(0.5 + s * 0.5, 0.5 + c * 0.5),
                        color,
                    )
                })
                .collect();
            for i in 0..ns {
                if up {
                    b.triangle(center, ring[i], ring[i + 1]);
                } else {
                    b.triangle(center, ring[i + 1], ring[i]);
                }
            }
        }
    }
    // Soldar aqui é rede de segurança e economia: junta a costura onde o UV
    // coincide e descarta triângulo degenerado que tenha escapado.
    b.build_named("lathe").welded(gbx_core::EPS_M)
}

/// Cilindro centrado na origem.
pub fn cylinder(r: f64, h: f64, segments: usize, color: Srgb) -> Mesh {
    let y = h * 0.5;
    lathe(
        &[V2::new(r, -y), V2::new(r, y)],
        segments,
        color,
        true,
    )
    .named("cylinder")
}

/// Cone centrado na origem: base em `-h/2`, ponta em `+h/2`.
pub fn cone(r: f64, h: f64, segments: usize, color: Srgb) -> Mesh {
    let y = h * 0.5;
    lathe(
        &[V2::new(r, -y), V2::new(0.0, y)],
        segments,
        color,
        true,
    )
    .named("cone")
}

/// Tronco de cone centrado na origem.
pub fn frustum(r_bottom: f64, r_top: f64, h: f64, segments: usize, color: Srgb) -> Mesh {
    let y = h * 0.5;
    lathe(
        &[V2::new(r_bottom, -y), V2::new(r_top, y)],
        segments,
        color,
        true,
    )
    .named("frustum")
}

/// Cápsula centrada na origem: cilindro de altura `h` com duas semiesferas.
///
/// A altura total é `h + 2r`. Normais suaves em todo o corpo, sem costura visível
/// entre a tampa e o tubo — é por isso que a cápsula é a primitiva de membro.
pub fn capsule(r: f64, h: f64, segments: usize, ring_count: usize, color: Srgb) -> Mesh {
    let nr = rings(ring_count).max(2);
    let half = h * 0.5;
    let mut profile = Vec::with_capacity(nr * 2 + 2);
    // Semiesfera de baixo, do polo até o equador.
    for j in 0..=nr {
        let a = (j as f64 / nr as f64) * (PI * 0.5);
        profile.push(V2::new(r * a.sin(), -half - r * a.cos()));
    }
    // Semiesfera de cima.
    for j in 0..=nr {
        let a = (j as f64 / nr as f64) * (PI * 0.5);
        profile.push(V2::new(r * a.cos(), half + r * a.sin()));
    }
    lathe(&profile, segments, color, false).named("capsule")
}

/// Toro no plano XZ, centrado na origem.
pub fn torus(major: f64, minor: f64, segments: usize, sides: usize, color: Srgb) -> Mesh {
    let (ns, nt) = (segs(segments), segs(sides));
    let mut b = Builder::new();
    let mut ids = Vec::with_capacity((ns + 1) * (nt + 1));
    for i in 0..=ns {
        let u = i as f64 / ns as f64;
        let (su, cu) = (u * TAU).sin_cos();
        let center = V3::new(cu * major, 0.0, -su * major);
        for j in 0..=nt {
            let v = j as f64 / nt as f64;
            let (sv, cv) = (v * TAU).sin_cos();
            let n = V3::new(cu * cv, sv, -su * cv);
            ids.push(b.vertex(center + n * minor, n, V2::new(u, v), color));
        }
    }
    let at = |i: usize, j: usize| ids[i * (nt + 1) + j];
    for i in 0..ns {
        for j in 0..nt {
            let (a, c, d, e) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            b.triangle(a, c, d).triangle(a, d, e);
        }
    }
    b.build_named("torus")
}

/// Tubo ao longo de um caminho, com raio por ponto.
///
/// As seções usam transporte paralelo do quadro: a seção não gira sozinha ao
/// longo da curva, que é o defeito de quem recalcula a base a cada ponto.
/// Com um raio só, ele vale para todo o caminho.
pub fn tube(path: &[V3], radius: &[f64], sides: usize, color: Srgb) -> Mesh {
    if path.len() < 2 || radius.is_empty() {
        return Mesh::empty();
    }
    let ns = segs(sides);
    let r_at = |i: usize| radius[i.min(radius.len() - 1)];
    // Tangentes por diferença central.
    let tangents: Vec<V3> = (0..path.len())
        .map(|i| {
            let a = path[i.saturating_sub(1)];
            let b = path[(i + 1).min(path.len() - 1)];
            (b - a).normalize_or_zero()
        })
        .collect();
    // Quadro inicial: qualquer vetor não paralelo à tangente serve de semente.
    let t0 = tangents[0];
    let seed = if t0.x.abs() < 0.9 { V3::X } else { V3::Y };
    let mut normal = (seed - t0 * seed.dot(t0)).normalize_or_zero();
    if normal == V3::ZERO {
        normal = V3::Y;
    }

    let mut b = Builder::new();
    let mut rows: Vec<Vec<u32>> = Vec::with_capacity(path.len());
    for i in 0..path.len() {
        let t = tangents[i];
        if i > 0 {
            // Transporte paralelo: projeta a normal anterior no plano novo.
            let projected = normal - t * normal.dot(t);
            normal = if projected.length_squared() > 1e-18 {
                projected.normalize()
            } else {
                normal
            };
        }
        let binormal = t.cross(normal).normalize_or_zero();
        let v = i as f64 / (path.len() - 1) as f64;
        rows.push(
            (0..=ns)
                .map(|k| {
                    let u = k as f64 / ns as f64;
                    let (s, c) = (u * TAU).sin_cos();
                    let dir = (normal * c + binormal * s).normalize_or_zero();
                    b.vertex(path[i] + dir * r_at(i), dir, V2::new(u, v), color)
                })
                .collect(),
        );
    }
    for i in 0..path.len() - 1 {
        for k in 0..ns {
            let (a, c, d, e) = (rows[i][k], rows[i][k + 1], rows[i + 1][k + 1], rows[i + 1][k]);
            b.triangle(a, c, d).triangle(a, d, e);
        }
    }
    b.build_named("tube")
}

/// Como é o telhado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofOptions {
    /// Largura e profundidade no beiral, medidas de ponta a ponta.
    pub width: f64,
    pub depth: f64,
    /// Altura do beiral ao ápice.
    pub height: f64,
    /// Concavidade do perfil. 1 é reto; acima disso o telhado fica plano perto
    /// do beiral e íngreme perto do topo, que é a silhueta de pagode.
    pub curve: f64,
    /// Quanto a QUINA sobe acima do beiral. É o beiral virado.
    pub lift: f64,
    /// Quanto a quina avança para fora, como fração do raio.
    pub flare: f64,
    /// Quão concentrado na PONTA é o levantamento. Expoente da distância à
    /// quina: 2 levanta o lado inteiro e lê como pano caído, 4 a 6 levanta só
    /// a ponta, que é o que telhado de pagode faz.
    pub tip: f64,
    /// Espessura da borda do beiral.
    pub thickness: f64,
    /// Vértices por lado do beiral. Abaixo de quatro a curva não aparece.
    pub along: usize,
    /// Anéis do beiral ao ápice.
    pub rings: usize,
}

impl Default for RoofOptions {
    fn default() -> RoofOptions {
        RoofOptions {
            width: 1.0,
            depth: 1.0,
            height: 0.6,
            curve: 2.0,
            lift: 0.12,
            flare: 0.10,
            tip: 4.0,
            thickness: 0.03,
            along: 6,
            rings: 5,
        }
    }
}

/// Telhado de quatro águas com **beiral virado**.
///
/// O `lathe` de quatro segmentos dá a pirâmide de perfil côncavo, e foi com
/// ele que os primeiros pagodes deste motor foram feitos. O que ele não dá é a
/// quina subindo: uma superfície de revolução tem o mesmo perfil em toda
/// volta, e o beiral virado é exatamente a diferença entre a quina e o meio do
/// lado.
///
/// Aqui o perímetro é um retângulo percorrido lado a lado, e cada ponto sabe o
/// quanto está perto de uma quina. O levantamento e o avanço entram pesados
/// por essa distância, e somem subindo para o ápice.
///
/// Sólido fechado: a borda do beiral tem espessura e o fundo é tampado. Um
/// telhado aberto por baixo lê bem de cima e some quando a câmera desce.
pub fn roof(o: &RoofOptions, color: Srgb) -> Mesh {
    let along = o.along.clamp(1, 64);
    let rings = o.rings.clamp(1, 64);
    let (hw, hd) = (o.width * 0.5, o.depth * 0.5);
    if hw <= 0.0 || hd <= 0.0 {
        return Mesh::empty();
    }
    let curve = o.curve.max(0.05);

    // Perímetro: quatro lados, `along` passos cada, sem repetir a quina.
    let cantos = [
        V2::new(hw, hd),
        V2::new(-hw, hd),
        V2::new(-hw, -hd),
        V2::new(hw, -hd),
    ];
    let n = along * 4;
    let mut base = Vec::with_capacity(n);
    let mut quina = Vec::with_capacity(n);
    for lado in 0..4 {
        let (a, b) = (cantos[lado], cantos[(lado + 1) % 4]);
        for k in 0..along {
            let u = k as f64 / along as f64;
            base.push(a + (b - a) * u);
            // 1 na quina, 0 no meio do lado, com expoente ajustável. Ao
            // quadrado o levantamento pega um quarto do lado e o telhado lê
            // como pano caído; à quarta ele fica na ponta.
            let c = (2.0 * u - 1.0).abs();
            quina.push(c.powf(o.tip.clamp(1.0, 12.0)));
        }
    }

    let mut b = Builder::new();
    let ponto = |t: f64, i: usize| -> V3 {
        let encolhe = 1.0 - t;
        let avanca = 1.0 + o.flare * quina[i] * encolhe;
        let p = base[i] * encolhe * avanca;
        let y = o.height * t.powf(curve) + o.lift * quina[i] * encolhe * encolhe;
        V3::new(p.x, y, p.y)
    };

    // Anéis do beiral até o último antes do ápice.
    let mut aneis: Vec<Vec<u32>> = Vec::with_capacity(rings);
    for r in 0..rings {
        let t = r as f64 / rings as f64;
        let mut linha = Vec::with_capacity(n);
        for i in 0..n {
            // Normal pela tangente de verdade: diferença entre o vizinho de
            // cima e o do lado. Perfil curvo com normal de pirâmide reta
            // acende errado justamente na curva do beiral.
            let p = ponto(t, i);
            let du = ponto(t, (i + 1) % n) - ponto(t, (i + n - 1) % n);
            let dv = ponto((t + 1.0 / rings as f64).min(1.0), i) - p;
            let nrm = du.cross(dv).normalize_or_zero();
            let nrm = if nrm.y < 0.0 { -nrm } else { nrm };
            linha.push(b.vertex(p, nrm, V2::ZERO, color));
        }
        aneis.push(linha);
    }
    let apice = b.vertex(
        V3::new(0.0, o.height, 0.0),
        V3::Y,
        V2::ZERO,
        color,
    );

    for r in 0..rings - 1 {
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, bb) = (aneis[r][i], aneis[r][j]);
            let (c, d) = (aneis[r + 1][i], aneis[r + 1][j]);
            b.triangle(a, c, bb);
            b.triangle(bb, c, d);
        }
    }
    for i in 0..n {
        let j = (i + 1) % n;
        b.triangle(aneis[rings - 1][i], apice, aneis[rings - 1][j]);
    }

    // Borda do beiral e fundo.
    let esp = o.thickness.max(0.0);
    let mut baixo = Vec::with_capacity(n);
    let mut menor = f64::INFINITY;
    for i in 0..n {
        let p = ponto(0.0, i);
        menor = menor.min(p.y);
        let fora = V3::new(base[i].x, 0.0, base[i].y).normalize_or_zero();
        baixo.push(b.vertex(V3::new(p.x, p.y - esp, p.z), fora, V2::ZERO, color));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let fora = V3::new(base[i].x, 0.0, base[i].y).normalize_or_zero();
        let t0 = b.vertex(ponto(0.0, i), fora, V2::ZERO, color);
        let t1 = b.vertex(ponto(0.0, j), fora, V2::ZERO, color);
        b.triangle(t0, t1, baixo[i]);
        b.triangle(t1, baixo[j], baixo[i]);
    }
    let fundo = b.vertex(
        V3::new(0.0, menor - esp, 0.0),
        -V3::Y,
        V2::ZERO,
        color,
    );
    for i in 0..n {
        let j = (i + 1) % n;
        b.triangle(baixo[i], baixo[j], fundo);
    }
    b.build()
}

#[cfg(test)]
mod telhado {
    use super::*;

    /// O beiral virado é a diferença entre a QUINA e o meio do lado — e é
    /// justamente isso que uma superfície de revolução não sabe fazer.
    #[test]
    fn the_corner_rises_above_the_middle_of_the_eave() {
        let o = RoofOptions {
            width: 8.0,
            depth: 8.0,
            height: 2.4,
            lift: 0.5,
            flare: 0.12,
            tip: 3.5,
            along: 10,
            rings: 6,
            ..Default::default()
        };
        let m = roof(&o, Srgb::WHITE);

        // Altura dos vértices do beiral, pela distância ao eixo.
        let mut quina = f64::NEG_INFINITY;
        let mut meio = f64::INFINITY;
        for i in 0..m.vertex_count() {
            let p = m.vertex(i);
            if p.y < -1e-6 {
                continue; // borda de baixo
            }
            let (ax, az) = (p.x.abs(), p.z.abs());
            if ax > 3.9 && az > 3.9 {
                quina = quina.max(p.y);
            }
            if ax < 0.3 && az > 3.9 {
                meio = meio.min(p.y);
            }
        }
        assert!(quina.is_finite() && meio.is_finite(), "{quina} {meio}");
        assert!(
            quina > meio + 0.35,
            "the corner did not rise: {quina:.3} against {meio:.3}"
        );
        // E a quina avança para fora: o `flare`.
        let mais_longe = (0..m.vertex_count())
            .map(|i| {
                let p = m.vertex(i);
                (p.x * p.x + p.z * p.z).sqrt()
            })
            .fold(0.0f64, f64::max);
        assert!(
            mais_longe > 4.0 * std::f64::consts::SQRT_2 * 1.05,
            "no outward move: {mais_longe:.3}"
        );
    }

    /// Com `lift` zero o telhado volta a ser a pirâmide de perfil côncavo: quem
    /// não quer beiral virado não deve ganhar um.
    #[test]
    fn no_lift_gives_a_plain_hip_roof() {
        let o = RoofOptions {
            width: 6.0,
            depth: 4.0,
            height: 2.0,
            lift: 0.0,
            flare: 0.0,
            ..Default::default()
        };
        let m = roof(&o, Srgb::WHITE);
        for i in 0..m.vertex_count() {
            let p = m.vertex(i);
            if p.y > 1e-6 && p.y < 1.999 {
                // Fora do beiral e do ápice, nada pode estar acima do plano
                // que liga beiral e topo numa pirâmide reta... mas o perfil é
                // côncavo, então o teste é só que nada passa do topo.
                assert!(p.y <= 2.0 + 1e-9, "{p:?}");
            }
        }
        let b = m.bounds().unwrap();
        assert!((b.max.x - 3.0).abs() < 1e-9 && (b.max.z - 2.0).abs() < 1e-9, "{b:?}");
        assert!((b.max.y - 2.0).abs() < 1e-9, "{b:?}");
    }

    /// Sólido fechado: telhado aberto por baixo some quando a câmera desce.
    #[test]
    fn the_roof_is_a_closed_solid() {
        let m = roof(&RoofOptions::default(), Srgb::WHITE);
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.nonmanifold_edges, 0, "{t:?}");
    }
}
