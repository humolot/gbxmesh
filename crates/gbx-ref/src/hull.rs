//! Casco visual: a interseção das silhuetas, em voxel.
//!
//! # O que isto é, e o que não é
//!
//! É um **envelope**: o maior sólido compatível com as silhuetas dadas. Serve de
//! blockout — a forma grosseira que o agente depois substitui por geometria
//! parametrizada limpa. Não é reconstrução.
//!
//! A limitação não é de implementação, é de informação. Silhueta não enxerga
//! concavidade: a separação entre as pernas aparece porque corta o contorno, um
//! nariz não aparece porque não corta. E vistas axiais deixam as diagonais
//! soltas — o casco de um cilindro visto só de frente e de lado é um prisma de
//! base quadrada.
//!
//! # A redução marginal diz se uma vista serviu
//!
//! Cada vista acrescentada é medida pelo quanto ela **tirou** de volume. Uma
//! vista de costas num objeto convexo em Z tira zero: ela tem a mesma silhueta
//! da frente e não restringe nada. Esse número impede alguém de achar que quatro
//! fotos valem quatro restrições.

use gbx_core::{Srgb, V3};
use gbx_mesh::Mesh;
use gbx_voxel::VoxelGrid;
use serde_json::{json, Value};

use crate::mask::Mask;
use crate::registration::{Registration, ViewRegistration};

/// O que o casco custou e o que ele vale.
#[derive(Clone, Debug)]
pub struct HullReport {
    pub resolution: usize,
    pub filled_voxels: usize,
    pub volume_m3: f64,
    /// Fração do volume da caixa que o casco ocupa.
    pub box_fraction: f64,
    /// Quanto do volume cada vista removeu, na ordem em que foram aplicadas.
    pub marginal_reduction: Vec<f64>,
    pub notes: Vec<String>,
}

impl HullReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "resolution": self.resolution,
            "filled_voxels": self.filled_voxels,
            "volume_m3": r(self.volume_m3),
            "box_fraction": r(self.box_fraction),
            "marginal_reduction": self.marginal_reduction.iter().map(|x| r(*x)).collect::<Vec<_>>(),
            "marginal_note": "quanto do volume cada vista removeu; perto de zero significa que \
aquela vista não acrescentou restrição",
            "is_upper_bound": true,
            "limits": "silhueta não enxerga concavidade; vistas axiais deixam as diagonais soltas",
            "notes": self.notes,
        })
    }
}

/// Projeta um ponto do mundo no espaço de pixels de uma vista.
///
/// Usa o mesmo alinhamento que o registro assumiu: o objeto apoiado em `y = 0`,
/// centrado em X e Z, com a base da caixa da máscara no chão.
pub fn project(p: V3, view: (f64, f64), reg: &ViewRegistration) -> (f64, f64) {
    let cam = gbx_render::Camera::new(view.0, view.1).world_to_camera();
    let q = cam.point(p);
    let lm = reg.landmarks;
    let cx = (lm.left + lm.right) as f64 * 0.5;
    (
        cx + q.x * reg.px_per_m,
        lm.bottom as f64 - q.y * reg.px_per_m,
    )
}

/// Constrói o casco visual.
///
/// `resolution` é a contagem de voxels na maior dimensão.
pub fn build(
    views: &[(f64, f64)],
    masks: &[Mask],
    reg: &Registration,
    resolution: usize,
    color: Srgb,
) -> std::result::Result<(Mesh, VoxelGrid, HullReport), String> {
    if masks.is_empty() || views.len() != masks.len() || reg.views.len() != masks.len() {
        return Err("é preciso uma vista e um registro por máscara".into());
    }
    let res = resolution.clamp(8, 256);
    let frame = reg.frame();
    let size = frame.size();
    let cell = size.max_element() / res as f64;
    if cell <= 0.0 || cell.is_nan() {
        return Err("a caixa derivada do registro está vazia".into());
    }
    let dims = [
        ((size.x / cell).ceil() as usize).max(1),
        ((size.y / cell).ceil() as usize).max(1),
        ((size.z / cell).ceil() as usize).max(1),
    ];
    let mut grid = VoxelGrid::new(dims, cell).map_err(|e| e.to_string())?;
    let grid = {
        let g = grid.clone().with_origin(frame.min);
        grid = g;
        grid
    };

    let center = |x: usize, y: usize, z: usize| {
        frame.min + V3::new(x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5) * cell
    };

    // Começa cheio e vai cortando: é literalmente a interseção das silhuetas.
    let mut filled: Vec<bool> = vec![true; dims[0] * dims[1] * dims[2]];
    let total = filled.len() as f64;
    let mut marginal = Vec::with_capacity(masks.len());
    let mut before = total;
    for (i, mask) in masks.iter().enumerate() {
        let reg_view = &reg.views[i];
        for x in 0..dims[0] {
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    let idx = (x * dims[1] + y) * dims[2] + z;
                    if !filled[idx] {
                        continue;
                    }
                    let (px, py) = project(center(x, y, z), views[i], reg_view);
                    let inside = px >= 0.0
                        && py >= 0.0
                        && (px as usize) < mask.width
                        && (py as usize) < mask.height
                        && mask.get(px as usize, py as usize);
                    if !inside {
                        filled[idx] = false;
                    }
                }
            }
        }
        let now = filled.iter().filter(|b| **b).count() as f64;
        marginal.push(if before > 0.0 { (before - now) / before } else { 0.0 });
        before = now;
    }

    let mut grid = grid;
    let mut count = 0usize;
    for x in 0..dims[0] {
        for y in 0..dims[1] {
            for z in 0..dims[2] {
                if filled[(x * dims[1] + y) * dims[2] + z] {
                    grid.set([x, y, z], Some(color.to_rgba8()));
                    count += 1;
                }
            }
        }
    }

    let mut notes = Vec::new();
    for (i, m) in marginal.iter().enumerate() {
        if *m < 0.01 && i > 0 {
            notes.push(format!(
                "a vista {i} removeu menos de 1% do volume: ela não acrescentou restrição",
            ));
        }
    }
    if count == 0 {
        notes.push(
            "o casco ficou vazio: as vistas provavelmente não estão registradas entre si".into(),
        );
    }
    let volume = count as f64 * cell.powi(3);
    let report = HullReport {
        resolution: res,
        filled_voxels: count,
        volume_m3: volume,
        box_fraction: volume / (size.x * size.y * size.z).max(1e-12),
        marginal_reduction: marginal,
        notes,
    };
    let mesh = grid.to_mesh(true, "hull_visual");
    Ok((mesh, grid, report))
}
