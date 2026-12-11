//! Folha de contato, turntable, zoom, diferença e sobreposição.
//!
//! # Uma tira, não quatro imagens
//!
//! Imagem custa contexto. Para um cliente que cobra por pixel, quatro PNG de
//! 840×840 custam cerca de 3.800 tokens; **uma tira** de quatro painéis de
//! 512×512 custa cerca de 1.400. O conteúdo é o mesmo e a comparação fica
//! melhor, porque os painéis estão lado a lado na mesma escala.
//!
//! A escala compartilhada não é detalhe: é o que faz a folha servir. Com cada
//! painel enquadrando o seu próprio recorte, o agente não consegue dizer se a
//! cabeça está grande ou se a câmera chegou mais perto.

use gbx_core::Aabb;
use gbx_mesh::Mesh;
use gbx_par::prelude::*;

use crate::image::{Image, Rgba};
use crate::raster::{render, Camera, RenderOptions, Style};

/// As quatro vistas da folha padrão.
pub const DEFAULT_VIEWS: [Camera; 4] = [
    Camera::FRONT,
    Camera::LEFT,
    Camera::BACK,
    Camera::THREE_QUARTER,
];

/// Enquadramento comum a um conjunto de malhas.
pub fn shared_frame<'a, I: IntoIterator<Item = &'a Mesh>>(meshes: I) -> Option<Aabb> {
    let mut out: Option<Aabb> = None;
    for m in meshes {
        if let Some(b) = m.used_bounds() {
            out = Some(match out {
                Some(a) => a.union(b),
                None => b,
            });
        }
    }
    out
}

/// Tira horizontal com uma vista por painel, todas na mesma escala.
///
/// A régua aparece só no primeiro painel: ela vale para todos, e repetir
/// gastaria pixel sem acrescentar informação.
pub fn sheet(mesh: &Mesh, views: &[Camera], o: &RenderOptions) -> Image {
    if views.is_empty() {
        return Image::new(o.size.0, o.size.1, o.background);
    }
    let frame = o.frame.or_else(|| mesh.used_bounds());
    let panels: Vec<Image> = views
        .par_iter()
        .enumerate()
        .map(|(i, cam)| {
            let mut opt = o.clone();
            opt.camera = *cam;
            opt.frame = frame;
            opt.label = Some(cam.name().to_uppercase());
            if i > 0 {
                opt.ruler = None;
                opt.dimensions = false;
            }
            render(mesh, &opt)
        })
        .collect();
    hstack(&panels, o.background, 2)
}

/// Grade de ângulos ao redor do modelo, numa só imagem.
///
/// Para ver um modelo por inteiro sem gastar uma chamada por ângulo.
pub fn turntable(mesh: &Mesh, count: usize, o: &RenderOptions) -> Image {
    let n = count.clamp(2, 36);
    let frame = o.frame.or_else(|| mesh.used_bounds());
    let panels: Vec<Image> = (0..n)
        .into_par_iter()
        .map(|k| {
            let yaw = 360.0 * k as f64 / n as f64;
            let mut opt = o.clone();
            opt.camera = Camera::new(yaw, o.camera.pitch);
            opt.frame = frame;
            opt.label = Some(format!("{yaw:.0}"));
            opt.ruler = None;
            opt.dimensions = false;
            render(mesh, &opt)
        })
        .collect();
    // Grade o mais quadrada possível: uma tira de 16 painéis seria ilegível.
    let cols = (n as f64).sqrt().ceil() as usize;
    grid(&panels, cols, o.background, 2)
}

