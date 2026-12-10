//! O servidor: JSON-RPC 2.0 em linhas, sobre entrada e saída padrão.
//!
//! # Transporte
//!
//! Só stdio nesta fase. É o que todo cliente de MCP fala por padrão, e é o que
//! o portão desta fase precisa. Transporte HTTP com SSE e visualizador com
//! recarga automática exigiriam um servidor HTTP — hoje seria ou uma dependência
//! nova ou um servidor escrito à mão sem cliente para testar contra. Fica para
//! quando houver necessidade medida, e não antes.
//!
//! # Leitura por padrão
//!
//! Todas as ferramentas de medida e de imagem funcionam sem permissão. Só
//! `build` escreve em disco, e só com `--allow-write`. Caminho é sempre relativo
//! ao espaço de trabalho, recusando `..` e verificando a forma canônica — um
//! link simbólico apontando para fora passa pela primeira checagem e não passa
//! pela segunda.
//!
//! # Uma linha, uma mensagem
//!
//! Mensagem é uma linha de JSON. Erro de análise não derruba o servidor: devolve
//! o erro de protocolo e segue lendo. Um servidor que morre com uma linha torta
//! obriga o cliente a reiniciar e perder o cache quente.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use gbx_graph::Cache;
use serde_json::{json, Value};

use crate::reference;
use crate::tools::{self, Args, Context, Output, ToolError};

/// Versão do protocolo que o servidor fala.
pub const PROTOCOL: &str = "2025-06-18";

type Handler = fn(&Args, &Context) -> tools::Result<Output>;

/// Uma ferramenta registrada.
struct Tool {
    name: &'static str,
    description: &'static str,
    schema: fn() -> Value,
    run: Handler,
    writes: bool,
}

fn s() -> Value {
    json!({"type": "string"})
}
fn n() -> Value {
    json!({"type": "integer"})
}
fn b() -> Value {
    json!({"type": "boolean"})
}
fn f() -> Value {
    json!({"type": "number"})
}

/// Argumentos comuns a toda ferramenta que pega um modelo.
fn model_args() -> Value {
    json!({
        "model": {"type": "string", "description": "caminho relativo de um arquivo .gbx"},
        "source": {"type": "string", "description": "texto .gbx embutido, no lugar de `model`"},
    })
}

/// Argumentos comuns às ferramentas de referência por imagem.
fn reference_args() -> Value {
    json!({
        "references": {
            "type": "array",
            "description": "lista de {path, view, source, label}. `source` é OBRIGATÓRIO: \
declare de onde a imagem veio e sob que licença",
            "items": {"type": "object"},
        },
        "height_m": {"type": "number", "description": "altura real do objeto em metros; \
silhueta não tem escala, então esta medida é obrigatória"},
        "tolerance": {"type": "number", "description": "tolerância de cor do fundo, 0 a 1"},
        "background": {"type": "string", "description": "cor de fundo #RRGGBB, força o método por croma"},
    })
}

/// Argumentos comuns a toda ferramenta de imagem.
fn image_args() -> Value {
    json!({
        "view": {"type": "string", "description": "front, left, back, right, three_quarter, top, game, ou `yaw,pitch`"},
        "style": {"type": "string", "description": "studio, toon ou mask"},
        "size": {"type": "integer", "description": "lado do painel em pixels"},
        "supersample": n(),
        "shadows": b(),
        "ambient_occlusion": b(),
        "outline": b(),
        "dimensions": b(),
        "ruler": {"type": "number", "description": "unidade da régua em metros"},
        "label": s(),
        "zoom": f(),
    })
}

