//! `gbxmesh`: a linha de comando.
//!
//! Fases 0 e 1 do projeto: construir a partir de um arquivo `.gbx`, medir,
//! exportar, e reaproveitar trabalho entre builds pelo cache de nó. Render,
//! campo de distância, MCP, UV e rig entram nas fases seguintes.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use gbx_core::Srgb;
use gbx_graph::{Cache, Evaluated};
use gbx_io::Format;
use gbx_mesh::{prims, Mesh};

mod demos;
mod editor;
mod fit;
mod manifest;
mod report;

use report::TriangleCount as _;

/// Nome da pasta de cache, por convenção ao lado do modelo.
const CACHE_DIR: &str = ".gbxcache";

#[derive(Parser)]
#[command(
    name = "gbxmesh",
    version,
    about = "gbxmesh — motor de geometria como código",
    long_about = "gbxmesh constrói modelos 3D a partir de arquivos .gbx, mede o que construiu \
e exporta em formato indexado.\n\nConvenções: metro, Y para cima, frente em +Z. Toda primitiva \
nasce centrada na origem; apoiar é a operação `ground`."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Constrói um arquivo .gbx e escreve os artefatos.
    Build {
        /// Arquivo .gbx.
        model: PathBuf,
        /// Pasta de saída.
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Formatos, separados por vírgula: glb, obj, stl, ply.
        #[arg(short, long, default_value = "glb")]
        formats: String,
        /// Não usa o cache de disco (o de memória continua, dentro do build).
        #[arg(long)]
        no_cache: bool,
        /// Pasta do cache. O padrão é `.gbxcache` ao lado do modelo.
        #[arg(long)]
        cache_dir: Option<PathBuf>,
    },

    /// Mede um arquivo .gbx sem escrever artefato.
    Inspect {
        model: PathBuf,
        #[arg(long)]
        no_cache: bool,
        #[arg(long)]
        cache_dir: Option<PathBuf>,
    },

    /// Renderiza uma vista do modelo.
    Render {
        model: PathBuf,
        /// `<morph>@<peso>`, repetível. Aplica os alvos como um motor
        /// aplicaria: soma dos deltas pelos pesos.
        #[arg(long)]
        morph: Vec<String>,
        #[arg(short, long)]
        out: PathBuf,
        /// front, left, back, right, three_quarter, top, game, ou `yaw,pitch`.
        #[arg(long, default_value = "front")]
        view: String,
        /// studio, toon ou mask.
        #[arg(long, default_value = "studio")]
        style: String,
        #[arg(long, default_value_t = 512)]
        size: usize,
        /// Unidade da régua em metros.
        #[arg(long)]
        ruler: Option<f64>,
        /// Escreve as cotas da caixa envolvente.
        #[arg(long)]
        dimensions: bool,
        /// Desliga sombra, oclusão e contorno.
        #[arg(long)]
        fast: bool,
        /// Aproxima a câmera. 1 enquadra o modelo inteiro, 4 mostra um quarto
        /// dele. Serve para olhar um defeito de perto sem gerar uma imagem
        /// enorme e jogar fora quase toda ela.
        #[arg(long, default_value_t = 1.0)]
        zoom: f64,
        /// Contorno de tinta. Ligado separa peça de peça em miniatura; para
        /// uma cena grande ele vira ruído, porque cada folha ganha borda.
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        outline: bool,
        /// Renderiza o modelo POSADO: `--pose <animação>@<segundo>`.
        ///
        /// Um rig que não pode ser olhado é um rig que ninguém sabe se está
        /// certo. A engine faz isto na GPU; aqui é na CPU, para ver.
        #[arg(long)]
        pose: Option<String>,
    },

    /// Folha de contato: várias vistas numa tira, na mesma escala.
    Sheet {
        model: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        /// Vistas separadas por vírgula.
        #[arg(long, default_value = "front,left,back,three_quarter")]
        views: String,
        #[arg(long, default_value_t = 320)]
        size: usize,
        #[arg(long, default_value = "studio")]
        style: String,
        #[arg(long)]
        fast: bool,
    },

    /// Relatório do rig: pesos e qualidade da deformação numa pose.
    Rig {
        model: PathBuf,
        /// `<animação>@<segundo>`. Sem isto, mede o quadro do meio de cada
        /// animação — que é onde o defeito costuma estar.
        #[arg(long)]
        pose: Option<String>,
    },

    /// Desdobra a UV e assa os mapas do atlas.
    Uv {
        model: PathBuf,
        /// Pasta de saída dos mapas e da malha com UV.
        #[arg(short, long, default_value = "out/uv")]
        out: PathBuf,
        /// Resolução do atlas.
        #[arg(long, default_value_t = 1024)]
        size: usize,
        /// Folga entre charts, em texels.
        #[arg(long, default_value_t = 4)]
        padding: usize,
        /// Ângulo máximo entre a normal da face e a média do chart.
        #[arg(long, default_value_t = 55.0)]
        spread: f64,
        /// Raios por texel na oclusão de ambiente.
        #[arg(long, default_value_t = 24)]
        ao_samples: usize,
        /// Limite de estiramento acima do qual o comando reprova.
        #[arg(long, default_value_t = 2.5)]
        max_stretch: f64,
        /// Fração máxima de texels sobrepostos aceita. O LSCM não garante
        /// injetividade, então zero absoluto não é promessa que se possa fazer.
        #[arg(long, default_value_t = 1e-4)]
        max_overlap: f64,
    },

    /// Abre o editor de nós no navegador, com prévia ao vivo.
    ///
    /// Serve uma página local e nada mais: escuta só em 127.0.0.1 e grava
    /// apenas no arquivo passado aqui.
    Edit {
        model: PathBuf,
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// Não abrir o navegador sozinho.
        #[arg(long)]
        no_open: bool,
    },

    /// Ajusta as proporções de um corpo contra silhuetas de referência.
    ///
    /// É uma busca, não inferência de forma a partir de foto: o motor gera um
    /// corpo, desenha a silhueta nas mesmas vistas e mede a sobreposição.
    Fit {
        #[command(flatten)]
        input: RefInput,
        /// Lados de cada anel do corpo.
        #[arg(long, default_value_t = 12)]
        sides: usize,
        /// Rodadas de refino. Cada uma usa metade do passo da anterior.
        #[arg(long, default_value_t = 4)]
        rounds: usize,
        /// Passo inicial dos multiplicadores.
        #[arg(long, default_value_t = 0.24)]
        step: f64,
        /// Resolução das máscaras comparadas.
        #[arg(long, default_value_t = 192)]
        size: usize,
        /// Ajusta também a altura, em vez de confiar na declarada.
        #[arg(long)]
        fit_height: bool,
        /// Grava o bloco `.gbx` resultante.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Entrada por imagem de referência.
    ///
    /// Não é image-to-3D: nenhum passo usa modelo treinado. O que existe é
    /// extração de silhueta, registro por altura declarada, paleta, casco
    /// visual (um envelope, para blockout) e crítica por IoU.
    Ref {
        #[command(subcommand)]
        action: RefAction,
    },

    /// Serve o protocolo MCP sobre entrada e saída padrão.
    Mcp {
        /// Pasta que o servidor pode ler.
        #[arg(long, default_value = ".")]
        workspace: PathBuf,
        /// Permite a ferramenta `build`, que escreve em disco.
        #[arg(long)]
        allow_write: bool,
    },

    /// Compara o malhador rápido com o de referência, campo por campo.
    ///
    /// É o instrumento do portão da fase 2: mede tempo, triângulos, poda e IoU
    /// de silhueta entre os dois malhadores. Sai com código 1 se algum campo
    /// ficar abaixo do IoU mínimo.
    Verify {
        model: PathBuf,
        /// IoU mínimo aceitável entre o rápido e a referência.
        #[arg(long, default_value_t = 0.98)]
        min_iou: f64,
        /// Resolução da silhueta usada na comparação.
        #[arg(long, default_value_t = 256)]
        silhouette: usize,
    },

    /// Mostra o grafo de operações do modelo (formato .gbxg).
    Graph {
        model: PathBuf,
        /// Grava num arquivo em vez de imprimir.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Inspeciona ou limpa o cache de disco.
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },

    /// Modelos embutidos em Rust (o que a linguagem ainda não expressa).
    Demo {
        /// Nome do modelo, ou `list`.
        name: String,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        #[arg(short, long, default_value = "glb")]
        formats: String,
    },

    /// Gera uma primitiva isolada.
    Prim {
        /// cube, plane, grid, sphere, icosphere, cylinder, cone, frustum, capsule, torus, vase
        kind: String,
        /// Arquivo de saída; a extensão escolhe o formato.
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 1.0)]
        width: f64,
        #[arg(long, default_value_t = 1.0)]
        height: f64,
        #[arg(long, default_value_t = 1.0)]
        depth: f64,
        #[arg(long, default_value_t = 0.5)]
        radius: f64,
        /// Raio secundário (toro, tronco de cone).
        #[arg(long, default_value_t = 0.15)]
        radius2: f64,
        #[arg(long, default_value_t = 32)]
        segments: usize,
        /// Anéis ou subdivisões.
        #[arg(long, default_value_t = 16)]
        rings: usize,
        #[arg(long, default_value = "#9AA0A6")]
        color: String,
        /// Apoia a malha em y = 0.
        #[arg(long)]
        ground: bool,
    },
}

