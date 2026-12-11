//! Baking: escrever no atlas o que a superfície sabe.
//!
//! # O passo que separa UV de textura
//!
//! Desdobrar dá coordenadas; baking dá os pixels. Todo mapa aqui sai do mesmo
//! lugar — um **g-buffer de atlas**, que é a posição e a normal do mundo em cada
//! texel, obtido rasterizando os triângulos no espaço UV. Com ele, cada mapa é
//! uma função do texel: a cor do vértice vira albedo, raios contra a geometria
//! viram oclusão, a variação da normal vira curvatura, e a normal de uma malha
//! densa projetada na malha leve vira mapa de normal.
//!
//! # A borda é obrigatória, não enfeite
//!
//! A filtragem bilinear da placa de vídeo lê texels vizinhos. Sem alargar a
//! cor para fora de cada chart, a borda puxa o fundo e aparece uma linha escura
//! em toda emenda. [`dilate`] existe por isso, e o número de texels de borda tem
//! de acompanhar o nível de mipmap que o asset vai usar.

pub mod decal;
pub use decal::{paint, Decal, DecalReport, Shape};

use gbx_core::{color, Srgb, V2, V3};
use gbx_mesh::Mesh;
use gbx_remesh::Bvh;
use gbx_render::Image;
use gbx_par::prelude::*;
use serde_json::{json, Value};

/// Posição, normal e validade por texel do atlas.
pub struct Gbuffer {
    pub size: usize,
    pub position: Vec<V3>,
    pub normal: Vec<V3>,
    /// Verdadeiro onde algum triângulo cobre o texel.
    pub valid: Vec<bool>,
}

impl Gbuffer {
    /// Fração do atlas que a malha cobre.
    pub fn coverage(&self) -> f64 {
        if self.valid.is_empty() {
            return 0.0;
        }
        self.valid.iter().filter(|v| **v).count() as f64 / self.valid.len() as f64
    }

    pub fn covered(&self) -> usize {
        self.valid.iter().filter(|v| **v).count()
    }
}

