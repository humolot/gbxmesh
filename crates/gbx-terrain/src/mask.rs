//! Máscaras 2D com borda macia.
//!
//! Não é a mesma coisa que `Region`, e a diferença é o motivo de existir: uma
//! região responde SIM ou NÃO, uma máscara responde QUANTO, de 0 a 1.
//!
//! Para terreno isso é a diferença entre um platô e um degrau. Achatar o chão
//! sob um templo com um teste binário cria uma parede vertical na borda do
//! círculo; com peso, o terreno desce até o platô ao longo de alguns metros, e
//! é isso que parece chão.
//!
//! As combinações são a lógica difusa de sempre: `and` é mínimo, `or` é
//! máximo, `not` é o complemento. Com peso 0 e 1 ela se comporta exatamente
//! como a lógica booleana, então nada de surpresa quando a borda é dura.

use gbx_core::{Hasher, V2};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Mask {
    All,
    /// Disco cheio. `soft` é a largura da borda macia, para DENTRO do raio.
    Disc { center: V2, radius: f64, soft: f64 },
    /// Anel entre dois raios.
    Ring {
        center: V2,
        inner: f64,
        outer: f64,
        soft: f64,
    },
    /// Retângulo alinhado aos eixos.
    Rect { min: V2, max: V2, soft: f64 },
    Not(Box<Mask>),
    And(Vec<Mask>),
    Or(Vec<Mask>),
}

