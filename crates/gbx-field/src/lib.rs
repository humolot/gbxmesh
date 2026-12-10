//! Campos de distância compilados, malhados em banda estreita.
//!
//! # O que este crate conserta
//!
//! A forma ingênua de um campo de distância em Rust é `Rc<dyn Fn(V3) -> f64>`,
//! com cada união e cada mistura embrulhando os filhos em outra closure. Avaliar
//! um ponto atravessa a árvore inteira com **uma chamada virtual por nó**. Pior:
//! a malhagem ingênua amostra a grade densa completa, e num humano a 1 cm isso
//! são milhões de amostras para uma superfície que ocupa cerca de 2% do volume.
//!
//! Aqui o campo é compilado numa [`Tape`]: um vetor plano de instruções em forma
//! SSA, avaliado por um laço sem despacho dinâmico. E a malhagem é esparsa:
//! blocos cujo interior não pode conter superfície são descartados sem serem
//! tocados, pela propriedade de Lipschitz descrita em [`shape`].
//!
//! # Dois malhadores, de propósito
//!
//! - [`mesh::reference`] é a grade densa com surface nets. É óbvio de ler e
//!   serve de verdade: toda otimização é comparada contra ele.
//! - [`mesh::mesh`] é o rápido: banda estreita, `rayon` e dual contouring com
//!   QEF, que preserva quina viva.
//!
//! Ter os dois não é desperdício. Sem o lento não há com o que comparar, e uma
//! otimização de malhagem erra de formas que teste de unidade não pega — a
//! comparação é por IoU de silhueta, em [`silhouette`].
//!
//! # Sem `std::simd`
//!
//! `std::simd` é instável e este motor compila em Rust estável. A vetorização
//! vem da forma dos dados: [`Tape::eval_batch`] avalia um lote de pontos com os
//! registradores em vetores paralelos, o que o LLVM vetoriza sozinho. É menos
//! controle e nenhuma dependência nova.

pub mod mesh;
pub mod shape;
pub mod silhouette;
pub mod tape;

pub use mesh::{mesh, reference, MeshOptions, MeshStats};
pub use shape::Shape;
pub use silhouette::{iou, Silhouette};
pub use tape::{Op, Tape, TapeBuilder};