/// Rasteriza a malha no espaço UV, guardando posição e normal por texel.
///
/// Sem UV não há o que rasterizar: devolve `None` em vez de inventar
/// coordenadas, porque um atlas feito de UV inventado é pior que nenhum.
pub fn gbuffer(mesh: &Mesh, size: usize) -> Option<Gbuffer> {
    let size = size.clamp(16, 8192);
    mesh.uvs()?;
    let n = size * size;
    let mut position = vec![V3::ZERO; n];
    let mut normal = vec![V3::ZERO; n];
    let mut valid = vec![false; n];

    for t in 0..mesh.triangle_count() {
        let idx = mesh.tri_indices(t);
        let p = mesh.tri(t);
        let uv = idx.map(|i| {
            let u = mesh.uvs().expect("verificado acima")[i as usize];
            V2::new(u[0] as f64 * size as f64, u[1] as f64 * size as f64)
        });
        let nrm = idx.map(|i| {
            mesh.normals()
                .map(|v| {
                    let q = v[i as usize];
                    V3::new(q[0] as f64, q[1] as f64, q[2] as f64)
                })
                .unwrap_or(V3::Y)
        });
        let area = (uv[1].x - uv[0].x) * (uv[2].y - uv[0].y)
            - (uv[1].y - uv[0].y) * (uv[2].x - uv[0].x);
        if area.abs() < 1e-12 {
            continue;
        }
        let lo_x = uv.iter().map(|q| q.x).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let hi_x = (uv.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
            .clamp(0, size as i64) as usize;
        let lo_y = uv.iter().map(|q| q.y).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let hi_y = (uv.iter().map(|q| q.y).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
            .clamp(0, size as i64) as usize;
        let inv = 1.0 / area;
        for y in lo_y..hi_y {
            for x in lo_x..hi_x {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((uv[1].x - px) * (uv[2].y - py) - (uv[1].y - py) * (uv[2].x - px)) * inv;
                let w1 = ((uv[2].x - px) * (uv[0].y - py) - (uv[2].y - py) * (uv[0].x - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let slot = y * size + x;
                position[slot] = p[0] * w0 + p[1] * w1 + p[2] * w2;
                normal[slot] = (nrm[0] * w0 + nrm[1] * w1 + nrm[2] * w2).normalize_or_zero();
                valid[slot] = true;
            }
        }
    }
    Some(Gbuffer {
        size,
        position,
        normal,
        valid,
    })
}

/// Albedo: a cor de vértice, interpolada no atlas.
pub fn albedo(mesh: &Mesh, g: &Gbuffer) -> Image {
    // Para interpolar cor, rasteriza de novo com a cor por vértice.
    let size = g.size;
    let mut img = Image::new(size, size, [0, 0, 0, 0]);
    let Some(colors) = mesh.colors() else {
        return img;
    };
    for t in 0..mesh.triangle_count() {
        let idx = mesh.tri_indices(t);
        let Some(uvs) = mesh.uvs() else { return img };
        let uv = idx.map(|i| {
            let u = uvs[i as usize];
            V2::new(u[0] as f64 * size as f64, u[1] as f64 * size as f64)
        });
        let c = idx.map(|i| colors[i as usize].0);
        let area = (uv[1].x - uv[0].x) * (uv[2].y - uv[0].y)
            - (uv[1].y - uv[0].y) * (uv[2].x - uv[0].x);
        if area.abs() < 1e-12 {
            continue;
        }
        let inv = 1.0 / area;
        let (lo_x, hi_x, lo_y, hi_y) = bounds(&uv, size);
        for y in lo_y..hi_y {
            for x in lo_x..hi_x {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((uv[1].x - px) * (uv[2].y - py) - (uv[1].y - py) * (uv[2].x - px)) * inv;
                let w1 = ((uv[2].x - px) * (uv[0].y - py) - (uv[2].y - py) * (uv[0].x - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let mix = |k: usize| {
                    (c[0][k] as f64 * w0 + c[1][k] as f64 * w1 + c[2][k] as f64 * w2)
                        .clamp(0.0, 255.0) as u8
                };
                img.set(x, y, [mix(0), mix(1), mix(2), 255]);
            }
        }
    }
    img
}

fn bounds(uv: &[V2; 3], size: usize) -> (usize, usize, usize, usize) {
    let lo_x = uv.iter().map(|q| q.x).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
    let hi_x = (uv.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
        .clamp(0, size as i64) as usize;
    let lo_y = uv.iter().map(|q| q.y).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
    let hi_y = (uv.iter().map(|q| q.y).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
        .clamp(0, size as i64) as usize;
    (lo_x, hi_x, lo_y, hi_y)
}

/// Direções numa semiesfera em torno da normal, por espiral de Fibonacci.
fn hemisphere(normal: V3, count: usize) -> Vec<V3> {
    let n = normal.normalize_or_zero();
    if n == V3::ZERO {
        return Vec::new();
    }
    let helper = if n.x.abs() < 0.9 { V3::X } else { V3::Y };
    let t = helper.cross(n).normalize_or_zero();
    let b = n.cross(t);
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..count)
        .map(|k| {
            let u = (k as f64 + 0.5) / count as f64;
            let r = u.sqrt();
            let a = golden * k as f64;
            (t * (a.cos() * r) + b * (a.sin() * r) + n * (1.0 - u).max(0.0).sqrt())
                .normalize_or_zero()
        })
        .filter(|d| *d != V3::ZERO)
        .collect()
}

/// Oclusão de ambiente, por traçado de raio contra a própria malha.
///
/// Determinística: as direções vêm de uma espiral fixa, não de sorteio. Um mapa
/// de oclusão com ruído diferente a cada execução impede comparar duas revisões.
pub fn ambient_occlusion(mesh: &Mesh, g: &Gbuffer, samples: usize) -> Image {
    let size = g.size;
    let mut img = Image::new(size, size, [0, 0, 0, 0]);
    if mesh.is_empty() {
        return img;
    }
    let bvh = Bvh::build(mesh);
    let extent = mesh.used_bounds().map(|b| b.extent()).unwrap_or(1.0);
    let bias = extent * 1e-4;
    let radius = extent * 0.25;
    let samples = samples.clamp(4, 256);

    let values: Vec<u8> = (0..size * size)
        .into_par_iter()
        .map(|i| {
            if !g.valid[i] {
                return 0u8;
            }
            let p = g.position[i] + g.normal[i] * bias;
            let dirs = hemisphere(g.normal[i], samples);
            if dirs.is_empty() {
                return 255;
            }
            let blocked = dirs.iter().filter(|d| bvh.occluded(p, **d, radius)).count();
            let open = 1.0 - blocked as f64 / dirs.len() as f64;
            (open.clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect();
    for i in 0..size * size {
        if g.valid[i] {
            let v = values[i];
            img.set(i % size, i / size, [v, v, v, 255]);
        }
    }
    img
}

/// Curvatura, a partir da variação da normal entre texels vizinhos.
///
/// Cinza médio é plano, claro é convexo, escuro é côncavo. Serve de máscara
/// para desgaste em quina e sujeira em fresta, que é o uso real dela.
pub fn curvature(g: &Gbuffer) -> Image {
    let size = g.size;
    let mut img = Image::new(size, size, [0, 0, 0, 0]);
    for y in 0..size {
        for x in 0..size {
            let i = y * size + x;
            if !g.valid[i] {
                continue;
            }
            let mut acc = 0.0;
            let mut count = 0.0;
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= size as i64 || ny >= size as i64 {
                    continue;
                }
                let j = ny as usize * size + nx as usize;
                if !g.valid[j] {
                    continue;
                }
                // Convexo quando o vizinho está "atrás" do plano deste texel.
                let delta = g.position[j] - g.position[i];
                let d = delta.normalize_or_zero();
                if d == V3::ZERO {
                    continue;
                }
                acc += -g.normal[i].dot(d);
                count += 1.0;
            }
            let k = if count > 0.0 { acc / count } else { 0.0 };
            let v = ((k * 4.0 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            img.set(x, y, [v, v, v, 255]);
        }
    }
    img
}

/// Mapa de normal em espaço tangente, da malha densa para a leve.
///
/// É o uso que importa: a malha leve carrega a UV, e a normal vem da densa, de
/// modo que o nível de detalhe barato mantenha o relevo do caro. Sem uma malha
/// densa diferente, o resultado é um mapa plano — correto e inútil, e o
/// relatório diz isso.
pub fn normal_map(source: &Mesh, target: &Mesh, g: &Gbuffer) -> Image {
    let size = g.size;
    let mut img = Image::new(size, size, [128, 128, 255, 255]);
    if source.is_empty() {
        return img;
    }
    let tangents = tangent_frames(target, g);
    let bvh = Bvh::build(source);
    let extent = source.used_bounds().map(|b| b.extent()).unwrap_or(1.0);
    let reach = extent * 0.05;

    let pixels: Vec<[u8; 4]> = (0..size * size)
        .into_par_iter()
        .map(|i| {
            if !g.valid[i] {
                return [0, 0, 0, 0];
            }
            // Acha a normal da superfície densa logo abaixo deste texel: o raio
            // sai de fora e entra, que é como o baking de alta para baixa anda.
            let n = closest_normal(&bvh, source, g.position[i], g.normal[i], reach)
                .unwrap_or(g.normal[i]);
            let (t, b) = tangents[i];
            if t == V3::ZERO {
                return [128, 128, 255, 255];
            }
            let local = V3::new(n.dot(t), n.dot(b), n.dot(g.normal[i])).normalize_or_zero();
            let enc = |v: f64| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            [enc(local.x), enc(local.y), enc(local.z), 255]
        })
        .collect();
    for i in 0..size * size {
        if g.valid[i] {
            img.set(i % size, i / size, pixels[i]);
        }
    }
    img
}

/// Normal da superfície mais próxima, buscando ao longo da normal do texel.
fn closest_normal(bvh: &Bvh, source: &Mesh, p: V3, n: V3, reach: f64) -> Option<V3> {
    // Se o ponto já está sobre a superfície densa, a normal é a de lá.
    let d = bvh.distance(p);
    if d > reach {
        return None;
    }
    // Procura o triângulo mais próximo por amostragem local: barato e suficiente
    // para uma malha densa, que por definição tem triângulo pequeno.
    let mut best: Option<(f64, V3)> = None;
    for t in 0..source.triangle_count() {
        let c = source.tri_centroid(t);
        let dist = (c - p).length();
        if dist > reach * 4.0 {
            continue;
        }
        let nrm = source.tri_cross(t).normalize_or_zero();
        if best.is_none() || dist < best.expect("verificado").0 {
            best = Some((dist, nrm));
        }
    }
    let _ = n;
    best.map(|(_, nrm)| nrm)
}

/// Base tangente por texel, derivada da própria UV.
fn tangent_frames(mesh: &Mesh, g: &Gbuffer) -> Vec<(V3, V3)> {
    let size = g.size;
    let mut out = vec![(V3::ZERO, V3::ZERO); size * size];
    let Some(uvs) = mesh.uvs() else { return out };
    for t in 0..mesh.triangle_count() {
        let idx = mesh.tri_indices(t);
        let p = mesh.tri(t);
        let uv = idx.map(|i| {
            let u = uvs[i as usize];
            V2::new(u[0] as f64, u[1] as f64)
        });
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let (d1, d2) = (uv[1] - uv[0], uv[2] - uv[0]);
        let det = d1.x * d2.y - d1.y * d2.x;
        if det.abs() < 1e-12 {
            continue;
        }
        let tangent = ((e1 * d2.y - e2 * d1.y) / det).normalize_or_zero();
        let pixel_uv = idx.map(|i| {
            let u = uvs[i as usize];
            V2::new(u[0] as f64 * size as f64, u[1] as f64 * size as f64)
        });
        let area = (pixel_uv[1].x - pixel_uv[0].x) * (pixel_uv[2].y - pixel_uv[0].y)
            - (pixel_uv[1].y - pixel_uv[0].y) * (pixel_uv[2].x - pixel_uv[0].x);
        if area.abs() < 1e-12 {
            continue;
        }
        let (lo_x, hi_x, lo_y, hi_y) = bounds(&pixel_uv, size);
        let inv = 1.0 / area;
        for y in lo_y..hi_y {
            for x in lo_x..hi_x {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((pixel_uv[1].x - px) * (pixel_uv[2].y - py)
                    - (pixel_uv[1].y - py) * (pixel_uv[2].x - px))
                    * inv;
                let w1 = ((pixel_uv[2].x - px) * (pixel_uv[0].y - py)
                    - (pixel_uv[2].y - py) * (pixel_uv[0].x - px))
                    * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let i = y * size + x;
                let n = g.normal[i];
                // Gram-Schmidt: tira do tangente a parte que aponta na normal.
                let t = (tangent - n * n.dot(tangent)).normalize_or_zero();
                out[i] = (t, n.cross(t));
            }
        }
    }
    out
}

/// Resultado da projeção de referências.
#[derive(Clone, Debug)]
pub struct ProjectionReport {
    pub observed_texels: usize,
    pub covered_texels: usize,
    /// Fração dos texels da malha que alguma referência enxergou.
    pub observed_fraction: f64,
    /// Fração observada por referência.
    pub per_reference: Vec<(String, f64)>,
    pub notes: Vec<String>,
}

impl ProjectionReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "observed_texels": self.observed_texels,
            "covered_texels": self.covered_texels,
            "observed_fraction": r(self.observed_fraction),
            "per_reference": self.per_reference.iter()
                .map(|(n, f)| json!({"label": n, "fraction": r(*f)}))
                .collect::<Vec<_>>(),
            "note": "texel não observado por nenhuma vista fica com a cor de preenchimento; \
nenhuma foto vê o que está do outro lado da superfície",
            "notes": self.notes,
        })
    }
}

/// Projeta as imagens de referência no atlas.
///
/// Cada texel recebe a média das referências que o enxergam, com peso pelo
/// ângulo de visada: uma superfície quase de perfil numa foto contribui pouco,
/// porque ali um pixel cobre muitos milímetros e a cor é pouco confiável.
pub fn project_references(
    set: &gbx_ref::ReferenceSet,
    g: &Gbuffer,
    fallback: Srgb,
) -> (Image, ProjectionReport) {
    let size = g.size;
    let mut img = Image::new(size, size, fallback.to_rgba8().0);
    let views = set.views();
    let mut per_reference = vec![0usize; set.refs.len()];
    let mut observed = 0usize;

    for i in 0..size * size {
        if !g.valid[i] {
            continue;
        }
        let (p, n) = (g.position[i], g.normal[i]);
        let mut acc = [0.0f64; 3];
        let mut weight = 0.0;
        for (vi, reference) in set.refs.iter().enumerate() {
            // Direção de onde a câmera olha, no mundo.
            let cam = gbx_render::Camera::new(views[vi].0, views[vi].1);
            let forward = cam.world_to_camera().inverse().dir(V3::new(0.0, 0.0, 1.0));
            let facing = n.dot(forward);
            if facing <= 0.05 {
                continue; // de costas para esta foto
            }
            let (px, py) = gbx_ref::hull::project(p, views[vi], &set.registration.views[vi]);
            if px < 0.0 || py < 0.0 {
                continue;
            }
            let (x, y) = (px as usize, py as usize);
            if x >= reference.image.width || y >= reference.image.height {
                continue;
            }
            if !reference.mask.get(x, y) {
                continue;
            }
            // Peso pelo ângulo, elevado: contribuição rasante vale pouco.
            let w = facing.powi(3);
            let c = reference.image.pixel(x, y);
            for k in 0..3 {
                acc[k] += color::to_linear(c[k] as f64 / 255.0) * w;
            }
            weight += w;
            per_reference[vi] += 1;
        }
        if weight > 0.0 {
            observed += 1;
            let out = |k: usize| {
                (color::to_srgb((acc[k] / weight).clamp(0.0, 1.0)) * 255.0).round() as u8
            };
            img.set(i % size, i / size, [out(0), out(1), out(2), 255]);
        }
    }

    let covered = g.covered();
    // `max(1)` em vez de condicional: cobertura zero dá fração zero, que é a
    // resposta certa para um atlas vazio.
    let fraction = if covered == 0 {
        0.0
    } else {
        observed as f64 / covered as f64
    };
    let mut notes = Vec::new();
    if fraction < 0.75 && covered > 0 {
        notes.push(format!(
            "só {:.0}% da superfície foi vista por alguma referência; o resto ficou com a cor de \
preenchimento. Mais vistas, inclusive obliquas, cobrem mais",
            fraction * 100.0
        ));
    }
    (
        img,
        ProjectionReport {
            observed_texels: observed,
            covered_texels: covered,
            observed_fraction: fraction,
            per_reference: set
                .refs
                .iter()
                .zip(&per_reference)
                .map(|(r, c)| {
                    // Divisor nulo não acontece: `covered` é zero só quando o
                    // atlas inteiro é inválido, e aí a lista está vazia.
                    let share = match covered {
                        0 => 0.0,
                        total => *c as f64 / total as f64,
                    };
                    (r.label.clone(), share)
                })
                .collect(),
            notes,
        },
    )
}

/// Alarga a cor para fora de cada chart, por `texels` passos.
///
/// A filtragem bilinear lê texels vizinhos; sem a borda, a emenda de cada chart
/// puxa o fundo e aparece uma linha escura na peça. Não é acabamento: é
/// requisito.
pub fn dilate(img: &Image, valid: &[bool], texels: usize) -> Image {
    let size = img.width();
    let mut out = img.clone();
    let mut filled = valid.to_vec();
    for _ in 0..texels.min(64) {
        let snapshot = filled.clone();
        let source = out.clone();
        for y in 0..size {
            for x in 0..size {
                let i = y * size + x;
                if snapshot[i] {
                    continue;
                }
                let mut acc = [0u32; 3];
                let mut count = 0u32;
                for (dx, dy) in [
                    (1i64, 0i64), (-1, 0), (0, 1), (0, -1),
                    (1, 1), (1, -1), (-1, 1), (-1, -1),
                ] {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= size as i64 || ny >= size as i64 {
                        continue;
                    }
                    let j = ny as usize * size + nx as usize;
                    if !snapshot[j] {
                        continue;
                    }
                    let c = source.get(nx as usize, ny as usize);
                    for k in 0..3 {
                        acc[k] += c[k] as u32;
                    }
                    count += 1;
                }
                // `checked_div` em vez de testar `count > 0` antes: o tipo
                // carrega a possibilidade de divisor nulo em vez de depender de
                // um `if` acima permanecer correto numa edição futura.
                if let Some(r) = acc[0].checked_div(count) {
                    out.set(
                        x,
                        y,
                        [r as u8, (acc[1] / count) as u8, (acc[2] / count) as u8, 255],
                    );
                    filled[i] = true;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_mesh::prims;
    use gbx_uv::{unwrap, UvOptions};

    fn unwrapped(mesh: &Mesh, size: usize) -> (Mesh, Gbuffer) {
        let o = UvOptions {
            texture_size: size,
            ..Default::default()
        };
        let (m, report) = unwrap(mesh, &o);
        assert_eq!(report.overlapping_texels, 0, "{:?}", report.notes);
        let g = gbuffer(&m, size).expect("a malha desdobrada tem UV");
        (m, g)
    }

    fn mean_of(img: &Image, valid: &[bool]) -> f64 {
        let mut sum = 0.0;
        let mut count = 0.0;
        for (i, ok) in valid.iter().enumerate() {
            if *ok {
                sum += img.get(i % img.width(), i / img.width())[0] as f64;
                count += 1.0;
            }
        }
        if count > 0.0 {
            sum / count
        } else {
            0.0
        }
    }

    #[test]
    fn the_gbuffer_covers_the_mesh_and_only_the_mesh() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::hex(0x7D5A3C));
        let (_, g) = unwrapped(&m, 128);
        let c = g.coverage();
        // Com os charts orientados, um cubo cobre boa parte do atlas.
        assert!(c > 0.45 && c < 0.95, "cobertura {c}");
        // Onde é válido, a posição está sobre a superfície do cubo.
        let bvh = Bvh::build(&m);
        for i in 0..g.valid.len() {
            if g.valid[i] {
                assert!(bvh.distance(g.position[i]) < 0.02, "texel fora da superfície");
                assert!((g.normal[i].length() - 1.0).abs() < 1e-6, "normal não unitária");
            }
        }
    }

    #[test]
    fn a_mesh_without_uv_has_no_gbuffer() {
        // Inventar UV seria pior que recusar: o atlas sairia errado em silêncio.
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let bare = Mesh::new(
            m.positions().to_vec(),
            m.indices().to_vec(),
            m.normals().map(|v| v.to_vec()),
            None,
            m.colors().map(|v| v.to_vec()),
            vec![],
        );
        assert!(gbuffer(&bare, 64).is_none());
    }

    #[test]
    fn albedo_carries_the_vertex_colors_into_the_atlas() {
        let color = Srgb::hex(0x7D5A3C);
        let m = prims::cube(1.0, 1.0, 1.0, color);
        let (uvm, g) = unwrapped(&m, 128);
        let img = albedo(&uvm, &g);
        // Todo texel válido tem a cor do cubo; os inválidos ficam vazios.
        let want = color.to_rgba8().0;
        let mut checked = 0;
        for i in 0..g.valid.len() {
            let c = img.get(i % g.size, i / g.size);
            if g.valid[i] {
                assert!(
                    (0..3).all(|k| (c[k] as i32 - want[k] as i32).abs() <= 2),
                    "texel {i}: {c:?} contra {want:?}"
                );
                checked += 1;
            }
        }
        assert!(checked > 100, "só {checked} texels conferidos");
    }

    #[test]
    fn occlusion_darkens_a_crevice_and_leaves_the_open_side_bright() {
        // Duas esferas encostadas: o vale entre elas é escuro, o lado de fora
        // é claro. É o que a oclusão existe para distinguir.
        let a = prims::sphere(0.3, 32, 16, Srgb::WHITE).translated(-0.26, 0.0, 0.0);
        let b = prims::sphere(0.3, 32, 16, Srgb::WHITE).translated(0.26, 0.0, 0.0);
        let m = Mesh::join([&a, &b]);
        let (uvm, g) = unwrapped(&m, 128);
        let img = ambient_occlusion(&uvm, &g, 24);

        let (mut valley, mut valley_n) = (0.0, 0.0);
        let (mut outside, mut outside_n) = (0.0, 0.0);
        for i in 0..g.valid.len() {
            if !g.valid[i] {
                continue;
            }
            let v = img.get(i % g.size, i / g.size)[0] as f64;
            // Perto do plano x = 0 é o vale; nas pontas é aberto.
            if g.position[i].x.abs() < 0.08 {
                valley += v;
                valley_n += 1.0;
            } else if g.position[i].x.abs() > 0.45 {
                outside += v;
                outside_n += 1.0;
            }
        }
        assert!(valley_n > 5.0 && outside_n > 5.0, "amostras insuficientes");
        let (valley, outside) = (valley / valley_n, outside / outside_n);
        assert!(
            valley < outside * 0.85,
            "o vale ({valley:.0}) tem de ser bem mais escuro que o lado aberto ({outside:.0})"
        );
    }

    #[test]
    fn occlusion_is_deterministic() {
        let m = prims::icosphere(0.4, 2, Srgb::WHITE);
        let (uvm, g) = unwrapped(&m, 64);
        let a = ambient_occlusion(&uvm, &g, 16);
        assert_eq!(a, ambient_occlusion(&uvm, &g, 16));
    }

    #[test]
    fn curvature_separates_convex_from_flat() {
        let sphere = prims::icosphere(0.5, 3, Srgb::WHITE);
        let (sm, sg) = unwrapped(&sphere, 128);
        let convex = mean_of(&curvature(&sg), &sg.valid);
        let _ = sm;

        let plane = prims::grid(1.0, 1.0, 16, 16, Srgb::WHITE);
        let (_, pg) = unwrapped(&plane, 128);
        let flat = mean_of(&curvature(&pg), &pg.valid);

        assert!(
            convex > flat + 8.0,
            "esfera ({convex:.0}) tem de ler mais convexa que o plano ({flat:.0})"
        );
        // Plano fica perto do cinza médio.
        assert!((flat - 127.5).abs() < 20.0, "plano em {flat:.0}");
    }

    #[test]
    fn the_normal_map_is_flat_without_a_denser_source() {
        // Quando a malha densa é a própria malha, o resultado é plano. Correto e
        // inútil — e é importante que seja previsível em vez de ruído.
        let m = prims::icosphere(0.5, 3, Srgb::WHITE);
        let (uvm, g) = unwrapped(&m, 64);
        let img = normal_map(&uvm, &uvm, &g);
        let mut off = 0;
        for i in 0..g.valid.len() {
            if !g.valid[i] {
                continue;
            }
            let c = img.get(i % g.size, i / g.size);
            // Normal tangente apontando para cima é (128, 128, 255).
            if (c[2] as i32) < 200 {
                off += 1;
            }
        }
        assert!(
            off * 20 < g.covered(),
            "{off} de {} texels fora do plano",
            g.covered()
        );
    }

    #[test]
    fn dilation_fills_the_gutter_without_touching_the_inside() {
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::hex(0x33406B));
        let (uvm, g) = unwrapped(&m, 128);
        let base = albedo(&uvm, &g);
        let grown = dilate(&base, &g.valid, 4);
        // Dentro não muda.
        for i in 0..g.valid.len() {
            if g.valid[i] {
                let (x, y) = (i % g.size, i / g.size);
                assert_eq!(base.get(x, y), grown.get(x, y), "o interior mudou");
            }
        }
        // E a borda ganhou cor.
        let before = (0..g.valid.len()).filter(|i| !g.valid[*i] && base.get(i % g.size, i / g.size)[3] > 0).count();
        let after = (0..g.valid.len()).filter(|i| !g.valid[*i] && grown.get(i % g.size, i / g.size)[3] > 0).count();
        assert!(after > before + 100, "a borda cresceu {} texels", after - before);
    }

    #[test]
    fn dilation_of_nothing_is_nothing() {
        let img = Image::new(16, 16, [0, 0, 0, 0]);
        let out = dilate(&img, &vec![false; 256], 3);
        assert_eq!(out, img);
    }

    #[test]
    fn every_baker_handles_an_empty_mesh() {
        let empty = Mesh::empty();
        assert!(gbuffer(&empty, 32).is_none());
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let (uvm, g) = unwrapped(&m, 32);
        // Oclusão contra malha vazia devolve atlas vazio, não pânico.
        let img = ambient_occlusion(&empty, &g, 8);
        assert_eq!(img.width(), 32);
        let n = normal_map(&empty, &uvm, &g);
        assert_eq!(n.width(), 32);
    }
}
