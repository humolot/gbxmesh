//! PLY binário little-endian, com normal e cor por vértice.
//!
//! É o formato de troca honesto para malha colorida sem material: cabeçalho
//! legível, corpo binário, cor por vértice como parte do padrão — e não como
//! extensão tolerada, que é o caso do OBJ.

use gbx_mesh::Mesh;

/// Serializa em PLY binário. Solda antes, para sair indexado.
pub fn to_ply(mesh: &Mesh) -> Vec<u8> {
    let m = mesh.welded(gbx_core::EPS_M);
    let has_n = m.normals().is_some();
    let has_c = m.colors().is_some();

    let mut head = String::new();
    head.push_str("ply\nformat binary_little_endian 1.0\n");
    head.push_str(&format!(
        "comment gbxmesh {} · metro, Y para cima, frente em +Z\n",
        env!("CARGO_PKG_VERSION")
    ));
    head.push_str(&format!("element vertex {}\n", m.vertex_count()));
    head.push_str("property float x\nproperty float y\nproperty float z\n");
    if has_n {
        head.push_str("property float nx\nproperty float ny\nproperty float nz\n");
    }
    if has_c {
        head.push_str("property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\n");
    }
    head.push_str(&format!("element face {}\n", m.triangle_count()));
    head.push_str("property list uchar uint vertex_indices\n");
    head.push_str("end_header\n");

    let per_vertex = 12 + if has_n { 12 } else { 0 } + if has_c { 4 } else { 0 };
    let mut out = Vec::with_capacity(head.len() + m.vertex_count() * per_vertex + m.triangle_count() * 13);
    out.extend_from_slice(head.as_bytes());
    for i in 0..m.vertex_count() {
        for v in m.positions()[i] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        if let Some(ns) = m.normals() {
            for v in ns[i] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        if let Some(cs) = m.colors() {
            out.extend_from_slice(&cs[i].0);
        }
    }
    for t in 0..m.triangle_count() {
        out.push(3);
        for i in m.tri_indices(t) {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    out
}
