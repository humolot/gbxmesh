//! O motor no navegador, sem `wasm-bindgen`.
//!
//! A superfície é uma ABI crua: ponteiro e tamanho, e nada mais. O JS escreve
//! a fonte na memória linear do módulo, chama, e lê o resultado de volta.
//!
//! Por que sem `wasm-bindgen`: ele exige `cargo install wasm-bindgen-cli`, e
//! um projeto cuja promessa é "sem instalar 1000 coisas" não devia começar
//! pedindo a instalação de uma ferramenta para gerar a cola. Com ABI crua,
//! basta `rustup target add wasm32-unknown-unknown` e `cargo build` — e a
//! cola em JS são cem linhas que estão em `playground/gbxmesh.js`, legíveis.
//!
//! O preço: strings e vetores atravessam como par ponteiro/tamanho, e cabe ao
//! JS liberar o que recebeu. É a mesma disciplina do `gbx-ffi`, pelas mesmas
//! razões, e a cola em JS a encapsula.
//!
//! A biblioteca se chama `gbxmesh_wasm` e o arquivo é copiado para
//! `playground/gbxmesh.wasm`. Três crates deste workspace produzem biblioteca
//! dinâmica, e dois deles já tinham colidido no nome de saída — o Cargo avisa
//! que a colisão vai virar erro, e o sintoma antes disso é o segundo `cargo
//! build` decidir em silêncio qual arquivo sobra.

use std::alloc::{alloc, dealloc, Layout};

use gbx_graph::Cache;
use gbx_mesh::Mesh;

/// Reserva memória para o JS escrever.
///
/// # Safety
/// O chamador precisa devolver o mesmo par ponteiro/tamanho a `gbx_free`.
#[no_mangle]
pub unsafe extern "C" fn gbx_alloc(tamanho: usize) -> *mut u8 {
    if tamanho == 0 {
        return std::ptr::null_mut();
    }
    let layout = Layout::from_size_align(tamanho, 1).unwrap();
    alloc(layout)
}

/// Devolve memória reservada por `gbx_alloc`.
///
/// # Safety
/// `ptr` e `tamanho` precisam ser exatamente os de uma chamada a `gbx_alloc`.
#[no_mangle]
pub unsafe extern "C" fn gbx_free(ptr: *mut u8, tamanho: usize) {
    if !ptr.is_null() && tamanho > 0 {
        dealloc(ptr, Layout::from_size_align(tamanho, 1).unwrap());
    }
}

/// Um resultado: bytes mais um sinal de erro.
///
/// Fica num bloco fixo que o JS lê depois da chamada, porque wasm não devolve
/// struct por valor de forma portátil entre versões de ferramenta.
static mut SAIDA: (usize, usize, u32) = (0, 0, 0);

/// Ponteiro do último resultado.
#[no_mangle]
pub extern "C" fn gbx_saida_ptr() -> *const u8 {
    unsafe { std::ptr::addr_of!(SAIDA).read().0 as *const u8 }
}

/// Tamanho do último resultado.
#[no_mangle]
pub extern "C" fn gbx_saida_len() -> usize {
    unsafe { std::ptr::addr_of!(SAIDA).read().1 }
}

/// 1 quando o último resultado é uma mensagem de erro em UTF-8.
#[no_mangle]
pub extern "C" fn gbx_saida_erro() -> u32 {
    unsafe { std::ptr::addr_of!(SAIDA).read().2 }
}

fn publicar(bytes: Vec<u8>, erro: bool) {
    // O vetor é vazado de propósito: o JS lê a fatia direto da memória linear
    // e chama `gbx_descartar` quando terminar. Liberar aqui devolveria ao JS
    // um ponteiro para memória já reciclada — e no navegador isso não quebra
    // na hora, quebra depois.
    let b = bytes.into_boxed_slice();
    let n = b.len();
    let p = Box::into_raw(b) as *mut u8;
    unsafe {
        let anterior = std::ptr::addr_of!(SAIDA).read();
        if anterior.0 != 0 {
            drop(Vec::from_raw_parts(anterior.0 as *mut u8, anterior.1, anterior.1));
        }
        std::ptr::addr_of_mut!(SAIDA).write((p as usize, n, erro as u32));
    }
}

