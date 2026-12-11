//! Superfície C do gbxmesh: para Unreal, GDExtension, C#, e o que mais não
//! for Rust nem Python.
//!
//! A parte difícil de uma fronteira destas não é geometria. É posse de
//! memória e o que acontece quando algo dá errado do lado de cá. Três regras,
//! e elas valem para tudo que está aqui:
//!
//! 1. **Toda coisa devolvida tem exatamente uma função que a libera.**
//!    `gbx_model` sai por `gbx_model_free`; `gbx_buffer` por
//!    `gbx_buffer_free`. Não há meio-termo, não há `free` genérico, e nada
//!    aqui devolve memória que o chamador deva liberar com o `free` dele.
//!
//! 2. **Pânico não atravessa.** Um `panic!` cruzando a fronteira para C é
//!    comportamento indefinido, e indefinido no sentido ruim: às vezes
//!    funciona. Toda função pública embrulha o corpo em `catch_unwind` e
//!    devolve nulo ou zero.
//!
//! 3. **Erro não se perde.** Quem devolve nulo escreve o motivo, e
//!    `gbx_last_error` o entrega. Sem isso a única informação que chega do
//!    outro lado é "deu nulo", o que não ajuda ninguém a consertar um `.gbx`.
//!
//! O cabeçalho é `include/gbxmesh.h`, escrito à mão e conferido por teste.
//!
//! A biblioteca se chama `gbxmesh_c`, não `gbxmesh`, porque o módulo Python
//! precisa do nome `gbxmesh`: é ele que decide o nome da função de
//! inicialização que o interpretador procura. Com os dois iguais, as duas
//! bibliotecas se sobrescrevem na pasta de saída — em silêncio, e o segundo
//! `cargo build` decide qual sobra.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use gbx_graph::Cache;
use gbx_mesh::Mesh;

thread_local! {
    /// Última mensagem de erro desta thread.
    ///
    /// Por thread, não global: duas threads chamando o motor ao mesmo tempo
    /// sobrescreveriam a mensagem uma da outra, e o relato de erro viraria
    /// sorteio.
    static ERRO: RefCell<CString> = RefCell::new(CString::new("").unwrap());
}

fn guardar_erro(m: impl AsRef<str>) {
    let texto = m.as_ref().replace('\0', " ");
    ERRO.with(|e| {
        *e.borrow_mut() = CString::new(texto).unwrap_or_else(|_| CString::new("erro").unwrap())
    });
}

/// Embrulha um corpo que pode entrar em pânico.
fn protegido<T>(padrao: T, f: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            guardar_erro(
                "o motor entrou em pânico; isto é defeito do gbxmesh, não do seu arquivo",
            );
            padrao
        }
    }
}

/// Um modelo lido e avaliado.
pub struct GbxModel {
    mesh: Mesh,
    inspect: String,
    /// O GLB já montado, com textura, esqueleto e morphs.
    glb: Option<Vec<u8>>,
}

/// Um bloco de bytes de posse do chamador.
pub struct GbxBuffer {
    bytes: Vec<u8>,
}

/// Versão do motor, terminada em nulo. Não precisa ser liberada: é estática.
#[no_mangle]
pub extern "C" fn gbx_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

/// A última mensagem de erro desta thread, ou texto vazio.
///
/// O ponteiro vale até a próxima chamada ao motor NESTA thread. Copie antes
/// de chamar outra coisa.
#[no_mangle]
pub extern "C" fn gbx_last_error() -> *const c_char {
    ERRO.with(|e| e.borrow().as_ptr())
}

/// Lê uma fonte `.gbx` e avalia. Devolve nulo em erro; veja `gbx_last_error`.
///
/// # Safety
/// `source` precisa ser um ponteiro válido para texto terminado em nulo.
#[no_mangle]
pub unsafe extern "C" fn gbx_build(source: *const c_char) -> *mut GbxModel {
    protegido(std::ptr::null_mut(), || {
        if source.is_null() {
            guardar_erro("fonte nula");
            return std::ptr::null_mut();
        }
        let texto = match CStr::from_ptr(source).to_str() {
            Ok(s) => s,
            Err(_) => {
                guardar_erro("a fonte não é UTF-8");
                return std::ptr::null_mut();
            }
        };
        let modelo = match gbx_lang::parse(texto) {
            Ok(m) => m,
            Err(e) => {
                guardar_erro(e.to_string());
                return std::ptr::null_mut();
            }
        };
        // Cache só em memória: a fronteira C não decide onde o chamador pode
        // escrever, e criar `.gbxcache` no diretório atual de um processo
        // alheio seria uma surpresa desagradável.
        // `assemble` e não `eval_main`: é ele que aplica textura, esqueleto,
        // animação e morphs. Chamar `eval_main` direto exportava a malha crua
        // e descartava tudo isso em silêncio.
        let montado = match modelo.assemble(&Cache::memory_only()) {
            Ok(v) => v,
            Err(e) => {
                guardar_erro(e.to_string());
                return std::ptr::null_mut();
            }
        };
        let inspect = serde_json::json!({
            "triangles": montado.mesh.triangle_count(),
            "vertices": montado.mesh.vertex_count(),
            "reports": montado.reports,
            "parts": montado.mesh.parts().iter().map(|p| serde_json::json!({
                "name": p.name, "triangles": p.triangle_count(),
            })).collect::<Vec<_>>(),
            "meta": modelo.meta.to_json(),
        })
        .to_string();
        guardar_erro("");
        Box::into_raw(Box::new(GbxModel {
            glb: montado.to_glb().ok(),
            mesh: montado.mesh,
            inspect,
        }))
    })
}

