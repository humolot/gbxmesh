//! Silhueta ortográfica e IoU, para comparar duas malhas sem renderizador.
//!
//! # Por que isto existe antes do renderizador
//!
//! Uma otimização de malhagem erra de formas que teste de unidade não pega:
//! contagem de triângulos bate, topologia fecha, volume fica perto, e a forma
//! está errada. A medida que pega isso é a silhueta — projetar as duas malhas na
//! mesma câmera e comparar as máscaras.
//!
//! `IoU` (interseção sobre união) é o número: 1,0 é máscara idêntica, e perder
//! um dedo numa figura de 1,8 m derruba o valor de forma visível. Nada aqui tem
//! luz, cor ou sombreamento — é máscara booleana, e é de propósito: o objetivo é
//! comparar **forma**, e iluminação só acrescentaria ruído.

use gbx_core::{Aabb, Axis, Xform, V3};
use gbx_mesh::Mesh;

/// Máscara booleana de uma vista.
#[derive(Clone, Debug)]
pub struct Silhouette {
    width: usize,
    height: usize,
    bits: Vec<bool>,
}

impl Silhouette {
    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn bits(&self) -> &[bool] {
        &self.bits
    }
    /// Quantos pixels estão cobertos.
    pub fn area(&self) -> usize {
        self.bits.iter().filter(|b| **b).count()
    }

    /// Desenho em texto, para ler num terminal ou numa mensagem de teste.
    pub fn ascii(&self) -> String {
        let mut s = String::with_capacity((self.width + 1) * self.height);
        for y in 0..self.height {
            for x in 0..self.width {
                s.push(if self.bits[y * self.width + x] { '#' } else { '.' });
            }
            s.push('\n');
        }
        s
    }
}

/// Câmera ortográfica: ângulos em graus e um enquadramento compartilhado.
///
/// O enquadramento é um argumento, e não algo deduzido de cada malha, porque é
/// o que torna duas silhuetas comparáveis: se a câmera se ajusta a cada modelo,
/// não se sabe se mudou o modelo ou a câmera.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub yaw: f64,
    pub pitch: f64,
    pub size: usize,
}

impl View {
    pub fn front(size: usize) -> View {
        View { yaw: 0.0, pitch: 0.0, size }
    }
    pub fn side(size: usize) -> View {
        View { yaw: 90.0, pitch: 0.0, size }
    }
    pub fn three_quarter(size: usize) -> View {
        View { yaw: 35.0, pitch: 20.0, size }
    }
}

/// Projeta e rasteriza a silhueta de uma malha.
pub fn of(mesh: &Mesh, view: View, frame: Aabb) -> Silhouette {
    let size = view.size.clamp(8, 4096);
    let mut bits = vec![false; size * size];
    if mesh.is_empty() || frame.is_empty() {
        return Silhouette { width: size, height: size, bits };
    }
    // Gira o mundo para a câmera: primeiro o yaw em Y, depois o pitch em X.
    let r = Xform::rotate(Axis::Y, -view.yaw).then(Xform::rotate(Axis::X, -view.pitch));
    // Enquadra pela esfera que contém a caixa, para a vista não mudar de escala
    // com o ângulo: é isso que mantém a comparação honesta entre ângulos.
    let center = frame.center();
    let half = (frame.size().length() * 0.5).max(1e-9);
    let scale = (size as f64 * 0.5) / half;
    let project = |p: V3| {
        let q = r.point(p - center);
        (
            q.x * scale + size as f64 * 0.5,
            size as f64 * 0.5 - q.y * scale,
        )
    };

    for t in 0..mesh.triangle_count() {
        let [a, b, c] = mesh.tri(t).map(project);
        rasterize(&mut bits, size, a, b, c);
    }
    Silhouette { width: size, height: size, bits }
}

/// Preenche um triângulo na máscara, por teste de coordenada baricêntrica.
fn rasterize(bits: &mut [bool], size: usize, a: (f64, f64), b: (f64, f64), c: (f64, f64)) {
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if area.abs() < 1e-12 {
        return; // triângulo de área nula não cobre pixel
    }
    let lo_x = a.0.min(b.0).min(c.0).floor().max(0.0) as usize;
    let hi_x = (a.0.max(b.0).max(c.0).ceil() as i64).clamp(0, size as i64) as usize;
    let lo_y = a.1.min(b.1).min(c.1).floor().max(0.0) as usize;
    let hi_y = (a.1.max(b.1).max(c.1).ceil() as i64).clamp(0, size as i64) as usize;
    let inv = 1.0 / area;
    for y in lo_y..hi_y {
        for x in lo_x..hi_x {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) * inv;
            let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) * inv;
            let w2 = 1.0 - w0 - w1;
            // Aceita qualquer orientação: silhueta não distingue frente de costas.
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                bits[y * size + x] = true;
            }
        }
    }
}

