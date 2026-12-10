//! O campo compilado: um vetor plano de instruções, sem closure e sem despacho.
//!
//! # Forma SSA
//!
//! Cada instrução escreve num registrador próprio, e o registrador **é** o
//! índice da instrução. Não há alocação de registradores, não há reuso, não há
//! como uma instrução ler algo que ainda não foi escrito: as entradas de uma
//! instrução são sempre índices menores que o dela. O laço de avaliação é um
//! `for` sobre um vetor.
//!
//! # Avaliação em lote
//!
//! [`Tape::eval_into`] avalia um lote de pontos trocando a ordem dos laços: para
//! cada instrução, percorre todos os pontos. Os registradores ficam em vetores
//! paralelos e contíguos, que é a forma que o LLVM vetoriza sozinho — sem
//! `std::simd`, que é instável, e sem dependência nova.
//!
//! # Caixa envolvente derivada, não varrida
//!
//! [`Tape::bounds`] combina as caixas das primitivas pelas regras das operações:
//! união soma, interseção corta, mistura suave acrescenta a folga do raio de
//! fusão. É exato e instantâneo, contra a alternativa de varrer uma grade grossa
//! procurando onde o campo muda de sinal.

use gbx_core::{Aabb, Hasher, Srgb, Xform, V3};

use crate::shape::Shape;

/// Referência a um valor já calculado na tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u32);

impl Id {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Uma instrução. O destino é o próprio índice dela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// Forma canônica, posicionada por `inv` (mundo para local) e com a
    /// distância multiplicada por `scale`.
    ///
    /// `scale` é o **menor** fator de escala quando a escala é não uniforme. É o
    /// que mantém o resultado 1-Lipschitz, ao custo de subestimar a distância em
    /// alguns eixos — subestimar é seguro, superestimar abriria buraco na malha.
    Prim { shape: Shape, inv: Xform, scale: f64 },
    /// União: `min(a, b)`.
    Min(Id, Id),
    /// Interseção: `max(a, b)`.
    Max(Id, Id),
    /// Subtração: `max(a, −b)`.
    Sub(Id, Id),
    /// União suave de raio `k`.
    SMin(Id, Id, f64),
    /// Interseção suave de raio `k`.
    SMax(Id, Id, f64),
    /// Dilata (`d > 0`) ou corrói (`d < 0`): `a − d`.
    Offset(Id, f64),
    /// Casca de espessura `2t` em torno da superfície: `|a| − t`.
    Shell(Id, f64),
    /// Inverte dentro e fora.
    Neg(Id),
}

/// Mistura mínima polinomial. Continua 1-Lipschitz para `k ≥ 0`.
#[inline]
pub fn smin(a: f64, b: f64, k: f64) -> f64 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    (b + (a - b) * h) - k * h * (1.0 - h)
}

/// Máximo suave, por dualidade com [`smin`].
#[inline]
pub fn smax(a: f64, b: f64, k: f64) -> f64 {
    -smin(-a, -b, k)
}

/// Campo compilado.
#[derive(Clone, Debug, PartialEq)]
pub struct Tape {
    ops: Vec<Op>,
    root: Id,
    /// Cor por instrução de primitiva, para pintar a malha pela peça mais próxima.
    colors: Vec<(Id, Srgb)>,
    bounds: Aabb,
}

/// Caixa comum a duas, ou `None` quando não se tocam.
fn intersect(a: Aabb, b: Aabb) -> Option<Aabb> {
    let r = Aabb::new(a.min.max(b.min), a.max.min(b.max));
    (!r.is_empty()).then_some(r)
}

/// Caixa usada quando a forma é ilimitada (negação, semiespaço solto).
fn unbounded() -> Aabb {
    let big = 1.0e6;
    Aabb::new(V3::splat(-big), V3::splat(big))
}