/// Libera um modelo. Chamar com nulo não faz nada.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build` e não pode ser liberado duas vezes.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_free(m: *mut GbxModel) {
    if !m.is_null() {
        drop(Box::from_raw(m));
    }
}

unsafe fn modelo<'a>(m: *const GbxModel) -> Option<&'a GbxModel> {
    if m.is_null() {
        guardar_erro("modelo nulo");
        None
    } else {
        Some(&*m)
    }
}

/// Número de triângulos, ou 0 se o ponteiro for nulo.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build`.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_triangles(m: *const GbxModel) -> u64 {
    protegido(0, || modelo(m).map(|x| x.mesh.triangle_count() as u64).unwrap_or(0))
}

/// Número de vértices, ou 0.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build`.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_vertices(m: *const GbxModel) -> u64 {
    protegido(0, || modelo(m).map(|x| x.mesh.vertex_count() as u64).unwrap_or(0))
}

/// Relatório do modelo em JSON, terminado em nulo. Libere com
/// `gbx_buffer_free`.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build`.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_inspect(m: *const GbxModel) -> *mut GbxBuffer {
    protegido(std::ptr::null_mut(), || match modelo(m) {
        None => std::ptr::null_mut(),
        Some(x) => {
            let mut bytes = x.inspect.clone().into_bytes();
            bytes.push(0);
            Box::into_raw(Box::new(GbxBuffer { bytes }))
        }
    })
}

/// Exporta GLB. Libere com `gbx_buffer_free`.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build`.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_export_glb(m: *const GbxModel) -> *mut GbxBuffer {
    protegido(std::ptr::null_mut(), || match modelo(m) {
        None => std::ptr::null_mut(),
        Some(x) => match &x.glb {
            Some(bytes) => Box::into_raw(Box::new(GbxBuffer {
                bytes: bytes.clone(),
            })),
            None => {
                guardar_erro("o modelo não pôde ser exportado como GLB");
                std::ptr::null_mut()
            }
        },
    })
}

/// Renderiza um PNG. `view` é `front`, `back`, `left`, `right`, `top`, `3q`, `game` ou `30,-20` Libere com
/// `gbx_buffer_free`.
///
/// # Safety
/// `m` precisa ter vindo de `gbx_build`; `view` precisa ser texto terminado
/// em nulo ou nulo.
#[no_mangle]
pub unsafe extern "C" fn gbx_model_render_png(
    m: *const GbxModel,
    view: *const c_char,
    size: u32,
) -> *mut GbxBuffer {
    protegido(std::ptr::null_mut(), || {
        let Some(x) = modelo(m) else {
            return std::ptr::null_mut();
        };
        let nome = if view.is_null() {
            "3q".to_string()
        } else {
            match CStr::from_ptr(view).to_str() {
                Ok(s) => s.to_string(),
                Err(_) => {
                    guardar_erro("a vista não é UTF-8");
                    return std::ptr::null_mut();
                }
            }
        };
        let Some(camera) = gbx_render::Camera::parse(&nome) else {
            guardar_erro(format!("vista desconhecida: {nome}"));
            return std::ptr::null_mut();
        };
        let lado = size.clamp(16, 4096) as usize;
        let mut o = gbx_render::RenderOptions::default().size(lado, lado);
        o.camera = camera;
        let bytes = gbx_render::render(&x.mesh, &o).to_png();
        Box::into_raw(Box::new(GbxBuffer { bytes }))
    })
}

/// Ponteiro para os bytes de um buffer, ou nulo.
///
/// # Safety
/// `b` precisa ter vindo de uma função deste módulo e ainda não ter sido
/// liberado.
#[no_mangle]
pub unsafe extern "C" fn gbx_buffer_data(b: *const GbxBuffer) -> *const u8 {
    if b.is_null() {
        std::ptr::null()
    } else {
        (*b).bytes.as_ptr()
    }
}

/// Tamanho em bytes, ou 0.
///
/// # Safety
/// `b` precisa ter vindo de uma função deste módulo.
#[no_mangle]
pub unsafe extern "C" fn gbx_buffer_len(b: *const GbxBuffer) -> usize {
    if b.is_null() {
        0
    } else {
        (*b).bytes.len()
    }
}