/// Argumentos comuns das ações de referência.
#[derive(clap::Args, Clone)]
struct RefInput {
    /// Imagem e vista, no formato `vista=caminho.png`. Repita para cada vista.
    #[arg(long = "image", value_name = "VISTA=ARQUIVO", required = true)]
    images: Vec<String>,
    /// Altura real do objeto em metros. Silhueta não tem escala, então é obrigatória.
    #[arg(long)]
    height: f64,
    /// De onde as imagens vieram e sob que licença. Obrigatório.
    #[arg(long)]
    source: String,
    /// Tolerância de cor do fundo, 0 a 1.
    #[arg(long, default_value_t = 0.08)]
    tolerance: f64,
    /// Cor de fundo #RRGGBB; força o método por croma.
    #[arg(long)]
    background: Option<String>,
}

#[derive(Subcommand)]
enum RefAction {
    /// Extrai as máscaras, registra e mostra a procedência.
    Inspect {
        #[command(flatten)]
        input: RefInput,
        /// Grava a tira de máscaras extraídas.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Extrai uma paleta pronta para colar num .gbx.
    Palette {
        #[command(flatten)]
        input: RefInput,
        #[arg(long, default_value_t = 6)]
        colors: usize,
    },
    /// Casco visual das silhuetas. É um envelope, para blockout.
    Hull {
        #[command(flatten)]
        input: RefInput,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 48)]
        resolution: usize,
    },
    /// Compara um modelo com as referências: IoU por vista e sobreposição.
    Critic {
        #[command(flatten)]
        input: RefInput,
        /// Arquivo .gbx do modelo.
        model: PathBuf,
        /// Grava a tira de sobreposições.
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 256)]
        size: usize,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Quantos blobs e quantos bytes há no cache.
    Stats {
        /// Pasta do cache.
        #[arg(long, default_value = CACHE_DIR)]
        dir: PathBuf,
    },
    /// Apaga o cache de disco.
    Clear {
        #[arg(long, default_value = CACHE_DIR)]
        dir: PathBuf,
    },
}

fn parse_formats(s: &str) -> Result<Vec<Format>> {
    let mut out = Vec::new();
    for raw in s.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let f = Format::from_extension(token)
            .with_context(|| format!("formato desconhecido: {token} (use glb, obj, stl ou ply)"))?;
        if !out.contains(&f) {
            out.push(f);
        }
    }
    if out.is_empty() {
        bail!("nenhum formato pedido");
    }
    Ok(out)
}

/// Monta o cache: pasta explícita, ou `.gbxcache` ao lado do modelo.
fn cache_for(model: &Path, no_cache: bool, dir: Option<&Path>) -> Cache {
    if no_cache {
        return Cache::memory_only();
    }
    match dir {
        Some(d) => Cache::with_dir(d),
        None => Cache::with_dir(
            model
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .join(CACHE_DIR),
        ),
    }
}

