//! Formas canônicas: cada uma na origem, eixo em Y, com distância **exata** ou
//! um limite inferior seguro.
//!
//! # A propriedade que tudo depende
//!
//! Toda forma aqui é **1-Lipschitz**: `|f(a) − f(b)| ≤ |a − b|`. Não é detalhe
//! matemático, é o que permite podar o espaço: se num ponto `m` o valor é
//! `|f(m)| > R`, então nenhum ponto a distância `R` de `m` pode estar na
//! superfície, e um bloco inteiro de amostras pode ser descartado sem ser
//! tocado. Uma forma que viole essa propriedade produz buraco na malha, e o
//! buraco aparece longe da causa.
//!
//! Por isso o elipsoide **não** usa a aproximação analítica conhecida (que
//! excede 1-Lipschitz em formas muito alongadas): é uma esfera unitária com
//! escala não uniforme, corrigida pelo menor fator de escala. Mesma decisão vale
//! para qualquer escala não uniforme no motor.

use gbx_core::{Aabb, V3};

/// Forma primitiva em posição canônica.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Esfera de raio `r` na origem.
    Sphere { r: f64 },
    /// Caixa de meias-dimensões `half`, com canto arredondado em `round`.
    Box { half: V3, round: f64 },
    /// Segmento de `a` a `b`, com raio variando de `ra` a `rb`.
    ///
    /// É a primitiva de membro: cápsula quando `ra == rb`, cone arredondado
    /// quando não. Guarda os pontos direto, sem transformação.
    Segment { a: V3, b: V3, ra: f64, rb: f64 },
    /// Tronco de cone ao longo de Y, base em `-h`, topo em `+h`.
    ConeY { r0: f64, r1: f64, h: f64 },
    /// Toro no plano XZ.
    Torus { major: f64, minor: f64 },
    /// Semiespaço `y ≤ 0`.
    PlaneY,
}

#[inline]
fn dot2(x: f64, y: f64) -> f64 {
    x * x + y * y
}

impl Shape {
    /// Distância assinada: negativa dentro, positiva fora.
    #[inline]
    pub fn eval(&self, p: V3) -> f64 {
        match *self {
            Shape::Sphere { r } => p.length() - r,
            Shape::Box { half, round } => {
                let q = p.abs() - half + V3::splat(round);
                q.max(V3::ZERO).length() + q.x.max(q.y.max(q.z)).min(0.0) - round
            }
            Shape::Segment { a, b, ra, rb } => segment(p, a, b, ra, rb),
            Shape::ConeY { r0, r1, h } => cone_y(p, r0, r1, h),
            Shape::Torus { major, minor } => {
                let q = ((p.x * p.x + p.z * p.z).sqrt() - major, p.y);
                dot2(q.0, q.1).sqrt() - minor
            }
            Shape::PlaneY => p.y,
        }
    }

    /// Caixa que contém a forma. Conservadora, nunca menor que a real.
    pub fn bounds(&self) -> Aabb {
        match *self {
            Shape::Sphere { r } => Aabb::new(V3::splat(-r), V3::splat(r)),
            Shape::Box { half, round } => {
                let h = half + V3::splat(round.max(0.0));
                Aabb::new(-h, h)
            }
            Shape::Segment { a, b, ra, rb } => {
                let r = ra.max(rb);
                Aabb::new(a.min(b) - V3::splat(r), a.max(b) + V3::splat(r))
            }
            Shape::ConeY { r0, r1, h } => {
                let r = r0.max(r1);
                Aabb::new(V3::new(-r, -h, -r), V3::new(r, h, r))
            }
            Shape::Torus { major, minor } => {
                let o = major + minor;
                Aabb::new(V3::new(-o, -minor, -o), V3::new(o, minor, o))
            }
            // Semiespaço é ilimitado; devolve uma caixa enorme e deixa a
            // interseção com outra forma dar o limite real.
            Shape::PlaneY => {
                let big = 1.0e6;
                Aabb::new(V3::splat(-big), V3::new(big, 0.0, big))
            }
        }
    }
}

