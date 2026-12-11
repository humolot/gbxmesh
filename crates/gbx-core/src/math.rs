//! Vetores, matrizes, transformações afins e caixas envolventes.
//!
//! A álgebra vem do `glam` em precisão dupla **escalar** (`DVec3`/`DMat3`), não
//! dos tipos vetorizados: um resultado reproduzível em toda plataforma vale mais
//! que alguns ciclos na camada de autoria. A vetorização entra onde rende, nos
//! amostradores de campo e no rasterizador, sobre dados já em `f32`.

use glam::{DAffine3, DMat3, DVec2, DVec3};

/// Vetor 3D de autoria.
pub type V3 = DVec3;
/// Vetor 2D de autoria (perfis, UV, plantas).
pub type V2 = DVec2;
/// Matriz linear 3×3.
pub type M3 = DMat3;

/// Eixo coordenado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// Vetor unitário do eixo.
    #[inline]
    pub fn unit(self) -> V3 {
        match self {
            Axis::X => V3::X,
            Axis::Y => V3::Y,
            Axis::Z => V3::Z,
        }
    }

    /// Índice do componente (0, 1, 2).
    #[inline]
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }

    /// Os outros dois eixos, em ordem cíclica.
    #[inline]
    pub fn others(self) -> [Axis; 2] {
        match self {
            Axis::X => [Axis::Y, Axis::Z],
            Axis::Y => [Axis::Z, Axis::X],
            Axis::Z => [Axis::X, Axis::Y],
        }
    }

    /// Aceita `"x"`, `"y"`, `"z"` em qualquer caixa.
    pub fn parse(s: &str) -> Option<Axis> {
        match s.trim().to_ascii_lowercase().as_str() {
            "x" => Some(Axis::X),
            "y" => Some(Axis::Y),
            "z" => Some(Axis::Z),
            _ => None,
        }
    }
}

/// Transformação afim: `p' = linear · p + translação`.
///
/// A composição é explícita no nome do método, porque trocar a ordem é o erro
/// mais comum em código de geometria: [`Xform::then`] aplica `self` primeiro,
/// [`Xform::after`] aplica o argumento primeiro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform(pub DAffine3);

