//! Núcleo do gbxmesh: matemática, transformações, aleatoriedade determinística,
//! ruído, cor e identidade de conteúdo.
//!
//! # Convenções (válidas em todo o motor)
//!
//! - Unidade: **metro**.
//! - **Y para cima**, **frente em +Z**.
//! - Para um personagem que encara +Z, a **esquerda dele é +X**, então ossos e
//!   peças com sufixo `.L` ficam em +X e `.R` em −X.
//! - Autoria em `f64` (este crate), armazenamento em `f32` (`gbx-mesh`).
//!   Precisão onde se calcula, memória onde se guarda.
//! - Tudo que depende de aleatoriedade recebe uma semente explícita. Não existe
//!   fonte de entropia implícita em nenhum ponto do motor.

pub mod color;
pub mod hash;
pub mod math;
pub mod noise;
pub mod rng;

pub use color::{Rgba8, Srgb};
pub use hash::{ContentHash, Hasher};
pub use math::{Aabb, Axis, Xform, M3, V2, V3};
pub use rng::Rng;

/// Tolerância linear padrão, em metros (1 µm). Abaixo disso duas posições são a
/// mesma posição para fins de soldagem e de comparação.
pub const EPS_M: f64 = 1e-6;

/// Verdadeiro quando `a` e `b` diferem por no máximo `eps`.
#[inline]
pub fn approx(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// Interpolação linear sem extrapolação: `t` é fixado em `0..=1`.
#[inline]
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Rampa suave de Hermite entre `edge0` e `edge1`.
#[inline]
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < f64::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Remapeia `x` de `[in0, in1]` para `[out0, out1]`, fixando nas pontas.
#[inline]
pub fn remap(x: f64, in0: f64, in1: f64, out0: f64, out1: f64) -> f64 {
    if (in1 - in0).abs() < f64::EPSILON {
        return out0;
    }
    lerp(out0, out1, (x - in0) / (in1 - in0))
}

/// `n` valores igualmente espaçados de `a` a `b`, inclusive nas pontas.
pub fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    match n {
        0 => Vec::new(),
        1 => vec![a],
        _ => (0..n)
            .map(|i| a + (b - a) * (i as f64 / (n - 1) as f64))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert!(approx(lerp(0.0, 10.0, 0.25), 2.5, 1e-12));
        assert_eq!(lerp(0.0, 10.0, 5.0), 10.0, "lerp não extrapola");
        assert_eq!(smoothstep(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 2.0), 1.0);
        assert!(approx(smoothstep(0.0, 1.0, 0.5), 0.5, 1e-12));
        assert!(approx(remap(5.0, 0.0, 10.0, 100.0, 200.0), 150.0, 1e-12));
        assert_eq!(linspace(0.0, 1.0, 3), vec![0.0, 0.5, 1.0]);
        assert_eq!(linspace(0.0, 1.0, 1), vec![0.0]);
        assert!(linspace(0.0, 1.0, 0).is_empty());
    }
}