/// Lê e avalia um `.gbx`, devolvendo o modelo, o resultado e o tempo de leitura.
fn evaluate(model: &Path, cache: &Cache) -> Result<(gbx_lang::Model, Evaluated, f64)> {
    let t0 = Instant::now();
    let parsed = gbx_lang::load(model)
        .with_context(|| format!("falhou lendo {}", model.display()))?;
    let parse_millis = t0.elapsed().as_secs_f64() * 1000.0;
    let ev = parsed
        .graph
        .eval_main(cache)
        .with_context(|| format!("falhou avaliando {}", model.display()))?;
    Ok((parsed, ev, parse_millis))
}

fn primitive(c: &Command) -> Result<Mesh> {
    let Command::Prim {
        kind,
        width,
        height,
        depth,
        radius,
        radius2,
        segments,
        rings,
        color,
        ground,
        ..
    } = c
    else {
        unreachable!("primitive só é chamada para Prim")
    };
    let col = Srgb::parse(color).with_context(|| format!("cor inválida: {color} (use #RRGGBB)"))?;
    let m = match kind.as_str() {
        "cube" => prims::cube(*width, *height, *depth, col),
        "plane" => prims::plane(*width, *depth, col),
        "grid" => prims::grid(*width, *depth, *segments, *segments, col),
        "sphere" => prims::sphere(*radius, *segments, *rings, col),
        "icosphere" => prims::icosphere(*radius, (*rings).min(5), col),
        "cylinder" => prims::cylinder(*radius, *height, *segments, col),
        "cone" => prims::cone(*radius, *height, *segments, col),
        "frustum" => prims::frustum(*radius, *radius2, *height, *segments, col),
        "capsule" => prims::capsule(*radius, *height, *segments, *rings, col),
        "torus" => prims::torus(*radius, *radius2, *segments, *rings, col),
        "vase" => prims::lathe(&demos::vase_profile(), *segments, col, true).named("vase"),
        other => bail!(
            "primitiva desconhecida: {other}\ndisponíveis: cube, plane, grid, sphere, icosphere, \
cylinder, cone, frustum, capsule, torus, vase"
        ),
    };
    Ok(if *ground { m.on_ground() } else { m })
}

/// Calcula os alvos de morph contra a malha que de fato saiu.
///
/// O delta é por vértice, na ordem da malha. Se o pipeline mexeu nela depois
/// do corpo — orçamento, solda do modelo, qualquer operação que mude a
/// contagem — o delta deixa de valer, e aplicá-lo mesmo assim não daria erro
/// em lugar nenhum: o modelo abriria e o personagem se contorceria.
///
/// Então a função COMPARA antes: reconstrói o corpo base e confere que ele é
/// a malha exportada, vértice a vértice. Quando não é, devolve nada e diz por
/// quê — um morph a menos é um aborrecimento, um morph errado é um defeito
/// que ninguém liga ao corpo.
fn build_morphs(
    final_mesh: &Mesh,
    set: &gbx_lang::MorphSet,
) -> (Vec<gbx_io::gltf::MorphData>, serde_json::Value) {
    let (base, _) = set.base.build();
    if base.vertex_count() != final_mesh.vertex_count() {
        return (
            Vec::new(),
            serde_json::json!({
                "applied": false,
                "why": format!(
                    "a malha exportada tem {} vértices e o corpo base {}: alguma operação \
                     depois do `body` mudou a malha, e o delta deixaria de valer",
                    final_mesh.vertex_count(),
                    base.vertex_count()
                ),
            }),
        );
    }
    let fora = base
        .positions()
        .iter()
        .zip(final_mesh.positions())
        .any(|(a, b)| (0..3).any(|k| (a[k] - b[k]).abs() > 1e-4));
    if fora {
        return (
            Vec::new(),
            serde_json::json!({
                "applied": false,
                "why": "a malha exportada tem a mesma contagem do corpo base mas outras \
                        posições: o corpo foi transformado depois, e o delta ficaria torto",
            }),
        );
    }
    let mut saida = Vec::new();
    let mut resumo = Vec::new();
    for (nome, corpo) in &set.variants {
        let (m, _) = corpo.build();
        if m.vertex_count() != base.vertex_count() {
            continue;
        }
        let deltas: Vec<[f32; 3]> = m
            .positions()
            .iter()
            .zip(base.positions())
            .map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]])
            .collect();
        let maior = deltas
            .iter()
            .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
            .fold(0.0f32, f32::max);
        resumo.push(serde_json::json!({
            "morph": nome,
            "max_move_m": (maior as f64 * 1000.0).round() / 1000.0,
        }));
        saida.push(gbx_io::gltf::MorphData {
            name: nome.clone(),
            positions: deltas,
        });
    }
    (
        saida,
        serde_json::json!({
            "applied": true,
            "targets": resumo,
            "note": "a solda do exportador fica DESLIGADA com morph: o delta é por vértice \
                     na ordem da malha, e soldar reordenaria a lista",
        }),
    )
}

/// Desenha a textura autoral: desdobra, assa a cor de vértice como fundo e
/// pinta os decalques por cima.
///
/// A cor de vértice continua sendo a base, não é substituída. Todo o trabalho
/// de cor já feito num modelo continua valendo, e a textura acrescenta só o
/// que a cor de vértice não consegue: o detalhe menor que um triângulo.
fn draw_texture(
    mesh: &Mesh,
    spec: &gbx_lang::TextureSpec,
) -> Result<(Mesh, gbx_render::Image, serde_json::Value)> {
    let (uvm, uv_report) = gbx_uv::unwrap(mesh, &gbx_uv::UvOptions::default());
    let Some(g) = gbx_bake::gbuffer(&uvm, spec.size) else {
        anyhow::bail!("a textura pediu atlas mas o desdobramento não produziu UV");
    };
    let base = gbx_bake::albedo(&uvm, &g);
    let (pintada, decal_report) = gbx_bake::paint(&base, &g, &spec.decals);
    let final_img = gbx_bake::dilate(&pintada, &g.valid, spec.padding.max(2));
    let mut v = decal_report.to_json();
    v["atlas"] = serde_json::json!({
        "size": spec.size,
        "coverage": (g.coverage() * 10_000.0).round() / 10_000.0,
        "stretch_max": (uv_report.stretch_max * 1000.0).round() / 1000.0,
        "charts": uv_report.charts,
    });
    Ok((uvm.with_material(&spec.slot), final_img, v))
}

