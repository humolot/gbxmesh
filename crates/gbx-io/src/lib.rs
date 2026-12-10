//! Exportação. Um formato de verdade (glTF) e três de conveniência.
//!
//! # O que este crate conserta
//!
//! Exportar sem índice custa três vértices por triângulo. Com POSITION, NORMAL e
//! COLOR em `f32`, são 108 bytes por triângulo — um personagem de um milhão de
//! triângulos vira um arquivo de 114 MB que nenhuma engine carrega.
//!
//! Aqui o caminho é: malha já indexada → soldagem → índices de 16 bits quando
//! couberem → cor em 4 bytes normalizados. O mesmo personagem cai para a faixa
//! de poucos megabytes, e o orçamento fica visível no relatório.

use std::path::Path;

pub mod gltf;
pub mod obj;
pub mod ply;
pub mod stl;

pub use gltf::{to_glb, GlbOptions};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("formato não reconhecido: {0}")]
    UnknownFormat(String),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Formatos de saída.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// glTF 2.0 binário. O único com partes, materiais e hierarquia.
    Glb,
    /// Wavefront OBJ. Texto; cor por vértice é extensão de fato, não padrão.
    Obj,
    /// STL binário. Só triângulos: sem cor, sem parte, sem normal por vértice.
    Stl,
    /// PLY binário. Cor por vértice de verdade; bom para troca com ferramenta de nuvem de pontos.
    Ply,
}

impl Format {
    pub fn from_extension(ext: &str) -> Option<Format> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "glb" | "gltf" => Some(Format::Glb),
            "obj" => Some(Format::Obj),
            "stl" => Some(Format::Stl),
            "ply" => Some(Format::Ply),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Format> {
        Format::from_extension(path.extension()?.to_str()?)
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Glb => "glb",
            Format::Obj => "obj",
            Format::Stl => "stl",
            Format::Ply => "ply",
        }
    }

    /// Verdadeiro quando o formato carrega as partes nomeadas da malha.
    pub fn keeps_parts(self) -> bool {
        matches!(self, Format::Glb | Format::Obj)
    }

    /// Verdadeiro quando o formato carrega cor por vértice.
    pub fn keeps_color(self) -> bool {
        matches!(self, Format::Glb | Format::Ply | Format::Obj)
    }
}

/// Serializa para bytes no formato pedido.
pub fn encode(m: &gbx_mesh::Mesh, format: Format) -> Result<Vec<u8>> {
    Ok(match format {
        Format::Glb => gltf::to_glb(m, &GlbOptions::default())?,
        Format::Obj => obj::to_obj(m).into_bytes(),
        Format::Stl => stl::to_stl(m),
        Format::Ply => ply::to_ply(m),
    })
}

/// Escreve um GLB com opções próprias. É por aqui que o skin entra.
pub fn write_glb(m: &gbx_mesh::Mesh, path: &Path, o: &GlbOptions) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, gltf::to_glb(m, o)?)?;
    Ok(())
}

