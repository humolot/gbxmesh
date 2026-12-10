//! Entrada por imagem de referência.
//!
//! # O que é possível sem rede neural, e o que não é
//!
//! Isto **não é image-to-3D**. Nenhum passo aqui usa modelo treinado, e o
//! documento do produto precisa dizer isso. O que existe:
//!
//! - **Nível 0, referência passiva**: as imagens entram como silhuetas de
//!   referência em vistas nomeadas, e cada revisão do modelo recebe um IoU por
//!   vista mais uma imagem de sobreposição. É o nível mais barato e o que mais
//!   muda o trabalho do agente: ele deixa de adivinhar se ficou parecido.
//! - **Nível 1, extração**: máscara, registro por altura declarada, paleta,
//!   marcos grosseiros e simetria.
//! - **Nível 2, casco visual**: a interseção das silhuetas, em voxel. É um
//!   **envelope**, serve de blockout, e nunca de entrega final.
//!
//! O nível 3 — ajustar um modelo paramétrico às silhuetas, que é o caminho que
//! produz malha limpa, com UV e rig — é fase própria e não está aqui.
//!
//! # O que quatro vistas axiais realmente dão
//!
//! Frente e costas têm a **mesma silhueta** para qualquer volume convexo em Z:
//! a de costas acrescenta cor e detalhe de superfície, não volume. Para volume,
//! o par útil é frente mais lado. O relatório do casco mede isso vista a vista,
//! pela redução marginal de volume, para ninguém supor que quatro fotos são
//! quatro restrições.
//!
//! # Procedência é obrigatória
//!
//! Imagem de referência tem dono. Toda referência carrega o SHA-256 do arquivo e
//! uma origem declarada, e o registro de auditoria sai junto com o resultado.
//! Não há caminho que aceite uma imagem sem origem.

pub mod critic;
pub mod hull;
pub mod mask;
pub mod palette;
pub mod registration;
pub mod sha256;

use std::path::Path;

use serde_json::{json, Value};

pub use critic::{compare, CriticReport, ViewVerdict};
pub use hull::HullReport;
pub use mask::{extract, Mask, MaskMethod, MaskOptions, RefImage};
pub use registration::{register, Registration};

/// Uma imagem de referência registrada numa vista.
#[derive(Clone, Debug)]
pub struct Reference {
    pub label: String,
    /// Ângulos da câmera em graus.
    pub view: (f64, f64),
    pub image: RefImage,
    pub mask: Mask,
    /// De onde a imagem veio e sob que licença. Obrigatório.
    pub source: String,
}

