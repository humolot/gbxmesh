//! O caminho.

use gbx_core::V3;

/// Um caminho no espaço.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub points: Vec<V3>,
    /// Fecha o laço: o último ponto liga no primeiro.
    pub closed: bool,
}

impl Curve {
    pub fn new(points: Vec<V3>) -> Curve {
        Curve {
            points,
            closed: false,
        }
    }
    pub fn closed(mut self) -> Curve {
        self.closed = true;
        self
    }
    pub fn len(&self) -> usize {
        self.points.len()
    }
    pub fn is_empty(&self) -> bool {
        self.points.len() < 2
    }

    /// Comprimento acumulado em cada ponto.
    pub fn arc_lengths(&self) -> Vec<f64> {
        let mut out = Vec::with_capacity(self.points.len());
        let mut acc = 0.0;
        for (i, p) in self.points.iter().enumerate() {
            if i > 0 {
                acc += (*p - self.points[i - 1]).length();
            }
            out.push(acc);
        }
        out
    }

    pub fn length(&self) -> f64 {
        self.arc_lengths().last().copied().unwrap_or(0.0)
    }
}

/// Suaviza por Catmull-Rom, com `per_segment` pontos novos entre cada par.
///
/// Catmull-Rom e não Bézier porque a curva PASSA pelos pontos dados. Quem
/// escreve `at 0,1,0` quer a curva ali, não quer um ponto de controle que a
/// puxa de longe — e explicar a diferença no meio de um modelo é pedir que a
/// pessoa aprenda uma coisa que ela não pediu.
///
/// A tensão padrão é a centrípeta (alpha = 0,5), que é a que não dá laço nem
/// ultrapassagem quando dois pontos ficam muito perto um do outro.
pub fn catmull_rom(points: &[V3], per_segment: usize, closed: bool) -> Vec<V3> {
    let n = points.len();
    if n < 2 || per_segment == 0 {
        return points.to_vec();
    }
    let ponto = |i: isize| -> V3 {
        if closed {
            points[i.rem_euclid(n as isize) as usize]
        } else {
            points[i.clamp(0, n as isize - 1) as usize]
        }
    };
    // Parametrização centrípeta: t cresce com a raiz da distância.
    let knot = |a: V3, b: V3, t: f64| -> f64 { t + (b - a).length().powf(0.5).max(1e-9) };

    let ultimo = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(ultimo * per_segment + 1);
    for i in 0..ultimo {
        let (p0, p1, p2, p3) = (
            ponto(i as isize - 1),
            ponto(i as isize),
            ponto(i as isize + 1),
            ponto(i as isize + 2),
        );
        let t0 = 0.0;
        let t1 = knot(p0, p1, t0);
        let t2 = knot(p1, p2, t1);
        let t3 = knot(p2, p3, t2);
        for k in 0..per_segment {
            let u = k as f64 / per_segment as f64;
            let t = t1 + (t2 - t1) * u;
            let seguro = |a: f64, b: f64| if (b - a).abs() < 1e-12 { 1.0 } else { b - a };
            let a1 = p0 * ((t1 - t) / seguro(t0, t1)) + p1 * ((t - t0) / seguro(t0, t1));
            let a2 = p1 * ((t2 - t) / seguro(t1, t2)) + p2 * ((t - t1) / seguro(t1, t2));
            let a3 = p2 * ((t3 - t) / seguro(t2, t3)) + p3 * ((t - t2) / seguro(t2, t3));
            let b1 = a1 * ((t2 - t) / seguro(t0, t2)) + a2 * ((t - t0) / seguro(t0, t2));
            let b2 = a2 * ((t3 - t) / seguro(t1, t3)) + a3 * ((t - t1) / seguro(t1, t3));
            out.push(b1 * ((t2 - t) / seguro(t1, t2)) + b2 * ((t - t1) / seguro(t1, t2)));
        }
    }
    if !closed {
        out.push(points[n - 1]);
    }
    out
}

