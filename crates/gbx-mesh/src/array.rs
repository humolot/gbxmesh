//! Repetir uma peça: verticilo de folhas, tufo de grama, degraus, colunata.
//!
//! Sem isto, uma franja de doze folhas é doze linhas escritas à mão — e mudar
//! de doze para catorze é reescrever as doze. `scatter` não serve: ele pousa
//! por raio sobre um alvo, que é colocação no CHÃO. Aqui a repetição é da
//! própria peça em torno de um eixo ou ao longo de uma direção, sem alvo.

use crate::Mesh;
use gbx_core::math::{Axis, V3, Xform};
use serde_json::{json, Value};

/// Como repetir.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    /// Em torno de um eixo: verticilo, roda, colunata circular.
    Radial {
        count: usize,
        axis: Axis,
        /// Quanto afastar do eixo antes de girar.
        radius: f64,
        /// Inclinação de cada cópia, para fora e para baixo. Negativo cai.
        tilt: f64,
        /// Ângulo da primeira cópia. Duas camadas com `start` diferente é o
        /// que desencontra os verticilos de um pinheiro.
        start: f64,
    },
    /// Ao longo de uma direção: degrau, estaca, tábua.
    Line { count: usize, step: V3 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrayOptions {
    pub pattern: Pattern,
    /// Escala da ÚLTIMA cópia. A primeira é sempre 1 e o resto interpola.
    ///
    /// É o que dá cone a partir de camadas iguais: sem rampa, um pinheiro de
    /// sete verticilos é um cilindro de folhas.
    pub scale: f64,
    /// Giro acumulado da última cópia em torno do próprio eixo.
    pub twist: f64,
}

impl Default for ArrayOptions {
    fn default() -> Self {
        Self {
            pattern: Pattern::Radial {
                count: 6,
                axis: Axis::Y,
                radius: 0.0,
                tilt: 0.0,
                start: 0.0,
            },
            scale: 1.0,
            twist: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArrayReport {
    pub copies: usize,
    pub triangles: usize,
    /// Triângulos que a peça original tinha. O produto é o custo, e multiplicar
    /// uma peça cara por trinta é a forma mais fácil de estourar um orçamento
    /// sem perceber.
    pub source_triangles: usize,
}

impl ArrayReport {
    pub fn to_json(&self) -> Value {
        json!({
            "copies": self.copies,
            "triangles": self.triangles,
            "source_triangles": self.source_triangles,
        })
    }
}

/// O referencial de um arranjo radial: para onde é "fora" e em torno de quê a
/// peça se deita.
///
/// **A peça é construída ao longo do RAIO**, e o raio é o primeiro eixo que
/// não é o de rotação: com `axis=y` a peça aponta para +X, com `axis=x` para
/// +Y, com `axis=z` para +X. `tilt` negativo sempre a deita contra o eixo.
///
/// A primeira versão escolhia o perpendicular por fórmula genérica — cruzar
/// com o eixo de menor componente — e com `axis=y` o raio caía em −Z. A peça,
/// construída em +X, ficava EM CIMA do eixo de inclinação, e `tilt` não fazia
/// absolutamente nada. O render não denunciou porque a queda que eu via vinha
/// da curva da própria folha. Convenção escrita vale mais que fórmula
/// elegante quando alguém precisa prever o resultado.
fn frame(axis: Axis) -> (V3, V3) {
    let u = axis.unit();
    let r = if axis == Axis::X { V3::Y } else { V3::X };
    (r, r.cross(u))
}

/// As transformações de cada cópia.
pub fn placements(o: &ArrayOptions) -> Vec<Xform> {
    let n = match o.pattern {
        Pattern::Radial { count, .. } | Pattern::Line { count, .. } => count.clamp(1, 4096),
    };
    (0..n)
        .map(|i| {
            // A rampa vai de 0 na primeira cópia a 1 na última. Com uma cópia
            // só não há rampa: dividir por `n - 1` daria divisão por zero, e
            // com `n` a última nunca chegaria ao valor pedido.
            let f = if n > 1 {
                i as f64 / (n - 1) as f64
            } else {
                0.0
            };
            let s = 1.0 + (o.scale - 1.0) * f;
            let giro = o.twist * f;
            match o.pattern {
                Pattern::Radial {
                    axis,
                    radius,
                    tilt,
                    start,
                    ..
                } => {
                    let u = axis.unit();
                    let (r, t) = frame(axis);
                    let ang = start + 360.0 * i as f64 / n as f64;
                    Xform::uniform(s)
                        .then(Xform::rotate_axis(u, giro))
                        .then(Xform::rotate_axis(t, tilt))
                        .then(Xform::translate(r * radius))
                        .then(Xform::rotate_axis(u, ang))
                }
                Pattern::Line { step, .. } => Xform::uniform(s)
                    .then(Xform::rotate_axis(
                        if step.length() > 1e-9 { step.normalize() } else { V3::Y },
                        giro,
                    ))
                    .then(Xform::translate(step * i as f64)),
            }
        })
        .collect()
}

pub fn array(m: &Mesh, o: &ArrayOptions) -> (Mesh, ArrayReport) {
    let xs = placements(o);
    let copias: Vec<Mesh> = xs.iter().map(|x| m.clone().transformed(x)).collect();
    let out = Mesh::join(copias.iter());
    let report = ArrayReport {
        copies: xs.len(),
        triangles: out.triangle_count(),
        source_triangles: m.triangle_count(),
    };
    (out, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims;
    use gbx_core::Srgb;

    fn peca() -> Mesh {
        // Uma caixa deslocada em +X: assim a rotação é visível, o que uma
        // peça centrada na origem esconderia.
        prims::cube(0.2, 0.2, 0.2, Srgb::WHITE).translated(0.5, 0.0, 0.0)
    }

    #[test]
    fn a_radial_array_closes_the_circle() {
        let (m, r) = array(
            &peca(),
            &ArrayOptions {
                pattern: Pattern::Radial {
                    count: 8,
                    axis: Axis::Y,
                    radius: 0.0,
                    tilt: 0.0,
                    start: 0.0,
                },
                ..Default::default()
            },
        );
        assert_eq!(r.copies, 8);
        assert_eq!(r.triangles, r.source_triangles * 8);
        let b = m.bounds().unwrap();
        // Oito cópias em roda: a figura fica simétrica em torno do eixo.
        assert!((b.max.x + b.min.x).abs() < 1e-6, "não ficou simétrica: {b:?}");
        assert!((b.max.z + b.min.z).abs() < 1e-6, "não ficou simétrica: {b:?}");
        assert!((b.max.x - 0.6).abs() < 1e-6, "mudou de raio: {b:?}");
    }

    #[test]
    fn one_copy_is_the_piece_itself() {
        // Com uma cópia não há rampa. Dividir por `n - 1` daria divisão por
        // zero, e é o caso que aparece quando alguém parametriza a contagem.
        let p = peca();
        let (m, r) = array(
            &p,
            &ArrayOptions {
                pattern: Pattern::Radial {
                    count: 1,
                    axis: Axis::Y,
                    radius: 0.0,
                    tilt: 0.0,
                    start: 0.0,
                },
                scale: 0.1,
                twist: 90.0,
            },
        );
        assert_eq!(r.copies, 1);
        assert_eq!(m.bounds(), p.bounds(), "a cópia única foi mexida");
    }

    #[test]
    fn the_scale_ramp_reaches_the_asked_value() {
        // Sem rampa, sete camadas empilhadas são um cilindro. A última cópia
        // tem que chegar exatamente na escala pedida, nem antes nem depois.
        let xs = placements(&ArrayOptions {
            pattern: Pattern::Line {
                count: 5,
                step: V3::new(0.0, 1.0, 0.0),
            },
            scale: 0.2,
            twist: 0.0,
        });
        let tamanho = |x: &Xform| x.dir(V3::X).length();
        assert!((tamanho(&xs[0]) - 1.0).abs() < 1e-9, "a primeira não é 1");
        assert!(
            (tamanho(&xs[4]) - 0.2).abs() < 1e-9,
            "a última deu {}",
            tamanho(&xs[4])
        );
        // E subiu: a quinta cópia está quatro passos acima.
        assert!((xs[4].point(V3::ZERO).y - 4.0).abs() < 1e-9);
    }

    #[test]
    fn tilt_leans_the_copies_without_moving_the_axis() {
        let (m, _) = array(
            &peca(),
            &ArrayOptions {
                pattern: Pattern::Radial {
                    count: 6,
                    axis: Axis::Y,
                    radius: 0.0,
                    tilt: -45.0,
                    start: 0.0,
                },
                ..Default::default()
            },
        );
        let b = m.bounds().unwrap();
        // Inclinadas para baixo, as cópias descem e encolhem em raio.
        assert!(b.min.y < -0.2, "a inclinação não baixou nada: {b:?}");
        assert!(b.max.x < 0.55, "a inclinação não encolheu o raio: {b:?}");
    }

    #[test]
    fn the_axis_can_be_any_of_the_three() {
        // O vetor perpendicular é escolhido cruzando com o eixo de MENOR
        // componente: cruzar com um fixo daria vetor nulo justamente quando o
        // eixo pedido fosse esse, que é o caso que aparece primeiro no uso.
        for eixo in [Axis::X, Axis::Y, Axis::Z] {
            let (m, r) = array(
                &peca(),
                &ArrayOptions {
                    pattern: Pattern::Radial {
                        count: 4,
                        axis: eixo,
                        radius: 0.3,
                        tilt: 0.0,
                        start: 0.0,
                    },
                    ..Default::default()
                },
            );
            assert_eq!(r.copies, 4);
            let b = m.bounds().unwrap();
            assert!(
                b.size().x > 0.1 && b.size().y > 0.1 && b.size().z > 0.1,
                "o eixo {eixo:?} degenerou: {b:?}"
            );
        }
    }
}
