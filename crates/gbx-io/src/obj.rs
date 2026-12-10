//! Wavefront OBJ, indexado, com grupos por parte.
//!
//! Cor por vértice no OBJ é extensão de fato (`v x y z r g b`): Blender e
//! MeshLab leem, outros ignoram em silêncio. Vai em **sRGB**, não em linear,
//! porque é assim que as ferramentas que leem a extensão interpretam.

use std::fmt::Write as _;

use gbx_mesh::Mesh;

/// Serializa em OBJ. Solda antes, para o arquivo sair indexado de verdade.
pub fn to_obj(mesh: &Mesh) -> String {
    let m = mesh.welded(gbx_core::EPS_M);
    let mut s = String::with_capacity(m.vertex_count() * 48 + m.triangle_count() * 24);
    let _ = writeln!(
        s,
        "# gbxmesh {} · {} triângulos · {} vértices",
        env!("CARGO_PKG_VERSION"),
        m.triangle_count(),
        m.vertex_count()
    );
    let _ = writeln!(s, "# metro, Y para cima, frente em +Z");

    match m.colors() {
        Some(cs) => {
            for (p, c) in m.positions().iter().zip(cs) {
                let q = |v: u8| v as f64 / 255.0;
                let _ = writeln!(
                    s,
                    "v {:.6} {:.6} {:.6} {:.4} {:.4} {:.4}",
                    p[0],
                    p[1],
                    p[2],
                    q(c.0[0]),
                    q(c.0[1]),
                    q(c.0[2])
                );
            }
        }
        None => {
            for p in m.positions() {
                let _ = writeln!(s, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
            }
        }
    }
    if let Some(uv) = m.uvs() {
        for u in uv {
            let _ = writeln!(s, "vt {:.6} {:.6}", u[0], u[1]);
        }
    }
    if let Some(ns) = m.normals() {
        for n in ns {
            let _ = writeln!(s, "vn {:.6} {:.6} {:.6}", n[0], n[1], n[2]);
        }
    }

    let has_uv = m.uvs().is_some();
    let has_n = m.normals().is_some();
    for part in m.parts_or_whole() {
        if part.triangle_count() == 0 {
            continue;
        }
        let _ = writeln!(s, "g {}", part.name);
        if let Some(slot) = &part.material {
            let _ = writeln!(s, "usemtl {slot}");
        }
        for t in part.tris.start..part.tris.end {
            let [a, b, c] = m.tri_indices(t).map(|i| i + 1); // OBJ conta de 1
            let f = |i: u32| match (has_uv, has_n) {
                (true, true) => format!("{i}/{i}/{i}"),
                (true, false) => format!("{i}/{i}"),
                (false, true) => format!("{i}//{i}"),
                (false, false) => format!("{i}"),
            };
            let _ = writeln!(s, "f {} {} {}", f(a), f(b), f(c));
        }
    }
    s
}