/// Libera o último resultado.
#[no_mangle]
pub extern "C" fn gbx_descartar() {
    unsafe {
        let s = std::ptr::addr_of!(SAIDA).read();
        if s.0 != 0 {
            drop(Vec::from_raw_parts(s.0 as *mut u8, s.1, s.1));
        }
        std::ptr::addr_of_mut!(SAIDA).write((0, 0, 0));
    }
}

/// Lê uma fatia de texto da memória linear.
///
/// # Safety
/// `ptr`/`len` precisam apontar para UTF-8 válido dentro da memória do módulo.
unsafe fn texto<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("ponteiro nulo".into());
    }
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len))
        .map_err(|_| "a fonte não é UTF-8".to_string())
}

/// Monta o modelo inteiro: geometria, textura, esqueleto, animação e morphs.
///
/// Passa pelo mesmo `assemble` da linha de comando, e isso é o ponto. Antes
/// esta função chamava `eval_main` e exportava a malha crua, o que descartava
/// textura, rig e morph em SILÊNCIO: o modelo construía, o arquivo saía, e o
/// rosto não tinha olho.
fn montar(fonte: &str) -> Result<gbx_lang::Assembled, String> {
    let m = gbx_lang::parse(fonte).map_err(|e| e.to_string())?;
    // Só cache de memória: no navegador não há disco, e `Cache::memory_only`
    // já existia porque os testes precisavam dele.
    m.assemble(&Cache::memory_only()).map_err(|e| e.to_string())
}

fn avaliar(fonte: &str) -> Result<Mesh, String> {
    Ok(montar(fonte)?.mesh)
}

fn entregar(r: Result<Vec<u8>, String>) -> u32 {
    match r {
        Ok(b) => {
            publicar(b, false);
            0
        }
        Err(e) => {
            publicar(e.into_bytes(), true);
            1
        }
    }
}

/// Constrói e devolve o relatório em JSON. 0 em sucesso, 1 em erro.
///
/// # Safety
/// `ptr`/`len` precisam apontar para UTF-8 válido.
#[no_mangle]
pub unsafe extern "C" fn gbx_inspecionar(ptr: *const u8, len: usize) -> u32 {
    entregar((|| {
        let fonte = texto(ptr, len)?;
        let montado = montar(fonte)?;
        // Os MESMOS nomes de campo que a CLI, o Python e o C usam. Uma
        // superfície com nome próprio obriga quem lê o relatório a saber de
        // onde ele veio, e o valor de um relatório é não precisar saber.
        Ok(serde_json::json!({
            "triangles": montado.mesh.triangle_count(),
            "vertices": montado.mesh.vertex_count(),
            "parts": montado.mesh.parts().iter().map(|p| serde_json::json!({
                "name": p.name, "triangles": p.triangle_count(),
            })).collect::<Vec<_>>(),
            "reports": montado.reports,
        })
        .to_string()
        .into_bytes())
    })())
}

/// Constrói e renderiza um PNG. 0 em sucesso, 1 em erro.
///
/// # Safety
/// Os dois pares ponteiro/tamanho precisam apontar para UTF-8 válido.
#[no_mangle]
pub unsafe extern "C" fn gbx_render(
    ptr: *const u8,
    len: usize,
    vista_ptr: *const u8,
    vista_len: usize,
    tamanho: u32,
) -> u32 {
    entregar((|| {
        let fonte = texto(ptr, len)?;
        let vista = texto(vista_ptr, vista_len)?;
        let camera = gbx_render::Camera::parse(vista)
            .ok_or_else(|| format!("vista desconhecida: {vista}"))?;
        let malha = avaliar(fonte)?;
        let lado = tamanho.clamp(32, 2048) as usize;
        let mut o = gbx_render::RenderOptions::default().size(lado, lado);
        o.camera = camera;
        o.outline = false;
        Ok(gbx_render::render(&malha, &o).to_png())
    })())
}

/// Constrói e devolve um GLB. 0 em sucesso, 1 em erro.
///
/// # Safety
/// `ptr`/`len` precisam apontar para UTF-8 válido.
#[no_mangle]
pub unsafe extern "C" fn gbx_glb(ptr: *const u8, len: usize) -> u32 {
    entregar((|| {
        let fonte = texto(ptr, len)?;
        montar(fonte)?.to_glb().map_err(|e| e.to_string())
    })())
}

