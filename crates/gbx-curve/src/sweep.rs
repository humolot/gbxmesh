//! Varredura: um perfil 2D levado ao longo de uma curva.

use gbx_core::{Hasher, Srgb, V2, V3};
use gbx_mesh::{Builder, Mesh};
use serde_json::{json, Value};
use std::f64::consts::TAU;

use crate::curve::{catmull_rom, resample};

/// O perfil que vai ser varrido, no plano XY.
#[derive(Clone, Debug, PartialEq)]
pub enum Profile {
    Circle { radius: f64, sides: usize },
    /// Polígono regular. Quatro lados é um trilho, três é um galho de desenho.
    Polygon { radius: f64, sides: usize },
    /// Estrela: raio externo e interno alternados.
    Star { outer: f64, inner: f64, points: usize },
    /// Fita plana: largura e espessura.
    Ribbon { width: f64, thickness: f64 },
    /// Pontos escritos à mão, em sentido anti-horário.
    Custom(Vec<V2>),
}

impl Profile {
    /// Os pontos do perfil, fechados (o último liga no primeiro).
    pub fn points(&self) -> Vec<V2> {
        match self {
            Profile::Circle { radius, sides } => {
                let n = (*sides).clamp(3, 256);
                (0..n)
                    .map(|i| {
                        let a = i as f64 / n as f64 * TAU;
                        V2::new(a.cos() * radius, a.sin() * radius)
                    })
                    .collect()
            }
            Profile::Polygon { radius, sides } => {
                let n = (*sides).clamp(3, 64);
                (0..n)
                    .map(|i| {
                        // Meia volta de deslocamento: um quadrado nasce com os
                        // lados paralelos aos eixos, não com as quinas.
                        let a = (i as f64 + 0.5) / n as f64 * TAU;
                        V2::new(a.cos() * radius, a.sin() * radius)
                    })
                    .collect()
            }
            Profile::Star {
                outer,
                inner,
                points,
            } => {
                let n = (*points).clamp(3, 64);
                (0..n * 2)
                    .map(|i| {
                        let a = i as f64 / (n * 2) as f64 * TAU;
                        let r = if i % 2 == 0 { *outer } else { *inner };
                        V2::new(a.cos() * r, a.sin() * r)
                    })
                    .collect()
            }
            Profile::Ribbon { width, thickness } => {
                let (w, t) = (width * 0.5, thickness * 0.5);
                vec![
                    V2::new(w, t),
                    V2::new(-w, t),
                    V2::new(-w, -t),
                    V2::new(w, -t),
                ]
            }
            Profile::Custom(p) => p.clone(),
        }
    }

