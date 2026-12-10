//! Renderizador CPU determinístico: os olhos do agente.
//!
//! # O que este crate resolve
//!
//! Um agente não vê o modelo. Ele escreve geometria, e sem imagem de volta o
//! ciclo de crítica não existe — ele fica adivinhando se a silhueta ficou certa.
//! Este crate é a metade que faltava: render fora de tela, determinístico, com
//! escala e cotas desenhadas na própria imagem.
//!
//! # Por que CPU, e por que não GPU nesta fase
//!
//! O caminho CPU é a **verdade**: mesma entrada, mesmos bytes de PNG, em
//! qualquer máquina e em integração contínua sem placa de vídeo. É isso que
//! permite comparar duas revisões e atribuir a diferença ao modelo.
//!
//! Um caminho GPU com `wgpu` daria PBR, sombra suave e mapeamento de tom — e
//! custaria cerca de oitenta dependências novas e um conjunto de shaders cuja
//! saída eu não tenho como verificar visualmente neste ambiente. Ficou fora
//! desta fase por isso, e não por falta de utilidade. O que foi feito no lugar
//! rende mais pelo mesmo esforço: **oclusão de ambiente e sombra por traçado de
//! raio contra a geometria**, com o BVH que já existia para medir desvio. Não
//! depende da câmera, não tem ruído, e não trouxe nenhuma dependência.
//!
//! # Orçamento de token é um requisito, não um detalhe
//!
//! Uma ferramenta que devolve imagem gasta contexto do agente. Quatro PNG de
//! 840×840 custam cerca de 3.800 tokens; uma tira de quatro painéis de 512×512
//! custa cerca de 1.400 e compara melhor. [`sheet::approx_tokens`] deixa a conta
//! explícita, e a folha de contato é o formato padrão por causa dela.

pub mod image;
pub mod raster;
pub mod sheet;

pub use image::Image;
pub use raster::{render, Camera, RenderOptions, Style, NAMED};
pub use sheet::{
    approx_tokens, diff, mask, overlay, sheet, shared_frame, turntable, zoom_part, DEFAULT_VIEWS,
};