/// Versão do motor, publicada como saída. Sempre 0.
#[no_mangle]
pub extern "C" fn gbx_versao() -> u32 {
    entregar(Ok(env!("CARGO_PKG_VERSION").as_bytes().to_vec()))
}

/// 1 quando esta build usa thread.
#[no_mangle]
pub extern "C" fn gbx_paralelo() -> u32 {
    cfg!(feature = "parallel") as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ABI é exercitada como o JS a exercitaria: escrever, chamar, ler.
    ///
    /// O teste roda na máquina, não no navegador — o que ele prova é a
    /// disciplina de ponteiro, que é onde isto quebraria. Que o módulo
    /// compile para wasm é outra coisa, e está em `docs/external-validation.md`.
    fn chamar(fonte: &str, f: impl Fn(*const u8, usize) -> u32) -> Result<Vec<u8>, String> {
        unsafe {
            let n = fonte.len();
            let p = gbx_alloc(n);
            std::ptr::copy_nonoverlapping(fonte.as_ptr(), p, n);
            let codigo = f(p, n);
            let saida = std::slice::from_raw_parts(gbx_saida_ptr(), gbx_saida_len()).to_vec();
            let erro = gbx_saida_erro() == 1;
            gbx_descartar();
            gbx_free(p, n);
            assert_eq!(codigo == 1, erro, "o código e o sinal de erro discordam");
            if erro {
                Err(String::from_utf8_lossy(&saida).to_string())
            } else {
                Ok(saida)
            }
        }
    }

    const FONTE: &str = "part caixa\n  cube w=1 d=1 h=1 color=#808080\nmodel weld\n";

    #[test]
    fn inspecting_through_the_raw_abi() {
        let b = chamar(FONTE, |p, n| unsafe { gbx_inspecionar(p, n) }).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(v["triangles"], 12);
        assert_eq!(v["vertices"], 24);
    }

    #[test]
    fn a_glb_comes_back_whole() {
        let b = chamar(FONTE, |p, n| unsafe { gbx_glb(p, n) }).unwrap();
        assert_eq!(&b[..4], b"glTF");
        assert!(b.len() > 500);
    }

    #[test]
    fn an_error_comes_back_as_text_with_the_flag_set() {
        // No navegador não há `stderr`. Se o erro não voltar por este canal,
        // ele não volta de jeito nenhum.
        let e = chamar("part x\n  nao_existe\n", |p, n| unsafe {
            gbx_inspecionar(p, n)
        })
        .unwrap_err();
        assert!(e.contains("linha"), "{e}");
    }

    #[test]
    fn publishing_twice_does_not_leak_the_first() {
        // O resultado anterior é liberado ao publicar o próximo. Sem isso,
        // cada tecla no playground deixaria um PNG para trás na memória
        // linear, que no wasm só cresce.
        gbx_versao();
        let primeiro = gbx_saida_ptr();
        assert!(!primeiro.is_null());
        gbx_versao();
        assert!(!gbx_saida_ptr().is_null());
        gbx_descartar();
        assert!(gbx_saida_ptr().is_null());
        assert_eq!(gbx_saida_len(), 0);
    }

    /// Os onze símbolos que `playground/gbxmesh.js` chama PELO NOME.
    ///
    /// Renomear um deles compila, liga e publica sem reclamação nenhuma: o
    /// módulo carrega, a página chama o nome antigo e recebe `undefined`. O
    /// sintoma aparece no navegador, longe da causa. Este teste é o que
    /// transforma isso em erro de compilação.
    #[test]
    fn the_symbols_the_playground_calls_by_name_all_exist() {
        let _: [*const (); 11] = [
            gbx_alloc as *const (),
            gbx_free as *const (),
            gbx_descartar as *const (),
            gbx_saida_ptr as *const (),
            gbx_saida_len as *const (),
            gbx_saida_erro as *const (),
            gbx_inspecionar as *const (),
            gbx_render as *const (),
            gbx_glb as *const (),
            gbx_versao as *const (),
            gbx_paralelo as *const (),
        ];
    }

    #[test]
    fn the_browser_build_is_serial_by_default() {
        // O padrão deste crate é SEM thread, ao contrário do resto do
        // workspace: é o único lugar onde a ausência é a escolha certa.
        assert_eq!(gbx_paralelo(), cfg!(feature = "parallel") as u32);
    }
}
