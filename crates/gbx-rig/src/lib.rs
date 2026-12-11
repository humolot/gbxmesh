//! Esqueleto, pesos e deformação.
//!
//! Até aqui o motor fazia geometria parada. Uma peça podia ter pivô e pai, o
//! que basta para braço de robô: hierarquia RÍGIDA, cada parte inteira girando
//! em torno de um ponto. Isso não serve para criatura — num cotovelo rígido a
//! malha abre uma fenda, e nenhuma quantidade de ajuste no pivô fecha.
//!
//! Skinning resolve isso ligando cada VÉRTICE a vários ossos com peso. O
//! cotovelo passa a dobrar porque os vértices perto dele são puxados pelos
//! dois lados ao mesmo tempo.
//!
//! **Pose de bind só com translação.** Cada osso guarda a cabeça e a ponta no
//! espaço do modelo, e a transformação local dele é a translação de uma cabeça
//! à outra — sem rotação nem escala. É o que faz uma rotação aplicada num osso
//! girar em torno da cabeça dele, que é o que todo mundo espera. O preço é não
//! haver "roll" de osso: a orientação de rolagem que alguns motores leem não
//! existe aqui, e isso está declarado em vez de escondido.

pub mod bind;
pub mod gltf;
pub mod skeleton;

pub use bind::{bind, measure_pose, pose_mesh, PoseReport, BindOptions, BindReport, Skin, MAX_INFLUENCES};
pub use gltf::{skin_data, Clip};
pub use skeleton::{bone_name, humanoid, humanoid_named, skin_matrices, Bone, Naming, Side, Joint, Pose, Skeleton};
