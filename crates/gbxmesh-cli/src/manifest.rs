//! Manifesto de saída: o que foi escrito, quanto custou e quanto se afastou.
//!
//! # Por que manifesto e não pacote nativo de engine
//!
//! O plano desta fase previa pacote de Unity, Godot e Unreal. Entregar isso de
//! verdade exigiria escrever `.uasset` (binário proprietário, sem formato
//! publicado), `.meta` do Unity (YAML com GUID cuja estabilidade entre versões
//! não é documentada) e arquivos de importação do Godot que a própria engine
//! regenera. Sem as três engines instaladas para verificar, qualquer um desses
//! seria código que **parece** funcionar.
//!
//! O que importa de fato já é entregue: glTF correto, indexado, com um nó por
//! parte, mais níveis de detalhe e proxy de colisão como arquivos irmãos, e este
//! manifesto dizendo o que cada arquivo é. As três engines importam `.glb`
//! nativamente; o manifesto é o que um script de importação lê para montar
//! prefab, cena ou blueprint sem adivinhar qual arquivo é LOD e qual é colisor.
//!
//! Pacote nativo volta ao roteiro quando houver engine instalada para validar a
//! saída, e não antes.

use std::path::Path;

use gbx_mesh::Mesh;
use serde_json::{json, Value};

use crate::report::round;

/// Uma saída escrita no disco.
pub struct Artifact {
    pub name: String,
    pub path: String,
    pub bytes: usize,
    pub mesh: Mesh,
    /// Desvio em relação à malha principal, quando faz sentido medir.
    pub deviation: Option<gbx_remesh::Deviation>,
    /// Relatório de colisão, quando a saída é um proxy.
    pub collision: Option<gbx_remesh::CollisionReport>,
}

impl Artifact {
    fn to_json(&self) -> Value {
        let tris = self.mesh.triangle_count().max(1) as f64;
        let mut v = json!({
            "name": self.name,
            "file": self.path,
            "triangles": self.mesh.triangle_count(),
            "vertices": self.mesh.vertex_count(),
            "parts": self.mesh.parts_or_whole().len(),
            "bytes": self.bytes,
            "mb": round(self.bytes as f64 / 1_048_576.0, 3),
            "bytes_per_triangle": round(self.bytes as f64 / tris, 2),
        });
        if let Some(d) = self.deviation {
            v["deviation"] = json!({
                "max_m": round(d.max, 5),
                "mean_m": round(d.mean, 6),
                "max_relative": round(d.max_relative, 5),
                "samples": d.samples,
                "note": "cota inferior da distância de Hausdorff, por amostragem de área",
            });
        }
        if let Some(c) = &self.collision {
            let mut col = json!({
                "kind": c.kind,
                "volume_m3": round(c.volume, 6),
                "source_volume_m3": round(c.source_volume, 6),
                "inflation": round(c.inflation, 3),
                "tight": c.tight,
            });
            // Só sai o que foi medido. O proxy pode chegar pronto do cache, e
            // nesse caso a folga e a margem não são conhecidas aqui.
            if let Some(x) = c.max_outside {
                col["max_outside_before_margin_m"] = json!(round(x, 6));
            }
            if let Some(x) = c.safety_scale {
                col["safety_scale"] = json!(round(x, 6));
            }
            v["collision"] = col;
        }
        v
    }
}

/// Monta o manifesto.
pub fn build(
    stem: &str,
    model: &gbx_lang::Model,
    artifacts: &[Artifact],
    budget_report: Option<&gbx_remesh::DecimateReport>,
) -> Value {
    let total: usize = artifacts.iter().map(|a| a.bytes).sum();
    let mut v = json!({
        "format": "gbxmanifest",
        "version": 1,
        "model": stem,
        "source_hash": model.source_hash.short(),
        "title": model.meta.title,
        "notes": model.meta.notes,
        "units": {"length": "meter", "up": "+Y", "front": "+Z", "left_of_character": "+X"},
        "outputs": artifacts.iter().map(|a| a.to_json()).collect::<Vec<_>>(),
        "total_bytes": total,
        "total_mb": round(total as f64 / 1_048_576.0, 3),
        "import": {
            "glb": "glTF 2.0 binário, indexado, um nó por parte nomeada",
            "lod": "arquivos irmãos `<nome>.lodN.glb`, do mais caro ao mais barato",
            "collision": "arquivo irmão `<nome>.collision.glb`, proxy convexo",
            "note": "pacote nativo de engine não é gerado; veja a nota do módulo manifest",
        },
    });
    if let Some(b) = budget_report {
        v["budget"] = json!({
            "requested": b.budget,
            "before": b.triangles_before,
            "after": b.triangles_after,
            "met": b.budget_met,
            "collapses": b.collapses,
            "exempt": {
                "parts": b.exempt_parts,
                "triangles": b.exempt_triangles,
                "rule": "parte com menos de 0,5% dos triângulos passa intacta: ela carrega \
quase nada do custo, e cortá-la destruiria o detalhe sem economizar",
            },
            "rejected": {
                "link_condition": b.rejected_link,
                "normal_flip": b.rejected_flip,
                "boundary": b.rejected_boundary,
            },
            "parts": b.parts.iter().map(|p| json!({
                "name": p.name, "before": p.before, "budget": p.budget, "after": p.after,
                "met": p.after <= p.budget, "exempt": p.exempt,
            })).collect::<Vec<_>>(),
        });
    }
    v
}

/// Escreve o manifesto ao lado dos artefatos.
pub fn write(dir: &Path, stem: &str, manifest: &Value) -> anyhow::Result<(String, usize)> {
    let path = dir.join(format!("{stem}.manifest.json"));
    let text = serde_json::to_string_pretty(manifest)? + "\n";
    std::fs::write(&path, &text)?;
    Ok((path.display().to_string(), text.len()))
}