/// Render aproximado de uma parte nomeada.
///
/// A escala **muda** aqui, de propósito: zoom existe para inspecionar detalhe, e
/// o rótulo diz qual parte está enquadrada para ninguém confundir com a folha.
pub fn zoom_part(mesh: &Mesh, part: &str, o: &RenderOptions) -> Option<Image> {
    let sub = mesh.part_mesh(part)?;
    let frame = sub.used_bounds()?;
    let mut opt = o.clone();
    // Enquadra a parte com uma folga, mas desenha a malha inteira: o contexto ao
    // redor é o que diz se a peça está encaixada ou flutuando.
    opt.frame = Some(frame.padded(frame.extent() * 0.15));
    opt.label = Some(format!("ZOOM {}", part.to_uppercase()));
    Some(render(mesh, &opt))
}

/// Tríptico `antes | depois | diferença`.
///
/// A diferença é por pixel e em falsa cor: vermelho onde só o antes cobria,
/// verde onde só o depois. Cinza onde os dois cobrem e o valor mudou pouco.
pub fn diff(before: &Image, after: &Image) -> Image {
    let (w, h) = (before.width().min(after.width()), before.height().min(after.height()));
    let mut delta = Image::new(w, h, [18, 18, 22, 255]);
    for y in 0..h {
        for x in 0..w {
            let a = before.get(x, y);
            let b = after.get(x, y);
            let la = luminance(a);
            let lb = luminance(b);
            // `unsigned_abs` deixa explícito que a diferença de dois `u8` cabe
            // num `u8`; `abs() as u8` seria um truncamento silencioso aos olhos
            // de quem lê.
            let d = (la as i32 - lb as i32).unsigned_abs().min(255) as u8;
            let c = if la > 24 && lb <= 24 {
                [220, 70, 70, 255]
            } else if lb > 24 && la <= 24 {
                [70, 210, 110, 255]
            } else if d > 12 {
                [d.saturating_add(40), d.saturating_add(40), 60, 255]
            } else {
                [18, 18, 22, 255]
            };
            delta.set(x, y, c);
        }
    }
    let mut labeled = delta.clone();
    labeled.label(6, 4, "DIFF", 1, [235, 238, 242, 255], [16, 18, 22, 190]);
    hstack(&[before.clone(), after.clone(), labeled], [18, 18, 22, 255], 2)
}

/// Silhueta do candidato sobre a imagem de referência.
///
/// É a imagem mais útil do método: mostra onde a forma está passando ou faltando
/// em relação ao alvo, sem precisar de número algum.
pub fn overlay(reference: &Image, candidate: &Image, tint: Rgba) -> Image {
    let (w, h) = (
        reference.width().min(candidate.width()),
        reference.height().min(candidate.height()),
    );
    let mut out = reference.crop(0, 0, w, h);
    for y in 0..h {
        for x in 0..w {
            if luminance(candidate.get(x, y)) > 24 {
                out.blend(x, y, [tint[0], tint[1], tint[2], 110]);
            }
        }
    }
    out.label(6, 4, "OVERLAY", 1, [235, 238, 242, 255], [16, 18, 22, 190]);
    out
}

/// Máscara de silhueta de uma malha, para sobreposição e para medir.
pub fn mask(mesh: &Mesh, o: &RenderOptions) -> Image {
    let mut opt = o.clone();
    opt.style = Style::Mask;
    opt.background = [0, 0, 0, 255];
    opt.outline = false;
    render(mesh, &opt)
}

#[inline]
fn luminance(c: Rgba) -> u8 {
    ((c[0] as u32 * 54 + c[1] as u32 * 183 + c[2] as u32 * 19) >> 8) as u8
}

/// Empilha imagens na horizontal, com um filete entre elas.
pub fn hstack(panels: &[Image], gap_color: Rgba, gap: usize) -> Image {
    if panels.is_empty() {
        return Image::new(1, 1, gap_color);
    }
    let h = panels.iter().map(|p| p.height()).max().unwrap_or(1);
    let w: usize = panels.iter().map(|p| p.width()).sum::<usize>() + gap * (panels.len() - 1);
    let mut out = Image::new(w, h, gap_color);
    let mut x = 0isize;
    for p in panels {
        out.paste(p, x, 0);
        x += (p.width() + gap) as isize;
    }
    out
}