/// Distância exata a um segmento de raio variável (cone arredondado).
///
/// Fórmula de Inigo Quilez. Cada ramo cobre uma região: tampa de `b`, tampa de
/// `a`, e o lado cônico entre elas.
fn segment(p: V3, a: V3, b: V3, ra: f64, rb: f64) -> f64 {
    let ba = b - a;
    let l2 = ba.length_squared();
    if l2 < 1e-18 {
        // Pontos coincidentes: é uma esfera, e dividir por `l2` daria NaN.
        return (p - a).length() - ra.max(rb);
    }
    let rr = ra - rb;
    let a2 = l2 - rr * rr;
    let il2 = 1.0 / l2;
    let pa = p - a;
    let y = pa.dot(ba);
    let z = y - l2;
    let x2 = (pa * l2 - ba * y).length_squared();
    let y2 = y * y * l2;
    let z2 = z * z * l2;
    let k = rr.signum() * rr * rr * x2;
    if z.signum() * a2 * z2 > k {
        return (x2 + z2).max(0.0).sqrt() * il2 - rb;
    }
    if y.signum() * a2 * y2 < k {
        return (x2 + y2).max(0.0).sqrt() * il2 - ra;
    }
    ((x2 * a2 * il2).max(0.0).sqrt() + y * rr) * il2 - ra
}

