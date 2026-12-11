//! A tartaruga 3D que lê a cadeia e vira geometria.
//!
//! Símbolos:
//!
//! | símbolo | efeito |
//! | --- | --- |
//! | `F` | anda para a frente desenhando um segmento |
//! | `f` | anda para a frente SEM desenhar |
//! | `+` `-` | gira em torno do eixo de cima (guinada) |
//! | `&` `^` | inclina para baixo e para cima (arfagem) |
//! | `\` `/` | rola para um lado e para o outro |
//! | `\|` | meia-volta |
//! | `[` `]` | guarda e devolve o estado |
//! | `!` | afina a espessura |
//! | `'` | engrossa |
//! | `<` `>` | encurta e alonga o passo |
//! | `L` | marca uma folha |
//!
//! `[` e `]` são o coração da coisa: sem eles a cadeia desenha um traço só, e
//! com eles ela desenha uma árvore.

use gbx_core::{Hasher, V3};
use serde_json::{json, Value};

/// Um pedaço desenhado: de onde até onde, e com que grossura.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub a: V3,
    pub b: V3,
    pub radius_a: f64,
    pub radius_b: f64,
    /// Profundidade na hierarquia de colchetes. Zero é o tronco.
    pub depth: usize,
}

/// Uma folha: onde e virada para onde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaf {
    pub at: V3,
    pub forward: V3,
    pub up: V3,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurtleOptions {
    /// Comprimento do passo, em metros.
    pub step: f64,
    /// Ângulo de cada giro, em graus.
    pub angle: f64,
    /// Espessura inicial.
    pub radius: f64,
    /// Quanto `!` multiplica a espessura, e quanto o passo encolhe por nível.
    pub thin: f64,
    pub shorten: f64,
    /// Puxão para cima por passo, de 0 a 1. É o tropismo: galho de verdade
    /// busca a luz, e sem isso a árvore fica com cara de ventilador.
    pub gravity: f64,
}

impl Default for TurtleOptions {
    fn default() -> TurtleOptions {
        TurtleOptions {
            step: 0.35,
            angle: 25.0,
            radius: 0.08,
            thin: 0.72,
            shorten: 0.82,
            gravity: 0.0,
        }
    }
}

impl TurtleOptions {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.f64(self.step)
            .f64(self.angle)
            .f64(self.radius)
            .f64(self.thin)
            .f64(self.shorten)
            .f64(self.gravity);
    }
    pub fn to_json(&self) -> Value {
        json!({
            "step": self.step, "angle": self.angle, "radius": self.radius,
            "thin": self.thin, "shorten": self.shorten, "gravity": self.gravity,
        })
    }
}

/// O estado da tartaruga.
#[derive(Clone, Copy, Debug)]
pub struct Turtle {
    pub pos: V3,
    /// Para onde ela anda.
    pub forward: V3,
    /// O "cima" dela. Guardar os dois evita recalcular um quadro a cada giro.
    pub up: V3,
    pub radius: f64,
    pub step: f64,
    pub depth: usize,
}

impl Turtle {
    fn left(&self) -> V3 {
        self.up.cross(self.forward).normalize_or_zero()
    }
    fn rotate(&mut self, axis: V3, degrees: f64) {
        let q = gbx_core::Xform::rotate_axis(axis, degrees);
        self.forward = q.dir(self.forward).normalize_or_zero();
        self.up = q.dir(self.up).normalize_or_zero();
        // Reortogonaliza: cem giros em f64 acumulam deriva, e um quadro torto
        // desalinha a planta inteira sem nenhum sintoma local.
        let f = self.forward;
        self.up = (self.up - f * self.up.dot(f)).normalize_or_zero();
        if self.up == V3::ZERO {
            self.up = if f.y.abs() < 0.9 { V3::Y } else { V3::X };
        }
    }
}

