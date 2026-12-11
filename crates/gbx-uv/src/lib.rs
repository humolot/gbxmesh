//! Desdobramento de UV: segmentar, achatar, empacotar e medir.
//!
//! # Por que isto é a fase difícil
//!
//! Uma superfície curva **não tem** desdobramento sem distorção: é teorema de
//! geometria diferencial, não limitação de implementação. Então não existe
//! resposta certa, só compromissos — distorção contra número de costuras,
//! ocupação do atlas contra uniformidade de resolução. O trabalho é escolher os
//! compromissos e, principalmente, **medir** o resultado, porque UV ruim só
//! aparece com a textura pronta, e aí já custou o baking inteiro.
//!
//! # O que fica fora, e por quê
//!
//! Não há empacotamento por forma do chart (só por caixa), não há costura
//! otimizada para esconder emenda, e não há reparametrização iterativa para
//! reduzir distorção depois do primeiro ajuste. São as três coisas que separam
//! isto de uma ferramenta madura como o xatlas, e cada uma é trabalho próprio.
//! O que existe é correto, medido, e suficiente para texturizar peça de asset.

pub mod atlas;
pub mod chart;
pub mod lscm;
pub mod solver;

use gbx_core::{Rgba8, V2, V3};
use gbx_mesh::{Mesh, Part};
use gbx_par::prelude::*;

pub use atlas::{pack, singular_values, Placement, UvReport};
pub use chart::{Chart, ChartOptions};

/// Como desdobrar.
#[derive(Clone, Debug)]
pub struct UvOptions {
    pub chart: ChartOptions,
    /// Resolução em que a sobreposição e a densidade são medidas.
    pub texture_size: usize,
    /// Folga entre charts, em texels. Sem folga, a interpolação bilinear puxa
    /// cor do chart vizinho e aparece uma linha na emenda.
    pub padding_texels: usize,
    /// Fração máxima de texels sobrepostos que se aceita.
    ///
    /// Zero absoluto não é alcançável de forma garantida: o LSCM **não garante
    /// injetividade**, e um chart côncavo pode dobrar sobre si mesmo em algum
    /// ponto. Quando isso acontece, o desdobramento é refeito com charts mais
    /// apertados — charts menores dobram menos. O limite declarado é o que diz
    /// quando parar de tentar.
    pub max_overlap_fraction: f64,
    /// Quantas vezes apertar os charts antes de desistir.
    pub max_attempts: usize,
}

impl Default for UvOptions {
    fn default() -> Self {
        UvOptions {
            chart: ChartOptions::default(),
            texture_size: 1024,
            padding_texels: 4,
            max_overlap_fraction: 1e-4,
            max_attempts: 3,
        }
    }
}

/// Desdobra a malha e devolve uma cópia com UV, mais o relatório.
///
/// Os vértices são **divididos por chart**: é o que a costura é. A malha de
/// saída tem mais vértices que a de entrada, e isso é esperado.
pub fn unwrap(mesh: &Mesh, o: &UvOptions) -> (Mesh, UvReport) {
    // Tenta com os charts pedidos e vai apertando enquanto houver dobra. Cada
    // tentativa é determinística, e o relatório diz quantas foram precisas.
    let attempts = o.max_attempts.clamp(1, 6);
    let mut best: Option<(Mesh, UvReport)> = None;
    for attempt in 0..attempts {
        let mut tried = o.clone();
        // Aperta o ângulo do chart a cada tentativa: chart menor é mais perto de
        // plano e dobra menos.
        tried.chart.spread_degrees = o.chart.spread_degrees * 0.62f64.powi(attempt as i32);
        let (m, mut r) = unwrap_once(mesh, &tried);
        r.attempts = attempt + 1;
        let good = r.overlap_fraction() <= o.max_overlap_fraction;
        // `is_none_or` só estabilizou em 1.82 e o MSRV declarado é 1.80.
        let better = match best.as_ref() {
            None => true,
            Some((_, b)) => r.overlapping_texels < b.overlapping_texels,
        };
        if better {
            best = Some((m, r));
        }
        if good {
            break;
        }
    }
    let (m, mut r) = best.expect("ao menos uma tentativa");
    if r.overlap_fraction() > o.max_overlap_fraction {
        r.notes.push(format!(
            "ainda há {:.4}% de texels sobrepostos depois de {} tentativas, acima do limite de {:.4}%. Aumente a resolução, a folga, ou aperte `spread_degrees`",
            r.overlap_fraction() * 100.0,
            r.attempts,
            o.max_overlap_fraction * 100.0
        ));
    }
    (m, r)
}