fn merge(parts: &[Value]) -> Value {
    let mut out = serde_json::Map::new();
    for p in parts {
        if let Value::Object(o) = p {
            out.extend(o.clone());
        }
    }
    Value::Object(out)
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "list_api",
        description: "A API da linguagem .gbx como dado: primitivas, modificadores, formas de \
campo, regiões, vistas e armadilhas conhecidas. Chame antes de escrever um modelo: é o que evita \
inventar função que não existe.",
        schema: || json!({}),
        run: tools::list_api,
        writes: false,
    },
    Tool {
        name: "eval",
        description: "Avalia texto .gbx embutido e devolve as medidas, sem escrever arquivo. \
Para experimentar uma forma antes de gravá-la.",
        schema: || json!({"source": {"type": "string", "description": "texto .gbx"}}),
        run: tools::eval,
        writes: false,
    },
    Tool {
        name: "inspect",
        description: "Mede um modelo: triângulos, vértices, tamanho em metros, volume, área, \
partes, topologia e o contrato `meta expect`. Não escreve nada.",
        schema: model_args,
        run: tools::inspect,
        writes: false,
    },
    Tool {
        name: "render",
        description: "Uma vista do modelo, DEVOLVIDA COMO IMAGEM. Ortográfico, com escala que \
não muda com o ângulo. Use `sheet` quando quiser várias vistas: sai mais barato em token.",
        schema: || merge(&[model_args(), image_args()]),
        run: tools::render,
        writes: false,
    },
    Tool {
        name: "sheet",
        description: "Folha de contato DEVOLVIDA COMO IMAGEM: várias vistas numa tira, todas na \
MESMA escala, com régua e cotas. É a ferramenta de olhar padrão — uma tira de quatro painéis \
custa cerca de um terço do que custariam quatro chamadas de `render`.",
        schema: || {
            merge(&[
                model_args(),
                image_args(),
                json!({"views": {"type": "array", "items": {"type": "string"}}}),
            ])
        },
        run: tools::sheet,
        writes: false,
    },
    Tool {
        name: "zoom",
        description: "Aproxima numa parte nomeada e devolve a imagem. ATENÇÃO: muda a escala, \
então não serve para comparar com a folha de contato.",
        schema: || merge(&[model_args(), image_args(), json!({"part": s()})]),
        run: tools::zoom,
        writes: false,
    },
    Tool {
        name: "turntable",
        description: "Vários ângulos ao redor do modelo, numa grade, em uma só imagem.",
        schema: || merge(&[model_args(), image_args(), json!({"count": n()})]),
        run: tools::turntable,
        writes: false,
    },
    Tool {
        name: "diff",
        description: "Compara duas versões: tríptico antes | depois | diferença como imagem, \
mais o desvio de superfície medido em metros. Vermelho é o que sumiu, verde o que apareceu.",
        schema: || {
            merge(&[
                image_args(),
                json!({
                    "before": {"type": "object", "description": "{model} ou {source}"},
                    "after": {"type": "object", "description": "{model} ou {source}"},
                }),
            ])
        },
        run: tools::diff,
        writes: false,
    },
    Tool {
        name: "validate",
        description: "Confere o contrato `meta expect`, a topologia e um orçamento opcional de \
triângulos, e devolve o que está errado com o motivo de cada achado.",
        schema: || merge(&[model_args(), json!({"budget": n()})]),
        run: tools::validate,
        writes: false,
    },
    Tool {
        name: "measure",
        description: "Mede uma parte nomeada e, com `other`, a distância entre duas partes — de \
centro e de SUPERFÍCIE. A de superfície é a que diz se as peças se tocam, flutuam ou se \
interpenetram.",
        schema: || merge(&[model_args(), json!({"part": s(), "other": s()})]),
        run: tools::measure,
        writes: false,
    },
    Tool {
        name: "verify",
        description: "Compara o malhador rápido de campo com o de referência: triângulos, poda, \
amostras e IoU de silhueta por campo do modelo.",
        schema: || merge(&[model_args(), json!({"min_iou": f(), "silhouette": n()})]),
        run: tools::verify,
        writes: false,
    },
    Tool {
        name: "unwrap",
        description: "Desdobra a UV da malha, assa os mapas e DEVOLVE O ATLAS DE ALBEDO COMO IMAGEM. Reporta estiramento, sobreposição, densidade de texel e ocupação do atlas — os números que dizem se a textura vai ficar utilizável antes de gastar o baking inteiro.",
        schema: || {
            merge(&[
                model_args(),
                json!({
                    "size": n(), "padding": n(), "spread": f(), "max_overlap": f(),
                }),
            ])
        },
        run: reference::unwrap,
        writes: false,
    },
    Tool {
        name: "reference_inspect",
        description: "Registra imagens de referência: extrai a máscara de cada uma, converte pixel em metro pela altura declarada, e DEVOLVE AS MÁSCARAS COMO IMAGEM para conferência. Reporta o erro de registro entre vistas e a procedência (SHA-256 e origem) de cada arquivo.",
        schema: reference_args,
        run: reference::inspect,
        writes: false,
    },
    Tool {
        name: "reference_palette",
        description: "Extrai uma paleta das imagens de referência, já escrita como linhas `palette` prontas para colar num .gbx.",
        schema: || merge(&[reference_args(), json!({"colors": n(), "prefix": s()})]),
        run: reference::palette,
        writes: false,
    },
    Tool {
        name: "reference_hull",
        description: "Casco visual: a interseção das silhuetas, como malha, DEVOLVIDA COMO IMAGEM. É um ENVELOPE para blockout, não reconstrução — silhueta não enxerga concavidade. Reporta quanto cada vista removeu de volume, para mostrar quais fotos realmente restringiram.",
        schema: || merge(&[reference_args(), json!({"resolution": n(), "size": n(), "out": s()})]),
        run: reference::hull,
        writes: false,
    },
    Tool {
        name: "reference_critic",
        description: "Compara um modelo com as imagens de referência: IoU de silhueta POR VISTA e uma IMAGEM de sobreposição por vista, mais o erro de altura. É o passo de crítica do método, com número em vez de impressão.",
        schema: || merge(&[reference_args(), model_args(), json!({"size": n()})]),
        run: reference::critic,
        writes: false,
    },
    Tool {
        name: "build",
        description: "Constrói e ESCREVE os artefatos: o modelo, cada nível de LOD e o proxy de \
colisão, em glTF binário. Precisa de --allow-write.",
        schema: || merge(&[model_args(), json!({"out": s(), "name": s()})]),
        run: tools::build,
        writes: true,
    },
];