    pub fn hash_into(&self, h: &mut Hasher) {
        match self {
            Profile::Circle { radius, sides } => {
                h.str("circle").f64(*radius).usize(*sides);
            }
            Profile::Polygon { radius, sides } => {
                h.str("polygon").f64(*radius).usize(*sides);
            }
            Profile::Star {
                outer,
                inner,
                points,
            } => {
                h.str("star").f64(*outer).f64(*inner).usize(*points);
            }
            Profile::Ribbon { width, thickness } => {
                h.str("ribbon").f64(*width).f64(*thickness);
            }
            Profile::Custom(p) => {
                h.str("custom").usize(p.len());
                for v in p {
                    h.f64(v.x).f64(v.y);
                }
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Profile::Circle { radius, sides } => json!({"circle": radius, "sides": sides}),
            Profile::Polygon { radius, sides } => json!({"polygon": radius, "sides": sides}),
            Profile::Star {
                outer,
                inner,
                points,
            } => json!({"star": [outer, inner], "points": points}),
            Profile::Ribbon { width, thickness } => json!({"ribbon": [width, thickness]}),
            Profile::Custom(p) => json!({"custom": p.len()}),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SweepOptions {
    /// Pontos novos entre cada par, por Catmull-Rom. Zero usa a polilinha.
    pub smooth: usize,
    /// Reamostra em tantos anéis, igualmente espaçados em comprimento. Zero
    /// mantém os pontos como estão.
    pub rings: usize,
    /// Escala do perfil no começo e no fim. É o que afina um galho.
    pub scale: (f64, f64),
    /// Torção total ao longo do caminho, em graus.
    pub twist: f64,
    /// Fecha as pontas.
    pub caps: bool,
    pub closed: bool,
}

impl Default for SweepOptions {
    fn default() -> SweepOptions {
        SweepOptions {
            smooth: 6,
            rings: 0,
            scale: (1.0, 1.0),
            twist: 0.0,
            caps: true,
            closed: false,
        }
    }
}

impl SweepOptions {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.usize(self.smooth)
            .usize(self.rings)
            .f64(self.scale.0)
            .f64(self.scale.1)
            .f64(self.twist)
            .usize(self.caps as usize)
            .usize(self.closed as usize);
    }
}

/// Quadros de transporte paralelo ao longo do caminho.
///
/// Devolve, por ponto, a tangente e dois eixos perpendiculares a ela. O
/// segundo eixo é carregado do ponto anterior, projetado no plano novo — é
/// isso que impede a fita de dar meia-volta num ponto de inflexão, que é o que
/// o quadro de Frenet faz.
fn frames(path: &[V3], closed: bool) -> Vec<(V3, V3, V3)> {
    let n = path.len();
    let tangente = |i: usize| -> V3 {
        let a = if i == 0 {
            if closed {
                path[n - 1]
            } else {
                path[0]
            }
        } else {
            path[i - 1]
        };
        let b = if i + 1 >= n {
            if closed {
                path[0]
            } else {
                path[n - 1]
            }
        } else {
            path[i + 1]
        };
        (b - a).normalize_or_zero()
    };
    let t0 = tangente(0);
    let semente = if t0.x.abs() < 0.9 { V3::X } else { V3::Y };
    let mut u = (semente - t0 * semente.dot(t0)).normalize_or_zero();
    if u == V3::ZERO {
        u = V3::Y;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = tangente(i);
        if i > 0 {
            let proj = u - t * u.dot(t);
            if proj.length_squared() > 1e-18 {
                u = proj.normalize();
            }
        }
        let v = t.cross(u).normalize_or_zero();
        out.push((t, u, v));
    }
    out
}

/// Leva o perfil ao longo do caminho.
pub fn sweep(path: &[V3], profile: &Profile, o: &SweepOptions, color: Srgb) -> Mesh {
    if path.len() < 2 {
        return Mesh::empty();
    }
    let perfil = profile.points();
    if perfil.len() < 3 {
        return Mesh::empty();
    }
    let mut pontos = if o.smooth > 0 {
        catmull_rom(path, o.smooth, o.closed)
    } else {
        path.to_vec()
    };
    if o.rings >= 2 && !o.closed {
        pontos = resample(&pontos, o.rings);
    }
    // Pontos repetidos dão tangente nula e um anel degenerado; tirar aqui é
    // mais barato que tratar o caso em toda conta adiante.
    pontos.dedup_by(|a, b| (*a - *b).length() < 1e-9);
    if pontos.len() < 2 {
        return Mesh::empty();
    }

    let quadros = frames(&pontos, o.closed);
    let n = pontos.len();
    let m = perfil.len();
    let mut b = Builder::new();
    let mut aneis: Vec<Vec<u32>> = Vec::with_capacity(n);
    for (i, p) in pontos.iter().enumerate() {
        let f = if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.0
        };
        let escala = o.scale.0 + (o.scale.1 - o.scale.0) * f;
        let giro = (o.twist * f).to_radians();
        let (sg, cg) = giro.sin_cos();
        let (_, u, v) = quadros[i];
        let mut linha = Vec::with_capacity(m);
        for q in &perfil {
            let (x, y) = (q.x * cg - q.y * sg, q.x * sg + q.y * cg);
            let desloc = u * (x * escala) + v * (y * escala);
            let normal = desloc.normalize_or_zero();
            linha.push(b.vertex(
                *p + desloc,
                if normal == V3::ZERO { V3::Y } else { normal },
                V2::new(0.0, f),
                color,
            ));
        }
        aneis.push(linha);
    }

    let ultimo = if o.closed { n } else { n - 1 };
    for i in 0..ultimo {
        let a = &aneis[i];
        let c = &aneis[(i + 1) % n];
        for k in 0..m {
            let k2 = (k + 1) % m;
            // Enrolamento para FORA. A normal de cada vértice já aponta para
            // fora, então um enrolamento invertido aqui passa despercebido no
            // render e some no motor de jogo, que descarta a face pelo
            // enrolamento. É o mesmo defeito que a saia do terreno teve.
            b.triangle(a[k], a[k2], c[k]);
            b.triangle(a[k2], c[k2], c[k]);
        }
    }

    if o.caps && !o.closed {
        for (anel, fim) in [(&aneis[0], false), (&aneis[n - 1], true)] {
            let centro = pontos[if fim { n - 1 } else { 0 }];
            let t = quadros[if fim { n - 1 } else { 0 }].0;
            let normal = if fim { t } else { -t };
            let c = b.vertex(centro, normal, V2::ZERO, color);
            // Tampa com o leque pelo CENTRO, não triangulando o polígono: um
            // perfil côncavo, como estrela, não aceita leque pelo primeiro
            // vértice, e o centro de um perfil fechado está sempre dentro.
            for k in 0..m {
                let k2 = (k + 1) % m;
                if fim {
                    b.triangle(anel[k], anel[k2], c);
                } else {
                    b.triangle(anel[k2], anel[k], c);
                }
            }
        }
    }
    b.build()
}

/// Interpola entre dois perfis ao longo do caminho.
///
/// É a varredura com o perfil mudando de forma, não só de tamanho: cano que
/// vira quadrado, chifre que começa redondo e acaba em lâmina. Os dois perfis
/// precisam do mesmo número de pontos — casar perfis de contagens diferentes é
/// um problema de correspondência, e resolvê-lo mal dá torção aleatória.
pub fn loft(path: &[V3], a: &Profile, z: &Profile, o: &SweepOptions, color: Srgb) -> Mesh {
    let (pa, pz) = (a.points(), z.points());
    if pa.len() != pz.len() || pa.len() < 3 {
        return Mesh::empty();
    }
    let mut pontos = if o.smooth > 0 {
        catmull_rom(path, o.smooth, o.closed)
    } else {
        path.to_vec()
    };
    if o.rings >= 2 && !o.closed {
        pontos = resample(&pontos, o.rings);
    }
    pontos.dedup_by(|x, y| (*x - *y).length() < 1e-9);
    if pontos.len() < 2 {
        return Mesh::empty();
    }
    let quadros = frames(&pontos, o.closed);
    let n = pontos.len();
    let m = pa.len();
    let mut b = Builder::new();
    let mut aneis: Vec<Vec<u32>> = Vec::with_capacity(n);
    for (i, p) in pontos.iter().enumerate() {
        let f = if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.0
        };
        let escala = o.scale.0 + (o.scale.1 - o.scale.0) * f;
        let giro = (o.twist * f).to_radians();
        let (sg, cg) = giro.sin_cos();
        let (_, u, v) = quadros[i];
        let mut linha = Vec::with_capacity(m);
        for k in 0..m {
            let q = pa[k] + (pz[k] - pa[k]) * f;
            let (x, y) = (q.x * cg - q.y * sg, q.x * sg + q.y * cg);
            let desloc = u * (x * escala) + v * (y * escala);
            let normal = desloc.normalize_or_zero();
            linha.push(b.vertex(
                *p + desloc,
                if normal == V3::ZERO { V3::Y } else { normal },
                V2::new(k as f64 / m as f64, f),
                color,
            ));
        }
        aneis.push(linha);
    }
    for i in 0..n - 1 {
        for k in 0..m {
            let k2 = (k + 1) % m;
            b.triangle(aneis[i][k], aneis[i][k2], aneis[i + 1][k]);
            b.triangle(aneis[i][k2], aneis[i + 1][k2], aneis[i + 1][k]);
        }
    }
    if o.caps {
        for (anel, fim) in [(&aneis[0], false), (&aneis[n - 1], true)] {
            let idx = if fim { n - 1 } else { 0 };
            let t = quadros[idx].0;
            let c = b.vertex(pontos[idx], if fim { t } else { -t }, V2::ZERO, color);
            for k in 0..m {
                let k2 = (k + 1) % m;
                if fim {
                    b.triangle(anel[k], anel[k2], c);
                } else {
                    b.triangle(anel[k2], anel[k], c);
                }
            }
        }
    }
    b.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reta(n: usize) -> Vec<V3> {
        (0..n).map(|i| V3::new(0.0, i as f64 * 0.5, 0.0)).collect()
    }

    /// Sólido fechado: varredura com tampa não pode ter aresta aberta, senão
    /// o colisor e a exportação herdam o buraco.
    #[test]
    fn a_capped_sweep_is_a_closed_solid() {
        for perfil in [
            Profile::Circle {
                radius: 0.2,
                sides: 12,
            },
            Profile::Polygon {
                radius: 0.2,
                sides: 4,
            },
            Profile::Star {
                outer: 0.25,
                inner: 0.1,
                points: 5,
            },
            Profile::Ribbon {
                width: 0.4,
                thickness: 0.05,
            },
        ] {
            let m = sweep(&reta(4), &perfil, &SweepOptions::default(), Srgb::WHITE);
            let t = m.topology();
            assert_eq!(t.open_edges, 0, "{perfil:?} deixou aresta aberta: {t:?}");
            assert_eq!(t.nonmanifold_edges, 0, "{perfil:?}: {t:?}");
            assert_eq!(t.flipped_edges, 0, "{perfil:?}: {t:?}");
        }
    }

    /// Transporte paralelo contra Frenet: numa curva em S a fita não pode dar
    /// meia-volta. Mede-se pelo ângulo entre anéis vizinhos — com Frenet ele
    /// salta 180 graus no ponto de inflexão.
    #[test]
    fn the_frame_does_not_flip_at_an_inflection() {
        // S no plano XY: sobe curvando para a direita, depois para a esquerda.
        let caminho: Vec<V3> = (0..40)
            .map(|i| {
                let t = i as f64 / 39.0 * 2.0 - 1.0;
                V3::new(t, t * t * t, 0.0)
            })
            .collect();
        let q = frames(&caminho, false);
        for par in q.windows(2) {
            let giro = par[0].1.dot(par[1].1).clamp(-1.0, 1.0).acos().to_degrees();
            assert!(giro < 25.0, "o quadro girou {giro:.1} graus de um passo para outro");
        }
    }

    /// `scale` afina: é o que faz um galho virar ponta.
    #[test]
    fn the_scale_ramp_tapers_the_sweep() {
        let o = SweepOptions {
            scale: (1.0, 0.1),
            smooth: 0,
            caps: false,
            ..Default::default()
        };
        let m = sweep(
            &reta(5),
            &Profile::Circle {
                radius: 0.3,
                sides: 10,
            },
            &o,
            Srgb::WHITE,
        );
        // Raio no primeiro e no último anel.
        let raio_em = |y: f64| -> f64 {
            (0..m.vertex_count())
                .filter(|i| (m.vertex(*i).y - y).abs() < 1e-6)
                .map(|i| {
                    let p = m.vertex(i);
                    (p.x * p.x + p.z * p.z).sqrt()
                })
                .fold(0.0f64, f64::max)
        };
        let base = raio_em(0.0);
        let topo = raio_em(2.0);
        assert!((base - 0.3).abs() < 1e-6, "base {base}");
        assert!((topo - 0.03).abs() < 1e-6, "topo {topo}");
    }

    /// Torção gira o perfil ao longo do caminho. Num perfil redondo não se vê;
    /// num quadrado, sim.
    #[test]
    fn twist_turns_the_profile_along_the_path() {
        let o = SweepOptions {
            twist: 90.0,
            smooth: 0,
            caps: false,
            ..Default::default()
        };
        let m = sweep(
            &reta(3),
            &Profile::Polygon {
                radius: 0.3,
                sides: 4,
            },
            &o,
            Srgb::WHITE,
        );
        let angulo = |y: f64| -> f64 {
            let p = (0..m.vertex_count())
                .filter(|i| (m.vertex(*i).y - y).abs() < 1e-6)
                .map(|i| m.vertex(i))
                .max_by(|a, b| a.x.total_cmp(&b.x))
                .unwrap();
            p.z.atan2(p.x).to_degrees()
        };
        let giro = (angulo(1.0) - angulo(0.0)).abs();
        assert!((giro - 90.0).abs() < 1.0, "torceu {giro:.1} graus, não 90");
    }

    /// Loft muda a FORMA, não só o tamanho: redondo vira quadrado.
    #[test]
    fn a_loft_changes_the_shape_along_the_way() {
        // Círculo para ESTRELA, não para polígono regular: os vértices de um
        // polígono regular estão todos no mesmo raio, igual aos do círculo, e
        // o loft entre os dois é só uma torção. O teste passava verde medindo
        // uma mudança que não existia.
        let a = Profile::Circle {
            radius: 0.3,
            sides: 16,
        };
        let z = Profile::Star {
            outer: 0.3,
            inner: 0.12,
            points: 8,
        };
        let m = loft(
            &reta(4),
            &a,
            &z,
            &SweepOptions {
                smooth: 0,
                ..Default::default()
            },
            Srgb::WHITE,
        );
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "{t:?}");
        // No começo os raios são iguais (círculo); no fim variam (polígono).
        // Sem o vértice central das tampas, que tem raio zero e estragaria a
        // medida de dispersão.
        let raios = |y: f64| -> Vec<f64> {
            (0..m.vertex_count())
                .filter(|i| (m.vertex(*i).y - y).abs() < 1e-6)
                .map(|i| {
                    let p = m.vertex(i);
                    (p.x * p.x + p.z * p.z).sqrt()
                })
                .filter(|r| *r > 1e-9)
                .collect()
        };
        let espalha = |v: Vec<f64>| -> f64 {
            let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = v.iter().cloned().fold(0.0f64, f64::max);
            hi - lo
        };
        assert!(espalha(raios(0.0)) < 1e-6, "o começo não era redondo");
        assert!(espalha(raios(1.5)) > 0.005, "o fim não virou polígono");
    }

    /// Perfis de contagens diferentes não casam, e inventar a
    /// correspondência daria torção aleatória. Melhor devolver vazio.
    #[test]
    fn a_loft_between_mismatched_profiles_is_refused() {
        let m = loft(
            &reta(3),
            &Profile::Circle {
                radius: 0.2,
                sides: 8,
            },
            &Profile::Circle {
                radius: 0.2,
                sides: 12,
            },
            &SweepOptions::default(),
            Srgb::WHITE,
        );
        assert!(m.is_empty());
    }
}
