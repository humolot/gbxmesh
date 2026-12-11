//! Servidor local do editor de nós.
//!
//! HTTP escrito com `std::net` e mais nada. Um servidor de verdade seria
//! irresponsável assim; este não é um servidor de verdade — é um cano entre
//! uma página aberta no navegador e o motor que já está nesta máquina, e vive
//! enquanto o comando vive.
//!
//! Por isso ele:
//!
//! - escuta **só em 127.0.0.1**, nunca em `0.0.0.0`. A diferença é entre uma
//!   ferramenta local e um serviço exposto na rede, e aqui há escrita em
//!   disco;
//! - escreve em **um arquivo só**, o que foi passado na linha de comando. Não
//!   há caminho vindo do navegador, então não há travessia de diretório para
//!   impedir;
//! - fecha a conexão a cada resposta. Sem keep-alive, sem pipelining, sem
//!   estado entre pedidos.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// A página do editor, embutida no binário.
///
/// Embutida e não servida do disco: o editor é parte do comando, e um arquivo
/// solto ao lado some, fica velho, ou é editado por engano.
const PAGINA: &str = include_str!("editor.html");

pub fn servir(modelo: &Path, porta: u16, abrir: bool) -> Result<()> {
    let modelo = modelo.to_path_buf();
    let escuta = TcpListener::bind(("127.0.0.1", porta))
        .with_context(|| format!("could not listen on 127.0.0.1:{porta}"))?;
    let url = format!("http://127.0.0.1:{porta}/");
    eprintln!("editor em {url}  (Ctrl+C para sair)");
    eprintln!("editando {}", modelo.display());
    if abrir {
        abrir_navegador(&url);
    }
    for conexao in escuta.incoming() {
        match conexao {
            Ok(fluxo) => {
                if let Err(e) = atender(fluxo, &modelo) {
                    eprintln!("request failed: {e}");
                }
            }
            Err(e) => eprintln!("connection failed: {e}"),
        }
    }
    Ok(())
}

fn abrir_navegador(url: &str) {
    // Melhor esforço: se não abrir, o endereço está impresso logo acima.
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .or_else(|_| std::process::Command::new("xdg-open").arg(url).spawn())
        .or_else(|_| std::process::Command::new("open").arg(url).spawn());
}

struct Pedido {
    metodo: String,
    caminho: String,
    corpo: Vec<u8>,
}

fn ler_pedido(fluxo: &TcpStream) -> Result<Pedido> {
    let mut leitor = BufReader::new(fluxo);
    let mut linha = String::new();
    leitor.read_line(&mut linha)?;
    let mut partes = linha.split_whitespace();
    let metodo = partes.next().unwrap_or("").to_string();
    let caminho = partes.next().unwrap_or("/").to_string();

    let mut tamanho = 0usize;
    loop {
        let mut cabecalho = String::new();
        if leitor.read_line(&mut cabecalho)? == 0 || cabecalho.trim().is_empty() {
            break;
        }
        if let Some(v) = cabecalho.to_ascii_lowercase().strip_prefix("content-length:") {
            tamanho = v.trim().parse().unwrap_or(0);
        }
    }
    // Teto no corpo: um `.gbx` tem alguns kilobytes, e aceitar qualquer
    // tamanho é convidar um pedido grande a comer a memória da máquina.
    if tamanho > 8 * 1024 * 1024 {
        anyhow::bail!("body too large: {tamanho} bytes");
    }
    let mut corpo = vec![0u8; tamanho];
    leitor.read_exact(&mut corpo)?;
    Ok(Pedido {
        metodo,
        caminho,
        corpo,
    })
}

fn responder(mut fluxo: TcpStream, codigo: u16, tipo: &str, corpo: &[u8]) -> Result<()> {
    let cabecalho = format!(
        "HTTP/1.1 {codigo} OK\r\nContent-Type: {tipo}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        corpo.len()
    );
    fluxo.write_all(cabecalho.as_bytes())?;
    fluxo.write_all(corpo)?;
    fluxo.flush()?;
    Ok(())
}

fn atender(fluxo: TcpStream, modelo: &PathBuf) -> Result<()> {
    let p = ler_pedido(&fluxo)?;
    let rota = p.caminho.split('?').next().unwrap_or("/");
    match (p.metodo.as_str(), rota) {
        ("GET", "/") => responder(fluxo, 200, "text/html; charset=utf-8", PAGINA.as_bytes()),

        ("GET", "/fonte") => {
            let texto = std::fs::read_to_string(modelo).unwrap_or_default();
            responder(fluxo, 200, "text/plain; charset=utf-8", texto.as_bytes())
        }

        ("POST", "/fonte") => {
            // Grava no arquivo que o comando recebeu, e em nenhum outro: o
            // navegador não escolhe caminho nenhum.
            std::fs::write(modelo, &p.corpo)?;
            responder(fluxo, 200, "text/plain", b"gravado")
        }

        ("POST", "/render") => {
            let fonte = String::from_utf8_lossy(&p.corpo).to_string();
            let vista = p
                .caminho
                .split_once("view=")
                .map(|(_, v)| v.split('&').next().unwrap_or("3q").to_string())
                .unwrap_or_else(|| "3q".into());
            match renderizar(&fonte, &vista) {
                Ok(png) => responder(fluxo, 200, "image/png", &png),
                Err(e) => responder(fluxo, 200, "text/plain; charset=utf-8", e.to_string().as_bytes()),
            }
        }

        ("POST", "/inspecionar") => {
            let fonte = String::from_utf8_lossy(&p.corpo).to_string();
            let v = match inspecionar(&fonte) {
                Ok(v) => v,
                Err(e) => serde_json::json!({ "erro": e.to_string() }),
            };
            responder(fluxo, 200, "application/json", v.to_string().as_bytes())
        }

        _ => responder(fluxo, 404, "text/plain", b"nao existe"),
    }
}

