//! `gbxmesh`: a linha de comando.
//!
//! Fase 0 do projeto: construir, medir e exportar. Render, linguagem de modelo,
//! grafo com cache e MCP entram nas fases seguintes; o que existe aqui já é o
//! caminho definitivo de malha e de arquivo.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use gbx_core::Srgb;
use gbx_io::Format;
use gbx_mesh::{prims, Mesh};

mod demos;
mod report;

#[derive(Parser)]
#[command(
    name = "gbxmesh",
    version,
    about = "gbxmesh — motor de geometria como código",
    long_about = "gbxmesh constrói modelos 3D a partir de código, mede o que construiu e \
exporta em formato indexado.\n\nConvenções: metro, Y para cima, frente em +Z. \
Toda primitiva nasce centrada na origem; use o modelo pronto ou `--ground` para apoiar."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Lista os modelos embutidos.
    List,

    /// Constrói um modelo embutido e escreve os artefatos.
    Build {
        /// Nome do modelo (veja `gbxmesh list`).
        model: String,
        /// Pasta de saída.
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Formatos, separados por vírgula: glb, obj, stl, ply.
        #[arg(short, long, default_value = "glb")]
        formats: String,
    },

    /// Mede um modelo embutido sem escrever arquivo.
    Inspect {
        /// Nome do modelo.
        model: String,
    },

    /// Gera uma primitiva isolada.
    Prim {
        /// cube, plane, grid, sphere, icosphere, cylinder, cone, frustum, capsule, torus, vase
        kind: String,
        /// Arquivo de saída; a extensão escolhe o formato.
        #[arg(short, long)]
        out: PathBuf,
        /// Largura, ou raio maior onde não houver largura.
        #[arg(long, default_value_t = 1.0)]
        width: f64,
        /// Altura.
        #[arg(long, default_value_t = 1.0)]
        height: f64,
        /// Profundidade.
        #[arg(long, default_value_t = 1.0)]
        depth: f64,
        /// Raio.
        #[arg(long, default_value_t = 0.5)]
        radius: f64,
        /// Raio secundário (toro, tronco de cone).
        #[arg(long, default_value_t = 0.15)]
        radius2: f64,
        /// Segmentos ao redor.
        #[arg(long, default_value_t = 32)]
        segments: usize,
        /// Anéis ou subdivisões.
        #[arg(long, default_value_t = 16)]
        rings: usize,
        /// Cor em hexadecimal sRGB.
        #[arg(long, default_value = "#9AA0A6")]
        color: String,
        /// Apoia a malha em y = 0.
        #[arg(long)]
        ground: bool,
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

fn color_of(s: &str) -> Result<Srgb> {
    Srgb::parse(s).with_context(|| format!("cor inválida: {s} (use #RRGGBB)"))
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
    let col = color_of(color)?;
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
        "vase" => gbx_mesh::prims::lathe(&demos::vase_profile(), *segments, col, true).named("vase"),
        other => bail!(
            "primitiva desconhecida: {other}\ndisponíveis: cube, plane, grid, sphere, icosphere, \
cylinder, cone, frustum, capsule, torus, vase"
        ),
    };
    Ok(if *ground { m.on_ground() } else { m })
}

fn model_or_bail(name: &str) -> Result<Mesh> {
    demos::build(name).with_context(|| {
        let names: Vec<&str> = demos::CATALOG.iter().map(|(n, _)| *n).collect();
        format!("modelo desconhecido: {name}\ndisponíveis: {}", names.join(", "))
    })
}

fn print_json(v: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Command::List => {
            let width = demos::CATALOG.iter().map(|(n, _)| n.len()).max().unwrap_or(8);
            for (name, about) in demos::CATALOG {
                println!("{name:<width$}  {about}");
            }
        }

        Command::Inspect { model } => {
            print_json(&report::of(&model_or_bail(model)?));
        }

        Command::Build {
            model,
            out,
            formats,
        } => {
            let formats = parse_formats(formats)?;
            let mesh = model_or_bail(model)?;
            std::fs::create_dir_all(out)
                .with_context(|| format!("não consegui criar {}", out.display()))?;
            let mut artifacts = Vec::new();
            for f in formats {
                let path = out.join(format!("{model}.{}", f.extension()));
                gbx_io::write(&mesh, &path)
                    .with_context(|| format!("falhou escrevendo {}", path.display()))?;
                let bytes = std::fs::metadata(&path)?.len() as usize;
                artifacts.push((path.display().to_string(), bytes));
            }
            print_json(&report::with_artifacts(report::of(&mesh), &artifacts));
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
    Ok(())
}