fn write_all(
    mesh: &Mesh,
    out: &Path,
    stem: &str,
    formats: &[Format],
    skin: Option<&gbx_io::gltf::SkinData>,
    textures: &[gbx_io::gltf::TextureData],
    morphs: &[gbx_io::gltf::MorphData],
) -> Result<Vec<(String, usize)>> {
    std::fs::create_dir_all(out).with_context(|| format!("não consegui criar {}", out.display()))?;
    let mut artifacts = Vec::new();
    for f in formats {
        let path = out.join(format!("{stem}.{}", f.extension()));
        match (f, skin) {
            // Só o glTF carrega skin. OBJ e STL não têm onde pôr, e exportar
            // o personagem em pose de bind sem avisar seria mentira por
            // omissão — o relatório diz quais formatos ficaram sem.
            (Format::Glb, s) => {
                let o = gbx_io::gltf::GlbOptions {
                    skin: s.cloned(),
                    textures: textures.to_vec(),
                    morphs: morphs.to_vec(),
                    ..Default::default()
                };
                gbx_io::write_glb(mesh, &path, &o)
            }
            _ => gbx_io::write(mesh, &path),
        }
        .with_context(|| format!("falhou escrevendo {}", path.display()))?;
        let bytes = std::fs::metadata(&path)?.len() as usize;
        artifacts.push((path.display().to_string(), bytes));
    }
    Ok(artifacts)
}

/// Aplica uma pose do modelo na malha, para olhar o rig.
///
/// `<animação>@<segundo>`; sem o `@`, o primeiro quadro. A interpolação entre
/// quadros é linear no ÂNGULO, igual à que o glTF declara — se fosse diferente
/// o render mostraria uma coisa e a engine outra.
fn pose_model(model: &gbx_lang::Model, mesh: &Mesh, spec: &str) -> Result<Mesh> {
    let rig = model
        .rig
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("este modelo não tem `rig`"))?;
    let (nome, tempo) = match spec.split_once('@') {
        None => (spec, None),
        Some((n, t)) => (n, Some(t.parse::<f64>().map_err(|_| {
            anyhow::anyhow!("`{t}` não é um tempo em segundos")
        })?)),
    };
    let clip = rig
        .clips
        .iter()
        .find(|c| c.name == nome)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "animação desconhecida: `{nome}`. O modelo tem: {}",
                rig.clips
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    if clip.frames.is_empty() {
        bail!("a animação `{nome}` não tem quadro");
    }
    let t = tempo.unwrap_or(clip.frames[0].0);
    // Interpola entre os dois quadros que cercam o tempo.
    let pose = {
        let mut antes = &clip.frames[0];
        let mut depois = &clip.frames[clip.frames.len() - 1];
        for par in clip.frames.windows(2) {
            if par[0].0 <= t && t <= par[1].0 {
                antes = &par[0];
                depois = &par[1];
                break;
            }
        }
        let span = depois.0 - antes.0;
        let f = if span.abs() < 1e-12 {
            0.0
        } else {
            ((t - antes.0) / span).clamp(0.0, 1.0)
        };
        let mut p = gbx_rig::Pose::rest(rig.skeleton.len());
        for i in 0..rig.skeleton.len() {
            let a = antes.1.euler.get(i).copied().unwrap_or_default();
            let b = depois.1.euler.get(i).copied().unwrap_or_default();
            p.set(i, a + (b - a) * f);
        }
        p
    };
    let (skin, _) = gbx_rig::bind(mesh, &rig.skeleton, &rig.bind);
    // Devolve a malha posada CRUA: quem quer render recalcula as normais,
    // quem quer medir precisa da lista de índices intacta.
    Ok(gbx_rig::pose_mesh(mesh, &rig.skeleton, &skin, &pose))
}

/// Relatório de colisão reconstruído a partir do proxy já avaliado.
///
/// O nó do grafo devolve só a malha; os números do proxy (volume, inflação) são
/// recalculados aqui para o manifesto, em vez de atravessarem o cache.
fn collision_report(source: &Mesh, proxy: &Mesh) -> Option<gbx_remesh::CollisionReport> {
    if proxy.is_empty() {
        return None;
    }
    let source_volume = source.volume().abs();
    let volume = proxy.volume().abs();
    let inflation = if source_volume > 0.0 {
        volume / source_volume
    } else {
        f64::INFINITY
    };
    // O tipo vem do nome da parte que o proxy carrega, não de palpite pela
    // contagem de partes — que estava sempre errado.
    let kind = match proxy.parts_or_whole().first().map(|p| p.name.clone()) {
        Some(n) if n.contains("boxes") => "part_boxes",
        Some(n) if n.contains("hull") => "convex_hull",
        _ => "unknown",
    };
    Some(gbx_remesh::CollisionReport {
        kind: kind.to_string(),
        triangles: proxy.triangle_count(),
        volume,
        source_volume,
        inflation,
        // A folga e a margem são medidas no crate de colisão. Aqui o proxy já
        // veio pronto do grafo, possivelmente do cache: `None` é a resposta
        // honesta, e o manifesto omite o campo.
        max_outside: None,
        safety_scale: None,
        tight: inflation.is_finite() && inflation <= 1.5,
    })
}

/// Monta o conjunto de referências a partir dos argumentos da linha de comando.
fn reference_set(input: &RefInput) -> Result<gbx_ref::ReferenceSet> {
    if input.source.trim().is_empty() {
        bail!("--source é obrigatório: imagem de referência tem dono, e a origem vai para o \
registro de auditoria junto com o SHA-256");
    }
    let o = gbx_ref::MaskOptions {
        tolerance: input.tolerance,
        background: input
            .background
            .as_deref()
            .map(|s| {
                gbx_core::Srgb::parse(s)
                    .with_context(|| format!("cor de fundo inválida: {s}"))
            })
            .transpose()?,
    };
    let mut refs = Vec::with_capacity(input.images.len());
    for spec in &input.images {
        let (view, path) = spec.split_once('=').with_context(|| {
            format!("`{spec}`: escreva `vista=arquivo.png`, por exemplo `front=ref/frente.png`")
        })?;
        refs.push(
            gbx_ref::ReferenceSet::load(
                Path::new(path),
                view,
                view,
                input.source.trim(),
                &o,
            )
            .map_err(|e| anyhow::anyhow!("{path}: {e}"))?,
        );
    }
    gbx_ref::ReferenceSet::new(refs, input.height).map_err(|e| anyhow::anyhow!("{e}"))
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_string()
}