fn avaliar(fonte: &str) -> Result<gbx_mesh::Mesh> {
    let m = gbx_lang::parse(fonte).map_err(|e| anyhow::anyhow!("{e}"))?;
    let v = m
        .graph
        .eval_main(&gbx_graph::Cache::memory_only())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(v.mesh)
}

fn renderizar(fonte: &str, vista: &str) -> Result<Vec<u8>> {
    let malha = avaliar(fonte)?;
    let camera = gbx_render::Camera::parse(vista)
        .ok_or_else(|| anyhow::anyhow!("unknown view: {vista}"))?;
    let mut o = gbx_render::RenderOptions::default().size(480, 480);
    o.camera = camera;
    o.outline = false;
    Ok(gbx_render::render(&malha, &o).to_png())
}

/// O MESMO relatório que `gbxmesh inspect` imprime.
///
/// Esta função montava o seu à mão, com `triangulos`/`partes`, e era a quinta
/// superfície a fazer isso — a mesma causa do defeito que o módulo wasm tinha.
/// Reusar `report::of` é o conserto que não volta: não há segundo lugar para
/// um nome divergir.
fn inspecionar(fonte: &str) -> Result<serde_json::Value> {
    Ok(crate::report::of(&avaliar(fonte)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTE: &str = "part caixa\n  cube w=1 d=1 h=1 color=#808080\nmodel weld\n";

    #[test]
    fn inspecting_counts_what_the_engine_built() {
        let v = inspecionar(FONTE).unwrap();
        assert_eq!(v["triangles"], 12);
        assert_eq!(v["parts"][0]["name"], "caixa");
        // E é o MESMO relatório que `gbxmesh inspect` imprime, não um parecido.
        // Montar o seu aqui à mão foi o defeito: nomes de campo divergiram e a
        // página ficou sendo a única que sabia ler o próprio servidor.
        assert_eq!(v, crate::report::of(&avaliar(FONTE).unwrap()));
    }

    #[test]
    fn rendering_returns_a_png() {
        let png = renderizar(FONTE, "front").unwrap();
        assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn a_broken_source_is_an_error_and_not_a_panic() {
        // O editor manda a fonte a cada parada de digitação, e metade das
        // vezes ela está pela metade. Derrubar o servidor a cada vírgula
        // faltando tornaria o editor inútil.
        let e = inspecionar("part x\n  isso_nao_existe\n").unwrap_err();
        assert!(e.to_string().contains("line"), "{e}");
        assert!(renderizar("part x\n", "front").is_err());
        assert!(renderizar(FONTE, "de-lado").is_err());
    }

    /// Sobe o servidor de verdade e conversa com ele por soquete.
    ///
    /// Testar as funções soltas provaria o motor, não o cano. O que pode
    /// quebrar aqui é a leitura do pedido — cabeçalho, `Content-Length`,
    /// corpo — e isso só aparece numa conexão.
    #[test]
    fn the_server_answers_over_a_real_socket() {
        let dir = std::env::temp_dir().join("gbxedit-teste");
        std::fs::create_dir_all(&dir).unwrap();
        let arquivo = dir.join("m.gbx");
        std::fs::write(&arquivo, FONTE).unwrap();

        // Porta zero: o sistema escolhe uma livre. Número fixo transforma
        // dois testes ao mesmo tempo em falha intermitente.
        let escuta = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let porta = escuta.local_addr().unwrap().port();
        let copia = arquivo.clone();
        std::thread::spawn(move || {
            for c in escuta.incoming().take(3) {
                let _ = atender(c.unwrap(), &copia);
            }
        });

        let pedir = |metodo: &str, rota: &str, corpo: &str| -> (String, Vec<u8>) {
            let mut s = TcpStream::connect(("127.0.0.1", porta)).unwrap();
            let cab = format!(
                "{metodo} {rota} HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
                corpo.len()
            );
            s.write_all(cab.as_bytes()).unwrap();
            s.write_all(corpo.as_bytes()).unwrap();
            let mut tudo = Vec::new();
            s.read_to_end(&mut tudo).unwrap();
            let corte = tudo
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .expect("sem fim de cabeçalho");
            (
                String::from_utf8_lossy(&tudo[..corte]).to_string(),
                tudo[corte + 4..].to_vec(),
            )
        };

        let (cab, corpo) = pedir("GET", "/", "");
        assert!(cab.contains("200"));
        assert!(String::from_utf8_lossy(&corpo).contains("node editor"));

        let (_, corpo) = pedir("POST", "/inspecionar", FONTE);
        let v: serde_json::Value = serde_json::from_slice(&corpo).unwrap();
        assert_eq!(v["triangles"], 12);

        let (cab, png) = pedir("POST", "/render?view=front", FONTE);
        assert!(cab.contains("image/png"), "{cab}");
        assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn the_page_never_asks_the_browser_for_a_file_path() {
        // O servidor grava em UM arquivo, o que veio na linha de comando.
        // Se a página começasse a mandar caminho, apareceria travessia de
        // diretório para impedir — e o jeito de não ter esse problema é não
        // ter esse parâmetro.
        assert!(!PAGINA.contains("/fonte?"), "a página manda caminho na query");
        for rota in ["\"/fonte\"", "\"/render", "\"/inspecionar\""] {
            assert!(PAGINA.contains(rota), "a página não usa {rota}");
        }
    }
}
