//! Mínimos quadrados esparsos, por gradiente conjugado.
//!
//! # Por que escrever isto em vez de usar uma biblioteca
//!
//! O sistema do LSCM é esparso, retangular e mal condicionado perto de
//! triângulo degenerado. Uma biblioteca de álgebra densa resolveria o problema
//! errado — uma malha de dez mil vértices daria uma matriz de vinte mil por
//! vinte mil — e uma biblioteca esparsa completa traria um grafo de
//! dependências desproporcional para o que são cem linhas de gradiente
//! conjugado sobre as equações normais.
//!
//! # A armadilha das equações normais
//!
//! Resolver `AᵀA x = Aᵀb` eleva o número de condição ao quadrado: um sistema
//! que já é delicado vira intratável. O remédio aqui é não formar `AᵀA`
//! explicitamente — o gradiente conjugado só precisa do produto
//! `AᵀA · v`, que é `Aᵀ(A·v)`, duas multiplicações esparsas. Mais a
//! regularização de Tikhonov, que garante positividade definida mesmo quando a
//! malha tem triângulo quase degenerado.

/// Matriz esparsa em linhas comprimidas.
#[derive(Clone, Debug, Default)]
pub struct Sparse {
    rows: usize,
    cols: usize,
    /// Início de cada linha em `indices` e `values`.
    starts: Vec<usize>,
    indices: Vec<u32>,
    values: Vec<f64>,
    /// Linha em construção, antes de `finish_row`.
    pending: Vec<(u32, f64)>,
}

impl Sparse {
    pub fn new(cols: usize) -> Sparse {
        Sparse {
            rows: 0,
            cols,
            starts: vec![0],
            indices: Vec::new(),
            values: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Acrescenta um termo à linha em construção. Coluna fora da faixa é
    /// ignorada: é assim que uma variável fixada some do sistema.
    pub fn push(&mut self, col: usize, value: f64) {
        if col < self.cols && value != 0.0 && value.is_finite() {
            self.pending.push((col as u32, value));
        }
    }

    /// Fecha a linha em construção.
    pub fn finish_row(&mut self) {
        // Soma coeficientes repetidos: o montador do LSCM escreve o mesmo
        // vértice mais de uma vez quando um triângulo o repete.
        self.pending.sort_unstable_by_key(|(c, _)| *c);
        let mut last: Option<u32> = None;
        for (c, v) in self.pending.drain(..) {
            if last == Some(c) {
                *self.values.last_mut().expect("there is a last one") += v;
            } else {
                self.indices.push(c);
                self.values.push(v);
                last = Some(c);
            }
        }
        self.rows += 1;
        self.starts.push(self.indices.len());
    }

    pub fn rows(&self) -> usize {
        self.rows
    }
    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn nonzeros(&self) -> usize {
        self.values.len()
    }

    /// `out = A · x`.
    pub fn mul(&self, x: &[f64], out: &mut [f64]) {
        for r in 0..self.rows {
            let (a, b) = (self.starts[r], self.starts[r + 1]);
            let mut sum = 0.0;
            for k in a..b {
                sum += self.values[k] * x[self.indices[k] as usize];
            }
            out[r] = sum;
        }
    }

    /// `out = Aᵀ · y`.
    pub fn mul_transpose(&self, y: &[f64], out: &mut [f64]) {
        out.iter_mut().for_each(|v| *v = 0.0);
        for r in 0..self.rows {
            let (a, b) = (self.starts[r], self.starts[r + 1]);
            let yr = y[r];
            if yr == 0.0 {
                continue;
            }
            for k in a..b {
                out[self.indices[k] as usize] += self.values[k] * yr;
            }
        }
    }
}

/// O que a solução custou.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveReport {
    pub iterations: usize,
    /// Norma do resíduo das equações normais ao parar.
    pub residual: f64,
    /// Verdadeiro quando convergiu dentro da tolerância, em vez de esgotar as
    /// iterações. Esgotar não é erro: a solução parcial costuma servir, e o
    /// relatório diz que foi isso que aconteceu.
    pub converged: bool,
}

/// Resolve `min |A x − b|²` com regularização `λ|x|²`.
///
/// `lambda` pequeno não muda a solução de um sistema bem posto e salva um mal
/// posto de devolver infinito.
pub fn least_squares(
    a: &Sparse,
    b: &[f64],
    lambda: f64,
    max_iterations: usize,
    tolerance: f64,
) -> (Vec<f64>, SolveReport) {
    let n = a.cols();
    let mut x = vec![0.0; n];
    if n == 0 || a.rows() == 0 {
        return (
            x,
            SolveReport {
                iterations: 0,
                residual: 0.0,
                converged: true,
            },
        );
    }
    let mut scratch_r = vec![0.0; a.rows()];

    // r = Aᵀb − (AᵀA + λI)x, com x = 0: r = Aᵀb.
    let mut r = vec![0.0; n];
    a.mul_transpose(b, &mut r);
    let mut p = r.clone();
    let mut rs = dot(&r, &r);
    let target = (rs.sqrt() * tolerance).max(1e-14);
    let mut ap = vec![0.0; n];

    let mut iterations = 0;
    let mut converged = rs.sqrt() <= target;
    while iterations < max_iterations && !converged {
        // ap = (AᵀA + λI) p, sem jamais formar AᵀA.
        a.mul(&p, &mut scratch_r);
        a.mul_transpose(&scratch_r, &mut ap);
        for i in 0..n {
            ap[i] += lambda * p[i];
        }
        let denom = dot(&p, &ap);
        if !denom.is_finite() || denom.abs() < 1e-300 {
            break;
        }
        let alpha = rs / denom;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let rs_new = dot(&r, &r);
        if !rs_new.is_finite() {
            break;
        }
        let beta = rs_new / rs;
        for i in 0..n {
            p[i] = r[i] + beta * p[i];
        }
        rs = rs_new;
        iterations += 1;
        converged = rs.sqrt() <= target;
    }
    if !x.iter().all(|v| v.is_finite()) {
        x.iter_mut().for_each(|v| *v = 0.0);
    }
    (
        x,
        SolveReport {
            iterations,
            residual: rs.sqrt(),
            converged,
        },
    )
}

#[inline]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monta uma matriz densa pequena como esparsa.
    fn from_rows(rows: &[&[f64]], cols: usize) -> Sparse {
        let mut a = Sparse::new(cols);
        for r in rows {
            for (c, v) in r.iter().enumerate() {
                a.push(c, *v);
            }
            a.finish_row();
        }
        a
    }

