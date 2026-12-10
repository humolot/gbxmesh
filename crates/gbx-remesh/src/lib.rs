//! Preparar a malha para sair: orçamento de triângulos, níveis de detalhe,
//! desvio medido e proxy de colisão.
//!
//! # O que esta etapa conserta
//!
//! Um malhador entrega a malha que a resolução pediu, não a que o destino
//! aceita. Um personagem orgânico a 1 cm sai com dezenas de milhares de
//! triângulos; o mesmo personagem num jogo precisa caber num orçamento, ter
//! versões mais baratas para longe da câmera e um colisor que não seja a malha
//! visual. Nada disso é otimização posterior: é o que separa "uma malha" de "um
//! asset".
//!
//! # A regra que vale para tudo aqui
//!
//! **Nenhuma redução acontece em silêncio.** Toda função devolve o que fez: o
//! orçamento pedido, o resultado, quantos colapsos foram recusados e por quê, e
//! o desvio medido em metros. Baixar o orçamento sem avisar, ou dizer que foi
//! atingido quando a topologia não permitiu, são as duas piores saídas
//! possíveis — e as mais tentadoras.

pub mod collision;
pub mod decimate;
pub mod deviation;
pub mod lod;

pub use collision::{collision, Collision, CollisionReport};
pub use decimate::{decimate, decimate_parts, DecimateOptions, DecimateReport, PartBudget};
pub use deviation::{measure, Bvh, Deviation, Hit};
pub use lod::{chain, Level, LodOptions};