impl Tape {
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }
    pub fn root(&self) -> Id {
        self.root
    }
    pub fn len(&self) -> usize {
        self.ops.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
    /// Caixa que contém a superfície. Conservadora.
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
    pub fn colors(&self) -> &[(Id, Srgb)] {
        &self.colors
    }

    /// Avalia um ponto. Aloca; para volume, use [`Tape::eval_into`].
    pub fn eval(&self, p: V3) -> f64 {
        let mut regs = vec![0.0; self.ops.len()];
        for (i, op) in self.ops.iter().enumerate() {
            regs[i] = apply(op, p, &regs);
        }
        regs[self.root.index()]
    }

    /// Avalia um lote. `out` recebe um valor por ponto; `scratch` é reaproveitado
    /// entre chamadas para não alocar por bloco.
    pub fn eval_into(&self, pts: &[V3], scratch: &mut Vec<f64>, out: &mut Vec<f64>) {
        let n = pts.len();
        out.clear();
        if n == 0 || self.ops.is_empty() {
            out.resize(n, 0.0);
            return;
        }
        scratch.clear();
        scratch.resize(self.ops.len() * n, 0.0);
        for (i, op) in self.ops.iter().enumerate() {
            let base = i * n;
            match *op {
                Op::Prim { shape, inv, scale } => {
                    for (k, p) in pts.iter().enumerate() {
                        scratch[base + k] = shape.eval(inv.point(*p)) * scale;
                    }
                }
                Op::Min(a, b) => binary(scratch, base, a, b, n, |x, y| x.min(y)),
                Op::Max(a, b) => binary(scratch, base, a, b, n, |x, y| x.max(y)),
                Op::Sub(a, b) => binary(scratch, base, a, b, n, |x, y| x.max(-y)),
                Op::SMin(a, b, k) => binary(scratch, base, a, b, n, move |x, y| smin(x, y, k)),
                Op::SMax(a, b, k) => binary(scratch, base, a, b, n, move |x, y| smax(x, y, k)),
                Op::Offset(a, d) => unary(scratch, base, a, n, move |x| x - d),
                Op::Shell(a, t) => unary(scratch, base, a, n, move |x| x.abs() - t),
                Op::Neg(a) => unary(scratch, base, a, n, |x| -x),
            }
        }
        let rb = self.root.index() * n;
        out.extend_from_slice(&scratch[rb..rb + n]);
    }

    /// Gradiente por diferença central. Seis avaliações.
    ///
    /// Em campo 1-Lipschitz o gradiente tem norma perto de 1 fora das quinas; nas
    /// quinas ele é descontínuo, e é justamente a diferença entre as normais dos
    /// dois lados que o dual contouring usa para manter a quina viva.
    pub fn gradient(&self, p: V3, h: f64) -> V3 {
        let d = |o: V3| self.eval(p + o) - self.eval(p - o);
        V3::new(
            d(V3::new(h, 0.0, 0.0)),
            d(V3::new(0.0, h, 0.0)),
            d(V3::new(0.0, 0.0, h)),
        ) / (2.0 * h)
    }

    /// Cor da primitiva mais próxima do ponto, se alguma declarou cor.
    pub fn nearest_color(&self, p: V3) -> Option<Srgb> {
        let mut best: Option<(f64, Srgb)> = None;
        for (id, c) in &self.colors {
            let Op::Prim { shape, inv, scale } = self.ops[id.index()] else {
                continue;
            };
            let d = shape.eval(inv.point(p)) * scale;
            // `is_none_or` só estabilizou em 1.82 e o MSRV declarado é 1.80.
            if best.is_none() || best.is_some_and(|(bd, _)| d < bd) {
                best = Some((d, *c));
            }
        }
        best.map(|(_, c)| c)
    }

    /// Alimenta o hash, para o grafo poder endereçar o resultado.
    pub fn hash_into(&self, h: &mut Hasher) {
        h.str("tape.v1");
        h.usize(self.ops.len());
        h.u32(self.root.0);
        for op in &self.ops {
            match *op {
                Op::Prim { shape, inv, scale } => {
                    h.str("prim");
                    hash_shape(h, &shape);
                    let m = inv.0.matrix3;
                    for v in [m.x_axis, m.y_axis, m.z_axis, inv.0.translation] {
                        h.f64(v.x).f64(v.y).f64(v.z);
                    }
                    h.f64(scale);
                }
                Op::Min(a, b) => {
                    h.str("min").u32(a.0).u32(b.0);
                }
                Op::Max(a, b) => {
                    h.str("max").u32(a.0).u32(b.0);
                }
                Op::Sub(a, b) => {
                    h.str("sub").u32(a.0).u32(b.0);
                }
                Op::SMin(a, b, k) => {
                    h.str("smin").u32(a.0).u32(b.0).f64(k);
                }
                Op::SMax(a, b, k) => {
                    h.str("smax").u32(a.0).u32(b.0).f64(k);
                }
                Op::Offset(a, d) => {
                    h.str("offset").u32(a.0).f64(d);
                }
                Op::Shell(a, t) => {
                    h.str("shell").u32(a.0).f64(t);
                }
                Op::Neg(a) => {
                    h.str("neg").u32(a.0);
                }
            }
        }
        h.usize(self.colors.len());
        for (id, c) in &self.colors {
            h.u32(id.0).f64(c.r).f64(c.g).f64(c.b);
        }
    }
}