/// Uma tentativa de desdobramento, com os charts exatamente como pedidos.
fn unwrap_once(mesh: &Mesh, o: &UvOptions) -> (Mesh, UvReport) {
    let empty = |notes: Vec<String>| UvReport {
        charts: 0,
        atlas_side_m: 0.0,
        occupancy: 0.0,
        stretch_mean: 0.0,
        stretch_max: 0.0,
        texel_density_mean: 0.0,
        texel_density_min: 0.0,
        texel_density_max: 0.0,
        chart_density_spread: 0.0,
        texture_size: o.texture_size,
        padding_texels: 0.0,
        overlapping_texels: 0,
        covered_texels: 0,
        flipped_triangles: 0,
        skipped_triangles: 0,
        charts_not_converged: 0,
        attempts: 1,
        notes,
    };
    if mesh.is_empty() {
        return (Mesh::empty(), empty(vec!["malha vazia".into()]));
    }

    // Topologia sobre vértices soldados por posição: sem isso cada quina plana
    // viraria uma fronteira de chart e o atlas estouraria de charts.
    let (groups, group_count) = gbx_mesh::weld::position_groups(mesh, gbx_core::EPS_M);
    let mut positions = vec![V3::ZERO; group_count];
    for i in 0..mesh.vertex_count() {
        positions[groups[i] as usize] = mesh.vertex(i);
    }
    let faces: Vec<[u32; 3]> = (0..mesh.triangle_count())
        .map(|t| mesh.tri_indices(t).map(|i| groups[i as usize]))
        .collect();

    let charts = chart::segment(&positions, &faces, &o.chart);
    if charts.is_empty() {
        return (mesh.clone(), empty(vec!["nenhum chart".into()]));
    }

    // Cada chart vira um problema independente: paralelizar é imediato.
    struct Flat {
        /// Vértice global de cada vértice local.
        verts: Vec<u32>,
        /// Faces em índices locais.
        faces: Vec<[u32; 3]>,
        /// Face global correspondente.
        source: Vec<u32>,
        uv: Vec<V2>,
        size: (f64, f64),
        converged: bool,
        skipped: usize,
    }

    let flats: Vec<Option<Flat>> = charts
        .par_iter()
        .map(|c| {
            let mut local_of = std::collections::HashMap::new();
            let mut verts = Vec::new();
            let mut local_faces = Vec::with_capacity(c.faces.len());
            for &fi in &c.faces {
                let f = faces[fi as usize];
                let mut tri = [0u32; 3];
                for k in 0..3 {
                    let g = f[k];
                    let slot = *local_of.entry(g).or_insert_with(|| {
                        verts.push(g);
                        verts.len() as u32 - 1
                    });
                    tri[k] = slot;
                }
                local_faces.push(tri);
            }
            let local_positions: Vec<V3> =
                verts.iter().map(|g| positions[*g as usize]).collect();
            let param = lscm::parameterize(&local_positions, &local_faces)?;

            // Escala o chart para que a área no UV seja a área no espaço: é o
            // que dá densidade de texel uniforme entre charts.
            let area_uv: f64 = local_faces
                .iter()
                .map(|f| {
                    let (a, b, cc) = (
                        param.uv[f[0] as usize],
                        param.uv[f[1] as usize],
                        param.uv[f[2] as usize],
                    );
                    ((b.x - a.x) * (cc.y - a.y) - (b.y - a.y) * (cc.x - a.x)).abs() * 0.5
                })
                .sum();
            let area_3d: f64 = local_faces
                .iter()
                .map(|f| {
                    let p = f.map(|i| local_positions[i as usize]);
                    (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
                })
                .sum();
            let scale = if area_uv > 1e-18 && area_3d > 0.0 {
                (area_3d / area_uv).sqrt()
            } else {
                1.0
            };
            let mut uv: Vec<V2> = param.uv.iter().map(|p| *p * scale).collect();
            // Gira o chart para a caixa dele ficar a menor possível.
            //
            // Não é afinação: o LSCM fixa os dois vértices mais distantes, então
            // um chart quadrado sai girado 45 graus e a caixa dele tem o DOBRO
            // da área da forma. Sem orientar, metade do atlas vira folga.
            let angle = best_orientation(&uv);
            if angle != 0.0 {
                let (s, c) = angle.sin_cos();
                for p in uv.iter_mut() {
                    *p = V2::new(p.x * c - p.y * s, p.x * s + p.y * c);
                }
            }
            // Encosta no canto, para o empacotador trabalhar com caixas que
            // começam na origem.
            let (mut lo, mut hi) = (V2::splat(f64::INFINITY), V2::splat(f64::NEG_INFINITY));
            for p in &uv {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            for p in uv.iter_mut() {
                *p -= lo;
            }
            let size = ((hi.x - lo.x).max(1e-9), (hi.y - lo.y).max(1e-9));
            Some(Flat {
                verts,
                faces: local_faces,
                source: c.faces.clone(),
                uv,
                size,
                converged: param.converged,
                skipped: param.skipped,
            })
        })
        .collect();

    let flats: Vec<Flat> = flats.into_iter().flatten().collect();
    if flats.is_empty() {
        return (
            mesh.clone(),
            empty(vec!["nenhum chart pôde ser achatado".into()]),
        );
    }
    let sizes: Vec<(f64, f64)> = flats.iter().map(|f| f.size).collect();
    // A folga é declarada em TEXELS, mas o empacotador trabalha em metros, e a
    // conversão depende do lado do atlas — que o próprio empacotamento decide.
    // Estimar uma vez não basta: quando o empacotador cresce o atlas para caber,
    // a folga em texels encolhe junto, e aparecem texels sobrepostos nas quinas.
    // Duas passadas resolvem: a segunda já conhece o lado real.
    let mut padding: f64 = sizes
        .iter()
        .map(|(w, h)| w * h)
        .sum::<f64>()
        .sqrt()
        .max(1e-9)
        * o.padding_texels as f64
        / o.texture_size.max(1) as f64;
    let mut packed = pack(&sizes, padding);
    for _ in 0..4 {
        let Some((_, side)) = packed else { break };
        let actual_texels = padding / side * o.texture_size as f64;
        if actual_texels >= o.padding_texels as f64 * 0.95 {
            break;
        }
        padding *= (o.padding_texels as f64 / actual_texels.max(1e-9)).min(4.0);
        packed = pack(&sizes, padding);
    }
    let Some((places, side)) = packed else {
        return (mesh.clone(), empty(vec!["os charts não couberam no atlas".into()]));
    };

    // Monta a malha de saída, dividindo vértice por chart.
    let mut out_pos: Vec<[f32; 3]> = Vec::new();
    let mut out_nrm: Vec<[f32; 3]> = Vec::new();
    let mut out_uv: Vec<[f32; 2]> = Vec::new();
    let mut out_col: Vec<Rgba8> = Vec::new();
    let mut out_idx: Vec<u32> = Vec::new();
    // Qual vértice original representa cada grupo, para herdar normal e cor.
    let mut representative = vec![u32::MAX; group_count];
    for i in (0..mesh.vertex_count()).rev() {
        representative[groups[i] as usize] = i as u32;
    }
    // Triângulo de saída -> triângulo de entrada, para refazer as partes, e
    // triângulo de saída -> chart, para medir a densidade por chart.
    let mut source_of_out: Vec<u32> = Vec::new();
    let mut chart_of_out: Vec<u32> = Vec::new();

    for (ci, flat) in flats.iter().enumerate() {
        let place = places[ci];
        let base = out_pos.len() as u32;
        for (k, g) in flat.verts.iter().enumerate() {
            let rep = representative[*g as usize] as usize;
            let p = positions[*g as usize];
            out_pos.push([p.x as f32, p.y as f32, p.z as f32]);
            out_nrm.push(
                mesh.normals()
                    .map(|n| n[rep])
                    .unwrap_or([0.0, 1.0, 0.0]),
            );
            out_col.push(
                mesh.colors()
                    .map(|c| c[rep])
                    .unwrap_or(Rgba8::WHITE),
            );
            let uv = flat.uv[k];
            out_uv.push([
                ((place.x + uv.x) / side) as f32,
                ((place.y + uv.y) / side) as f32,
            ]);
        }
        for (k, f) in flat.faces.iter().enumerate() {
            out_idx.extend_from_slice(&[f[0] + base, f[1] + base, f[2] + base]);
            source_of_out.push(flat.source[k]);
            chart_of_out.push(ci as u32);
        }
    }

    // Refaz as partes: cada triângulo de saída herda a parte do triângulo de
    // origem, e a ordem é reagrupada por parte para as faixas serem contíguas.
    let part_of_source: Vec<usize> = {
        let parts = mesh.parts_or_whole();
        let mut map = vec![0usize; mesh.triangle_count()];
        let total = map.len();
        for (pi, p) in parts.iter().enumerate() {
            map[p.tris.start.min(total)..p.tris.end.min(total)]
                .iter_mut()
                .for_each(|slot| *slot = pi);
        }
        map
    };
    let parts = mesh.parts_or_whole();
    let mut order: Vec<usize> = (0..source_of_out.len()).collect();
    order.sort_by_key(|t| part_of_source[source_of_out[*t] as usize]);
    let mut sorted_idx = Vec::with_capacity(out_idx.len());
    let mut sorted_chart = Vec::with_capacity(chart_of_out.len());
    let mut ranges: Vec<(usize, usize)> = vec![(usize::MAX, 0); parts.len()];
    for (new_t, &old_t) in order.iter().enumerate() {
        sorted_idx.extend_from_slice(&out_idx[old_t * 3..old_t * 3 + 3]);
        sorted_chart.push(chart_of_out[old_t]);
        let pi = part_of_source[source_of_out[old_t] as usize];
        if ranges[pi].0 == usize::MAX {
            ranges[pi].0 = new_t;
        }
        ranges[pi].1 = new_t + 1;
    }
    let out_parts: Vec<Part> = parts
        .iter()
        .enumerate()
        .filter(|(i, _)| ranges[*i].0 != usize::MAX)
        .map(|(i, p)| Part {
            tris: ranges[i].0..ranges[i].1,
            ..p.clone()
        })
        .collect();

    let out = Mesh::new(
        out_pos,
        sorted_idx,
        Some(out_nrm),
        Some(out_uv),
        Some(out_col),
        out_parts,
    );

    let meta: Vec<(bool, usize)> = flats.iter().map(|f| (f.converged, f.skipped)).collect();
    let mut report = measure(&out, o, flats.len(), side, &sizes, &places, &meta, &sorted_chart);
    report.padding_texels = padding / side * o.texture_size as f64;
    (out, report)
}

/// Ângulo que minimiza a área da caixa envolvente do chart.
///
/// Varredura em passos de três graus sobre meia volta. O método exato — calipers
/// rotativos sobre o fecho convexo — daria um ângulo melhor por alguns décimos
/// de porcento de área, e custaria o fecho convexo por chart. A varredura acha
/// o essencial: tirar o chart de uma diagonal.
fn best_orientation(uv: &[V2]) -> f64 {
    if uv.len() < 3 {
        return 0.0;
    }
    let mut best = (f64::INFINITY, 0.0f64);
    let steps = 30;
    for k in 0..steps {
        let angle = std::f64::consts::FRAC_PI_2 * k as f64 / steps as f64;
        let (s, c) = angle.sin_cos();
        let (mut lo, mut hi) = (V2::splat(f64::INFINITY), V2::splat(f64::NEG_INFINITY));
        for p in uv {
            let q = V2::new(p.x * c - p.y * s, p.x * s + p.y * c);
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let area = (hi.x - lo.x).max(1e-12) * (hi.y - lo.y).max(1e-12);
        if area < best.0 {
            best = (area, angle);
        }
    }
    best.1
}

/// Mede o resultado: distorção, densidade e sobreposição.
#[allow(clippy::too_many_arguments)]
fn measure(
    mesh: &Mesh,
    o: &UvOptions,
    charts: usize,
    side: f64,
    sizes: &[(f64, f64)],
    places: &[Placement],
    meta: &[(bool, usize)],
    chart_of_triangle: &[u32],
) -> UvReport {
    let size = o.texture_size.clamp(16, 8192);
    let mut stretch_sum = 0.0;
    let mut weight_sum = 0.0;
    let mut stretch_max: f64 = 0.0;
    let mut density_min = f64::INFINITY;
    let mut density_max: f64 = 0.0;
    let mut density_sum = 0.0;
    let mut flipped = 0usize;
    let mut skipped: usize = meta.iter().map(|m| m.1).sum();
    // Soma ponderada por área, por chart: é assim que se confere se a
    // normalização de escala realmente deu a mesma resolução a todos.
    let mut chart_density = vec![0.0f64; charts];
    let mut chart_weight = vec![0.0f64; charts];

    // Texels cobertos, para achar sobreposição. Amostragem no centro com uma
    // folga mínima: dois triângulos vizinhos compartilham aresta, e sem a folga
    // o texel da aresta contaria como sobreposto em toda malha.
    let mut coverage = vec![0u16; size * size];

    for t in 0..mesh.triangle_count() {
        let p = mesh.tri(t);
        let idx = mesh.tri_indices(t);
        let uv = idx.map(|i| {
            let u = mesh.uvs().map(|v| v[i as usize]).unwrap_or([0.0, 0.0]);
            V2::new(u[0] as f64, u[1] as f64)
        });
        let area3d = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
        let signed_uv = (uv[1].x - uv[0].x) * (uv[2].y - uv[0].y)
            - (uv[1].y - uv[0].y) * (uv[2].x - uv[0].x);
        if signed_uv < 0.0 {
            flipped += 1;
        }
        match singular_values(p, uv) {
            Some((s1, s2)) if s2 > 1e-12 => {
                let ratio = s1 / s2;
                stretch_sum += ratio * area3d;
                weight_sum += area3d;
                stretch_max = stretch_max.max(ratio);
                // Densidade: texels por metro ao longo da direção menos densa.
                let density = s2 * size as f64;
                density_min = density_min.min(density);
                density_max = density_max.max(density);
                density_sum += density * area3d;
                if let Some(&c) = chart_of_triangle.get(t) {
                    if (c as usize) < charts {
                        chart_density[c as usize] += density * area3d;
                        chart_weight[c as usize] += area3d;
                    }
                }
            }
            _ => skipped += 1,
        }
        rasterize(&mut coverage, size, uv);
    }

    // Dispersão entre as médias de cada chart. Medida, não suposta: a
    // normalização de escala deveria igualar todas, e conferir é o que separa
    // "funciona" de "deveria funcionar".
    let chart_spread = {
        let means: Vec<f64> = chart_density
            .iter()
            .zip(&chart_weight)
            .filter(|(_, w)| **w > 0.0)
            .map(|(d, w)| d / w)
            .collect();
        let lo = means.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = means.iter().cloned().fold(0.0f64, f64::max);
        if hi > 0.0 && lo.is_finite() {
            (hi - lo) / hi
        } else {
            0.0
        }
    };
    let covered = coverage.iter().filter(|c| **c > 0).count();
    let overlapping = coverage.iter().filter(|c| **c > 1).count();
    let used: f64 = sizes.iter().map(|(w, h)| w * h).sum();
    let occupancy = if side > 0.0 { used / (side * side) } else { 0.0 };
    let not_converged = meta.iter().filter(|m| !m.0).count();

    let mut notes = Vec::new();
    if overlapping > 0 {
        notes.push(format!(
            "{overlapping} texels sobrepostos: o baking vai escrever duas superfícies no mesmo \
lugar. Aumente a folga ou a resolução"
        ));
    }
    if flipped > 0 {
        notes.push(format!(
            "{flipped} triângulos invertidos no UV: a textura aparece espelhada neles"
        ));
    }
    if not_converged > 0 {
        notes.push(format!(
            "{not_converged} charts não convergiram no número de iterações; a parametrização \
deles é parcial"
        ));
    }
    let _ = places;

    UvReport {
        charts,
        atlas_side_m: side,
        occupancy,
        stretch_mean: if weight_sum > 0.0 {
            stretch_sum / weight_sum
        } else {
            0.0
        },
        stretch_max,
        texel_density_mean: if weight_sum > 0.0 {
            density_sum / weight_sum
        } else {
            0.0
        },
        texel_density_min: if density_min.is_finite() { density_min } else { 0.0 },
        texel_density_max: density_max,
        chart_density_spread: chart_spread,
        texture_size: size,
        padding_texels: 0.0,
        overlapping_texels: overlapping,
        covered_texels: covered,
        flipped_triangles: flipped,
        skipped_triangles: skipped,
        charts_not_converged: not_converged,
        attempts: 1,
        notes,
    }
}

/// Marca os texels cobertos por um triângulo de UV.
fn rasterize(coverage: &mut [u16], size: usize, uv: [V2; 3]) {
    let to_px = |p: V2| (p.x * size as f64, p.y * size as f64);
    let (a, b, c) = (to_px(uv[0]), to_px(uv[1]), to_px(uv[2]));
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if area.abs() < 1e-12 {
        return;
    }
    let lo_x = a.0.min(b.0).min(c.0).floor().max(0.0) as usize;
    let hi_x = (a.0.max(b.0).max(c.0).ceil() as i64).clamp(0, size as i64) as usize;
    let lo_y = a.1.min(b.1).min(c.1).floor().max(0.0) as usize;
    let hi_y = (a.1.max(b.1).max(c.1).ceil() as i64).clamp(0, size as i64) as usize;
    let inv = 1.0 / area;
    // Folga para dentro: o texel exatamente sobre a aresta pertence a um
    // triângulo só, e vizinhos não contam como sobreposição.
    const INSET: f64 = 1e-6;
    for y in lo_y..hi_y {
        for x in lo_x..hi_x {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) * inv;
            let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) * inv;
            let w2 = 1.0 - w0 - w1;
            if w0 > INSET && w1 > INSET && w2 > INSET {
                coverage[y * size + x] = coverage[y * size + x].saturating_add(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn options(size: usize) -> UvOptions {
        UvOptions {
            texture_size: size,
            ..Default::default()
        }
    }

    /// Verdadeiro quando todo UV está dentro de [0, 1].
    fn inside_unit(m: &Mesh) -> bool {
        m.uvs()
            .map(|uv| uv.iter().all(|p| (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1])))
            .unwrap_or(false)
    }

    #[test]
    fn a_cube_unwraps_into_six_undistorted_charts() {
        // O caso de resposta conhecida: cada lado é plano, então a distorção
        // tem de ser essencialmente zero.
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::hex(0x7D5A3C));
        let (out, r) = unwrap(&m, &options(256));
        assert_eq!(r.charts, 6, "{r:?}");
        assert_eq!(out.triangle_count(), m.triangle_count(), "nenhuma face some");
        assert!(inside_unit(&out), "UV fora de [0,1]");
        assert!(
            r.stretch_max < 1.02,
            "um plano não pode distorcer: máximo {}",
            r.stretch_max
        );
        assert_eq!(r.overlapping_texels, 0, "{:?}", r.notes);
        assert_eq!(r.flipped_triangles, 0);
        assert_eq!(r.skipped_triangles, 0);
        assert_eq!(r.charts_not_converged, 0);
    }

    #[test]
    fn the_texel_density_is_uniform_across_charts() {
        // O que mais importa num atlas: a mesma resolução sobre a peça inteira.
        // Um cubo com faces de tamanhos muito diferentes é o teste duro.
        let m = prims::cube(2.0, 0.4, 1.0, Srgb::WHITE);
        let (_, r) = unwrap(&m, &options(512));
        assert!(
            r.density_spread() < 0.05,
            "dispersão de densidade {} entre charts de áreas bem diferentes",
            r.density_spread()
        );
        assert!(r.texel_density_mean > 0.0);
    }

    #[test]
    fn an_organic_mesh_unwraps_without_overlap() {
        let m = prims::icosphere(0.5, 3, Srgb::hex(0x33406B));
        let (out, r) = unwrap(&m, &options(512));
        assert!(r.charts >= 4 && r.charts < 60, "{} charts", r.charts);
        assert_eq!(out.triangle_count(), m.triangle_count());
        assert!(inside_unit(&out));
        // Sobreposição corrompe o baking: tem de ser zero, não "pouca".
        assert_eq!(
            r.overlapping_texels, 0,
            "{} texels sobrepostos de {} cobertos",
            r.overlapping_texels, r.covered_texels
        );
        assert!(r.covered_texels > 1_000, "cobriu {} texels", r.covered_texels);
        // Esfera não é desenvolvível: distorção existe, mas tem de ser modesta.
        assert!(r.stretch_mean < 1.4, "estiramento médio {}", r.stretch_mean);
    }

    #[test]
    fn a_capsule_keeps_its_parts_and_gains_vertices() {
        let m = prims::capsule(0.2, 0.6, 32, 10, Srgb::WHITE).named("membro");
        let (out, r) = unwrap(&m, &options(512));
        assert_eq!(out.parts().len(), 1);
        assert_eq!(out.parts()[0].name, "membro");
        assert_eq!(out.parts()[0].triangle_count(), out.triangle_count());
        // Costura é vértice dividido: a saída tem mais vértices que a entrada.
        assert!(
            out.vertex_count() >= m.vertex_count(),
            "{} contra {}",
            out.vertex_count(),
            m.vertex_count()
        );
        assert_eq!(r.overlapping_texels, 0, "{:?}", r.notes);
    }

    #[test]
    fn parts_survive_the_unwrap() {
        let a = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE).named("a").with_material("metal");
        let b = prims::sphere(0.4, 24, 12, Srgb::WHITE)
            .translated(3.0, 0.0, 0.0)
            .named("b");
        let m = Mesh::join([&a, &b]);
        let (out, _) = unwrap(&m, &options(512));
        let names: Vec<&str> = out.parts().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert_eq!(out.part("a").unwrap().material.as_deref(), Some("metal"));
        // As faixas somam o total e não se cruzam.
        let total: usize = out.parts().iter().map(|p| p.triangle_count()).sum();
        assert_eq!(total, out.triangle_count());
        assert_eq!(out.part("a").unwrap().triangle_count(), a.triangle_count());
    }

    #[test]
    fn the_geometry_is_untouched() {
        // Desdobrar muda UV e divide vértice; não pode mexer na forma.
        let m = prims::icosphere(0.5, 2, Srgb::WHITE);
        let (out, _) = unwrap(&m, &options(256));
        assert!((out.volume() - m.volume()).abs() < 1e-9, "volume mudou");
        let (a, b) = (m.used_bounds().unwrap(), out.used_bounds().unwrap());
        assert!((a.size() - b.size()).length() < 1e-6, "caixa mudou");
        assert!((out.area() - m.area()).abs() < 1e-9, "área mudou");
    }

    #[test]
    fn padding_separates_the_charts() {
        // Sem folga, a interpolação bilinear puxa cor do chart vizinho.
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let tight = unwrap(&m, &UvOptions { padding_texels: 0, ..options(256) }).1;
        let loose = unwrap(&m, &UvOptions { padding_texels: 16, ..options(256) }).1;
        assert!(
            loose.occupancy < tight.occupancy,
            "mais folga tem de ocupar menos: {} contra {}",
            loose.occupancy,
            tight.occupancy
        );
        assert_eq!(loose.overlapping_texels, 0);
    }

    #[test]
    fn charts_are_oriented_to_waste_less_atlas() {
        // Regressão: sem orientar, um chart quadrado sai girado 45 graus e a
        // caixa dele tem o dobro da área da forma — metade do atlas vira folga.
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let (out, r) = unwrap(&m, &options(256));
        // Os seis charts somam 6 m² de área; a caixa de cada um tem de ficar
        // perto disso, não perto de 12.
        let boxed = r.occupancy * r.atlas_side_m * r.atlas_side_m;
        assert!(
            boxed < 6.0 * 1.25,
            "as caixas somam {boxed:.2} m² para 6 m² de chart: os charts estão tortos"
        );
        // E o atlas fica razoavelmente cheio.
        assert!(r.occupancy > 0.45, "ocupação {}", r.occupancy);
        assert_eq!(r.overlapping_texels, 0);
        assert!(inside_unit(&out));
    }

    #[test]
    fn the_unwrap_is_deterministic() {
        let m = prims::icosphere(0.5, 2, Srgb::WHITE);
        let a = unwrap(&m, &options(256)).0;
        for _ in 0..3 {
            assert_eq!(unwrap(&m, &options(256)).0.hash(), a.hash());
        }
    }

    #[test]
    fn an_empty_mesh_is_safe() {
        let (out, r) = unwrap(&Mesh::empty(), &options(64));
        assert!(out.is_empty());
        assert_eq!(r.charts, 0);
        assert_eq!(r.overlap_fraction(), 0.0);
        assert_eq!(r.density_spread(), 0.0);
        assert!(!r.notes.is_empty(), "tem de dizer por que não fez nada");
    }

    #[test]
    fn the_report_explains_what_went_wrong() {
        let m = prims::sphere(0.5, 32, 16, Srgb::WHITE);
        // Resolução minúscula: tudo colide no mesmo texel e a sobreposição
        // aparece. O relatório tem de dizer isso em vez de devolver zero.
        let (_, r) = unwrap(&m, &options(16));
        if r.overlapping_texels > 0 {
            assert!(
                r.notes.iter().any(|n| n.contains("sobrepostos")),
                "{:?}",
                r.notes
            );
        }
        assert!(r.to_json()["overlap"]["note"].is_string());
    }
}