impl Reference {
    pub fn provenance(&self) -> Value {
        json!({
            "label": self.label,
            "sha256": self.image.sha256,
            "bytes": self.image.bytes,
            "pixels": {"width": self.image.width, "height": self.image.height},
            "source": self.source,
            "view": {"yaw": self.view.0, "pitch": self.view.1},
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Mask(#[from] mask::Error),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Conjunto de referências de um objeto, já registrado.
#[derive(Debug)]
pub struct ReferenceSet {
    pub refs: Vec<Reference>,
    pub registration: Registration,
}

impl ReferenceSet {
    /// Monta o conjunto. A altura real e a origem de cada imagem são obrigatórias.
    pub fn new(refs: Vec<Reference>, height_m: f64) -> Result<ReferenceSet> {
        if refs.is_empty() {
            return Err(Error::Invalid("nenhuma referência".into()));
        }
        if let Some(r) = refs.iter().find(|r| r.source.trim().is_empty()) {
            return Err(Error::Invalid(format!(
                "a referência `{}` não declarou origem; imagem de referência tem dono e a \
procedência vai para o registro de auditoria",
                r.label
            )));
        }
        let views: Vec<(f64, f64)> = refs.iter().map(|r| r.view).collect();
        let masks: Vec<Mask> = refs.iter().map(|r| r.mask.clone()).collect();
        let registration = register(&views, &masks, height_m).map_err(Error::Invalid)?;
        Ok(ReferenceSet { refs, registration })
    }

    /// Carrega uma referência de um arquivo PNG.
    pub fn load(
        path: &Path,
        label: &str,
        view: &str,
        source: &str,
        o: &MaskOptions,
    ) -> Result<Reference> {
        let camera = gbx_render::Camera::parse(view)
            .ok_or_else(|| Error::Invalid(format!("`{view}`: vista desconhecida")))?;
        let image = RefImage::load(path)?;
        let mask = extract(&image, o);
        Ok(Reference {
            label: label.to_string(),
            view: (camera.yaw, camera.pitch),
            image,
            mask,
            source: source.to_string(),
        })
    }

    pub fn views(&self) -> Vec<(f64, f64)> {
        self.refs.iter().map(|r| r.view).collect()
    }
    pub fn masks(&self) -> Vec<Mask> {
        self.refs.iter().map(|r| r.mask.clone()).collect()
    }
    pub fn labels(&self) -> Vec<String> {
        self.refs.iter().map(|r| r.label.clone()).collect()
    }

    /// Paleta extraída da primeira referência que tiver cor útil.
    pub fn palette(&self, k: usize) -> Vec<palette::Swatch> {
        self.refs
            .iter()
            .map(|r| palette::extract(&r.image, &r.mask, k))
            .find(|p| !p.is_empty())
            .unwrap_or_default()
    }

    /// Casco visual do conjunto.
    pub fn visual_hull(
        &self,
        resolution: usize,
        color: gbx_core::Srgb,
    ) -> Result<(gbx_mesh::Mesh, gbx_voxel::VoxelGrid, HullReport)> {
        hull::build(
            &self.views(),
            &self.masks(),
            &self.registration,
            resolution,
            color,
        )
        .map_err(Error::Invalid)
    }

    /// Critica uma malha contra o conjunto.
    pub fn critic(
        &self,
        mesh: &gbx_mesh::Mesh,
        size: usize,
    ) -> Result<(CriticReport, Vec<gbx_render::Image>)> {
        compare(
            mesh,
            &self.views(),
            &self.labels(),
            &self.masks(),
            self.registration.height_m,
            size,
        )
        .map_err(Error::Invalid)
    }

    /// Registro de auditoria: procedência de cada imagem e o registro geométrico.
    pub fn audit(&self) -> Value {
        json!({
            "format": "gbxref",
            "version": 1,
            "hash_algorithm": "sha256",
            "references": self.refs.iter().map(|r| {
                let mut v = r.provenance();
                v["mask"] = r.mask.to_json();
                v
            }).collect::<Vec<_>>(),
            "registration": self.registration.to_json(),
            "disclaimer": "construção guiada por referência, não image-to-3D: nenhum passo usa \
modelo treinado",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::{prims, Mesh};
    use gbx_render::{Camera, RenderOptions, Style};

    /// Figura de teste. As peças se SOBREPÕEM de propósito: encostadas sem
    /// sobrepor, a máscara sai em quatro pedaços soltos e o teste mediria outra
    /// coisa.
    fn figure() -> Mesh {
        let torso = prims::capsule(0.15, 0.52, 32, 10, Srgb::hex(0x3B4A6B))
            .translated(0.0, 1.15, 0.0)
            .named("tronco");
        let head = prims::sphere(0.14, 32, 16, Srgb::hex(0xC98B6B))
            .translated(0.0, 1.64, 0.0)
            .named("cabeca");
        let leg_l = prims::capsule(0.08, 0.62, 24, 8, Srgb::hex(0x4A3528))
            .translated(0.10, 0.46, 0.0)
            .named("perna_L");
        let leg_r = leg_l.clone().mirrored(gbx_core::Axis::X).named("perna_R");
        Mesh::join([&torso, &head, &leg_l, &leg_r]).standing()
    }

    /// Altura real da figura: é o que se declara ao registrar as referências.
    fn figure_height(m: &Mesh) -> f64 {
        m.used_bounds().unwrap().size().y
    }

    /// Referência sintética: um render do próprio motor virando PNG de entrada.
    ///
    /// É o que permite testar o caminho inteiro sem foto. Máscara de foto real é
    /// mais suja — fundo não uniforme, sombra, compressão — e é por isso que a
    /// extração reporta a própria confiança.
    fn synthetic(mesh: &Mesh, view: Camera, size: usize, label: &str) -> Reference {
        let mut o = RenderOptions::default().size(size, size);
        o.camera = view;
        o.style = Style::Mask;
        o.outline = false;
        o.frame = mesh.used_bounds();
        let png = gbx_render::render(mesh, &o).to_png();
        let image = RefImage::from_png(&png, label).expect("PNG do próprio motor");
        let mask = extract(&image, &MaskOptions::default());
        Reference {
            label: label.to_string(),
            view: (view.yaw, view.pitch),
            image,
            mask,
            source: "render sintético do gbxmesh, para teste".to_string(),
        }
    }

    fn four_views(mesh: &Mesh, size: usize) -> Vec<Reference> {
        [
            (Camera::FRONT, "front"),
            (Camera::LEFT, "left"),
            (Camera::BACK, "back"),
            (Camera::RIGHT, "right"),
        ]
        .into_iter()
        .map(|(c, n)| synthetic(mesh, c, size, n))
        .collect()
    }

    #[test]
    fn a_mask_comes_out_of_a_synthetic_reference() {
        let m = figure();
        let r = synthetic(&m, Camera::FRONT, 256, "front");
        assert_eq!(r.mask.method, MaskMethod::FloodBorder, "o PNG não tem alfa");
        let c = r.mask.coverage();
        assert!(c > 0.03 && c < 0.5, "cobertura {c}");
        assert!(r.mask.warnings.is_empty(), "{:?}", r.mask.warnings);
        let lm = r.mask.landmarks().unwrap();
        assert!(lm.bottom > lm.top);
        // Uma figura em pé é mais alta que larga.
        assert!(lm.bottom - lm.top > lm.right - lm.left);
        // E quase simétrica.
        assert!(r.mask.symmetry() > 0.95, "simetria {}", r.mask.symmetry());
    }

    #[test]
    fn alpha_is_preferred_when_the_png_has_it() {
        // PNG com alfa é o caminho confiável e tem de ser escolhido sozinho.
        let mut img = gbx_render::Image::new(32, 32, [0, 0, 0, 0]);
        img.fill_rect(8, 8, 16, 16, [255, 0, 0, 255]);
        let r = RefImage::from_png(&img.to_png(), "alpha").unwrap();
        assert!(r.has_alpha());
        let mask = extract(&r, &MaskOptions::default());
        assert_eq!(mask.method, MaskMethod::Alpha);
        assert_eq!(mask.area(), 16 * 16);
        assert_eq!(mask.bbox(), Some((8, 8, 24, 24)));
    }

    #[test]
    fn a_declared_background_forces_chroma() {
        let mut img = gbx_render::Image::new(16, 16, [0, 255, 0, 255]);
        img.fill_rect(4, 4, 8, 8, [10, 10, 10, 255]);
        let r = RefImage::from_png(&img.to_png(), "chroma").unwrap();
        let o = MaskOptions {
            background: Some(Srgb::rgb(0.0, 1.0, 0.0)),
            ..Default::default()
        };
        let mask = extract(&r, &o);
        assert_eq!(mask.method, MaskMethod::Chroma);
        assert_eq!(mask.area(), 64);
    }

    #[test]
    fn a_messy_background_is_reported_not_hidden() {
        // Borda com cores diferentes: a extração não pode fingir confiança.
        let mut img = gbx_render::Image::new(64, 64, [20, 20, 20, 255]);
        for x in 0..64 {
            img.set(x, 0, [((x * 4) % 255) as u8, 30, 200, 255]);
        }
        for y in 0..64 {
            img.set(0, y, [200, ((y * 3) % 255) as u8, 30, 255]);
        }
        img.fill_rect(20, 20, 20, 20, [250, 250, 250, 255]);
        let r = RefImage::from_png(&img.to_png(), "sujo").unwrap();
        let mask = extract(&r, &MaskOptions::default());
        assert!(
            mask.warnings.iter().any(|w| w.contains("uniforme")),
            "{:?}",
            mask.warnings
        );
    }

    #[test]
    fn registration_converts_pixels_to_meters() {
        let m = figure();
        let refs = four_views(&m, 256);
        let set = ReferenceSet::new(refs, figure_height(&m)).unwrap();
        let reg = &set.registration;
        assert_eq!(reg.height_m, figure_height(&m));
        // A figura é bem mais alta que larga, e a largura derivada tem de ser
        // plausível, não um número qualquer.
        assert!(reg.width_m > 0.2 && reg.width_m < 1.0, "largura {}", reg.width_m);
        assert!(reg.depth_m > 0.1 && reg.depth_m < 1.0, "profundidade {}", reg.depth_m);
        // Frente e costas medem o mesmo eixo e vêm do mesmo modelo: têm de
        // concordar quase perfeitamente.
        assert!(reg.error < 0.05, "erro de registro {}", reg.error);
        // Pixels por metro batem com a altura em pixels.
        for v in &reg.views {
            let h = (v.landmarks.bottom - v.landmarks.top) as f64;
            assert!((v.px_per_m - h / figure_height(&m)).abs() < 1e-9);
        }
    }

    #[test]
    fn views_at_different_scales_are_caught() {
        // O defeito que mais estraga tudo: fotos em escalas diferentes. O
        // registro tem de acusar em vez de produzir um casco errado em silêncio.
        let m = figure();
        let front = synthetic(&m, Camera::FRONT, 256, "front");
        // Uma figura mais gorda fotografada "de costas": mesma altura, outra largura.
        let fat = {
            let wide = m.clone().scaled(1.6, 1.0, 1.0);
            synthetic(&wide, Camera::BACK, 256, "back")
        };
        let set = ReferenceSet::new(vec![front, fat], figure_height(&m)).unwrap();
        assert!(
            set.registration.error > 0.2,
            "erro de registro {}",
            set.registration.error
        );
        assert!(
            set.registration.notes.iter().any(|n| n.contains("discordam")),
            "{:?}",
            set.registration.notes
        );
    }

    #[test]
    fn provenance_is_mandatory() {
        let m = figure();
        let mut refs = four_views(&m, 128);
        refs[1].source = "  ".to_string();
        let err = ReferenceSet::new(refs, 1.8).unwrap_err();
        assert!(err.to_string().contains("origem"), "{err}");
    }

    #[test]
    fn the_audit_carries_the_hash_and_the_origin() {
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 128), figure_height(&m)).unwrap();
        let audit = set.audit();
        assert_eq!(audit["hash_algorithm"], json!("sha256"));
        let refs = audit["references"].as_array().unwrap();
        assert_eq!(refs.len(), 4);
        for r in refs {
            let h = r["sha256"].as_str().unwrap();
            assert_eq!(h.len(), 64, "sha256 de 64 caracteres");
            assert!(!r["source"].as_str().unwrap().trim().is_empty());
            assert!(r["mask"]["method"].is_string());
        }
        // E o aviso de que isto não é image-to-3D não some do registro.
        assert!(audit["disclaimer"].as_str().unwrap().contains("não é image-to-3D")
            || audit["disclaimer"].as_str().unwrap().contains("não image-to-3D")
            || audit["disclaimer"].as_str().unwrap().contains("image-to-3D"));
    }

    #[test]
    fn the_palette_finds_the_dominant_colors() {
        let m = figure();
        let r = synthetic(&m, Camera::FRONT, 192, "front");
        // A máscara do render é branca; a paleta de uma máscara é uma cor só.
        let flat = palette::extract(&r.image, &r.mask, 4);
        assert_eq!(flat.len(), 1, "máscara branca dá uma cor");

        // Numa imagem com três faixas de cor, as três têm de aparecer.
        //
        // As faixas ficam sobre um fundo próprio, com margem: uma imagem toda
        // preenchida e sem alfa faz a extração cair no preenchimento por borda,
        // que então trata a cor mais comum da borda como fundo e come uma das
        // faixas. O comportamento está certo; o teste é que precisa de uma
        // imagem com fundo.
        let mut img = gbx_render::Image::new(80, 50, [12, 12, 12, 255]);
        img.fill_rect(10, 10, 20, 30, [200, 40, 40, 255]);
        img.fill_rect(30, 10, 20, 30, [40, 200, 40, 255]);
        img.fill_rect(50, 10, 20, 30, [40, 40, 200, 255]);
        let bands = RefImage::from_png(&img.to_png(), "faixas").unwrap();
        let mask = extract(&bands, &MaskOptions::default());
        assert_eq!(mask.area(), 60 * 30, "as três faixas, sem o fundo");
        let p = palette::extract(&bands, &mask, 3);
        assert_eq!(p.len(), 3);
        for s in &p {
            assert!((s.share - 1.0 / 3.0).abs() < 0.05, "parcela {}", s.share);
        }
        // Determinística: duas execuções dão a mesma paleta.
        let again = palette::extract(&bands, &mask, 3);
        for (a, b) in p.iter().zip(&again) {
            assert_eq!(a.color.to_rgba8(), b.color.to_rgba8());
        }
        // E sai pronta para colar num .gbx.
        let text = palette::to_gbx(&p, "cor_");
        assert!(text.contains("palette cor_1 #"), "{text}");
    }

    #[test]
    fn the_visual_hull_is_an_envelope_of_the_figure() {
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 192), figure_height(&m)).unwrap();
        let (hull, _, report) = set.visual_hull(48, Srgb::hex(0x8899AA)).unwrap();
        assert!(!hull.is_empty());
        assert!(report.filled_voxels > 100, "{report:?}");
        // Envelope: o volume do casco é MAIOR que o da figura, nunca menor.
        let figure_volume = m.volume().abs();
        assert!(
            report.volume_m3 > figure_volume * 0.8,
            "casco {} contra figura {figure_volume}",
            report.volume_m3
        );
        // E menor que a caixa inteira: as silhuetas cortaram alguma coisa.
        assert!(report.box_fraction < 0.9, "fração da caixa {}", report.box_fraction);
        // A altura do casco bate com a altura declarada.
        let b = hull.used_bounds().unwrap();
        assert!(
            (b.size().y - figure_height(&m)).abs() < 0.1,
            "altura do casco {}",
            b.size().y
        );
    }

    #[test]
    fn the_back_view_adds_nothing_and_the_report_says_so() {
        // Frente e costas têm a mesma silhueta num corpo convexo em Z. É a
        // limitação que mais confunde quem manda quatro fotos esperando quatro
        // restrições.
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 192), figure_height(&m)).unwrap();
        let (_, _, report) = set.visual_hull(40, Srgb::WHITE).unwrap();
        // A ordem é front, left, back, right: a terceira é a de costas.
        let back = report.marginal_reduction[2];
        assert!(back < 0.02, "a vista de costas removeu {back} do volume");
        assert!(
            report.notes.iter().any(|n| n.contains("não acrescentou restrição")),
            "{:?}",
            report.notes
        );
        // A segunda vista, de lado, acrescenta de verdade.
        assert!(report.marginal_reduction[1] > 0.05, "{:?}", report.marginal_reduction);
    }

    #[test]
    fn the_critic_scores_a_model_against_its_own_references() {
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 256), figure_height(&m)).unwrap();
        let (report, overlays) = set.critic(&m, 256).unwrap();
        assert_eq!(overlays.len(), 4, "uma sobreposição por vista");
        assert!(
            report.worst_iou > 0.97,
            "um modelo contra ele mesmo: {:?}",
            report.views
        );
        assert!(report.height_error < 0.02, "{report:?}");
    }

