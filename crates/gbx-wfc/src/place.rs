//! Da grade resolvida para a cena: onde cada peça vai e virada para onde.

use crate::{Cell, Grid};
use gbx_core::math::{Axis, V3, Xform};

/// Onde uma peça entra na cena.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Posta {
    /// Índice da peça na lista declarada — e, no grafo, da malha de entrada.
    pub tile: usize,
    pub xform: Xform,
}

/// Converte células em transformações.
///
/// A grade é centrada na origem como toda primitiva do motor: um kit de 20×20
/// nasce em torno de 0,0 e não no canto, senão todo modelo que o use precisa
/// de um `move` corretivo que ninguém lembra de pôr.
///
/// A peça é girada em torno do PRÓPRIO centro antes de ir para a célula. Girar
/// depois de transladar jogaria a peça para longe, e o erro só apareceria nas
/// rotações diferentes de zero — o tipo de bug que passa no teste simétrico.
pub fn postas(g: &Grid, cells: &[Cell]) -> Vec<Posta> {
    let (w, d) = (g.width.max(1) as f64, g.depth.max(1) as f64);
    let c = g.cell;
    cells
        .iter()
        .map(|cel| {
            let x = (cel.x as f64 - (w - 1.0) * 0.5) * c;
            let z = (cel.z as f64 - (d - 1.0) * 0.5) * c;
            let giro = Xform::rotate(Axis::Y, cel.turns as f64 * 90.0);
            Posta {
                tile: cel.tile,
                xform: giro.then(Xform::translate(V3::new(x, 0.0, z))),
            }
        })
        .collect()
}