impl Default for Xform {
    fn default() -> Self {
        Xform::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Xform = Xform(DAffine3::IDENTITY);

    #[inline]
    pub fn translate(t: V3) -> Xform {
        Xform(DAffine3::from_translation(t))
    }

    #[inline]
    pub fn scale(s: V3) -> Xform {
        Xform(DAffine3::from_scale(s))
    }

    #[inline]
    pub fn uniform(s: f64) -> Xform {
        Xform::scale(V3::splat(s))
    }

    /// Rotação de mão direita em torno de um eixo, em **graus**.
    #[inline]
    pub fn rotate(axis: Axis, degrees: f64) -> Xform {
        let r = degrees.to_radians();
        Xform(DAffine3::from_mat3(match axis {
            Axis::X => DMat3::from_rotation_x(r),
            Axis::Y => DMat3::from_rotation_y(r),
            Axis::Z => DMat3::from_rotation_z(r),
        }))
    }

    /// Rotação em torno de um ponto, em graus.
    pub fn rotate_about(axis: Axis, degrees: f64, pivot: V3) -> Xform {
        Xform::translate(-pivot)
            .then(Xform::rotate(axis, degrees))
            .then(Xform::translate(pivot))
    }

    /// Rotação em torno de um eixo QUALQUER, em graus.
    ///
    /// `rotate` só gira em torno de X, Y ou Z, e uma tartaruga 3D precisa
    /// girar em torno do próprio "para cima" e do próprio "para a esquerda",
    /// que não são eixos do mundo.
    #[inline]
    pub fn rotate_axis(axis: V3, degrees: f64) -> Xform {
        let a = axis.normalize_or_zero();
        if a == V3::ZERO {
            return Xform::IDENTITY;
        }
        Xform(DAffine3::from_axis_angle(a, degrees.to_radians()))
    }

    /// A partir de um quatérnio. Serve à animação, que fala em quatérnio.
    #[inline]
    pub fn from_quat(q: glam::DQuat) -> Xform {
        Xform(DAffine3::from_quat(q))
    }

    /// Espelhamento no plano perpendicular ao eixo. Inverte o sentido das faces.
    #[inline]
    pub fn mirror(axis: Axis) -> Xform {
        let mut s = V3::ONE;
        s[axis.index()] = -1.0;
        Xform::scale(s)
    }

    /// Aplica `self` primeiro, depois `outer`.
    #[inline]
    pub fn then(self, outer: Xform) -> Xform {
        Xform(outer.0 * self.0)
    }

    /// Aplica `inner` primeiro, depois `self`.
    #[inline]
    pub fn after(self, inner: Xform) -> Xform {
        Xform(self.0 * inner.0)
    }

    /// Transforma um ponto (sofre translação).
    #[inline]
    pub fn point(&self, p: V3) -> V3 {
        self.0.transform_point3(p)
    }

    /// Transforma uma direção (ignora translação).
    #[inline]
    pub fn dir(&self, v: V3) -> V3 {
        self.0.transform_vector3(v)
    }

    /// Transforma uma normal de superfície: inversa transposta da parte linear.
    ///
    /// Necessário sempre que a escala é não uniforme — escalar em Y e rotacionar
    /// a normal como se fosse direção dá normal fora da superfície.
    pub fn normal(&self, n: V3) -> V3 {
        self.0
            .matrix3
            .inverse()
            .transpose()
            .mul_vec3(n)
            .normalize_or_zero()
    }

    #[inline]
    pub fn inverse(self) -> Xform {
        Xform(self.0.inverse())
    }

    /// Verdadeiro quando a transformação espelha o espaço: o sentido dos
    /// triângulos precisa ser invertido para a normal continuar apontando para fora.
    #[inline]
    pub fn flips_winding(&self) -> bool {
        self.0.matrix3.determinant() < 0.0
    }
}

/// Caixa envolvente alinhada aos eixos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: V3,
    pub max: V3,
}

impl Aabb {
    /// Caixa invertida: ponto de partida para acumular com [`Aabb::grow`].
    pub const EMPTY: Aabb = Aabb {
        min: V3::splat(f64::INFINITY),
        max: V3::splat(f64::NEG_INFINITY),
    };

    pub fn new(min: V3, max: V3) -> Aabb {
        Aabb { min, max }
    }

    /// `None` para entrada vazia, em vez de uma caixa inventada na origem.
    pub fn of<'a, I: IntoIterator<Item = &'a V3>>(points: I) -> Option<Aabb> {
        let mut b = Aabb::EMPTY;
        let mut any = false;
        for p in points {
            b.grow(*p);
            any = true;
        }
        any.then_some(b)
    }