/// Interseção sobre união de duas máscaras do mesmo tamanho.
///
/// Devolve 1,0 para duas máscaras vazias: não há discordância entre elas.
pub fn iou(a: &Silhouette, b: &Silhouette) -> f64 {
    if a.width != b.width || a.height != b.height {
        return 0.0;
    }
    let (mut inter, mut union) = (0usize, 0usize);
    for (x, y) in a.bits.iter().zip(&b.bits) {
        if *x && *y {
            inter += 1;
        }
        if *x || *y {
            union += 1;
        }
    }
    if union == 0 {
        return 1.0;
    }
    inter as f64 / union as f64
}

/// Compara duas malhas em três vistas, devolvendo o menor IoU.
///
/// O **menor** e não a média: um defeito que só aparece de lado não pode ser
/// diluído por duas vistas em que a forma está certa.
pub fn worst_iou(a: &Mesh, b: &Mesh, size: usize) -> f64 {
    let frame = match (a.used_bounds(), b.used_bounds()) {
        (Some(x), Some(y)) => x.union(y),
        (Some(x), None) | (None, Some(x)) => x,
        (None, None) => return 1.0,
    };
    [View::front(size), View::side(size), View::three_quarter(size)]
        .into_iter()
        .map(|v| iou(&of(a, v, frame), &of(b, v, frame)))
        .fold(1.0f64, f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn frame_of(m: &Mesh) -> Aabb {
        m.used_bounds().unwrap()
    }

    #[test]
    fn a_mesh_matches_itself() {
        let m = prims::sphere(0.5, 32, 16, Srgb::WHITE);
        let f = frame_of(&m);
        let s = of(&m, View::front(64), f);
        assert!((iou(&s, &s) - 1.0).abs() < 1e-12);
        assert_eq!(worst_iou(&m, &m, 64), 1.0);
        assert!(s.area() > 0, "a silhueta não pode estar vazia");
    }

    #[test]
    fn a_sphere_projects_to_a_disc() {
        let m = prims::sphere(0.5, 64, 32, Srgb::WHITE);
        let s = of(&m, View::front(128), frame_of(&m));
        // A esfera é enquadrada pela diagonal da sua caixa, então o disco tem
        // raio size/2 * (1/sqrt(3)) do semilado — a razão de área é previsível.
        let expected = std::f64::consts::PI * (128.0 / 2.0 / 3f64.sqrt()).powi(2);
        let got = s.area() as f64;
        assert!(
            (got / expected - 1.0).abs() < 0.05,
            "área {got}, esperado ~{expected}"
        );
    }

    #[test]
    fn different_shapes_disagree() {
        let a = prims::sphere(0.5, 32, 16, Srgb::WHITE);
        let b = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let w = worst_iou(&a, &b, 96);
        assert!(w < 0.85, "esfera e cubo não deveriam concordar: {w}");
    }

    #[test]
    fn a_missing_limb_is_detected() {
        // O caso que motiva a métrica: a forma principal bate, falta um pedaço.
        let body = prims::capsule(0.15, 0.6, 24, 8, Srgb::WHITE);
        let arm = prims::capsule(0.04, 0.3, 16, 6, Srgb::WHITE)
            .rotated(Axis::Z, 70.0)
            .translated(0.25, 0.1, 0.0);
        let whole = Mesh::join([&body, &arm]);
        let w = worst_iou(&whole, &body, 128);
        assert!(w < 0.95, "perder um braço deveria aparecer: IoU {w}");
        assert!(w > 0.5, "mas não é uma forma completamente outra: {w}");
    }

    #[test]
    fn small_differences_stay_above_the_gate() {
        // Duas esferas com resolução diferente: a forma é a mesma, e o portão de
        // 0,98 tem de tolerar a diferença de tesselação.
        let a = prims::sphere(0.5, 24, 12, Srgb::WHITE);
        let b = prims::sphere(0.5, 96, 48, Srgb::WHITE);
        let w = worst_iou(&a, &b, 192);
        assert!(w > 0.98, "tesselação diferente não deveria reprovar: {w}");
    }

    #[test]
    fn empty_and_mismatched_inputs_are_safe() {
        let e = Mesh::empty();
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        assert_eq!(worst_iou(&e, &e, 32), 1.0, "dois vazios concordam");
        assert_eq!(worst_iou(&e, &m, 32), 0.0, "vazio contra cheio não concorda");
        let a = of(&m, View::front(32), frame_of(&m));
        let b = of(&m, View::front(64), frame_of(&m));
        assert_eq!(iou(&a, &b), 0.0, "tamanhos diferentes não se comparam");
    }

    #[test]
    fn ascii_is_readable() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let s = of(&m, View::front(12), frame_of(&m));
        let art = s.ascii();
        assert_eq!(art.lines().count(), 12);
        assert!(art.contains('#') && art.contains('.'));
    }
}
