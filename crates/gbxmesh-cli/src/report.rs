//! Relatório de uma malha: os números que o agente lê ao lado do render.
//!
//! Tudo em JSON, porque é o que uma ferramenta MCP devolve e o que um diff de
//! revisão compara. Nenhum campo é opinião: ou é medida, ou é contagem.

use gbx_mesh::Mesh;
use serde_json::{json, Value};

/// Arredonda para `d` casas, para o relatório não encher de ruído de ponto
/// flutuante que faz dois builds iguais parecerem diferentes.
pub fn round(x: f64, d: i32) -> f64 {
    let k = 10f64.powi(d);
    (x * k).round() / k
}

/// Relatório completo de uma malha.
pub fn of(m: &Mesh) -> Value {
    let t = m.topology();
    let b = m.used_bounds();
    let size = b.map(|b| b.size()).unwrap_or(gbx_core::V3::ZERO);
    let parts: Vec<Value> = m
        .parts_or_whole()
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "triangles": p.triangle_count(),
                "material": p.material,
                "parent": p.parent,
            })
        })
        .collect();
    json!({
        "hash": m.hash().short(),
        "triangles": m.triangle_count(),
        "vertices": m.vertex_count(),
        "parts": parts,
        "size_m": {
            "x": round(size.x, 4),
            "y": round(size.y, 4),
            "z": round(size.z, 4),
        },
        "center_m": b.map(|b| json!({
            "x": round(b.center().x, 4),
            "y": round(b.center().y, 4),
            "z": round(b.center().z, 4),
        })),
        "area_m2": round(m.area(), 5),
        "volume_m3": round(m.volume(), 6),
        "topology": {
            "positions": t.positions,
            "edges": t.edges,
            "open_edges": t.open_edges,
            "nonmanifold_edges": t.nonmanifold_edges,
            "flipped_edges": t.flipped_edges,
            "components": t.components,
            "euler": t.euler,
            "closed": t.is_closed(),
            "consistently_oriented": t.is_consistently_oriented(),
        },
    })
}

/// Acrescenta ao relatório o custo real em disco de cada artefato escrito.
///
/// Bytes por triângulo é a métrica que mantém o exportador honesto: é o número
/// que a fase 0 do projeto se compromete a derrubar.
pub fn with_artifacts(mut report: Value, artifacts: &[(String, usize)]) -> Value {
    let tris = report["triangles"].as_u64().unwrap_or(0).max(1) as f64;
    let list: Vec<Value> = artifacts
        .iter()
        .map(|(path, bytes)| {
            json!({
                "path": path,
                "bytes": bytes,
                "mb": round(*bytes as f64 / 1_048_576.0, 3),
                "bytes_per_triangle": round(*bytes as f64 / tris, 2),
            })
        })
        .collect();
    report["artifacts"] = json!(list);
    report["artifacts_total_bytes"] = json!(artifacts.iter().map(|(_, b)| b).sum::<usize>());
    report
}

/// Acrescenta o que o arquivo `.gbx` declarou e o que a avaliação custou.
pub fn with_model(
    mut report: Value,
    model: &gbx_lang::Model,
    ev: &gbx_graph::Evaluated,
    parse_millis: f64,
) -> Value {
    let size = ev
        .mesh
        .used_bounds()
        .map(|b| b.size())
        .unwrap_or(gbx_core::V3::ZERO);
    let expect = model.check_expect(size);
    let all_ok = expect.iter().all(|e| e["ok"] == json!(true));
    report["meta"] = model.meta.to_json();
    report["source_hash"] = json!(model.source_hash.short());
    report["expect"] = json!(expect);
    // Sem `expect` declarado não há o que aprovar nem reprovar: `null`, não `true`.
    report["expect_ok"] = if model.meta.expect.is_empty() {
        Value::Null
    } else {
        json!(all_ok)
    };
    report["graph"] = ev.to_json();
    report["graph"]["parse_millis"] = json!(round(parse_millis, 2));
    report["graph"]["nodes_in_file"] = json!(model.graph.len());
    report["graph"]["deduped_inserts"] = json!(model.graph.deduped());
    report
}