fn print_json(v: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// Código de saída 1 quando um contrato `expect` falhou: um script de CI precisa
/// disso para reprovar sem interpretar JSON.
fn exit_code(report: &serde_json::Value) -> i32 {
    i32::from(report["expect_ok"] == serde_json::json!(false))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut failed = false;

    match &cli.command {
        Command::Build {
            model,
            out,
            formats,
            no_cache,
            cache_dir,
        } => {
            let formats = parse_formats(formats)?;
            let cache = cache_for(model, *no_cache, cache_dir.as_deref());
            let (parsed, ev, parse_millis) = evaluate(model, &cache)?;
            let stem = stem_of(model);
            // Rig: os pesos são calculados sobre a malha FINAL, depois de
            // orçamento e solda. Calcular antes amarraria peso a vértice que
            // a decimação vai apagar.
            let rig = parsed.rig.as_ref().map(|r| {
                let (skin, relatorio) = gbx_rig::bind(&ev.mesh, &r.skeleton, &r.bind);
                let dados = gbx_rig::skin_data(&r.skeleton, &skin, &r.clips);
                (dados, relatorio, skin)
            });
            // A textura vem ANTES da escrita: ela devolve a malha com UV, e é
            // essa malha que vai para o arquivo. Desdobrar depois de escrever
            // exportaria o modelo sem coordenada de textura, com a textura
            // dentro dele — o pior dos dois mundos.
            let (mesh_final, texturas, texture_report) = match &parsed.meta.texture {
                None => (ev.mesh.clone(), Vec::new(), None),
                Some(spec) => {
                    let (m, img, rel) = draw_texture(&ev.mesh, spec)?;
                    let png = img.to_png();
                    std::fs::create_dir_all(out).ok();
                    let caminho = out.join(format!("{stem}.{}.png", spec.slot));
                    std::fs::write(&caminho, &png)?;
                    (
                        m,
                        vec![gbx_io::gltf::TextureData {
                            slot: spec.slot.clone(),
                            png,
                        }],
                        Some(rel),
                    )
                }
            };
            let (morphs, morph_report) = match &parsed.morphs {
                None => (Vec::new(), None),
                Some(set) => {
                    let (m, rel) = build_morphs(&mesh_final, set);
                    (m, Some(rel))
                }
            };
            let artifacts = write_all(
                &mesh_final,
                out,
                &stem,
                &formats,
                rig.as_ref().map(|(d, _, _)| d),
                &texturas,
                &morphs,
            )?;

            // Saídas nomeadas além de `model`: níveis de detalhe e colisão. Cada
            // uma é um nó do grafo, então passa pelo mesmo cache.
            let mut entries = vec![manifest::Artifact {
                name: "model".to_string(),
                path: artifacts[0].0.clone(),
                bytes: artifacts[0].1,
                mesh: ev.mesh.clone(),
                deviation: None,
                collision: None,
            }];
            let main_format = formats[0];
            for (name, node) in parsed.graph.outputs() {
                if name == "model" {
                    continue;
                }
                let sub = parsed.graph.eval(*node, &cache)?;
                let path = out.join(format!("{stem}.{name}.{}", main_format.extension()));
                gbx_io::write(&sub.mesh, &path)
                    .with_context(|| format!("falhou escrevendo {}", path.display()))?;
                let bytes = std::fs::metadata(&path)?.len() as usize;
                let is_collision = name == "collision";
                entries.push(manifest::Artifact {
                    name: name.clone(),
                    path: path.display().to_string(),
                    bytes,
                    deviation: (!is_collision && !sub.mesh.is_empty())
                        .then(|| gbx_remesh::measure(&ev.mesh, &sub.mesh, 4_000)),
                    collision: is_collision
                        .then(|| collision_report(&ev.mesh, &sub.mesh))
                        .flatten(),
                    mesh: sub.mesh,
                });
            }
            // O relatório do rig entra junto dos outros: quantos vértices
            // ficaram órfãos, quantos têm peso vazando entre membros.
            let mut reports = ev.reports.clone();
            if let Some((dados, relatorio, _)) = &rig {
                let mut v = relatorio.to_json();
                v["clips"] = serde_json::json!(dados
                    .clips
                    .iter()
                    .map(|c| serde_json::json!({
                        "name": c.name,
                        "frames": c.times.len(),
                        "channels": c.rotations.iter().filter(|r| !r.is_empty()).count(),
                        "seconds": c.times.last().copied().unwrap_or(0.0),
                    }))
                    .collect::<Vec<_>>());
                v["skeleton"] = parsed
                    .rig
                    .as_ref()
                    .map(|r| r.skeleton.to_json())
                    .unwrap_or(serde_json::Value::Null);
                v["formats_without_skin"] = serde_json::json!(formats
                    .iter()
                    .filter(|f| **f != Format::Glb)
                    .map(|f| f.extension())
                    .collect::<Vec<_>>());
                reports.push(v);
            }
            let mut man = manifest::build(&stem, &parsed, &entries, &reports);
            if let Some(tr) = texture_report {
                man["texture"] = tr;
            }
            if let Some(mr) = morph_report {
                man["morphs"] = mr;
            }
            let (man_path, man_bytes) = manifest::write(out, &stem, &man)?;

            let mut all: Vec<(String, usize)> = entries
                .iter()
                .map(|a| (a.path.clone(), a.bytes))
                .collect();
            // Os formatos extras do `--formats` entram na conta do total.
            all.extend(artifacts.iter().skip(1).cloned());
            all.push((man_path, man_bytes));

            let mut r = report::with_model(
                report::with_artifacts(report::of(&ev.mesh), &all),
                &parsed,
                &ev,
                parse_millis,
            );
            r["manifest"] = man;
            failed = exit_code(&r) != 0;
            print_json(&r);
        }

        Command::Inspect {
            model,
            no_cache,
            cache_dir,
        } => {
            let cache = cache_for(model, *no_cache, cache_dir.as_deref());
            let (parsed, ev, parse_millis) = evaluate(model, &cache)?;
            let r = report::with_model(report::of(&ev.mesh), &parsed, &ev, parse_millis);
            failed = exit_code(&r) != 0;
            print_json(&r);
        }

        Command::Verify {
            model,
            min_iou,
            silhouette,
        } => {
            let parsed = gbx_lang::load(model)
                .with_context(|| format!("falhou lendo {}", model.display()))?;
            let fields: Vec<&gbx_graph::Node> = parsed
                .graph
                .nodes()
                .iter()
                .filter(|n| matches!(n.op, gbx_graph::Op::Field { .. }))
                .collect();
            if fields.is_empty() {
                bail!("{} não tem campo de distância para comparar", model.display());
            }
            let mut out = Vec::new();
            for (i, node) in fields.iter().enumerate() {
                let gbx_graph::Op::Field {
                    tape,
                    res,
                    sharp,
                    block,
                    color,
                } = &node.op
                else {
                    unreachable!("filtrado acima")
                };
                let mut o = gbx_field::MeshOptions::default().res(*res).sharp(*sharp);
                o.block = *block;
                o.color = *color;

                let t0 = Instant::now();
                let (fast, stats) = gbx_field::mesh(tape, &o);
                let fast_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let t1 = Instant::now();
                let (slow, slow_stats) = gbx_field::reference(tape, &o);
                let slow_ms = t1.elapsed().as_secs_f64() * 1000.0;
                let iou = gbx_field::silhouette::worst_iou(&fast, &slow, *silhouette);
                if iou < *min_iou {
                    failed = true;
                }
                out.push(serde_json::json!({
                    "field": i,
                    "node": node.hash.short(),
                    "instructions": tape.len(),
                    "res": res,
                    "sharp": sharp,
                    "fast": {
                        "triangles": fast.triangles_for_report(),
                        "millis": report::round(fast_ms, 2),
                        "samples": stats.samples,
                        "dense_samples": stats.dense_samples,
                        "sample_ratio": report::round(stats.sample_ratio(), 2),
                        "blocks_kept": stats.blocks_kept,
                        "blocks_total": stats.blocks_total,
                        "pruned_percent": report::round(stats.pruned_fraction() * 100.0, 1),
                        "gradient_samples": stats.gradient_samples,
                    },
                    "reference": {
                        "triangles": slow.triangles_for_report(),
                        "millis": report::round(slow_ms, 2),
                        "samples": slow_stats.samples,
                    },
                    "speedup": report::round(slow_ms / fast_ms.max(1e-9), 2),
                    "worst_iou": report::round(iou, 5),
                    "ok": iou >= *min_iou,
                }));
            }
            print_json(&serde_json::json!({
                "model": model.display().to_string(),
                "min_iou": min_iou,
                "fields": out,
                "ok": !failed,
            }));
        }

        Command::Render {
            model,
            morph,
            out,
            view,
            style,
            size,
            ruler,
            dimensions,
            fast,
            zoom,
            outline,
            pose,
        } => {
            let cache = cache_for(model, false, None);
            let (parsed, ev, _) = evaluate(model, &cache)?;
            let mesh = match pose {
                None => ev.mesh.clone(),
                // Normais recalculadas só aqui: posar move o vértice e deixa a
                // normal do formato antigo.
                Some(spec) => {
                    pose_model(&parsed, &ev.mesh, spec.as_str())?.with_smooth_normals(50.0)
                }
            };
            // Alvos de morph, aplicados como um motor aplicaria: a soma dos
            // deltas pelos pesos. Reconstruir a variante direto daria uma
            // imagem mais bonita e testaria outra coisa — o que embarca no
            // glTF é o delta, então é o delta que a prévia tem de mostrar.
            let mesh = if morph.is_empty() {
                mesh
            } else {
                let set = parsed
                    .morphs
                    .as_ref()
                    .context("o modelo não declara nenhum morph")?;
                let (alvos, _) = build_morphs(&mesh, set);
                let mut pos: Vec<gbx_core::V3> =
                    (0..mesh.vertex_count()).map(|i| mesh.vertex(i)).collect();
                for pedido in morph {
                    let (nome, peso) = match pedido.split_once('@') {
                        None => (pedido.as_str(), 1.0),
                        Some((n, w)) => (n, w.parse::<f64>().unwrap_or(1.0)),
                    };
                    let alvo = alvos
                        .iter()
                        .find(|a| a.name == nome)
                        .with_context(|| {
                            format!(
                                "morph desconhecido: `{nome}`. O modelo tem {}",
                                alvos
                                    .iter()
                                    .map(|a| a.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?;
                    for (p, d) in pos.iter_mut().zip(&alvo.positions) {
                        *p += gbx_core::V3::new(d[0] as f64, d[1] as f64, d[2] as f64) * peso;
                    }
                }
                mesh.with_positions(&pos).with_smooth_normals(50.0)
            };

            // O render refaz a textura quando o modelo declara uma.
            //
            // É caro — desdobrar e assar de novo a cada prévia — mas a
            // alternativa é prévia que não mostra o rosto, e prévia que mente
            // não serve para revisar.
            let (mesh, textura) = match &parsed.meta.texture {
                None => (mesh, None),
                Some(spec) => {
                    let (m, img, _) = draw_texture(&mesh, spec)?;
                    (m, Some(img))
                }
            };
            let mut o = gbx_render::RenderOptions::default().size(*size, *size);
            o.texture = textura;
            o.zoom = zoom.clamp(0.1, 10.0);
            o.outline = *outline;
            o.camera = gbx_render::Camera::parse(view)
                .with_context(|| format!("vista desconhecida: {view}"))?;
            o.style = gbx_render::Style::parse(style)
                .with_context(|| format!("estilo desconhecido: {style} (studio, toon ou mask)"))?;
            o.ruler = *ruler;
            o.dimensions = *dimensions;
            if *fast {
                o = o.fast();
            }
            let img = gbx_render::render(&mesh, &o);
            let bytes = img.save(out).with_context(|| format!("falhou escrevendo {}", out.display()))?;
            print_json(&serde_json::json!({
                "file": out.display().to_string(),
                "view": o.camera.name(),
                "style": style,
                "width": img.width(),
                "height": img.height(),
                "bytes": bytes,
                "approx_tokens": gbx_render::approx_tokens(&img),
                "triangles": ev.mesh.triangle_count(),
            }));
        }

        Command::Sheet {
            model,
            out,
            views,
            size,
            style,
            fast,
        } => {
            let cache = cache_for(model, false, None);
            let (_, ev, _) = evaluate(model, &cache)?;
            let cams: Vec<gbx_render::Camera> = views
                .split(',')
                .map(|v| {
                    gbx_render::Camera::parse(v.trim())
                        .with_context(|| format!("vista desconhecida: {v}"))
                })
                .collect::<Result<_>>()?;
            let mut o = gbx_render::RenderOptions::default().size(*size, *size);
            o.style = gbx_render::Style::parse(style)
                .with_context(|| format!("estilo desconhecido: {style}"))?;
            o.dimensions = true;
            if let Some(b) = ev.mesh.used_bounds() {
                // Régua com unidade redonda para a altura do modelo.
                let extent = b.size().y.max(b.extent());
                o.ruler = Some(
                    [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0]
                        .into_iter()
                        .find(|u| extent / u <= 12.0)
                        .unwrap_or(10.0),
                );
            }
            if *fast {
                o = o.fast();
            }
            let img = gbx_render::sheet(&ev.mesh, &cams, &o);
            let bytes = img.save(out).with_context(|| format!("falhou escrevendo {}", out.display()))?;
            print_json(&serde_json::json!({
                "file": out.display().to_string(),
                "views": cams.iter().map(|c| c.name()).collect::<Vec<_>>(),
                "width": img.width(),
                "height": img.height(),
                "bytes": bytes,
                "approx_tokens": gbx_render::approx_tokens(&img),
                "note": "todos os painéis na mesma escala; a régua do primeiro vale para todos",
            }));
        }

        Command::Rig { model, pose } => {
            let cache = cache_for(model, false, None);
            let (parsed, ev, _) = evaluate(model, &cache)?;
            let rig = parsed
                .rig
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("este modelo não tem `rig`"))?;
            let (_, relatorio) = gbx_rig::bind(&ev.mesh, &rig.skeleton, &rig.bind);
            let mut v = relatorio.to_json();
            v["skeleton"] = rig.skeleton.to_json();

            // Mede a deformação. Sem pose escolhida, o meio de cada animação.
            let alvos: Vec<String> = match pose {
                Some(p) => vec![p.clone()],
                None => rig
                    .clips
                    .iter()
                    .filter(|c| !c.frames.is_empty())
                    .map(|c| {
                        let fim = c.frames[c.frames.len() - 1].0;
                        format!("{}@{}", c.name, fim * 0.5)
                    })
                    .collect(),
            };
            let mut medidas = Vec::new();
            for alvo in &alvos {
                let posado = pose_model(&parsed, &ev.mesh, alvo)?;
                let m = gbx_rig::measure_pose(&ev.mesh, &posado);
                let mut j = m.to_json();
                j["pose"] = serde_json::json!(alvo);
                medidas.push(j);
            }
            v["poses"] = serde_json::json!(medidas);
            // Os piores vértices por número de ossos distantes, para saber
            // ONDE olhar em vez de caçar no render.
            print_json(&v);
        }

        Command::Uv {
            model,
            out,
            size,
            padding,
            spread,
            ao_samples,
            max_stretch,
            max_overlap,
        } => {
            let cache = cache_for(model, false, None);
            let (_, ev, _) = evaluate(model, &cache)?;
            let o = gbx_uv::UvOptions {
                chart: gbx_uv::ChartOptions {
                    spread_degrees: *spread,
                    ..Default::default()
                },
                texture_size: *size,
                padding_texels: *padding,
                max_overlap_fraction: *max_overlap,
                max_attempts: 3,
            };
            let t0 = Instant::now();
            let (uvm, report) = gbx_uv::unwrap(&ev.mesh, &o);
            let unwrap_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let Some(g) = gbx_bake::gbuffer(&uvm, *size) else {
                bail!("o desdobramento não produziu UV; veja o relatório");
            };
            std::fs::create_dir_all(out)?;
            let stem = stem_of(model);

            let t1 = Instant::now();
            let maps: Vec<(&str, gbx_render::Image)> = vec![
                ("albedo", gbx_bake::albedo(&uvm, &g)),
                ("ao", gbx_bake::ambient_occlusion(&uvm, &g, *ao_samples)),
                ("curvature", gbx_bake::curvature(&g)),
            ];
            let bake_ms = t1.elapsed().as_secs_f64() * 1000.0;
            let mut written = Vec::new();
            for (name, img) in &maps {
                let grown = gbx_bake::dilate(img, &g.valid, (*padding).max(2));
                let path = out.join(format!("{stem}.{name}.png"));
                let bytes = grown.save(&path)?;
                written.push(serde_json::json!({
                    "map": name, "file": path.display().to_string(), "bytes": bytes,
                }));
            }
            let mesh_path = out.join(format!("{stem}.uv.glb"));
            gbx_io::write(&uvm, &mesh_path)?;

            let mut r = report.to_json();
            r["mesh"] = serde_json::json!({
                "file": mesh_path.display().to_string(),
                "triangles": uvm.triangle_count(),
                "vertices_before": ev.mesh.vertex_count(),
                "vertices_after": uvm.vertex_count(),
                "note": "a costura é vértice dividido: a malha com UV tem mais vértices",
            });
            r["atlas_coverage"] = serde_json::json!(report::round(g.coverage(), 4));
            r["maps"] = serde_json::json!(written);
            r["millis"] = serde_json::json!({
                "unwrap": report::round(unwrap_ms, 1),
                "bake": report::round(bake_ms, 1),
            });
            let ok = report.overlap_fraction() <= *max_overlap && report.stretch_max <= *max_stretch;
            r["ok"] = serde_json::json!(ok);
            failed = !ok;
            print_json(&r);
        }

        Command::Edit {
            model,
            port,
            no_open,
        } => {
            if !model.exists() {
                bail!("{} não existe", model.display());
            }
            editor::servir(model, *port, !*no_open)?;
        }

        Command::Fit {
            input,
            sides,
            rounds,
            step,
            size,
            fit_height,
            out,
        } => {
            let set = reference_set(input)?;
            let base = gbx_body::Body {
                proportions: gbx_body::Proportions {
                    height: input.height,
                    sides: (*sides).clamp(4, 64),
                    ..Default::default()
                },
                ..Default::default()
            };
            let (_, rel) = fit::fit(
                &set,
                &base,
                &fit::FitOptions {
                    rounds: *rounds,
                    size: *size,
                    step: *step,
                    fit_height: *fit_height,
                },
            )?;
            let mut rel = rel;
            if let Some(path) = out {
                let texto = rel["gbx"].as_str().unwrap_or_default().to_string();
                std::fs::write(path, &texto)?;
                rel["file"] = serde_json::json!(path.display().to_string());
            }
            rel["provenance"] = set.audit();
            print_json(&rel);
        }

        Command::Ref { action } => {
            let input = match action {
                RefAction::Inspect { input, .. }
                | RefAction::Palette { input, .. }
                | RefAction::Hull { input, .. }
                | RefAction::Critic { input, .. } => input,
            };
            let set = reference_set(input)?;
            match action {
                RefAction::Inspect { out, .. } => {
                    let mut r = set.audit();
                    if let Some(path) = out {
                        let panels: Vec<gbx_render::Image> = set
                            .refs
                            .iter()
                            .map(|x| {
                                gbx_ref::critic::to_image(
                                    &x.mask,
                                    [235, 238, 242, 255],
                                    [18, 18, 22, 255],
                                )
                            })
                            .collect();
                        let strip =
                            gbx_render::sheet::hstack(&panels, [18, 18, 22, 255], 2);
                        strip.save(path)?;
                        r["mask_strip"] = serde_json::json!(path.display().to_string());
                    }
                    print_json(&r);
                }
                RefAction::Palette { colors, .. } => {
                    let swatches = set.palette(*colors);
                    print_json(&serde_json::json!({
                        "colors": gbx_ref::palette::to_json(&swatches),
                        "gbx": gbx_ref::palette::to_gbx(&swatches, "cor_"),
                    }));
                }
                RefAction::Hull { out, resolution, .. } => {
                    let (mesh, _, report) = set
                        .visual_hull(*resolution, gbx_core::Srgb::hex(0x8899AA))
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    gbx_io::write(&mesh, out)?;
                    print_json(&serde_json::json!({
                        "file": out.display().to_string(),
                        "triangles": mesh.triangle_count(),
                        "hull": report.to_json(),
                        "warning": "ENVELOPE, não reconstrução: blockout, nunca entrega final",
                    }));
                }
                RefAction::Critic { model, out, size, .. } => {
                    let cache = cache_for(model, false, None);
                    let (_, ev, _) = evaluate(model, &cache)?;
                    let (report, overlays) = set
                        .critic(&ev.mesh, *size)
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    let mut r = report.to_json();
                    if let Some(path) = out {
                        let strip =
                            gbx_render::sheet::hstack(&overlays, [18, 18, 22, 255], 2);
                        strip.save(path)?;
                        r["overlay"] = serde_json::json!(path.display().to_string());
                    }
                    r["provenance"] = serde_json::json!(set
                        .refs
                        .iter()
                        .map(|x| x.provenance())
                        .collect::<Vec<_>>());
                    print_json(&r);
                }
            }
        }

        Command::Mcp {
            workspace,
            allow_write,
        } => {
            let srv = gbx_mcp::Server::new(workspace, *allow_write)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            srv.serve(std::io::stdin().lock(), std::io::stdout().lock())?;
        }

        Command::Graph { model, out } => {
            let parsed = gbx_lang::load(model)
                .with_context(|| format!("falhou lendo {}", model.display()))?;
            let text = serde_json::to_string_pretty(&parsed.graph.to_json())? + "\n";
            match out {
                Some(path) => {
                    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(path, &text)
                        .with_context(|| format!("falhou escrevendo {}", path.display()))?;
                    println!("{}", path.display());
                }
                None => print!("{text}"),
            }
        }

        Command::Cache { action } => match action {
            CacheAction::Stats { dir } => {
                let c = Cache::with_dir(dir);
                let (files, bytes) = c.disk_usage();
                print_json(&serde_json::json!({
                    "dir": dir.display().to_string(),
                    "exists": dir.exists(),
                    "blobs": files,
                    "bytes": bytes,
                    "mb": report::round(bytes as f64 / 1_048_576.0, 3),
                }));
            }
            CacheAction::Clear { dir } => {
                let removed = Cache::with_dir(dir)
                    .clear_disk()
                    .with_context(|| format!("falhou limpando {}", dir.display()))?;
                print_json(&serde_json::json!({
                    "dir": dir.display().to_string(),
                    "removed_blobs": removed,
                }));
            }
        },

        Command::Demo { name, out, formats } => {
            if name == "list" {
                let width = demos::CATALOG.iter().map(|(n, _)| n.len()).max().unwrap_or(8);
                for (n, about) in demos::CATALOG {
                    println!("{n:<width$}  {about}");
                }
            } else {
                let formats = parse_formats(formats)?;
                let mesh = demos::build(name).with_context(|| {
                    let names: Vec<&str> = demos::CATALOG.iter().map(|(n, _)| *n).collect();
                    format!("modelo desconhecido: {name}\ndisponíveis: {}", names.join(", "))
                })?;
                let artifacts = write_all(&mesh, out, name, &formats, None, &[], &[])?;
                print_json(&report::with_artifacts(report::of(&mesh), &artifacts));
            }
        }

        Command::Prim { out, .. } => {
            let mesh = primitive(&cli.command)?;
            gbx_io::write(&mesh, out)
                .with_context(|| format!("falhou escrevendo {}", out.display()))?;
            let bytes = std::fs::metadata(out)?.len() as usize;
            print_json(&report::with_artifacts(
                report::of(&mesh),
                &[(out.display().to_string(), bytes)],
            ));
        }
    }

    if failed {
        // `expect` reprovado não é erro de execução: o relatório já saiu inteiro.
        std::process::exit(1);
    }
    Ok(())
}