fn hash_shape(h: &mut Hasher, s: &Shape) {
    let v3 = |h: &mut Hasher, v: &V3| {
        h.f64(v.x).f64(v.y).f64(v.z);
    };
    match *s {
        Shape::Sphere { r } => {
            h.str("sphere").f64(r);
        }
        Shape::Box { half, round } => {
            h.str("box");
            v3(h, &half);
            h.f64(round);
        }
        Shape::Segment { a, b, ra, rb } => {
            h.str("segment");
            v3(h, &a);
            v3(h, &b);
            h.f64(ra).f64(rb);
        }
        Shape::ConeY { r0, r1, h: hh } => {
            h.str("cone").f64(r0).f64(r1).f64(hh);
        }
        Shape::Torus { major, minor } => {
            h.str("torus").f64(major).f64(minor);
        }
        Shape::PlaneY => {
            h.str("plane");
        }
    }
}

#[inline]
fn apply(op: &Op, p: V3, regs: &[f64]) -> f64 {
    match *op {
        Op::Prim { shape, inv, scale } => shape.eval(inv.point(p)) * scale,
        Op::Min(a, b) => regs[a.index()].min(regs[b.index()]),
        Op::Max(a, b) => regs[a.index()].max(regs[b.index()]),
        Op::Sub(a, b) => regs[a.index()].max(-regs[b.index()]),
        Op::SMin(a, b, k) => smin(regs[a.index()], regs[b.index()], k),
        Op::SMax(a, b, k) => smax(regs[a.index()], regs[b.index()], k),
        Op::Offset(a, d) => regs[a.index()] - d,
        Op::Shell(a, t) => regs[a.index()].abs() - t,
        Op::Neg(a) => -regs[a.index()],
    }
}

/// Aplica uma binária sobre duas linhas de registrador.
///
/// As três fatias não podem se sobrepor do ponto de vista do compilador, então
/// a cópia intermediária é o preço de manter o laço vetorizável sem `unsafe`.
#[inline]
fn binary(regs: &mut [f64], base: usize, a: Id, b: Id, n: usize, f: impl Fn(f64, f64) -> f64) {
    let (ab, bb) = (a.index() * n, b.index() * n);
    for k in 0..n {
        regs[base + k] = f(regs[ab + k], regs[bb + k]);
    }
}

#[inline]
fn unary(regs: &mut [f64], base: usize, a: Id, n: usize, f: impl Fn(f64) -> f64) {
    let ab = a.index() * n;
    for k in 0..n {
        regs[base + k] = f(regs[ab + k]);
    }
}

/// Monta uma [`Tape`]. Cada método devolve o [`Id`] do valor produzido.
#[derive(Debug, Default)]
pub struct TapeBuilder {
    ops: Vec<Op>,
    colors: Vec<(Id, Srgb)>,
}

impl TapeBuilder {
    pub fn new() -> TapeBuilder {
        TapeBuilder::default()
    }

    fn push(&mut self, op: Op) -> Id {
        self.ops.push(op);
        Id(self.ops.len() as u32 - 1)
    }

    /// Primitiva com transformação rígida (sem escala).
    fn rigid(&mut self, shape: Shape, place: Xform) -> Id {
        self.push(Op::Prim {
            shape,
            inv: place.inverse(),
            scale: 1.0,
        })
    }

    pub fn sphere(&mut self, center: V3, r: f64) -> Id {
        self.rigid(Shape::Sphere { r }, Xform::translate(center))
    }

    /// Elipsoide como esfera unitária com escala não uniforme.
    ///
    /// Não usa a aproximação analítica conhecida de propósito: ela excede
    /// 1-Lipschitz em formas alongadas, e a poda por bola depende dessa
    /// propriedade. Aqui o resultado é um limite inferior seguro da distância.
    pub fn ellipsoid(&mut self, center: V3, radii: V3) -> Id {
        let r = V3::new(radii.x.abs().max(1e-9), radii.y.abs().max(1e-9), radii.z.abs().max(1e-9));
        let place = Xform::scale(r).then(Xform::translate(center));
        let scale = r.x.min(r.y).min(r.z);
        self.push(Op::Prim {
            shape: Shape::Sphere { r: 1.0 },
            inv: place.inverse(),
            scale,
        })
    }

    pub fn cube(&mut self, center: V3, half: V3, round: f64) -> Id {
        self.rigid(Shape::Box { half, round }, Xform::translate(center))
    }

    /// Caixa girada: `rotation` é aplicada antes da translação.
    pub fn cube_at(&mut self, place: Xform, half: V3, round: f64) -> Id {
        self.rigid(Shape::Box { half, round }, place)
    }

    /// Cápsula entre dois pontos.
    pub fn capsule(&mut self, a: V3, b: V3, r: f64) -> Id {
        self.rigid(Shape::Segment { a, b, ra: r, rb: r }, Xform::IDENTITY)
    }

    /// Cápsula de raio variável: a primitiva de membro que afina.
    pub fn tapered(&mut self, a: V3, b: V3, ra: f64, rb: f64) -> Id {
        self.rigid(Shape::Segment { a, b, ra, rb }, Xform::IDENTITY)
    }