/// Atalho de contagem, para o relatório de verificação não precisar de `Mesh`
/// importado em todo lugar.
pub trait TriangleCount {
    fn triangles_for_report(&self) -> usize;
}

impl TriangleCount for Mesh {
    fn triangles_for_report(&self) -> usize {
        self.triangle_count()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    const FONTE: &str = "part caixa\n  cube w=1 d=1 h=1 color=#808080\nmodel weld\n";

    /// Chama a ABI crua do wasm como o JS do playground a chama.
    fn relatorio_do_wasm() -> serde_json::Value {
        unsafe {
            let n = FONTE.len();
            let p = gbxmesh_wasm::gbx_alloc(n);
            std::ptr::copy_nonoverlapping(FONTE.as_ptr(), p, n);
            let codigo = gbxmesh_wasm::gbx_inspecionar(p, n);
            let saida =
                std::slice::from_raw_parts(gbxmesh_wasm::gbx_saida_ptr(), gbxmesh_wasm::gbx_saida_len())
                    .to_vec();
            gbxmesh_wasm::gbx_descartar();
            gbxmesh_wasm::gbx_free(p, n);
            assert_eq!(codigo, 0, "{}", String::from_utf8_lossy(&saida));
            serde_json::from_slice(&saida).unwrap()
        }
    }

    fn chaves(v: &serde_json::Value) -> BTreeSet<String> {
        v.as_object().expect("o relatório é um objeto").keys().cloned().collect()
    }

    /// As superfícies entregam o MESMO relatório.
    ///
    /// Isto existe porque elas já discordaram. O módulo wasm escrevia
    /// `triangulos`/`partes` enquanto a CLI, o Python e o C escreviam
    /// `triangles`/`parts`, e nada reclamava: cada superfície montava o JSON à
    /// mão e cada uma estava internamente certa. Quem lê o relatório é que
    /// precisava saber de onde ele veio — e o valor de um relatório é
    /// exatamente não precisar saber.
    ///
    /// Compara os relatórios DE VERDADE, construindo o mesmo modelo pelas
    /// duas, em vez de conferir cada uma contra uma lista escrita aqui: lista
    /// repetida em dois lugares sai de sincronia pelo mesmo motivo que o
    /// defeito original.
    #[test]
    fn the_wasm_report_names_its_fields_like_the_cli() {
        let modelo = gbx_lang::parse(FONTE).unwrap();
        let malha = modelo.graph.eval_main(&gbx_graph::Cache::memory_only()).unwrap();
        let cli = super::of(&malha.mesh);
        let wasm = relatorio_do_wasm();

        // O da CLI é o mais completo; o do navegador é um subconjunto, porque
        // medida de topologia custa caro numa aba a cada tecla. O que não se
        // admite é um nome DIFERENTE para o mesmo número.
        let so_no_wasm: Vec<_> = chaves(&wasm)
            .difference(&chaves(&cli))
            .filter(|k| k.as_str() != "reports")
            .cloned()
            .collect();
        assert!(
            so_no_wasm.is_empty(),
            "campos que só o wasm tem, logo com nome próprio: {so_no_wasm:?}"
        );

        // E os valores batem, não só os nomes.
        for campo in ["triangles", "vertices"] {
            assert_eq!(wasm[campo], cli[campo], "campo `{campo}`");
        }
        let (pw, pc) = (wasm["parts"].as_array().unwrap(), cli["parts"].as_array().unwrap());
        assert_eq!(pw.len(), pc.len());
        assert_eq!(pw[0]["name"], pc[0]["name"]);
        assert_eq!(pw[0]["triangles"], pc[0]["triangles"]);
    }
}