    #[inline]
    pub fn grow(&mut self, p: V3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    #[inline]
    pub fn union(self, o: Aabb) -> Aabb {
        Aabb {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }

    #[inline]
    pub fn size(&self) -> V3 {
        (self.max - self.min).max(V3::ZERO)
    }

    #[inline]
    pub fn center(&self) -> V3 {
        (self.min + self.max) * 0.5
    }

    /// Maior dimensão, em metros. Serve para escolher resolução e enquadramento.
    #[inline]
    pub fn extent(&self) -> f64 {
        let s = self.size();
        s.x.max(s.y).max(s.z)
    }

    /// Expande em todas as direções.
    #[inline]
    pub fn padded(self, pad: f64) -> Aabb {
        Aabb {
            min: self.min - V3::splat(pad),
            max: self.max + V3::splat(pad),
        }
    }

    #[inline]
    pub fn contains(&self, p: V3) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    pub fn intersects(&self, o: &Aabb) -> bool {
        self.min.cmple(o.max).all() && o.min.cmple(self.max).all()
    }

    /// Caixa transformada: envolve os oito cantos transformados.
    pub fn transformed(&self, x: &Xform) -> Aabb {
        let mut out = Aabb::EMPTY;
        for i in 0..8 {
            out.grow(x.point(V3::new(
                if i & 1 == 0 { self.min.x } else { self.max.x },
                if i & 2 == 0 { self.min.y } else { self.max.y },
                if i & 4 == 0 { self.min.z } else { self.max.z },
            )));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: V3, b: V3) -> bool {
        (a - b).length() < 1e-12
    }

    #[test]
    fn rotations_follow_the_right_hand() {
        assert!(close(Xform::rotate(Axis::Y, 90.0).dir(V3::Z), V3::X));
        assert!(close(Xform::rotate(Axis::X, 90.0).dir(V3::Y), V3::Z));
        assert!(close(Xform::rotate(Axis::Z, 90.0).dir(V3::X), V3::Y));
    }

    #[test]
    fn composition_order_is_explicit() {
        // escala primeiro, translada depois
        let t = Xform::uniform(2.0).then(Xform::translate(V3::X));
        assert!(close(t.point(V3::Y), V3::new(1.0, 2.0, 0.0)));
        // translada primeiro, escala depois
        let t = Xform::uniform(2.0).after(Xform::translate(V3::X));
        assert!(close(t.point(V3::Y), V3::new(2.0, 2.0, 0.0)));
        // `after` é o inverso de `then`
        let a = Xform::rotate(Axis::Y, 30.0);
        let b = Xform::translate(V3::new(1.0, 2.0, 3.0));
        assert_eq!(a.then(b), b.after(a));
    }

    #[test]
    fn rotate_about_keeps_the_pivot_fixed() {
        let x = Xform::rotate_about(Axis::Z, 180.0, V3::X);
        assert!(close(x.point(V3::X), V3::X));
        assert!(close(x.point(V3::ZERO), V3::new(2.0, 0.0, 0.0)));
    }

    #[test]
    fn mirror_flips_winding_and_rotation_does_not() {
        assert!(Xform::mirror(Axis::X).flips_winding());
        assert!(!Xform::rotate(Axis::Y, 33.0).flips_winding());
    }

    #[test]
    fn normals_survive_non_uniform_scale() {
        // Achatar em Y: a normal de um plano inclinado 45° deve inclinar para Y.
        let x = Xform::scale(V3::new(1.0, 0.5, 1.0));
        let n = x.normal(V3::new(0.0, 1.0, 1.0).normalize());
        let as_dir = x.dir(V3::new(0.0, 1.0, 1.0).normalize()).normalize();
        assert!(n.y > as_dir.y, "normal correta inclina mais em Y que a direção");
        assert!(approx_unit(n));
    }

    fn approx_unit(v: V3) -> bool {
        (v.length() - 1.0).abs() < 1e-12
    }

    #[test]
    fn aabb() {
        let pts = [V3::new(1.0, -2.0, 0.0), V3::new(-1.0, 3.0, 0.5)];
        let b = Aabb::of(&pts).unwrap();
        assert_eq!(b.size(), V3::new(2.0, 5.0, 0.5));
        assert_eq!(b.extent(), 5.0);
        assert!(b.contains(V3::ZERO));
        assert!(!b.contains(V3::new(9.0, 0.0, 0.0)));
        assert!(Aabb::of(&[]).is_none());
        assert!(Aabb::EMPTY.is_empty());
        assert_eq!(Aabb::EMPTY.size(), V3::ZERO);
    }

    #[test]
    fn aabb_transformed_wraps_the_corners() {
        let b = Aabb::new(V3::ZERO, V3::ONE);
        let r = b.transformed(&Xform::rotate(Axis::Y, 45.0));
        let half = 2f64.sqrt();
        assert!(approx_eq(r.size().x, half) && approx_eq(r.size().z, half));
        assert!(approx_eq(r.size().y, 1.0));
    }

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn axis_helpers() {
        assert_eq!(Axis::parse("Y"), Some(Axis::Y));
        assert_eq!(Axis::parse("w"), None);
        assert_eq!(Axis::Y.others(), [Axis::Z, Axis::X]);
        assert_eq!(Axis::Z.unit(), V3::Z);
    }
}