/// Rampa suave de Hermite entre `a` e `b`.
#[inline]
fn ramp(a: f64, b: f64, x: f64) -> f64 {
    if (b - a).abs() < 1e-12 {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Mask {
    /// Peso em `[0, 1]`.
    pub fn weight(&self, p: V2) -> f64 {
        match self {
            Mask::All => 1.0,
            Mask::Disc {
                center,
                radius,
                soft,
            } => {
                let d = (p - *center).length();
                // Cheio até `radius - soft`, zero em `radius`.
                1.0 - ramp((radius - soft).max(0.0), *radius, d)
            }
            Mask::Ring {
                center,
                inner,
                outer,
                soft,
            } => {
                let d = (p - *center).length();
                let sobe = ramp(*inner, inner + soft, d);
                let desce = 1.0 - ramp((outer - soft).max(*inner), *outer, d);
                sobe.min(desce)
            }
            Mask::Rect { min, max, soft } => {
                let fx = ramp(min.x, min.x + soft, p.x).min(1.0 - ramp(max.x - soft, max.x, p.x));
                let fy = ramp(min.y, min.y + soft, p.y).min(1.0 - ramp(max.y - soft, max.y, p.y));
                fx.min(fy)
            }
            Mask::Not(m) => 1.0 - m.weight(p),
            Mask::And(parts) => parts.iter().fold(1.0f64, |a, m| a.min(m.weight(p))),
            Mask::Or(parts) => parts.iter().fold(0.0f64, |a, m| a.max(m.weight(p))),
        }
    }

    /// Centro da forma, quando ela tem um.
    ///
    /// Serve para o platô automático saber onde medir. `And` devolve o centro
    /// do primeiro lado que tiver um — é o que casa com `disc ... and not
    /// ring ...`, que é como se escreve "este morro, menos a trilha".
    pub fn center(&self) -> Option<V2> {
        match self {
            Mask::All | Mask::Not(_) => None,
            Mask::Disc { center, .. } | Mask::Ring { center, .. } => Some(*center),
            Mask::Rect { min, max, .. } => Some((*min + *max) * 0.5),
            Mask::And(parts) | Mask::Or(parts) => parts.iter().find_map(|m| m.center()),
        }
    }

    pub fn hash_into(&self, h: &mut Hasher) {
        let v2 = |h: &mut Hasher, p: &V2| {
            h.f64(p.x).f64(p.y);
        };
        match self {
            Mask::All => {
                h.str("all");
            }
            Mask::Disc {
                center,
                radius,
                soft,
            } => {
                h.str("disc");
                v2(h, center);
                h.f64(*radius).f64(*soft);
            }
            Mask::Ring {
                center,
                inner,
                outer,
                soft,
            } => {
                h.str("ring");
                v2(h, center);
                h.f64(*inner).f64(*outer).f64(*soft);
            }
            Mask::Rect { min, max, soft } => {
                h.str("rect");
                v2(h, min);
                v2(h, max);
                h.f64(*soft);
            }
            Mask::Not(m) => {
                h.str("not");
                m.hash_into(h);
            }
            Mask::And(parts) | Mask::Or(parts) => {
                h.str(if matches!(self, Mask::And(_)) { "and" } else { "or" });
                h.usize(parts.len());
                for m in parts {
                    m.hash_into(h);
                }
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Mask::All => json!("all"),
            Mask::Disc {
                center,
                radius,
                soft,
            } => json!({"disc": [center.x, center.y], "radius": radius, "soft": soft}),
            Mask::Ring {
                center,
                inner,
                outer,
                soft,
            } => json!({"ring": [center.x, center.y], "inner": inner, "outer": outer, "soft": soft}),
            Mask::Rect { min, max, soft } => {
                json!({"rect": [min.x, min.y, max.x, max.y], "soft": soft})
            }
            Mask::Not(m) => json!({"not": m.to_json()}),
            Mask::And(p) => json!({"and": p.iter().map(|m| m.to_json()).collect::<Vec<_>>()}),
            Mask::Or(p) => json!({"or": p.iter().map(|m| m.to_json()).collect::<Vec<_>>()}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disc_is_full_inside_and_fades_to_the_rim() {
        let m = Mask::Disc {
            center: V2::ZERO,
            radius: 10.0,
            soft: 4.0,
        };
        assert_eq!(m.weight(V2::ZERO), 1.0);
        assert_eq!(m.weight(V2::new(5.9, 0.0)), 1.0);
        let meio = m.weight(V2::new(8.0, 0.0));
        assert!(meio > 0.3 && meio < 0.7, "{meio}");
        assert_eq!(m.weight(V2::new(10.1, 0.0)), 0.0);
    }

    /// Com borda dura a máscara tem de se comportar como um teste booleano:
    /// quem escreve `soft=0` não quer surpresa.
    #[test]
    fn a_hard_edge_behaves_like_a_predicate() {
        let m = Mask::Disc {
            center: V2::ZERO,
            radius: 5.0,
            soft: 0.0,
        };
        assert_eq!(m.weight(V2::new(4.999, 0.0)), 1.0);
        assert_eq!(m.weight(V2::new(5.001, 0.0)), 0.0);
    }

    #[test]
    fn and_is_the_minimum_and_or_is_the_maximum() {
        let a = Mask::Disc {
            center: V2::new(-2.0, 0.0),
            radius: 4.0,
            soft: 3.0,
        };
        let b = Mask::Disc {
            center: V2::new(2.0, 0.0),
            radius: 4.0,
            soft: 3.0,
        };
        let p = V2::new(0.5, 0.0);
        let (wa, wb) = (a.weight(p), b.weight(p));
        assert_eq!(Mask::And(vec![a.clone(), b.clone()]).weight(p), wa.min(wb));
        assert_eq!(Mask::Or(vec![a.clone(), b.clone()]).weight(p), wa.max(wb));
        assert!((Mask::Not(Box::new(a)).weight(p) - (1.0 - wa)).abs() < 1e-12);
    }

    #[test]
    fn a_ring_is_empty_at_the_centre_and_full_between_the_radii() {
        let m = Mask::Ring {
            center: V2::ZERO,
            inner: 10.0,
            outer: 16.0,
            soft: 2.0,
        };
        assert_eq!(m.weight(V2::ZERO), 0.0);
        assert_eq!(m.weight(V2::new(13.0, 0.0)), 1.0);
        assert_eq!(m.weight(V2::new(20.0, 0.0)), 0.0);
    }
}
