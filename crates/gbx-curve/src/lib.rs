//! Curvas e varredura: perfil levado ao longo de um caminho.
//!
//! O `tube` do núcleo já leva um CÍRCULO por uma polilinha, e isso resolve
//! cano e corda. O que ele não faz é o resto: perfil que não é círculo, perfil
//! que muda de tamanho ao longo do caminho, torção, e caminho suave escrito
//! com poucos pontos.
//!
//! Essas quatro coisas juntas são o que fazem chifre, trilho, cipó, galho,
//! moldura e tentáculo — formas que hoje só saem empilhando primitivas e
//! ficando com costura em cada junta.
//!
//! **Os quadros são de transporte paralelo**, não de Frenet. O quadro de
//! Frenet usa a segunda derivada e dá meia-volta num ponto de inflexão: uma
//! fita varrida com ele vira do avesso no meio do caminho, sem que a curva
//! tenha feito nada de estranho. O transporte paralelo carrega a normal
//! anterior projetada no plano novo, e só torce o quanto a curva torce.

pub mod curve;
pub mod sweep;

pub use curve::{catmull_rom, resample, Curve};
pub use sweep::{loft, sweep, Profile, SweepOptions};
