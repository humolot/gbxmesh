//! Soldagem de vértices e geração de normais suaves.
//!
//! # Por que isto é a maior economia de bytes do motor
//!
//! Uma malha não soldada carrega três vértices por triângulo. Soldada, um cubo
//! de 12 triângulos cai de 36 para 24 vértices (as quinas precisam de normal
//! própria), e uma esfera suave cai de 3n para ~n/2. No arquivo exportado isso
//! é um fator de 2 a 3 direto, antes de qualquer compressão.
//!
//! A soldagem **preserva a ordem dos triângulos**: as faixas de parte continuam
//! válidas sem recálculo.

use std::collections::HashMap;

use gbx_core::{Rgba8, V3};

use crate::{Mesh, Part};

/// Chave de quantização de um vértice completo.
///
/// Quantizar é obrigatório: comparar `f32` por igualdade não solda duas
/// posições que diferem no último bit, e é exatamente isso que dois geradores
/// produzem na mesma aresta. A chave usa inteiros, então é exata e hasheável.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    p: [i64; 3],
    n: [i32; 3],
    uv: [i32; 2],
    c: [u8; 4],
}

#[inline]
fn q(v: f32, inv: f64) -> i64 {
    // `round` e não `trunc`: trunc parte o zero em dois baldes.
    (v as f64 * inv).round() as i64
}

/// Solda vértices idênticos dentro da tolerância, considerando todos os
/// atributos: dois vértices na mesma posição mas com normais diferentes (uma
/// quina) continuam separados, como têm de continuar.
pub fn weld(m: &Mesh, tol: f64) -> Mesh {
    let tol = if tol > 0.0 { tol } else { gbx_core::EPS_M };
    let inv = 1.0 / tol;
    // Normal e UV em escala própria: 1e-3 de normal é meio grau, suficiente.
    let n_inv = 1.0e3;
    let uv_inv = 1.0e5;

    let mut map: HashMap<Key, u32> = HashMap::with_capacity(m.vertex_count());
    let mut remap = vec![0u32; m.vertex_count()];
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(m.vertex_count());
    let mut normal = m.normals().map(|_| Vec::with_capacity(m.vertex_count()));
    let mut uv0 = m.uvs().map(|_| Vec::with_capacity(m.vertex_count()));
    let mut color = m.colors().map(|_| Vec::with_capacity(m.vertex_count()));

    for i in 0..m.vertex_count() {
        let p = m.positions()[i];
        let n = m.normals().map(|v| v[i]).unwrap_or([0.0; 3]);
        let uv = m.uvs().map(|v| v[i]).unwrap_or([0.0; 2]);
        let c = m.colors().map(|v| v[i]).unwrap_or(Rgba8::WHITE);
        let key = Key {
            p: [q(p[0], inv), q(p[1], inv), q(p[2], inv)],
            n: [
                (n[0] as f64 * n_inv).round() as i32,
                (n[1] as f64 * n_inv).round() as i32,
                (n[2] as f64 * n_inv).round() as i32,
            ],
            uv: [
                (uv[0] as f64 * uv_inv).round() as i32,
                (uv[1] as f64 * uv_inv).round() as i32,
            ],
            c: c.0,
        };
        match map.get(&key) {
            Some(&j) => remap[i] = j,
            None => {
                let j = pos.len() as u32;
                map.insert(key, j);
                remap[i] = j;
                pos.push(p);
                if let Some(v) = normal.as_mut() {
                    v.push(n);
                }
                if let Some(v) = uv0.as_mut() {
                    v.push(uv);
                }
                if let Some(v) = color.as_mut() {
                    v.push(c);
                }
            }
        }
    }

    // Triângulo que degenerou (dois índices iguais) sai: superfície de área zero
    // não desenha nada e atrapalha toda análise de topologia.
    let mut idx = Vec::with_capacity(m.indices().len());
    let mut new_of_old = vec![usize::MAX; m.triangle_count()];
    for t in 0..m.triangle_count() {
        let [a, b, c] = m.tri_indices(t).map(|i| remap[i as usize]);
        if a == b || b == c || a == c {
            continue;
        }
        new_of_old[t] = idx.len() / 3;
        idx.extend_from_slice(&[a, b, c]);
    }

    let parts = m
        .parts()
        .iter()
        .filter_map(|p| {
            let kept: Vec<usize> = (p.tris.start..p.tris.end)
                .filter(|&t| new_of_old[t] != usize::MAX)
                .map(|t| new_of_old[t])
                .collect();
            let lo = *kept.iter().min()?;
            let hi = *kept.iter().max()?;
            Some(Part {
                tris: lo..hi + 1,
                ..p.clone()
            })
        })
        .collect();

    Mesh::new(pos, idx, normal, uv0, color, parts)
}