/// Libera um buffer. Chamar com nulo não faz nada.
///
/// # Safety
/// `b` precisa ter vindo de uma função deste módulo e não pode ser liberado
/// duas vezes.
#[no_mangle]
pub unsafe extern "C" fn gbx_buffer_free(b: *mut GbxBuffer) {
    if !b.is_null() {
        drop(Box::from_raw(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTE: &str = "part caixa\n  cube w=1 d=1 h=1 color=#808080\nmodel weld\n";

    fn c(s: &str) -> CString {
        CString::new(s).unwrap()
    }

    /// Lê, usa, libera — o ciclo que todo chamador vai escrever.
    #[test]
    fn the_round_trip_a_c_caller_would_write() {
        unsafe {
            let src = c(FONTE);
            let m = gbx_build(src.as_ptr());
            assert!(!m.is_null(), "{:?}", CStr::from_ptr(gbx_last_error()));
            assert_eq!(gbx_model_triangles(m), 12);
            assert!(gbx_model_vertices(m) > 0);

            let glb = gbx_model_export_glb(m);
            assert!(!glb.is_null());
            let n = gbx_buffer_len(glb);
            assert!(n > 100, "glb pequeno demais: {n}");
            let bytes = std::slice::from_raw_parts(gbx_buffer_data(glb), 4);
            assert_eq!(bytes, b"glTF", "o GLB não começa com a assinatura");
            gbx_buffer_free(glb);

            let png = gbx_model_render_png(m, c("front").as_ptr(), 64);
            assert!(!png.is_null());
            let cab = std::slice::from_raw_parts(gbx_buffer_data(png), 4);
            assert_eq!(cab, &[0x89, b'P', b'N', b'G'], "não é PNG");
            gbx_buffer_free(png);

            let j = gbx_model_inspect(m);
            let texto = CStr::from_ptr(gbx_buffer_data(j) as *const c_char)
                .to_str()
                .unwrap()
                .to_string();
            gbx_buffer_free(j);
            let v: serde_json::Value = serde_json::from_str(&texto).unwrap();
            assert_eq!(v["triangles"], 12);

            gbx_model_free(m);
        }
    }

    #[test]
    fn a_bad_source_returns_null_and_says_why() {
        // "Deu nulo" não ajuda ninguém a consertar um `.gbx`. O motivo tem de
        // atravessar a fronteira junto.
        unsafe {
            let src = c("part x\n  cubo_que_nao_existe\n");
            let m = gbx_build(src.as_ptr());
            assert!(m.is_null());
            let erro = CStr::from_ptr(gbx_last_error()).to_str().unwrap();
            assert!(!erro.is_empty(), "nulo sem motivo");
            assert!(
                erro.contains("cubo_que_nao_existe") || erro.contains("linha"),
                "mensagem inútil: {erro}"
            );
        }
    }

    #[test]
    fn null_in_null_out_without_crashing() {
        // Toda função tem de aguentar nulo: do outro lado da fronteira não há
        // tipo que garanta o contrário.
        unsafe {
            assert!(gbx_build(std::ptr::null()).is_null());
            assert_eq!(gbx_model_triangles(std::ptr::null()), 0);
            assert_eq!(gbx_model_vertices(std::ptr::null()), 0);
            assert!(gbx_model_inspect(std::ptr::null()).is_null());
            assert!(gbx_model_export_glb(std::ptr::null()).is_null());
            assert!(gbx_model_render_png(std::ptr::null(), std::ptr::null(), 32).is_null());
            assert!(gbx_buffer_data(std::ptr::null()).is_null());
            assert_eq!(gbx_buffer_len(std::ptr::null()), 0);
            // E liberar nulo é permitido, como manda o costume do C.
            gbx_model_free(std::ptr::null_mut());
            gbx_buffer_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn an_unknown_view_is_an_error_and_not_a_default() {
        // Cair num padrão silencioso daria uma imagem que o chamador não
        // pediu, e ele não teria como saber.
        unsafe {
            let src = c(FONTE);
            let m = gbx_build(src.as_ptr());
            let png = gbx_model_render_png(m, c("de-lado-assim").as_ptr(), 32);
            assert!(png.is_null());
            let erro = CStr::from_ptr(gbx_last_error()).to_str().unwrap();
            assert!(erro.contains("de-lado-assim"), "{erro}");
            gbx_model_free(m);
        }
    }

    #[test]
    fn the_header_declares_everything_the_library_exports() {
        // Cabeçalho escrito à mão sai de sincronia em silêncio, e o sintoma é
        // um símbolo que não resolve na hora de ligar — longe daqui.
        let fonte = include_str!("lib.rs");
        let cabecalho = include_str!("../include/gbxmesh.h");
        let exportadas: Vec<&str> = fonte
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub extern \"C\" fn "))
            .chain(
                fonte
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("pub unsafe extern \"C\" fn ")),
            )
            .map(|l| l.split('(').next().unwrap())
            .collect();
        assert!(exportadas.len() >= 10, "achei só {:?}", exportadas);
        for nome in exportadas {
            assert!(
                cabecalho.contains(nome),
                "`{nome}` é exportada e não está no cabeçalho"
            );
        }
    }
}
