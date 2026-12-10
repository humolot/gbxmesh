//! Servidor MCP local do gbxmesh.
//!
//! # O que este crate resolve
//!
//! Um agente que escreve geometria precisa de duas coisas que texto não dá:
//! **ver** o que construiu e **medir** sem adivinhar. Um servidor que expõe
//! construir e inspecionar mas não devolve imagem deixa o agente dirigindo um
//! loop de crítica visual às cegas — e era exatamente o estado da arte que este
//! motor substitui.
//!
//! Aqui `render`, `sheet`, `zoom`, `turntable` e `diff` devolvem **conteúdo de
//! imagem do protocolo**, não um caminho de arquivo que o agente não consegue
//! abrir. E `list_api` devolve a linguagem como dado, o que elimina a classe de
//! erro mais comum: inventar função que não existe.
//!
//! # Segurança
//!
//! Leitura por padrão; só `build` escreve, e só com permissão explícita.
//! Caminho é relativo ao espaço de trabalho, recusa `..` e é conferido na forma
//! canônica.

pub mod base64;
pub mod reference;
pub mod server;
pub mod tools;

pub use server::{Server, PROTOCOL};