    #[test]
    fn solves_a_square_system_exactly() {
        // 2x + y = 5 ; x + 3y = 10  ->  x = 1, y = 3
        let a = from_rows(&[&[2.0, 1.0], &[1.0, 3.0]], 2);
        let (x, r) = least_squares(&a, &[5.0, 10.0], 0.0, 200, 1e-12);
        assert!((x[0] - 1.0).abs() < 1e-8, "{x:?}");
        assert!((x[1] - 3.0).abs() < 1e-8, "{x:?}");
        assert!(r.converged, "{r:?}");
    }

    #[test]
    fn solves_an_overdetermined_system_in_the_least_squares_sense() {
        // Três pontos quase numa reta: a melhor reta passa pela média.
        let a = from_rows(&[&[1.0, 1.0], &[2.0, 1.0], &[3.0, 1.0]], 2);
        let (x, _) = least_squares(&a, &[2.0, 4.1, 5.9], 0.0, 300, 1e-12);
        assert!((x[0] - 1.95).abs() < 0.05, "inclinação {}", x[0]);
        assert!((x[1] - 0.1).abs() < 0.1, "intercepto {}", x[1]);
    }

    #[test]
    fn a_rank_deficient_system_does_not_blow_up() {
        // Duas colunas idênticas: sem regularização a solução é indeterminada.
        let a = from_rows(&[&[1.0, 1.0], &[1.0, 1.0]], 2);
        let (x, r) = least_squares(&a, &[2.0, 2.0], 1e-8, 200, 1e-10);
        assert!(x.iter().all(|v| v.is_finite()), "{x:?}");
        // A regularização escolhe a solução de menor norma: as duas iguais.
        assert!((x[0] - x[1]).abs() < 1e-6, "{x:?}");
        assert!((x[0] + x[1] - 2.0).abs() < 1e-4, "{x:?}");
        assert!(r.residual.is_finite());
    }

    #[test]
    fn repeated_coefficients_in_a_row_are_summed() {
        let mut a = Sparse::new(1);
        a.push(0, 2.0);
        a.push(0, 3.0);
        a.finish_row();
        assert_eq!(a.nonzeros(), 1, "a linha tem um coeficiente só");
        let mut out = vec![0.0; 1];
        a.mul(&[1.0], &mut out);
        assert_eq!(out[0], 5.0);
    }

    #[test]
    fn columns_outside_the_range_are_dropped() {
        // É assim que uma variável fixada some do sistema.
        let mut a = Sparse::new(2);
        a.push(0, 1.0);
        a.push(5, 9.0);
        a.finish_row();
        assert_eq!(a.nonzeros(), 1);
        // E coeficiente não finito também não entra.
        let mut a = Sparse::new(2);
        a.push(0, f64::NAN);
        a.push(1, f64::INFINITY);
        a.finish_row();
        assert_eq!(a.nonzeros(), 0);
    }

    #[test]
    fn transpose_matches_the_definition() {
        let a = from_rows(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]], 3);
        let mut y = vec![0.0; 3];
        a.mul_transpose(&[1.0, 1.0], &mut y);
        assert_eq!(y, vec![5.0, 7.0, 9.0]);
        let mut z = vec![0.0; 2];
        a.mul(&[1.0, 0.0, 0.0], &mut z);
        assert_eq!(z, vec![1.0, 4.0]);
    }

    #[test]
    fn empty_input_is_safe() {
        let a = Sparse::new(0);
        let (x, r) = least_squares(&a, &[], 0.0, 10, 1e-9);
        assert!(x.is_empty());
        assert!(r.converged);
        let a = Sparse::new(3);
        let (x, _) = least_squares(&a, &[], 0.0, 10, 1e-9);
        assert_eq!(x, vec![0.0; 3]);
    }

    #[test]
    fn convergence_is_reported_honestly() {
        // Sistema grande e mal condicionado com poucas iterações: não pode
        // dizer que convergiu.
        let n = 60;
        let mut a = Sparse::new(n);
        for i in 0..n {
            for j in 0..n {
                a.push(j, 1.0 / ((i + j + 1) as f64));
            }
            a.finish_row();
        }
        let b = vec![1.0; n];
        let (_, r) = least_squares(&a, &b, 0.0, 3, 1e-14);
        assert!(!r.converged, "três iterações não resolvem isto: {r:?}");
        assert_eq!(r.iterations, 3);
    }
}