    pub fn cone(&mut self, center: V3, r0: f64, r1: f64, height: f64) -> Id {
        self.rigid(
            Shape::ConeY {
                r0,
                r1,
                h: height * 0.5,
            },
            Xform::translate(center),
        )
    }

    pub fn torus(&mut self, center: V3, major: f64, minor: f64) -> Id {
        self.rigid(Shape::Torus { major, minor }, Xform::translate(center))
    }

    /// Semiespaço `y ≤ value`.
    pub fn below_y(&mut self, value: f64) -> Id {
        self.rigid(Shape::PlaneY, Xform::translate(V3::new(0.0, value, 0.0)))
    }

    pub fn union(&mut self, a: Id, b: Id) -> Id {
        self.push(Op::Min(a, b))
    }
    pub fn intersect(&mut self, a: Id, b: Id) -> Id {
        self.push(Op::Max(a, b))
    }
    pub fn cut(&mut self, a: Id, b: Id) -> Id {
        self.push(Op::Sub(a, b))
    }
    pub fn smooth_union(&mut self, a: Id, b: Id, k: f64) -> Id {
        self.push(Op::SMin(a, b, k))
    }
    pub fn smooth_intersect(&mut self, a: Id, b: Id, k: f64) -> Id {
        self.push(Op::SMax(a, b, k))
    }
    pub fn offset(&mut self, a: Id, d: f64) -> Id {
        self.push(Op::Offset(a, d))
    }
    pub fn shell(&mut self, a: Id, t: f64) -> Id {
        self.push(Op::Shell(a, t))
    }
    pub fn negate(&mut self, a: Id) -> Id {
        self.push(Op::Neg(a))
    }

    /// Une uma lista. Lista vazia devolve `None`.
    pub fn union_all(&mut self, ids: &[Id]) -> Option<Id> {
        let mut it = ids.iter().copied();
        let first = it.next()?;
        Some(it.fold(first, |acc, id| self.union(acc, id)))
    }

    /// Une suavemente uma lista, com o mesmo raio de fusão.
    ///
    /// `k` manda na leitura da forma: 0,03 a 0,05 deixa pescoço e cintura
    /// visíveis; acima de 0,06 tudo derrete num volume só.
    pub fn smooth_union_all(&mut self, ids: &[Id], k: f64) -> Option<Id> {
        let mut it = ids.iter().copied();
        let first = it.next()?;
        Some(it.fold(first, |acc, id| self.smooth_union(acc, id, k)))
    }

    /// Marca uma primitiva com cor. Ignorado em instrução que não é primitiva.
    pub fn paint(&mut self, id: Id, color: Srgb) -> Id {
        if matches!(self.ops.get(id.index()), Some(Op::Prim { .. })) {
            self.colors.retain(|(i, _)| *i != id);
            self.colors.push((id, color));
        }
        id
    }

    /// Fecha a tape numa raiz, derivando a caixa envolvente.
    pub fn build(self, root: Id) -> Tape {
        let bounds = derive_bounds(&self.ops, root);
        Tape {
            ops: self.ops,
            root,
            colors: self.colors,
            bounds,
        }
    }
}

/// Caixa de cada instrução, combinada pelas regras das operações.
fn derive_bounds(ops: &[Op], root: Id) -> Aabb {
    let mut b: Vec<Aabb> = Vec::with_capacity(ops.len());
    for op in ops {
        let v = match *op {
            Op::Prim { shape, inv, .. } => shape.bounds().transformed(&inv.inverse()),
            Op::Min(a, b2) => b[a.index()].union(b[b2.index()]),
            // Interseção que não se toca é vazia, e uma caixa vazia faz o
            // malhador devolver malha vazia em vez de varrer o espaço inteiro.
            Op::Max(a, b2) => intersect(b[a.index()], b[b2.index()])
                .unwrap_or(Aabb::new(V3::ZERO, V3::ZERO)),
            // Subtrair não pode crescer além do que estava lá.
            Op::Sub(a, _) => b[a.index()],
            // A mistura suave estufa para fora até o raio de fusão.
            Op::SMin(a, b2, k) => b[a.index()].union(b[b2.index()]).padded(k.abs()),
            Op::SMax(a, b2, k) => intersect(b[a.index()], b[b2.index()])
                .unwrap_or(Aabb::new(V3::ZERO, V3::ZERO))
                .padded(k.abs()),
            Op::Offset(a, d) => b[a.index()].padded(d.max(0.0)),
            Op::Shell(a, t) => b[a.index()].padded(t.abs()),
            // Inverter dentro e fora torna a forma ilimitada.
            Op::Neg(_) => unbounded(),
        };
        b.push(v);
    }
    b.get(root.index()).copied().unwrap_or(Aabb::EMPTY)
}