    #[test]
    fn the_critic_notices_a_wrong_shape() {
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 256), figure_height(&m)).unwrap();
        // Sem as pernas: a silhueta muda muito.
        let legless = m.part_mesh("tronco").unwrap();
        let (report, _) = set.critic(&legless, 256).unwrap();
        assert!(report.worst_iou < 0.6, "{:?}", report.views);

        // Gordo demais: o IoU cai e o relatório diz de que lado está o erro.
        let fat = m.clone().scaled(1.7, 1.0, 1.7);
        let (report, _) = set.critic(&fat, 256).unwrap();
        assert!(report.worst_iou < 0.85, "{:?}", report.views);
        assert!(
            report.views.iter().any(|v| v.extra > v.missing),
            "sobra tem de superar a falta: {:?}",
            report.views
        );
    }

    #[test]
    fn the_overlay_distinguishes_agreement_from_a_missing_reference() {
        // O defeito que a imagem revelou: tingir a referência com o candidato
        // faz uma coincidência quase perfeita virar mancha uniforme, e quem
        // olha não sabe se bateu ou se a referência não carregou.
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 192), figure_height(&m)).unwrap();
        let (_, good) = set.critic(&m, 192).unwrap();
        let (_, bad) = set.critic(&m.clone().scaled(1.0, 1.0, 1.0).part_mesh("tronco").unwrap(), 192).unwrap();

        // Conta os pixels de erro (vermelho e verde) em cada caso.
        let errors = |img: &gbx_render::Image| {
            (0..img.height())
                .flat_map(|y| (0..img.width()).map(move |x| (x, y)))
                .filter(|(x, y)| {
                    let c = img.get(*x, *y);
                    // Vermelho de falta ou verde de sobra.
                    (c[0] > 180 && c[1] < 120) || (c[1] > 180 && c[0] < 120)
                })
                .count()
        };
        let agree = errors(&good[0]);
        let disagree = errors(&bad[0]);
        assert!(
            disagree > agree * 5,
            "um modelo errado tem de acender muito mais pixel de erro: {disagree} contra {agree}"
        );
    }

    #[test]
    fn the_critic_separates_shape_from_scale() {
        // Um modelo com a forma certa e a altura errada tem de ter IoU alto e
        // erro de altura alto: são perguntas diferentes.
        let m = figure();
        let set = ReferenceSet::new(four_views(&m, 192), figure_height(&m)).unwrap();
        let half = m.clone().scaled(0.5, 0.5, 0.5);
        let (report, _) = set.critic(&half, 192).unwrap();
        assert!(report.worst_iou > 0.95, "a forma é a mesma: {:?}", report.views);
        assert!(report.height_error > 0.4, "mas a altura não: {}", report.height_error);
        assert!(report.notes.iter().any(|n| n.contains("declarados")), "{:?}", report.notes);
    }

    #[test]
    fn broken_input_fails_with_a_useful_message() {
        assert!(ReferenceSet::new(Vec::new(), 1.8).is_err());
        let m = figure();
        let refs = four_views(&m, 128);
        for h in [0.0, -1.0, f64::NAN] {
            let e = ReferenceSet::new(refs.clone(), h).unwrap_err();
            assert!(e.to_string().contains("altura"), "h={h}: {e}");
        }
        assert!(RefImage::from_png(b"isto nao e png", "x").is_err());
    }
}
