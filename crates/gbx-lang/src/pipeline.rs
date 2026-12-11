//! Do `Model` ao GLB, num lugar só.
//!
//! Esta função existe por causa de um defeito que custou caro encontrar: a
//! CLI montava o GLB passo a passo — desdobrar, pintar, pesar, calcular
//! morph — e as outras superfícies (navegador, Python, C) chamavam
//! `to_glb` direto. Resultado: elas **descartavam textura, esqueleto,
//! animação e morphs em silêncio**. O modelo construía, o arquivo saía, e o
//! rosto simplesmente não tinha olho.
//!
//! Quatro superfícies montando a mesma coisa à mão é a garantia de que três
//! vão ficar para trás. Agora há uma montagem, e quem quiser um GLB a chama.
//!
//! **A ordem importa e não é óbvia.** O desdobramento de UV PARTE vértices nas
//! costuras — uma esfera de 273 vértices vira 302 — então ele tem de vir
//! ANTES da pesagem do esqueleto. Na versão anterior vinha depois, e um
//! modelo com textura e rig juntos recusava a exportação com "o rig tem pesos
//! para 468 vértices e a malha tem 730". Alto, pelo menos; mas significava
//! que personagem texturizado e animado não existia.

use gbx_graph::Cache;
use gbx_io::gltf::{GlbOptions, MorphData, SkinData, TextureData};
use gbx_mesh::Mesh;
use serde_json::{json, Value};

use crate::{Model, Result};

/// Tudo que um GLB completo precisa, já reunido.
pub struct Assembled {
    pub mesh: Mesh,
    pub skin: Option<SkinData>,
    pub textures: Vec<TextureData>,
    pub morphs: Vec<MorphData>,
    /// O que cada etapa tem a contar. Vazio quando o modelo não a usa.
    pub reports: Value,
}

impl Assembled {
    /// Os bytes de um GLB com tudo que o modelo declarou.
    pub fn to_glb(&self) -> Result<Vec<u8>> {
        Ok(gbx_io::gltf::to_glb(
            &self.mesh,
            &GlbOptions {
                skin: self.skin.clone(),
                textures: self.textures.clone(),
                morphs: self.morphs.clone(),
                ..Default::default()
            },
        )?)
    }
}

impl Model {
    /// Avalia o grafo e monta tudo: textura, esqueleto, animação e morphs.
    pub fn assemble(&self, cache: &Cache) -> Result<Assembled> {
        let avaliado = self.graph.eval_main(cache)?;
        let mut reports = json!({});

        // 1. Textura ANTES do rig: desdobrar parte vértice, e pesar sobre a
        //    malha antiga deixaria o esqueleto com pesos para uma contagem
        //    que o arquivo não tem.
        let (mesh, textures) = match &self.meta.texture {
            None => (avaliado.mesh, Vec::new()),
            Some(spec) => {
                let (m, img, rel) = desenhar_textura(&avaliado.mesh, spec)?;
                reports["texture"] = rel;
                (
                    m,
                    vec![TextureData {
                        slot: spec.slot.clone(),
                        png: img.to_png(),
                    }],
                )
            }
        };

        // 2. Esqueleto sobre a malha FINAL. Os pesos são por vértice, e a
        //    malha final é a que vai para o arquivo.
        let skin = match &self.rig {
            None => None,
            Some(r) => {
                let (pesos, relatorio) = gbx_rig::bind(&mesh, &r.skeleton, &r.bind);
                reports["skin"] = relatorio.to_json();
                Some(gbx_rig::skin_data(&r.skeleton, &pesos, &r.clips))
            }
        };

        // 3. Morphs, com a guarda que já existia: o delta é por vértice, e se
        //    a malha mudou de forma ou de contagem desde o corpo base ele
        //    deixa de valer.
        let (morphs, rel_morph) = match &self.morphs {
            None => (Vec::new(), None),
            Some(set) => montar_morphs(&mesh, set),
        };
        if let Some(r) = rel_morph {
            reports["morphs"] = r;
        }

        Ok(Assembled {
            mesh,
            skin,
            textures,
            morphs,
            reports,
        })
    }
}

