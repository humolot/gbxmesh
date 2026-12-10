//! STL binário.
//!
//! O formato não tem cor, nem parte, nem normal por vértice, nem índice: são 50
//! bytes por triângulo, sempre. Existe aqui porque impressão 3D e software de
//! CAD ainda pedem, não porque sirva de formato de asset.

use gbx_mesh::Mesh;

/// Serializa em STL binário. Normal por face, calculada da geometria.
pub fn to_stl(m: &Mesh) -> Vec<u8> {
    let tris = m.triangle_count();
    let mut out = Vec::with_capacity(84 + tris * 50);
    let mut header = [0u8; 80];
    let tag = format!("gbxmesh {} binary STL", env!("CARGO_PKG_VERSION"));
    let bytes = tag.as_bytes();
    header[..bytes.len().min(80)].copy_from_slice(&bytes[..bytes.len().min(80)]);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tris as u32).to_le_bytes());
    for t in 0..tris {
        let n = m.tri_cross(t).normalize_or_zero();
        for v in [n.x as f32, n.y as f32, n.z as f32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for p in m.tri(t) {
            for v in [p.x as f32, p.y as f32, p.z as f32] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes()); // atributo, sempre zero
    }
    out
}