/// Reamostra o caminho em `n` pontos igualmente espaçados em COMPRIMENTO.
///
/// Sem isso, um caminho com pontos apertados num trecho e largos noutro dá
/// anéis apertados num lado e esticados no outro, e a textura e a iluminação
/// denunciam.
pub fn resample(points: &[V3], n: usize) -> Vec<V3> {
    if points.len() < 2 || n < 2 {
        return points.to_vec();
    }
    let c = Curve::new(points.to_vec());
    let s = c.arc_lengths();
    let total = s[s.len() - 1];
    if total <= 0.0 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(n);
    let mut j = 0usize;
    for i in 0..n {
        let alvo = total * i as f64 / (n - 1) as f64;
        while j + 2 < points.len() && s[j + 1] < alvo {
            j += 1;
        }
        let span = (s[j + 1] - s[j]).max(1e-12);
        let f = ((alvo - s[j]) / span).clamp(0.0, 1.0);
        out.push(points[j] + (points[j + 1] - points[j]) * f);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catmull_rom_passes_through_the_given_points() {
        let pts = vec![
            V3::new(0.0, 0.0, 0.0),
            V3::new(1.0, 0.5, 0.0),
            V3::new(2.0, 0.0, 0.5),
            V3::new(3.0, 1.0, 0.0),
        ];
        let suave = catmull_rom(&pts, 8, false);
        assert_eq!(suave.len(), 3 * 8 + 1);
        // Cada ponto dado tem de aparecer na saída.
        for p in &pts {
            assert!(
                suave.iter().any(|q| (*q - *p).length() < 1e-9),
                "a curva não passou por {p:?}"
            );
        }
        // E as pontas são as pontas.
        assert!((suave[0] - pts[0]).length() < 1e-12);
        assert!((suave[suave.len() - 1] - pts[3]).length() < 1e-12);
    }

    /// Centrípeta não dá laço: o teste é dois pontos quase juntos no meio, que
    /// é onde a parametrização uniforme ultrapassa.
    #[test]
    fn close_points_do_not_make_a_loop() {
        let pts = vec![
            V3::new(0.0, 0.0, 0.0),
            V3::new(1.0, 0.0, 0.0),
            V3::new(1.02, 0.0, 0.0),
            V3::new(2.0, 0.0, 0.0),
        ];
        let suave = catmull_rom(&pts, 12, false);
        // Monotônico em x: laço faria voltar.
        for par in suave.windows(2) {
            assert!(
                par[1].x >= par[0].x - 1e-9,
                "voltou: {:?} depois de {:?}",
                par[1],
                par[0]
            );
        }
    }

    #[test]
    fn resampling_spaces_the_points_evenly() {
        // Pontos apertados no começo, largos no fim.
        let pts = vec![
            V3::new(0.0, 0.0, 0.0),
            V3::new(0.1, 0.0, 0.0),
            V3::new(0.2, 0.0, 0.0),
            V3::new(3.0, 0.0, 0.0),
        ];
        let r = resample(&pts, 11);
        assert_eq!(r.len(), 11);
        let d: Vec<f64> = r.windows(2).map(|p| (p[1] - p[0]).length()).collect();
        let lo = d.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = d.iter().cloned().fold(0.0f64, f64::max);
        assert!((hi - lo).abs() < 1e-9, "espaçamento {lo} a {hi}");
    }

    #[test]
    fn a_closed_curve_wraps_around() {
        let pts = vec![
            V3::new(1.0, 0.0, 0.0),
            V3::new(0.0, 0.0, 1.0),
            V3::new(-1.0, 0.0, 0.0),
            V3::new(0.0, 0.0, -1.0),
        ];
        let aberta = catmull_rom(&pts, 6, false);
        let fechada = catmull_rom(&pts, 6, true);
        assert_eq!(fechada.len(), 4 * 6, "a fechada não repete o primeiro");
        assert!(fechada.len() > aberta.len() - 6);
        // Todos os pontos ficam perto do círculo unitário.
        for p in &fechada {
            let r = (p.x * p.x + p.z * p.z).sqrt();
            assert!((0.68..1.02).contains(&r), "raio {r} em {p:?}");
        }
    }
}