/// Arruma imagens numa grade de `cols` colunas.
pub fn grid(panels: &[Image], cols: usize, gap_color: Rgba, gap: usize) -> Image {
    if panels.is_empty() {
        return Image::new(1, 1, gap_color);
    }
    let cols = cols.max(1);
    let rows = panels.len().div_ceil(cols);
    let pw = panels.iter().map(|p| p.width()).max().unwrap_or(1);
    let ph = panels.iter().map(|p| p.height()).max().unwrap_or(1);
    let w = pw * cols + gap * (cols - 1);
    let h = ph * rows + gap * (rows.saturating_sub(1));
    let mut out = Image::new(w, h, gap_color);
    for (i, p) in panels.iter().enumerate() {
        let (c, r) = (i % cols, i / cols);
        out.paste(p, (c * (pw + gap)) as isize, (r * (ph + gap)) as isize);
    }
    out
}

/// Custo aproximado de uma imagem em tokens, para clientes que cobram por pixel.
///
/// A conta é `largura × altura / 750`. Existe aqui porque o orçamento de token é
/// o limite real de uma ferramenta que devolve imagem, e deixá-lo implícito
/// levaria a devolver quatro imagens grandes onde uma tira resolve.
pub fn approx_tokens(img: &Image) -> usize {
    (img.width() * img.height()).div_ceil(750)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn model() -> Mesh {
        let body = prims::capsule(0.16, 0.5, 24, 8, Srgb::hex(0x7D5A3C))
            .translated(0.0, 0.5, 0.0)
            .named("corpo");
        let head = prims::sphere(0.14, 24, 12, Srgb::hex(0xE8B58A))
            .translated(0.0, 1.0, 0.0)
            .named("cabeca");
        Mesh::join([&body, &head]).standing()
    }

    fn fast() -> RenderOptions {
        RenderOptions::default().size(64, 64).fast()
    }

    #[test]
    fn the_sheet_is_one_strip_with_every_view() {
        let o = fast().ruler(0.5);
        let img = sheet(&model(), &DEFAULT_VIEWS, &o);
        assert_eq!(img.height(), 64);
        assert_eq!(img.width(), 64 * 4 + 2 * 3, "quatro painéis e três filetes");
    }

    #[test]
    fn panels_share_the_scale() {
        // Cada painel renderizado sozinho com o mesmo enquadramento tem de sair
        // igual ao painel correspondente da tira: é o que prova a escala comum.
        let m = model();
        let frame = m.used_bounds().unwrap();
        let o = fast();
        let strip = sheet(&m, &DEFAULT_VIEWS, &o);
        for (i, cam) in DEFAULT_VIEWS.iter().enumerate() {
            let mut single = o.clone();
            single.camera = *cam;
            single.frame = Some(frame);
            single.label = Some(cam.name().to_uppercase());
            let want = render(&m, &single);
            let got = strip.crop(i * (64 + 2), 0, 64, 64);
            assert_eq!(got, want, "painel {i} ({})", cam.name());
        }
    }

    #[test]
    fn the_sheet_fits_the_token_budget() {
        // O portão da fase: uma folha de quatro vistas em no máximo 1.500 tokens.
        let o = RenderOptions::default().size(512, 512);
        let img = sheet(&model(), &DEFAULT_VIEWS, &o);
        let cost = approx_tokens(&img);
        assert!(cost <= 1_500, "a folha custa {cost} tokens");
        // Quatro imagens separadas de 840x840 custariam bem mais: é a comparação
        // que justifica o formato de tira.
        let four_big = 4 * (840 * 840) / 750;
        assert!(cost * 2 < four_big, "tira {cost} contra quatro grandes {four_big}");
    }

    #[test]
    fn an_empty_view_list_gives_one_blank_panel() {
        let img = sheet(&model(), &[], &fast());
        assert_eq!((img.width(), img.height()), (64, 64));
    }

    #[test]
    fn turntable_makes_a_square_grid() {
        let img = turntable(&model(), 9, &fast());
        assert_eq!(img.width(), 64 * 3 + 2 * 2);
        assert_eq!(img.height(), 64 * 3 + 2 * 2);
        // Contagem fora de faixa é fixada em vez de gerar imagem absurda.
        let one = turntable(&model(), 0, &fast());
        assert!(one.width() >= 64);
    }

    #[test]
    fn zoom_frames_a_named_part() {
        let m = model();
        let wide = render(&m, &fast());
        let close = zoom_part(&m, "cabeca", &fast()).expect("a parte existe");
        assert_ne!(close, wide, "o zoom tem de mudar o enquadramento");
        assert!(zoom_part(&m, "nao_existe", &fast()).is_none());
    }

    #[test]
    fn diff_marks_what_appeared_and_what_vanished() {
        let m = model();
        // Enquadramento compartilhado, senão cada máscara se ajusta ao próprio
        // tamanho e duas formas proporcionais saem idênticas — que é exatamente
        // a invariância de escala do renderizador funcionando.
        let frame = m.used_bounds().unwrap();
        let o = fast().frame(frame);
        let before = mask(&m, &o);
        // Sem a cabeça: diferença de forma inequívoca, não de proporção.
        let body_only = m.part_mesh("corpo").expect("a parte existe");
        let after = mask(&body_only, &o);
        let d = diff(&before, &after);
        assert_eq!(d.width(), 64 * 3 + 2 * 2, "tríptico");
        // O painel da direita tem vermelho (sumiu) em algum lugar.
        let panel = d.crop(2 * (64 + 2), 0, 64, 64);
        let red = (0..64)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let c = panel.get(*x, *y);
                c[0] > 180 && c[1] < 120
            })
            .count();
        assert!(red > 10, "o que sumiu tem de aparecer em vermelho: {red} pixels");
    }

    #[test]
    fn diff_of_identical_images_is_empty() {
        let m = model();
        let a = mask(&m, &fast());
        let d = diff(&a, &a);
        let panel = d.crop(2 * (64 + 2), 0, 64, 64);
        let marked = (0..64)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let c = panel.get(*x, *y);
                // Ignora a tarja do rótulo.
                *y > 16 && (c[0] > 60 || c[1] > 60)
            })
            .count();
        assert_eq!(marked, 0, "sem mudança não pode haver marca: {marked}");
    }

    #[test]
    fn overlay_tints_the_candidate_over_the_reference() {
        let m = model();
        let reference = render(&m, &fast());
        let candidate = mask(&m.clone().scaled(0.7, 0.7, 0.7), &fast());
        let over = overlay(&reference, &candidate, [80, 200, 255, 255]);
        assert_eq!((over.width(), over.height()), (64, 64));
        assert_ne!(over, reference, "a sobreposição tem de marcar algo");
    }

    #[test]
    fn shared_frame_covers_every_mesh() {
        let a = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        let b = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE).translated(5.0, 0.0, 0.0);
        let f = shared_frame([&a, &b]).unwrap();
        assert!(f.contains(gbx_core::V3::new(5.5, 0.5, 0.5)));
        assert!(f.contains(gbx_core::V3::new(-0.5, -0.5, -0.5)));
        assert!(shared_frame([] as [&Mesh; 0]).is_none());
        assert!(shared_frame([&Mesh::empty()]).is_none());
    }

    #[test]
    fn token_cost_tracks_the_pixels() {
        assert_eq!(approx_tokens(&Image::new(750, 1, [0; 4])), 1);
        assert_eq!(approx_tokens(&Image::new(1024, 1024, [0; 4])), 1399);
        assert_eq!(approx_tokens(&Image::new(2048, 512, [0; 4])), 1399);
    }
}