/// Escreve escolhendo o formato pela extensão, criando as pastas do caminho.
pub fn write(m: &gbx_mesh::Mesh, path: &Path) -> Result<()> {
    let format = Format::from_path(path).ok_or_else(|| {
        Error::UnknownFormat(
            path.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("(sem extensão)")
                .to_string(),
        )
    })?;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    std::fs::write(path, encode(m, format)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_extension() {
        assert_eq!(Format::from_extension("GLB"), Some(Format::Glb));
        assert_eq!(Format::from_extension(".obj"), Some(Format::Obj));
        assert_eq!(Format::from_extension("fbx"), None);
        assert_eq!(Format::from_path(Path::new("a/b/c.ply")), Some(Format::Ply));
        assert_eq!(Format::from_path(Path::new("sem_extensao")), None);
        assert_eq!(Format::Stl.extension(), "stl");
        assert!(Format::Glb.keeps_parts() && !Format::Stl.keeps_parts());
    }

    #[test]
    fn unknown_extension_is_an_error_not_a_panic() {
        let m = gbx_mesh::prims::cube(1.0, 1.0, 1.0, gbx_core::Srgb::WHITE);
        let dir = std::env::temp_dir().join("gbxmesh-io-test");
        let err = write(&m, &dir.join("x.fbx")).unwrap_err();
        assert!(matches!(err, Error::UnknownFormat(_)), "{err}");
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::{prims, Mesh, Part};

    fn model() -> Mesh {
        let body = prims::cube(1.0, 2.0, 1.0, Srgb::hex(0x4A3528)).named("corpo");
        let head = prims::sphere(0.5, 24, 12, Srgb::hex(0xE8B58A))
            .translated(0.0, 1.5, 0.0)
            .named("cabeca")
            .with_material("pele");
        Mesh::join([&body, &head])
    }

    #[test]
    fn glb_round_trips_and_is_indexed() {
        let m = model();
        let raw = to_glb(&m, &GlbOptions::default()).unwrap();
        let (doc, bin) = gltf::unpack_glb(&raw).unwrap();

        assert_eq!(doc["asset"]["version"], "2.0");
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 2, "um nó por parte");
        assert_eq!(doc["nodes"][0]["name"], "corpo");
        assert_eq!(doc["nodes"][1]["name"], "cabeca");
        assert_eq!(doc["buffers"][0]["byteLength"].as_u64().unwrap() as usize, bin.len());

        for mesh in doc["meshes"].as_array().unwrap() {
            let prim = &mesh["primitives"][0];
            assert!(prim["indices"].is_number(), "primitiva sem índice");
            assert!(prim["attributes"]["POSITION"].is_number());
            assert!(prim["attributes"]["NORMAL"].is_number());
            assert!(prim["attributes"]["COLOR_0"].is_number());
            assert!(prim["attributes"]["TEXCOORD_0"].is_number());
            assert_eq!(prim["mode"], 4, "triângulos");
        }
        // O material do slot é um material próprio, separado do padrão.
        let mats = doc["materials"].as_array().unwrap();
        assert_eq!(mats.len(), 2);
        assert_eq!(mats[1]["name"], "pele");
        assert_eq!(doc["meshes"][1]["primitives"][0]["material"], 1);
    }

    #[test]
    fn glb_offsets_are_aligned_and_inside_the_buffer() {
        let m = model();
        let (doc, bin) = gltf::unpack_glb(&to_glb(&m, &GlbOptions::default()).unwrap()).unwrap();
        for v in doc["bufferViews"].as_array().unwrap() {
            let off = v["byteOffset"].as_u64().unwrap() as usize;
            let len = v["byteLength"].as_u64().unwrap() as usize;
            assert_eq!(off % 4, 0, "byteOffset {off} desalinhado");
            assert!(off + len <= bin.len(), "view passa do buffer");
        }
        // Tamanho total múltiplo de 4, como o contêiner exige.
        let raw = to_glb(&m, &GlbOptions::default()).unwrap();
        assert_eq!(raw.len() % 4, 0);
    }

    #[test]
    fn position_accessor_carries_min_and_max() {
        let m = prims::cube(2.0, 4.0, 6.0, Srgb::WHITE);
        let (doc, _) = gltf::unpack_glb(&to_glb(&m, &GlbOptions::default()).unwrap()).unwrap();
        let acc = &doc["accessors"][0];
        assert_eq!(acc["type"], "VEC3");
        let lo: Vec<f64> = acc["min"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let hi: Vec<f64> = acc["max"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert_eq!(lo, vec![-1.0, -2.0, -3.0]);
        assert_eq!(hi, vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn small_parts_use_sixteen_bit_indices() {
        let (doc, _) = gltf::unpack_glb(&to_glb(&model(), &GlbOptions::default()).unwrap()).unwrap();
        let idx_acc = doc["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize;
        assert_eq!(
            doc["accessors"][idx_acc]["componentType"], 5123,
            "peça pequena deve usar u16"
        );
    }

    #[test]
    fn color_is_four_bytes_normalized_and_linear() {
        let (doc, bin) =
            gltf::unpack_glb(&to_glb(&prims::cube(1.0, 1.0, 1.0, Srgb::rgb(0.5, 0.5, 0.5)), &GlbOptions::default()).unwrap())
                .unwrap();
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        let acc = &doc["accessors"][attrs["COLOR_0"].as_u64().unwrap() as usize];
        assert_eq!(acc["componentType"], 5121, "unsigned byte");
        assert_eq!(acc["normalized"], true);
        assert_eq!(acc["type"], "VEC4");
        let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let off = view["byteOffset"].as_u64().unwrap() as usize;
        // sRGB 0.5 em linear é ~0.214, ou seja ~55 de 255.
        assert!((bin[off] as i32 - 55).abs() <= 2, "cor não foi para linear: {}", bin[off]);
    }

    #[test]
    fn glb_is_far_smaller_than_unwelded_f32_colors() {
        // Linha de base do que este crate substitui: 3 vértices por triângulo,
        // posição + normal + cor em f32 = 108 bytes por triângulo.
        let m = prims::icosphere(1.0, 4, Srgb::hex(0x33406B));
        let baseline = m.triangle_count() * 108;
        let actual = to_glb(&m, &GlbOptions::default()).unwrap().len();
        assert!(
            actual * 2 < baseline,
            "{} triângulos: {actual} B contra {baseline} B de linha de base",
            m.triangle_count()
        );
    }

    #[test]
    fn obj_is_indexed_and_keeps_groups() {
        let s = obj::to_obj(&model());
        let verts = s.lines().filter(|l| l.starts_with("v ")).count();
        let faces = s.lines().filter(|l| l.starts_with("f ")).count();
        assert_eq!(faces, model().triangle_count());
        assert!(verts < faces * 3, "OBJ não indexado: {verts} vértices para {faces} faces");
        assert!(s.contains("\ng corpo\n"));
        assert!(s.contains("\ng cabeca\n"));
        assert!(s.contains("usemtl pele"));
        assert!(s.lines().any(|l| l.starts_with("vn ")));
        assert!(s.lines().any(|l| l.starts_with("vt ")));
        // Índices do OBJ contam de 1 e não podem passar do total.
        for l in s.lines().filter(|l| l.starts_with("f ")) {
            for tok in l.split_whitespace().skip(1) {
                let i: usize = tok.split('/').next().unwrap().parse().unwrap();
                assert!(i >= 1 && i <= verts, "índice {i} fora de 1..={verts}");
            }
        }
    }

    #[test]
    fn stl_has_exact_binary_size() {
        let m = model();
        let b = stl::to_stl(&m);
        assert_eq!(b.len(), 84 + m.triangle_count() * 50);
        let count = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
        assert_eq!(count, m.triangle_count());
    }

    #[test]
    fn ply_header_matches_the_body() {
        let m = model();
        let b = ply::to_ply(&m);
        let head_end = b.windows(11).position(|w| w == b"end_header\n").unwrap() + 11;
        let head = std::str::from_utf8(&b[..head_end]).unwrap();
        assert!(head.starts_with("ply\nformat binary_little_endian 1.0\n"));
        let welded = m.welded(gbx_core::EPS_M);
        assert!(head.contains(&format!("element vertex {}\n", welded.vertex_count())));
        assert!(head.contains(&format!("element face {}\n", welded.triangle_count())));
        let per_vertex = 12 + 12 + 4;
        let expected = head_end + welded.vertex_count() * per_vertex + welded.triangle_count() * 13;
        assert_eq!(b.len(), expected, "corpo não bate com o cabeçalho");
    }

    #[test]
    fn empty_mesh_exports_without_panic() {
        let e = Mesh::empty();
        for f in [Format::Glb, Format::Obj, Format::Stl, Format::Ply] {
            let bytes = encode(&e, f).unwrap();
            assert!(!bytes.is_empty(), "{f:?} produziu zero bytes");
        }
        let (doc, _) = gltf::unpack_glb(&encode(&e, Format::Glb).unwrap()).unwrap();
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn parts_with_zero_triangles_are_skipped() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let m = Mesh::new(
            m.positions().to_vec(),
            m.indices().to_vec(),
            m.normals().map(|v| v.to_vec()),
            m.uvs().map(|v| v.to_vec()),
            m.colors().map(|v| v.to_vec()),
            vec![Part::new("cheia", 0..12), Part::new("vazia", 12..12)],
        );
        let (doc, _) = gltf::unpack_glb(&to_glb(&m, &GlbOptions::default()).unwrap()).unwrap();
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(doc["nodes"][0]["name"], "cheia");
    }

    #[test]
    fn unpack_rejects_garbage() {
        assert!(gltf::unpack_glb(b"nope").is_err());
        let mut raw = to_glb(&model(), &GlbOptions::default()).unwrap();
        raw[0] = 0;
        assert!(gltf::unpack_glb(&raw).is_err());
    }

    #[test]
    fn write_creates_parent_directories() {
        let dir = std::env::temp_dir().join(format!("gbxmesh-io-{}", std::process::id()));
        let path = dir.join("nested/deep/model.glb");
        let _ = std::fs::remove_dir_all(&dir);
        write(&model(), &path).unwrap();
        assert!(path.is_file());
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