/// Lê a cadeia e devolve os segmentos e as folhas.
pub fn grow(chain: &str, o: &TurtleOptions) -> (Vec<Segment>, Vec<Leaf>) {
    let mut t = Turtle {
        pos: V3::ZERO,
        forward: V3::Y,
        up: V3::Z,
        radius: o.radius.max(1e-5),
        step: o.step.max(1e-5),
        depth: 0,
    };
    let mut pilha: Vec<Turtle> = Vec::new();
    let mut segmentos = Vec::new();
    let mut folhas = Vec::new();

    for c in chain.chars() {
        match c {
            'F' | 'f' => {
                let mut dir = t.forward;
                if o.gravity != 0.0 {
                    // Mistura com o "para cima" e renormaliza: puxar sem
                    // renormalizar encurtaria o passo junto.
                    dir = (dir * (1.0 - o.gravity) + V3::Y * o.gravity).normalize_or_zero();
                    if dir == V3::ZERO {
                        dir = t.forward;
                    }
                    t.forward = dir;
                    let f = t.forward;
                    t.up = (t.up - f * t.up.dot(f)).normalize_or_zero();
                }
                let fim = t.pos + dir * t.step;
                if c == 'F' {
                    segmentos.push(Segment {
                        a: t.pos,
                        b: fim,
                        radius_a: t.radius,
                        radius_b: t.radius * o.thin.clamp(0.05, 1.0),
                        depth: t.depth,
                    });
                    t.radius *= o.thin.clamp(0.05, 1.0);
                }
                t.pos = fim;
            }
            '+' => t.rotate(t.up, o.angle),
            '-' => t.rotate(t.up, -o.angle),
            '&' => {
                let e = t.left();
                t.rotate(e, o.angle)
            }
            '^' => {
                let e = t.left();
                t.rotate(e, -o.angle)
            }
            '\\' => t.rotate(t.forward, o.angle),
            '/' => t.rotate(t.forward, -o.angle),
            '|' => t.rotate(t.up, 180.0),
            '[' => {
                pilha.push(t);
                t.depth += 1;
                t.step *= o.shorten.clamp(0.05, 1.5);
            }
            ']' => {
                if let Some(v) = pilha.pop() {
                    t = v;
                }
            }
            '!' => t.radius *= o.thin.clamp(0.05, 1.0),
            '\'' => t.radius /= o.thin.clamp(0.05, 1.0),
            '<' => t.step *= o.shorten.clamp(0.05, 1.5),
            '>' => t.step /= o.shorten.clamp(0.05, 1.5),
            'L' => folhas.push(Leaf {
                at: t.pos,
                forward: t.forward,
                up: t.up,
                depth: t.depth,
            }),
            _ => {}
        }
    }
    (segmentos, folhas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f_walks_forward_and_draws() {
        let (s, _) = grow("FF", &TurtleOptions {
            step: 1.0,
            thin: 1.0,
            ..Default::default()
        });
        assert_eq!(s.len(), 2);
        assert!((s[0].a - V3::ZERO).length() < 1e-12);
        assert!((s[0].b - V3::new(0.0, 1.0, 0.0)).length() < 1e-12);
        assert!((s[1].b - V3::new(0.0, 2.0, 0.0)).length() < 1e-12);
    }

    /// `f` anda sem desenhar: serve para deixar espaço entre partes.
    #[test]
    fn lowercase_f_moves_without_drawing() {
        let (s, _) = grow("fF", &TurtleOptions {
            step: 1.0,
            thin: 1.0,
            ..Default::default()
        });
        assert_eq!(s.len(), 1);
        assert!((s[0].a - V3::new(0.0, 1.0, 0.0)).length() < 1e-12);
    }

    /// Os colchetes são o que transforma um traço numa árvore: o galho volta
    /// ao tronco em vez de continuar de onde o anterior parou.
    #[test]
    fn brackets_return_the_turtle_to_where_it_branched() {
        let o = TurtleOptions {
            step: 1.0,
            angle: 90.0,
            thin: 1.0,
            shorten: 1.0,
            ..Default::default()
        };
        let (s, _) = grow("F[+F][-F]F", &o);
        assert_eq!(s.len(), 4);
        // Os dois galhos saem do MESMO ponto, o topo do primeiro segmento.
        let forquilha = V3::new(0.0, 1.0, 0.0);
        assert!((s[1].a - forquilha).length() < 1e-12, "{:?}", s[1]);
        assert!((s[2].a - forquilha).length() < 1e-12, "{:?}", s[2]);
        // E o tronco continua dali para cima, não de onde o galho parou.
        assert!((s[3].a - forquilha).length() < 1e-12, "{:?}", s[3]);
        assert!((s[3].b - V3::new(0.0, 2.0, 0.0)).length() < 1e-12);
        // Profundidade: o tronco é zero, os galhos são um.
        assert_eq!(s[0].depth, 0);
        assert_eq!(s[1].depth, 1);
        assert_eq!(s[3].depth, 0);
    }

    /// Espessura cai a cada segmento: tronco grosso, ponta fina.
    #[test]
    fn the_branch_gets_thinner_as_it_goes() {
        let (s, _) = grow("FFFF", &TurtleOptions {
            thin: 0.5,
            ..Default::default()
        });
        for par in s.windows(2) {
            assert!(par[1].radius_a < par[0].radius_a, "não afinou");
        }
        assert!((s[0].radius_b - s[1].radius_a).abs() < 1e-12, "degrau na junta");
    }

    /// O quadro não pode derivar: cem giros em f64 acumulam, e um quadro
    /// torto desalinha a planta inteira sem sintoma local.
    #[test]
    fn the_frame_stays_orthogonal_after_many_turns() {
        let cadeia: String = std::iter::repeat_n("+&\\^-/", 200).collect();
        let o = TurtleOptions {
            angle: 37.0,
            ..Default::default()
        };
        let (_, _) = grow(cadeia.as_str(), &o);
        // Refaz o percurso guardando o estado final.
        let mut t = Turtle {
            pos: V3::ZERO,
            forward: V3::Y,
            up: V3::Z,
            radius: 0.1,
            step: 0.3,
            depth: 0,
        };
        for c in cadeia.chars() {
            match c {
                '+' => t.rotate(t.up, o.angle),
                '-' => t.rotate(t.up, -o.angle),
                '&' => {
                    let e = t.left();
                    t.rotate(e, o.angle)
                }
                '^' => {
                    let e = t.left();
                    t.rotate(e, -o.angle)
                }
                '\\' => t.rotate(t.forward, o.angle),
                '/' => t.rotate(t.forward, -o.angle),
                _ => {}
            }
        }
        assert!((t.forward.length() - 1.0).abs() < 1e-9, "{}", t.forward.length());
        assert!((t.up.length() - 1.0).abs() < 1e-9);
        assert!(t.forward.dot(t.up).abs() < 1e-9, "quadro torto: {}", t.forward.dot(t.up));
    }

    /// Tropismo: com gravidade, os galhos terminam mais altos do que sem.
    #[test]
    fn gravity_pulls_the_branches_up() {
        let cadeia = "F[+F[+F][-F]][-F[+F][-F]]";
        let alto = |g: f64| -> f64 {
            let (s, _) = grow(cadeia, &TurtleOptions {
                angle: 50.0,
                gravity: g,
                ..Default::default()
            });
            s.iter().map(|x| x.b.y).fold(0.0f64, f64::max)
        };
        assert!(alto(0.4) > alto(0.0) * 1.05, "{} contra {}", alto(0.4), alto(0.0));
    }
}