/// Desdobra, assa a cor de vértice como fundo e pinta os decalques.
pub fn desenhar_textura(
    mesh: &Mesh,
    spec: &crate::TextureSpec,
) -> Result<(Mesh, gbx_render::Image, Value)> {
    let (uvm, uv_report) = gbx_uv::unwrap(mesh, &gbx_uv::UvOptions::default());
    let Some(g) = gbx_bake::gbuffer(&uvm, spec.size) else {
        return Err(crate::Error::Pipeline(
            "the texture asked for an atlas but unwrapping produced no UV".into(),
        ));
    };
    let base = gbx_bake::albedo(&uvm, &g);
    let (pintada, decal) = gbx_bake::paint(&base, &g, &spec.decals);
    let final_img = gbx_bake::dilate(&pintada, &g.valid, spec.padding.max(2));
    let mut v = decal.to_json();
    v["atlas"] = json!({
        "size": spec.size,
        "coverage": (g.coverage() * 10_000.0).round() / 10_000.0,
        "stretch_max": (uv_report.stretch_max * 1000.0).round() / 1000.0,
        "charts": uv_report.charts,
    });
    // Devolve a IMAGEM, não o PNG: quem exporta codifica, quem renderiza a
    // prévia usa direto. Devolver só os bytes obrigaria o caminho da prévia
    // a decodificar um PNG que ele mesmo acabou de pedir para codificar.
    Ok((uvm.with_material(&spec.slot), final_img, v))
}