/// Distância exata a um tronco de cone ao longo de Y.
fn cone_y(p: V3, r0: f64, r1: f64, h: f64) -> f64 {
    let q = ((p.x * p.x + p.z * p.z).sqrt(), p.y);
    let k1 = (r1, h);
    let k2 = (r1 - r0, 2.0 * h);
    let ca = (
        q.0 - q.0.min(if q.1 < 0.0 { r0 } else { r1 }),
        q.1.abs() - h,
    );
    let t = (((k1.0 - q.0) * k2.0 + (k1.1 - q.1) * k2.1) / dot2(k2.0, k2.1)).clamp(0.0, 1.0);
    let cb = (q.0 - k1.0 + k2.0 * t, q.1 - k1.1 + k2.1 * t);
    let s = if cb.0 < 0.0 && ca.1 < 0.0 { -1.0 } else { 1.0 };
    s * dot2(ca.0, ca.1).min(dot2(cb.0, cb.1)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Rng;

    /// Testa numericamente que a forma é 1-Lipschitz, que é a propriedade de
    /// que toda a poda depende.
    fn assert_lipschitz(name: &str, s: Shape, extent: f64) {
        let mut r = Rng::stream(1, name);
        let mut worst = 0.0f64;
        for _ in 0..20_000 {
            let p = V3::new(
                r.range(-extent, extent),
                r.range(-extent, extent),
                r.range(-extent, extent),
            );
            let q = p + V3::new(
                r.range(-0.1, 0.1),
                r.range(-0.1, 0.1),
                r.range(-0.1, 0.1),
            );
            let d = (q - p).length();
            if d < 1e-9 {
                continue;
            }
            worst = worst.max((s.eval(q) - s.eval(p)).abs() / d);
        }
        // Folga de 1% para o ruído de ponto flutuante do quociente.
        assert!(worst <= 1.01, "{name} não é 1-Lipschitz: razão {worst}");
    }

    fn shapes() -> Vec<(&'static str, Shape, f64)> {
        vec![
            ("sphere", Shape::Sphere { r: 0.5 }, 2.0),
            (
                "box",
                Shape::Box {
                    half: V3::new(0.3, 0.5, 0.2),
                    round: 0.05,
                },
                2.0,
            ),
            (
                "box_sharp",
                Shape::Box {
                    half: V3::new(0.4, 0.4, 0.4),
                    round: 0.0,
                },
                2.0,
            ),
            (
                "capsule",
                Shape::Segment {
                    a: V3::new(0.0, -0.3, 0.0),
                    b: V3::new(0.0, 0.3, 0.0),
                    ra: 0.15,
                    rb: 0.15,
                },
                2.0,
            ),
            (
                "tapered",
                Shape::Segment {
                    a: V3::new(-0.3, 0.0, 0.0),
                    b: V3::new(0.3, 0.1, 0.0),
                    ra: 0.2,
                    rb: 0.05,
                },
                2.0,
            ),
            ("cone", Shape::ConeY { r0: 0.4, r1: 0.1, h: 0.5 }, 2.0),
            ("torus", Shape::Torus { major: 0.5, minor: 0.15 }, 2.0),
            ("plane", Shape::PlaneY, 2.0),
        ]
    }

    #[test]
    fn every_shape_is_one_lipschitz() {
        for (name, s, e) in shapes() {
            assert_lipschitz(name, s, e);
        }
    }

    #[test]
    fn signs_are_right_at_known_points() {
        let s = Shape::Sphere { r: 0.5 };
        assert!(s.eval(V3::ZERO) < 0.0);
        assert!((s.eval(V3::new(0.5, 0.0, 0.0))).abs() < 1e-12, "a borda é zero");
        assert!(s.eval(V3::new(1.0, 0.0, 0.0)) > 0.0);
        assert!((s.eval(V3::new(1.0, 0.0, 0.0)) - 0.5).abs() < 1e-12, "distância exata");

        let b = Shape::Box { half: V3::splat(0.5), round: 0.0 };
        assert!((b.eval(V3::new(1.0, 0.0, 0.0)) - 0.5).abs() < 1e-12);
        assert!(b.eval(V3::ZERO) < 0.0);

        let t = Shape::Torus { major: 0.5, minor: 0.1 };
        assert!(t.eval(V3::ZERO) > 0.0, "o centro do toro é vazio");
        assert!(t.eval(V3::new(0.5, 0.0, 0.0)) < 0.0);

        assert_eq!(Shape::PlaneY.eval(V3::new(9.0, -2.0, 3.0)), -2.0);
    }

    #[test]
    fn capsule_distance_is_exact_on_the_side() {
        let c = Shape::Segment {
            a: V3::new(0.0, -0.5, 0.0),
            b: V3::new(0.0, 0.5, 0.0),
            ra: 0.2,
            rb: 0.2,
        };
        // Ao lado do meio do segmento, a distância é raio radial menos o raio.
        assert!((c.eval(V3::new(0.7, 0.0, 0.0)) - 0.5).abs() < 1e-12);
        // Acima da tampa.
        assert!((c.eval(V3::new(0.0, 1.0, 0.0)) - 0.3).abs() < 1e-12);
        // Pontos coincidentes degeneram em esfera, sem NaN.
        let degenerate = Shape::Segment { a: V3::ZERO, b: V3::ZERO, ra: 0.3, rb: 0.3 };
        assert!((degenerate.eval(V3::new(0.5, 0.0, 0.0)) - 0.2).abs() < 1e-12);
    }

    #[test]
    fn bounds_contain_the_surface() {
        for (name, s, _) in shapes() {
            if matches!(s, Shape::PlaneY) {
                continue; // ilimitado por natureza
            }
            let b = s.bounds();
            // Amostra a caixa: todo ponto negativo tem de estar dentro dela, e a
            // borda da caixa não pode ter ponto negativo.
            let mut r = Rng::stream(7, name);
            for _ in 0..5_000 {
                let p = V3::new(
                    r.range(b.min.x - 0.5, b.max.x + 0.5),
                    r.range(b.min.y - 0.5, b.max.y + 0.5),
                    r.range(b.min.z - 0.5, b.max.z + 0.5),
                );
                if s.eval(p) < 0.0 {
                    assert!(b.contains(p), "{name}: ponto interno fora da caixa: {p:?}");
                }
            }
        }
    }

    #[test]
    fn no_nan_anywhere_in_a_wide_sweep() {
        for (name, s, _) in shapes() {
            let mut r = Rng::stream(11, name);
            for _ in 0..20_000 {
                let p = V3::new(r.range(-50.0, 50.0), r.range(-50.0, 50.0), r.range(-50.0, 50.0));
                let v = s.eval(p);
                assert!(v.is_finite(), "{name}: valor não finito em {p:?}");
            }
            // Exatamente na origem e nos eixos, onde as fórmulas dividem.
            for p in [V3::ZERO, V3::X, V3::Y, V3::Z, -V3::Y] {
                assert!(s.eval(p).is_finite(), "{name} em {p:?}");
            }
        }
    }
}