/// Servidor MCP.
pub struct Server {
    ctx: Context,
}

impl Server {
    /// Abre o servidor sobre um espaço de trabalho.
    pub fn new(workspace: &Path, allow_write: bool) -> std::result::Result<Server, String> {
        let root: PathBuf = std::fs::canonicalize(workspace)
            .map_err(|e| format!("{}: {e}", workspace.display()))?;
        if !root.is_dir() {
            return Err("o espaço de trabalho precisa ser uma pasta".into());
        }
        let cache = Cache::with_dir(root.join(".gbxcache"));
        Ok(Server {
            ctx: Context {
                root,
                allow_write,
                cache,
            },
        })
    }

    /// As ferramentas disponíveis, conforme a permissão.
    pub fn tools(&self) -> Vec<Value> {
        TOOLS
            .iter()
            .filter(|t| self.ctx.allow_write || !t.writes)
            .map(|t| tools::schema(t.name, t.description, (t.schema)(), required_of(t.name)))
            .collect()
    }

    fn call(&self, name: &str, args: &Value) -> tools::Result<Output> {
        let tool = TOOLS
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| ToolError(format!("ferramenta desconhecida: {name}")))?;
        if tool.writes && !self.ctx.allow_write {
            return Err(ToolError(format!(
                "`{name}` escreve em disco e este servidor está em modo de leitura"
            )));
        }
        (tool.run)(&Args(args), &self.ctx)
    }

    /// Trata uma mensagem. `None` para notificação, que não tem resposta.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let result: std::result::Result<Value, Value> = match method {
            "initialize" => {
                let version = msg["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or(PROTOCOL)
                    .to_string();
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "gbxmesh", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "Geometria como código. Metro, Y para cima, frente em +Z. \
Comece por `list_api`; use `sheet` para olhar e `validate` para medir. Caminhos são relativos ao \
espaço de trabalho.",
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools()})),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let args = msg["params"]
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                Ok(match self.call(name, &args) {
                    Ok(out) => json!({
                        "content": out.to_content(),
                        "structuredContent": out.data,
                        "isError": false,
                    }),
                    // Erro de ferramenta é resultado, não erro de protocolo: o
                    // agente precisa ler a mensagem e corrigir a chamada.
                    Err(e) => json!({
                        "content": [{"type": "text", "text": e.0}],
                        "isError": true,
                    }),
                })
            }
            m if m.starts_with("notifications/") => return None,
            _ => Err(json!({"code": -32601, "message": format!("método não encontrado: {method}")})),
        };
        let id = id?;
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
        })
    }

    /// Atende até a entrada fechar.
    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(msg) => self.handle(&msg),
                Err(e) => Some(json!({
                    "jsonrpc": "2.0", "id": null,
                    "error": {"code": -32700, "message": e.to_string()},
                })),
            };
            if let Some(r) = reply {
                writeln!(output, "{r}")?;
                output.flush()?;
            }
        }
        Ok(())
    }
}

