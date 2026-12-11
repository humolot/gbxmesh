//! Da planta para a malha.

use crate::{City, CityReport, Rect, Rng};
use gbx_core::math::{V3, Xform};
use gbx_mesh::{prims, Mesh};

/// Uma caixa apoiada no chão, com a base no retângulo dado.
fn caixa(r: &Rect, y0: f64, h: f64, cor: gbx_core::Srgb) -> Mesh {
    prims::cube(r.w(), h, r.d(), cor)
        .transformed(&Xform::translate(V3::new(r.cx(), y0 + h * 0.5, r.cz())))
}

/// Gera a cidade inteira.
///
/// O chão é a própria rua: asfalto por baixo de tudo, e cada quadra é uma laje
/// de calçada levantada alguns centímetros. É mais barato que modelar rua por
/// rua e dá a mesma leitura — a rua é o que sobra entre as quadras, que é o
/// que ela é de verdade.
pub fn build(c: &City) -> (Mesh, CityReport) {
    let (blocks, _roads, report) = c.plan();
    let p = c.palette;
    let mut partes: Vec<Mesh> = Vec::new();

    // Asfalto.
    partes.push(
        prims::cube(c.width, 0.3, c.depth, p.road)
            .transformed(&Xform::translate(V3::new(0.0, -0.15, 0.0))),
    );

    // A cor da parede alterna por prédio, não por quadra: uma quadra inteira
    // da mesma cor vira bloco único visto de cima.
    let mut rng = Rng::new(c.seed.wrapping_mul(0xD6E8_FEB8_6659_FD93) | 1);
    let calcada = 0.14;

    for b in &blocks {
        partes.push(caixa(&b.rect, 0.0, calcada, p.pavement));
        for lot in &b.lots {
            let Some(f) = lot.footprint else { continue };
            let cor = if rng.f64() < 0.5 { p.wall_a } else { p.wall_b };
            match lot.setback {
                None => {
                    partes.push(caixa(&f, calcada, lot.height, cor));
                    partes.push(caixa(&f, calcada + lot.height, 0.35, p.roof));
                }
                Some((altura, fracao)) => {
                    // Base larga até `altura`, torre estreita acima.
                    partes.push(caixa(&f, calcada, altura, cor));
                    partes.push(caixa(&f, calcada + altura, 0.3, p.roof));
                    let margem = f.w().min(f.d()) * (1.0 - fracao) * 0.5;
                    if let Some(t) = f.inset(margem) {
                        let resto = (lot.height - altura).max(c.floor);
                        partes.push(caixa(&t, calcada + altura + 0.3, resto, cor));
                        partes.push(caixa(&t, calcada + altura + 0.3 + resto, 0.3, p.roof));
                    }
                }
            }
        }
    }

    (Mesh::join(partes.iter()), report)
}