/// Calcula os alvos de morph contra a malha que de fato saiu.
pub fn montar_morphs(final_mesh: &Mesh, set: &crate::MorphSet) -> (Vec<MorphData>, Option<Value>) {
    let (base, _) = set.base.build();
    if base.vertex_count() != final_mesh.vertex_count() {
        return (
            Vec::new(),
            Some(json!({
                "applied": false,
                "why": format!(
                    "the exported mesh has {} vertices and the base body {}: some operation \
                     after the `body` changed the mesh, and the delta would stop being valid. \
                     UV unwrapping is one of those operations: it splits vertices at the seam",
                    final_mesh.vertex_count(),
                    base.vertex_count()
                ),
            })),
        );
    }
    let fora = base
        .positions()
        .iter()
        .zip(final_mesh.positions())
        .any(|(a, b)| (0..3).any(|k| (a[k] - b[k]).abs() > 1e-4));
    if fora {
        return (
            Vec::new(),
            Some(json!({
                "applied": false,
                "why": "the exported mesh has the same count as the base body but different \
                        positions: the body was transformed afterwards, and the delta would be skewed",
            })),
        );
    }
    let mut saida = Vec::new();
    let mut resumo = Vec::new();
    for (nome, corpo) in &set.variants {
        let (m, _) = corpo.build();
        if m.vertex_count() != base.vertex_count() {
            continue;
        }
        let deltas: Vec<[f32; 3]> = m
            .positions()
            .iter()
            .zip(base.positions())
            .map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]])
            .collect();
        let maior = deltas
            .iter()
            .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
            .fold(0.0f32, f32::max);
        resumo.push(json!({ "morph": nome, "max_move_m": (maior as f64 * 1000.0).round() / 1000.0 }));
        saida.push(MorphData {
            name: nome.clone(),
            positions: deltas,
        });
    }
    (
        saida,
        Some(json!({
            "applied": true,
            "targets": resumo,
            "note": "the exporter's welding is OFF when there are morphs: the delta is per \
                     vertex in mesh order, and welding would reorder the list",
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn montar(fonte: &str) -> Assembled {
        crate::parse(fonte)
            .expect("devia compilar")
            .assemble(&Cache::memory_only())
            .expect("devia montar")
    }

    const COM_TEXTURA: &str = "\
part cabeca
  sphere r=0.4 seg=20 rings=12 color=#E8C4A0
texture pele res=128 padding=3
  decal olho at=0,0.1,0.4 dir=0,0,1 size=0.08,0.06 color=#202020
model weld
";

    #[test]
    fn a_textured_model_carries_the_atlas_into_the_glb() {
        // O defeito que motivou este módulo: as superfícies que não eram a
        // CLI chamavam `eval_main` e exportavam a malha crua. O modelo
        // construía, o arquivo saía, e o rosto não tinha olho.
        let a = montar(COM_TEXTURA);
        assert_eq!(a.textures.len(), 1, "a textura não entrou na montagem");
        assert_eq!(a.textures[0].slot, "pele");
        assert_eq!(&a.textures[0].png[..4], &[0x89, b'P', b'N', b'G']);
        assert!(a.mesh.uvs().is_some(), "a malha saiu sem UV");
        // E o decalque acertou o alvo — zero texel seria "errou", não "pouco".
        assert_eq!(a.reports["texture"]["missed"].as_array().unwrap().len(), 0);

        let glb = a.to_glb().unwrap();
        let (doc, _) = gbx_io::gltf::unpack_glb(&glb).unwrap();
        assert_eq!(doc["images"].as_array().unwrap().len(), 1);
        assert!(doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_number());
    }

    #[test]
    fn texture_and_rig_can_coexist() {
        // ESTE é o outro defeito. O desdobramento de UV PARTE vértice na
        // costura — uma esfera de 273 vira 302 — e a pesagem vinha antes. Um
        // modelo com os dois recusava a exportação com "o rig tem pesos para
        // 468 vértices e a malha tem 730". Alto, mas significava que
        // personagem texturizado e animado não existia.
        let a = montar(
            "\
body boneco h=1.7 sides=10
rig boneco
texture pele res=128
  decal marca at=0,1.6,0.1 dir=0,0,1 size=0.1,0.08 color=#ff0000
model weld
",
        );
        assert_eq!(a.textures.len(), 1);
        let skin = a.skin.as_ref().expect("sem esqueleto");
        assert_eq!(
            skin.joints.len(),
            a.mesh.vertex_count(),
            "a pesagem não acompanhou a malha final"
        );
        // E o GLB aceita: é ele que recusava antes.
        let glb = a.to_glb().expect("o GLB recusou textura com rig");
        let (doc, _) = gbx_io::gltf::unpack_glb(&glb).unwrap();
        assert_eq!(doc["skins"].as_array().unwrap().len(), 1);
        assert_eq!(doc["images"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_plain_model_gains_nothing_it_did_not_ask_for() {
        let a = montar("part c
  cube w=1 d=1 h=1 color=#808080
model weld
");
        assert!(a.textures.is_empty());
        assert!(a.skin.is_none());
        assert!(a.morphs.is_empty());
        let (doc, _) = gbx_io::gltf::unpack_glb(&a.to_glb().unwrap()).unwrap();
        assert!(doc.get("images").is_none());
        assert!(doc.get("skins").is_none());
    }

    #[test]
    fn morphs_are_dropped_with_a_reason_when_the_mesh_moved() {
        // Textura e morph juntos ainda não funcionam: o desdobramento parte
        // vértice e o delta deixa de valer. O que NÃO pode acontecer é
        // aplicá-lo mesmo assim — delta no vértice errado não dá erro em
        // lugar nenhum, o modelo abre e o personagem se contorce.
        let a = montar(
            "\
body figura h=1.8 sides=10
  morph forte shoulders=1.4
texture pele res=64
  decal m at=0,1.6,0.1 dir=0,0,1 size=0.1,0.08 color=#ff0000
model weld
",
        );
        assert!(a.morphs.is_empty(), "o morph foi aplicado sobre malha trocada");
        let porque = a.reports["morphs"]["why"].as_str().unwrap_or("");
        assert!(porque.contains("vertices"), "sem motivo: {porque}");
        assert!(
            porque.contains("seam") || porque.contains("UV"),
            "o motivo não aponta o desdobramento: {porque}"
        );
    }

    #[test]
    fn morphs_survive_when_nothing_moved_the_mesh() {
        let a = montar(
            "\
body figura h=1.8 sides=10
  morph forte shoulders=1.4
  morph magro chest=0.8
model weld
",
        );
        assert_eq!(a.morphs.len(), 2);
        assert_eq!(a.reports["morphs"]["applied"], true);
    }
}