/// Campos obrigatórios por ferramenta.
fn required_of(name: &str) -> &'static [&'static str] {
    match name {
        "eval" => &["source"],
        "reference_inspect" | "reference_palette" | "reference_hull" => {
            &["references", "height_m"]
        }
        "reference_critic" => &["references", "height_m"],
        "zoom" => &["part"],
        "measure" => &["part"],
        "diff" => &["before", "after"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gbxmesh-mcp-{}-{tag}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn call(srv: &Server, id: u32, name: &str, args: Value) -> Value {
        srv.handle(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }))
        .expect("tools/call sempre responde")
    }

    /// Confere que a chamada deu certo e devolve o conteúdo estruturado.
    ///
    /// Devolve por valor: emprestar de um `Value` temporário faria o teste não
    /// compilar, e clonar JSON de teste não custa nada.
    fn ok(reply: &Value) -> Value {
        assert_eq!(
            reply["result"]["isError"],
            json!(false),
            "a chamada falhou: {}",
            reply["result"]["content"][0]["text"]
        );
        reply["result"]["structuredContent"].clone()
    }

    /// A imagem devolvida pelo protocolo, se houver.
    fn image_part(reply: &Value) -> Option<&Value> {
        reply["result"]["content"]
            .as_array()?
            .iter()
            .find(|c| c["type"] == json!("image"))
    }

    const ITER_1: &str = "
meta title \"Mascote\"
meta expect height 0.70 0.80
palette pelo #7D5A3C
part tronco
  capsule r=0.16 h=0.14 seg=24 rings=8 color=pelo
  move 0 0.30 0
part cabeca
  sphere r=0.12 seg=24 rings=12 color=pelo
  move 0 0.55 0
model standing
";

    const ITER_2: &str = "
meta title \"Mascote\"
meta expect height 0.70 0.80
palette pelo #7D5A3C
part tronco
  capsule r=0.16 h=0.14 seg=24 rings=8 color=pelo
  move 0 0.32 0
part cabeca
  sphere r=0.14 seg=24 rings=12 color=pelo
  move 0 0.66 0
model standing
";

    #[test]
    fn an_agent_completes_the_method_loop_over_mcp_alone() {
        // O portão da fase 4. Cada passo do método é uma chamada, e a etapa de
        // OLHAR devolve imagem de verdade — não um caminho de arquivo.
        let dir = workspace("loop");
        let srv = Server::new(&dir, false).unwrap();

        // 1. Apresentação.
        let init = srv
            .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                            "params": {"protocolVersion": "2025-03-26"}}))
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], json!("2025-03-26"));
        assert_eq!(init["result"]["serverInfo"]["name"], json!("gbxmesh"));

        // 2. Descobrir a linguagem, em vez de inventar função.
        let api = ok(&call(&srv, 2, "list_api", json!({})));
        assert!(api["primitives"].as_array().unwrap().len() > 8);
        assert!(api["pitfalls"].as_array().unwrap().len() >= 3);

        // 3. CONSTRUIR a iteração 1.
        let built = ok(&call(&srv, 3, "eval", json!({"source": ITER_1})));
        assert!(built["measures"]["triangles"].as_u64().unwrap() > 100);

        // 4. OLHAR: a folha de contato volta como imagem.
        let look = call(&srv, 4, "sheet", json!({"source": ITER_1}));
        let img = image_part(&look).expect("a folha tem de voltar como imagem");
        assert_eq!(img["mimeType"], json!("image/png"));
        let b64 = img["data"].as_str().unwrap();
        assert!(b64.len() > 1_000, "a imagem está vazia: {} bytes", b64.len());
        let sheet_data = ok(&look);
        assert_eq!(sheet_data["views"].as_array().unwrap().len(), 4);

        // 5. MEDIR: o contrato declarado é conferido.
        let check = ok(&call(&srv, 5, "validate", json!({"source": ITER_1})));
        assert_eq!(check["ok"], json!(false), "a altura estava fora da faixa");
        let findings = check["findings"].as_array().unwrap();
        assert!(
            findings.iter().any(|f| f["what"].as_str().unwrap_or("").contains("height")),
            "{findings:?}"
        );

        // 6. CRITICAR e CORRIGIR: a iteração 2 passa.
        let fixed = ok(&call(&srv, 6, "validate", json!({"source": ITER_2})));
        assert_eq!(fixed["ok"], json!(true), "{fixed}");
        assert_eq!(fixed["expect_ok"], json!(true));

        // 7. Comparar as duas revisões, com imagem e número.
        let compare = call(
            &srv,
            7,
            "diff",
            json!({"before": {"source": ITER_1}, "after": {"source": ITER_2}}),
        );
        assert!(image_part(&compare).is_some(), "o diff tem de voltar com imagem");
        let d = ok(&compare);
        assert!(d["deviation"]["max_m"].as_f64().unwrap() > 0.0, "{d}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sheet_fits_the_token_budget() {
        // O outro número do portão: a folha em no máximo 1.500 tokens.
        let dir = workspace("tokens");
        let srv = Server::new(&dir, false).unwrap();
        let reply = call(&srv, 1, "sheet", json!({"source": ITER_1}));
        let data = ok(&reply);
        let cost = data["image"]["approx_tokens"].as_u64().unwrap();
        assert!(cost <= 1_500, "a folha custa {cost} tokens");
        // E o custo é reportado junto com a imagem, não escondido.
        assert!(data["image"]["width"].as_u64().unwrap() > 100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_image_tool_returns_an_image() {
        let dir = workspace("images");
        let srv = Server::new(&dir, false).unwrap();
        for (tool, args) in [
            ("render", json!({"source": ITER_1, "size": 64})),
            ("sheet", json!({"source": ITER_1, "size": 48})),
            ("zoom", json!({"source": ITER_1, "part": "cabeca", "size": 64})),
            ("turntable", json!({"source": ITER_1, "count": 4, "size": 48})),
        ] {
            let reply = call(&srv, 1, tool, args);
            let img = image_part(&reply)
                .unwrap_or_else(|| panic!("`{tool}` tem de devolver imagem"));
            assert_eq!(img["mimeType"], json!("image/png"), "{tool}");
            // Base64 válido e com assinatura de PNG no começo.
            let b64 = img["data"].as_str().unwrap();
            assert!(b64.starts_with("iVBORw0KGgo"), "{tool}: {}", &b64[..12.min(b64.len())]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zoom_warns_that_it_changes_the_scale() {
        // Um agente que compara um zoom com a folha tira conclusão errada; o
        // aviso vai no próprio resultado.
        let dir = workspace("zoomnote");
        let srv = Server::new(&dir, false).unwrap();
        let data = ok(&call(
            &srv,
            1,
            "zoom",
            json!({"source": ITER_1, "part": "cabeca", "size": 48}),
        ));
        let note = data["image"]["note"].as_str().unwrap();
        assert!(note.contains("escala"), "{note}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn measure_tells_whether_parts_touch() {
        let dir = workspace("measure");
        let srv = Server::new(&dir, false).unwrap();
        let data = ok(&call(
            &srv,
            1,
            "measure",
            json!({"source": ITER_1, "part": "tronco", "other": "cabeca"}),
        ));
        assert!(data["center_distance_m"].as_f64().unwrap() > 0.0);
        assert!(data["surface_gap_m"].is_number(), "{data}");
        assert!(data["touching"].is_boolean());
        // Parte inexistente erra com a lista do que existe.
        let bad = call(&srv, 2, "measure", json!({"source": ITER_1, "part": "asa"}));
        assert_eq!(bad["result"]["isError"], json!(true));
        let msg = bad["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("tronco") && msg.contains("cabeca"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writing_is_refused_unless_allowed() {
        let dir = workspace("readonly");
        let ro = Server::new(&dir, false).unwrap();
        assert!(
            !ro.tools().iter().any(|t| t["name"] == json!("build")),
            "`build` não pode nem aparecer na lista em modo de leitura"
        );
        let reply = call(&ro, 1, "build", json!({"source": ITER_1}));
        assert_eq!(reply["result"]["isError"], json!(true));
        let msg = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("leitura"), "{msg}");

        let rw = Server::new(&dir, true).unwrap();
        assert!(rw.tools().iter().any(|t| t["name"] == json!("build")));
        let data = ok(&call(
            &rw,
            2,
            "build",
            json!({"source": ITER_1, "out": "out", "name": "mascote"}),
        ));
        assert!(data["total_bytes"].as_u64().unwrap() > 0);
        assert!(dir.join("out/mascote.glb").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_cannot_escape_the_workspace() {
        let dir = workspace("escape");
        let srv = Server::new(&dir, true).unwrap();
        for path in ["../segredo.gbx", "a/../../fora.gbx"] {
            let reply = call(&srv, 1, "inspect", json!({"model": path}));
            assert_eq!(reply["result"]["isError"], json!(true), "{path}");
            let msg = reply["result"]["content"][0]["text"].as_str().unwrap();
            assert!(msg.contains("relativo") || msg.contains("escapa"), "{path}: {msg}");
        }
        let absolute = if cfg!(windows) { "C:\\x.gbx" } else { "/x.gbx" };
        let reply = call(&srv, 2, "inspect", json!({"model": absolute}));
        assert_eq!(reply["result"]["isError"], json!(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_model_file_in_the_workspace_works() {
        let dir = workspace("file");
        std::fs::write(dir.join("m.gbx"), ITER_2).unwrap();
        let srv = Server::new(&dir, false).unwrap();
        let data = ok(&call(&srv, 1, "inspect", json!({"model": "m.gbx"})));
        assert_eq!(data["meta"]["title"], json!("Mascote"));
        assert!(data["measures"]["triangles"].as_u64().unwrap() > 100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protocol_errors_do_not_kill_the_server() {
        let dir = workspace("protocol");
        let srv = Server::new(&dir, false).unwrap();
        // Notificação não tem resposta.
        assert!(srv
            .handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none());
        // Método desconhecido é erro de protocolo.
        let r = srv
            .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "banana"}))
            .unwrap();
        assert_eq!(r["error"]["code"], json!(-32601));
        // Ferramenta desconhecida é erro de resultado, não de protocolo: o
        // agente precisa ler a mensagem e corrigir.
        let r = call(&srv, 2, "naoexiste", json!({}));
        assert_eq!(r["result"]["isError"], json!(true));
        assert!(r.get("error").is_none());
        // Argumento faltando também.
        let r = call(&srv, 3, "eval", json!({}));
        assert_eq!(r["result"]["isError"], json!(true));
        assert!(r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("source"));
        // Linha torta no fluxo não derruba o servidor, e o que vem depois é atendido.
        let input = "{\"nao e json\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n";
        let mut out = Vec::new();
        srv.serve(input.as_bytes(), &mut out).unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["error"]["code"], json!(-32700));
        assert_eq!(lines[1]["id"], json!(9));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_tool_list_describes_every_tool() {
        let dir = workspace("list");
        let srv = Server::new(&dir, true).unwrap();
        let tools = srv.tools();
        assert_eq!(tools.len(), TOOLS.len());
        for t in &tools {
            let name = t["name"].as_str().unwrap();
            assert!(
                t["description"].as_str().unwrap().len() > 40,
                "`{name}` precisa de uma descrição que diga quando usar"
            );
            assert_eq!(t["inputSchema"]["type"], json!("object"), "{name}");
            assert_eq!(t["inputSchema"]["additionalProperties"], json!(false), "{name}");
        }
        // As ferramentas de imagem precisam dizer isso na descrição, senão o
        // agente não sabe que pode olhar.
        for name in ["render", "sheet", "zoom", "turntable", "diff"] {
            let t = tools.iter().find(|t| t["name"] == json!(name)).unwrap();
            let d = t["description"].as_str().unwrap().to_lowercase();
            assert!(d.contains("imagem"), "`{name}`: {d}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Grava referências sintéticas no espaço de trabalho e devolve a lista de
    /// argumentos, com a altura real medida.
    fn write_references(dir: &Path, src: &str) -> (Value, f64) {
        let model = gbx_lang::parse(src).unwrap();
        let mesh = model
            .graph
            .eval_main(&gbx_graph::Cache::memory_only())
            .unwrap()
            .mesh;
        std::fs::create_dir_all(dir.join("ref")).unwrap();
        let mut list = Vec::new();
        for (view, cam) in [
            ("front", gbx_render::Camera::FRONT),
            ("left", gbx_render::Camera::LEFT),
        ] {
            let mut o = gbx_render::RenderOptions::default().size(192, 192);
            o.camera = cam;
            o.style = gbx_render::Style::Mask;
            o.outline = false;
            o.frame = mesh.used_bounds();
            let file = format!("ref/{view}.png");
            gbx_render::render(&mesh, &o).save(&dir.join(&file)).unwrap();
            list.push(json!({
                "path": file, "view": view,
                "source": "render sintético do gbxmesh, para teste",
                "label": view,
            }));
        }
        let height = mesh.used_bounds().unwrap().size().y;
        (json!(list), height)
    }

    #[test]
    fn reference_tools_report_iou_registration_and_provenance() {
        // O portão da fase 5: IoU por vista, erro de registro, e procedência
        // obrigatória no registro de auditoria.
        let dir = workspace("ref");
        let srv = Server::new(&dir, false).unwrap();
        let (refs, height) = write_references(&dir, ITER_2);
        let base = json!({"references": refs, "height_m": height});

        // Registro: máscaras, erro e procedência, com imagem para conferir.
        let look = call(&srv, 1, "reference_inspect", base.clone());
        assert!(image_part(&look).is_some(), "as máscaras têm de voltar como imagem");
        let audit = ok(&look);
        assert_eq!(audit["hash_algorithm"], json!("sha256"));
        for r in audit["references"].as_array().unwrap() {
            assert_eq!(r["sha256"].as_str().unwrap().len(), 64);
            assert!(!r["source"].as_str().unwrap().is_empty());
        }
        let reg = &audit["registration"];
        assert!(reg["error"].as_f64().unwrap() >= 0.0, "{reg}");
        assert_eq!(reg["declared_height_m"].as_f64().unwrap(), height);

        // Crítica: IoU por vista contra o próprio modelo, com sobreposição.
        let mut args = base.clone();
        args["source"] = json!(ITER_2);
        let verdict = call(&srv, 2, "reference_critic", args);
        assert!(image_part(&verdict).is_some(), "a sobreposição tem de voltar como imagem");
        let d = ok(&verdict);
        let views = d["views"].as_array().unwrap();
        assert_eq!(views.len(), 2);
        for v in views {
            assert!(v["iou"].as_f64().unwrap() > 0.97, "{v}");
            assert!(v["label"].is_string());
        }
        assert!(d["height_error"].as_f64().unwrap() < 0.02, "{d}");

        // Um modelo errado derruba o IoU.
        let mut args = base.clone();
        args["source"] = json!(ITER_1);
        let worse = ok(&call(&srv, 3, "reference_critic", args));
        assert!(
            worse["worst_iou"].as_f64().unwrap() < d["worst_iou"].as_f64().unwrap(),
            "o modelo anterior devia pontuar pior"
        );

        // Casco visual: envelope, com o aviso junto.
        let hull = call(&srv, 4, "reference_hull", {
            let mut a = base.clone();
            a["resolution"] = json!(32);
            a["size"] = json!(128);
            a
        });
        assert!(image_part(&hull).is_some());
        let h = ok(&hull);
        assert!(h["warning"].as_str().unwrap().contains("ENVELOPE"));
        assert!(h["hull"]["is_upper_bound"] == json!(true));
        assert!(h["hull"]["filled_voxels"].as_u64().unwrap() > 10, "{h}");

        // Paleta sai pronta para colar.
        let pal = ok(&call(&srv, 5, "reference_palette", base.clone()));
        assert!(pal["gbx"].as_str().unwrap().contains("palette cor_1 #"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_unwrap_tool_returns_the_atlas_as_an_image() {
        let dir = workspace("unwrap");
        let srv = Server::new(&dir, false).unwrap();
        let reply = call(
            &srv,
            1,
            "unwrap",
            json!({"source": ITER_2, "size": 128, "spread": 55.0}),
        );
        let img = image_part(&reply).expect("o atlas tem de voltar como imagem");
        assert_eq!(img["mimeType"], json!("image/png"));
        let d = ok(&reply);
        assert!(d["charts"].as_u64().unwrap() > 0, "{d}");
        assert!(d["stretch"]["max"].as_f64().unwrap() < 3.0, "{d}");
        assert!(d["texel_density"]["mean_per_m"].as_f64().unwrap() > 0.0);
        // A costura divide vértice: a malha com UV tem mais.
        let m = &d["mesh"];
        assert!(
            m["vertices_after"].as_u64().unwrap() >= m["vertices_before"].as_u64().unwrap(),
            "{m}"
        );
        // E a nota sobre densidade explica a diferença entre as duas dispersões.
        assert!(d["texel_density"]["note"].as_str().unwrap().contains("conforme"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reference_without_a_source_is_refused() {
        // Procedência é obrigatória em todo caminho, sem exceção.
        let dir = workspace("prov");
        let srv = Server::new(&dir, false).unwrap();
        let (mut refs, height) = write_references(&dir, ITER_2);
        refs[0]["source"] = json!("");
        let reply = call(
            &srv,
            1,
            "reference_inspect",
            json!({"references": refs, "height_m": height}),
        );
        assert_eq!(reply["result"]["isError"], json!(true));
        let msg = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("source") && msg.contains("licença"), "{msg}");

        // E a altura real também é obrigatória: silhueta não tem escala.
        let (refs, _) = write_references(&dir, ITER_2);
        let reply = call(&srv, 2, "reference_inspect", json!({"references": refs}));
        assert_eq!(reply["result"]["isError"], json!(true));
        let msg = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("height_m"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_workspace_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join("gbxmesh-nao-existe-de-jeito-nenhum");
        assert!(Server::new(&missing, false).is_err());
    }

    #[test]
    fn verify_reports_the_field_comparison() {
        let dir = workspace("verify");
        let srv = Server::new(&dir, false).unwrap();
        // Resolução fina o bastante para haver bloco a podar: numa esfera
        // pequena com célula grossa, todos os blocos contêm superfície e a poda
        // é zero por geometria, não por defeito.
        let src = "
field bola res=0.015
  sphere 0,0,0 0.3
";
        let data = ok(&call(&srv, 1, "verify", json!({"source": src, "silhouette": 96})));
        assert_eq!(data["ok"], json!(true), "{data}");
        let f = &data["fields"][0];
        assert!(f["worst_iou"].as_f64().unwrap() >= 0.98, "{f}");
        assert!(f["pruned_percent"].as_f64().unwrap() > 0.0);
        // Modelo sem campo erra com mensagem clara.
        let bad = call(&srv, 2, "verify", json!({"source": "part a\n  cube"}));
        assert_eq!(bad["result"]["isError"], json!(true));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