/// Mapa de vértices que ocupam a mesma posição, ignorando os outros atributos.
///
/// É o mapa que a análise de topologia precisa: sem ele, todo cubo de face plana
/// pareceria ter 36 vértices soltos e 36 arestas abertas.
pub fn position_groups(m: &Mesh, tol: f64) -> (Vec<u32>, usize) {
    let tol = if tol > 0.0 { tol } else { gbx_core::EPS_M };
    let inv = 1.0 / tol;
    let mut map: HashMap<[i64; 3], u32> = HashMap::with_capacity(m.vertex_count());
    let mut remap = vec![0u32; m.vertex_count()];
    let mut next = 0u32;
    for i in 0..m.vertex_count() {
        let p = m.positions()[i];
        let key = [q(p[0], inv), q(p[1], inv), q(p[2], inv)];
        let id = *map.entry(key).or_insert_with(|| {
            let v = next;
            next += 1;
            v
        });
        remap[i] = id;
    }
    (remap, next as usize)
}

/// Normais suaves por média ponderada pela área do triângulo, agrupando por
/// posição e respeitando um limite de quina.
///
/// Ponderar pela área importa: num leque de triângulos finos junto a um largo, a
/// média sem peso puxa a normal para o lado dos finos e cria um brilho torto.
pub fn smooth_normals(m: &Mesh, crease_degrees: f64) -> Mesh {
    let tris = m.triangle_count();
    if tris == 0 {
        return m.clone();
    }
    let (groups, ngroups) = position_groups(m, gbx_core::EPS_M);
    let limit = crease_degrees.clamp(0.0, 180.0).to_radians().cos();

    // Normal de face e normal média por grupo de posição.
    let face_n: Vec<V3> = (0..tris).map(|t| m.tri_cross(t)).collect();
    let mut group_n = vec![V3::ZERO; ngroups];
    for t in 0..tris {
        for i in m.tri_indices(t) {
            group_n[groups[i as usize] as usize] += face_n[t];
        }
    }
    let group_n: Vec<V3> = group_n.into_iter().map(|n| n.normalize_or_zero()).collect();

    // Cada canto de triângulo recebe a média do grupo, salvo se a face divergir
    // além do limite de quina — nesse caso fica com a própria normal.
    let mut pos = Vec::with_capacity(tris * 3);
    let mut normal = Vec::with_capacity(tris * 3);
    let mut uv0 = m.uvs().map(|_| Vec::with_capacity(tris * 3));
    let mut color = m.colors().map(|_| Vec::with_capacity(tris * 3));
    let mut idx = Vec::with_capacity(tris * 3);
    for t in 0..tris {
        let fon = face_n[t].normalize_or_zero();
        for i in m.tri_indices(t) {
            let g = group_n[groups[i as usize] as usize];
            let n = if fon.dot(g) >= limit { g } else { fon };
            idx.push(pos.len() as u32);
            pos.push(m.positions()[i as usize]);
            normal.push([n.x as f32, n.y as f32, n.z as f32]);
            if let (Some(dst), Some(src)) = (uv0.as_mut(), m.uvs()) {
                dst.push(src[i as usize]);
            }
            if let (Some(dst), Some(src)) = (color.as_mut(), m.colors()) {
                dst.push(src[i as usize]);
            }
        }
    }
    // Soldar depois recupera a economia que a duplicação por canto gastou.
    Mesh::new(pos, idx, Some(normal), uv0, color, m.parts().to_vec()).welded(gbx_core::EPS_M)
}
