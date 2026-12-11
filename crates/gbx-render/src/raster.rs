//! O rasterizador: os olhos do agente.
//!
//! # Determinístico de propósito
//!
//! Nada aqui amostra em tempo de execução de forma imprevisível: a oclusão de
//! ambiente usa direções derivadas de uma semente fixa, e o resto é aritmética.
//! Duas execuções dão os mesmos bytes de PNG. Sem isso, comparar duas revisões
//! mediria o ruído do renderizador junto com a mudança do modelo.
//!
//! # A câmera não muda de escala com o ângulo
//!
//! O enquadramento vem da esfera que contém a caixa do modelo, não da caixa
//! projetada. Desperdiça alguma área de tela e paga por isso em algo que vale
//! mais: a vista de frente e a de lado têm a **mesma** escala, então um agente
//! pode medir numa e conferir na outra. Câmera que se ajusta a cada vista torna
//! impossível saber se mudou o modelo ou o enquadramento.
//!
//! # Sombra e oclusão por BVH, não por aproximação de tela
//!
//! Oclusão de ambiente em espaço de tela é barata e mente: ela depende do que
//! está visível, então girar a câmera muda o sombreamento de um ponto que não
//! mudou. Aqui as duas são calculadas por traçado de raio contra a geometria, por
//! vértice, e interpoladas. Custa mais e não depende da câmera.

use gbx_core::{Aabb, Axis, Rgba8, Srgb, Xform, V3};
use gbx_mesh::Mesh;
use gbx_remesh::Bvh;
use gbx_par::prelude::*;

use crate::image::{Image, Rgba};

/// Câmera ortográfica por ângulos, em graus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub yaw: f64,
    pub pitch: f64,
}

impl Camera {
    pub const fn new(yaw: f64, pitch: f64) -> Camera {
        Camera { yaw, pitch }
    }
    /// De frente para o modelo, que encara +Z.
    pub const FRONT: Camera = Camera::new(0.0, 0.0);
    pub const BACK: Camera = Camera::new(180.0, 0.0);
    /// Do lado esquerdo do modelo, que é +X.
    pub const LEFT: Camera = Camera::new(90.0, 0.0);
    pub const RIGHT: Camera = Camera::new(-90.0, 0.0);
    pub const THREE_QUARTER: Camera = Camera::new(35.0, 18.0);
    pub const TOP: Camera = Camera::new(0.0, 89.9);
    /// Vista isométrica de jogo.
    pub const GAME: Camera = Camera::new(45.0, 30.0);

    /// Nome para ângulos. Aceita também `yaw,pitch`.
    pub fn parse(s: &str) -> Option<Camera> {
        let t = s.trim().to_ascii_lowercase();
        Some(match t.as_str() {
            "front" | "frente" => Camera::FRONT,
            "back" | "costas" => Camera::BACK,
            "left" | "esquerda" => Camera::LEFT,
            "right" | "direita" => Camera::RIGHT,
            "three_quarter" | "tresquartos" | "3q" => Camera::THREE_QUARTER,
            "top" | "topo" => Camera::TOP,
            "game" | "jogo" => Camera::GAME,
            _ => {
                let (a, b) = t.split_once(',')?;
                Camera::new(a.trim().parse().ok()?, b.trim().parse().ok()?)
            }
        })
    }

    /// Nome canônico, para rótulo e nome de arquivo.
    pub fn name(&self) -> String {
        for (n, c) in NAMED {
            if self == *c {
                return n.to_string();
            }
        }
        format!("{:.0},{:.0}", self.yaw, self.pitch)
    }

    /// Transformação que leva o mundo para o espaço da câmera: primeiro o yaw
    /// em torno de Y, depois o pitch em torno de X.
    pub fn world_to_camera(self) -> Xform {
        Xform::rotate(Axis::Y, -self.yaw).then(Xform::rotate(Axis::X, -self.pitch))
    }
}

/// As câmeras nomeadas, em ordem de uso na folha de contato.
pub const NAMED: &[(&str, &Camera)] = &[
    ("front", &Camera::FRONT),
    ("left", &Camera::LEFT),
    ("back", &Camera::BACK),
    ("right", &Camera::RIGHT),
    ("three_quarter", &Camera::THREE_QUARTER),
    ("top", &Camera::TOP),
    ("game", &Camera::GAME),
];

/// Como sombrear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Luz difusa, oclusão de ambiente, sombra projetada. Para avaliar forma.
    Studio,
    /// Bandas de luz discretas e contorno forte. Para avaliar silhueta e leitura.
    Toon,
    /// Branco sobre preto. Para medir silhueta e comparar revisões.
    Mask,
}

impl Style {
    pub fn parse(s: &str) -> Option<Style> {
        match s.trim().to_ascii_lowercase().as_str() {
            "studio" | "estudio" => Some(Style::Studio),
            "toon" => Some(Style::Toon),
            "mask" | "mascara" => Some(Style::Mask),
            _ => None,
        }
    }
}

/// Opções de render.
#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Textura de cor base. Quando presente e a malha tem UV, ela substitui a
    /// cor de vértice.
    pub texture: Option<Image>,
    pub size: (usize, usize),
    pub camera: Camera,
    pub style: Style,
    pub background: Rgba,
    /// Fator de supersampling, 1 a 3.
    pub supersample: usize,
    /// Direção **de onde vem** a luz.
    pub sun: V3,
    pub shadows: bool,
    pub ambient_occlusion: bool,
    /// Raios por vértice na oclusão. 0 desliga.
    pub ao_samples: usize,
    pub outline: bool,
    /// Enquadramento compartilhado. `None` usa a caixa da própria malha.
    pub frame: Option<Aabb>,
    /// Aproxima ou afasta. 1,0 enquadra a esfera que contém a caixa.
    pub zoom: f64,
    /// Unidade da régua, em metros. `None` não desenha régua.
    pub ruler: Option<f64>,
    /// Rótulo no canto. `None` usa o nome da câmera.
    pub label: Option<String>,
    /// Escreve as cotas da caixa envolvente.
    pub dimensions: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            texture: None,
            size: (512, 512),
            camera: Camera::FRONT,
            style: Style::Studio,
            background: [24, 26, 30, 255],
            supersample: 2,
            sun: V3::new(-0.45, 0.78, 0.62),
            shadows: true,
            ambient_occlusion: true,
            ao_samples: 24,
            outline: true,
            frame: None,
            zoom: 1.0,
            ruler: None,
            label: None,
            dimensions: false,
        }
    }
}

impl RenderOptions {
    pub fn size(mut self, w: usize, h: usize) -> Self {
        self.size = (w, h);
        self
    }
    pub fn camera(mut self, c: Camera) -> Self {
        self.camera = c;
        self
    }
    pub fn style(mut self, s: Style) -> Self {
        self.style = s;
        self
    }
    pub fn frame(mut self, b: Aabb) -> Self {
        self.frame = Some(b);
        self
    }
    pub fn ruler(mut self, unit: f64) -> Self {
        self.ruler = Some(unit);
        self
    }
    pub fn label(mut self, s: &str) -> Self {
        self.label = Some(s.to_string());
        self
    }
    /// Desliga tudo que custa raio. Para quando só a silhueta importa.
    pub fn fast(mut self) -> Self {
        self.shadows = false;
        self.ambient_occlusion = false;
        self.outline = false;
        self.supersample = 1;
        self
    }
}

/// Direções numa semi-esfera, por espiral de Fibonacci.
///
/// Determinístico e espalhado. Amostragem aleatória daria ruído diferente a cada
/// execução, e comparar duas revisões mediria esse ruído.
fn hemisphere(normal: V3, count: usize) -> Vec<V3> {
    let n = normal.normalize_or_zero();
    if n == V3::ZERO {
        return Vec::new();
    }
    // Base ortonormal em torno da normal.
    let helper = if n.x.abs() < 0.9 { V3::X } else { V3::Y };
    let t = helper.cross(n).normalize_or_zero();
    let b = n.cross(t);
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..count)
        .map(|k| {
            // Distribuição por cosseno: mais raios perto da normal, que é de onde
            // vem mais luz ambiente.
            let u = (k as f64 + 0.5) / count as f64;
            let r = u.sqrt();
            let a = golden * k as f64;
            (t * (a.cos() * r) + b * (a.sin() * r) + n * (1.0 - u).max(0.0).sqrt())
                .normalize_or_zero()
        })
        .filter(|d| *d != V3::ZERO)
        .collect()
}

/// Normais por vértice, da malha ou calculadas da geometria.
fn vertex_normals(mesh: &Mesh) -> Vec<V3> {
    if let Some(ns) = mesh.normals() {
        return ns
            .iter()
            .map(|n| V3::new(n[0] as f64, n[1] as f64, n[2] as f64).normalize_or_zero())
            .collect();
    }
    let mut out = vec![V3::ZERO; mesh.vertex_count()];
    for t in 0..mesh.triangle_count() {
        let c = mesh.tri_cross(t);
        for i in mesh.tri_indices(t) {
            out[i as usize] += c;
        }
    }
    out.into_iter().map(|n| n.normalize_or_zero()).collect()
}

/// Luz e oclusão por vértice.
struct Lighting {
    /// 1,0 totalmente aberto; 0,0 totalmente ocluído.
    openness: Vec<f64>,
    /// 1,0 iluminado; 0,0 na sombra.
    lit: Vec<f64>,
}

fn light_vertices(mesh: &Mesh, normals: &[V3], o: &RenderOptions, extent: f64) -> Lighting {
    let n = mesh.vertex_count();
    let needs = (o.ambient_occlusion && o.ao_samples > 0) || o.shadows;
    if !needs || mesh.is_empty() {
        return Lighting {
            openness: vec![1.0; n],
            lit: vec![1.0; n],
        };
    }
    let bvh = Bvh::build(mesh);
    let sun = o.sun.normalize_or_zero();
    // Deslocamento ao longo da normal para o raio não bater na própria face.
    let bias = extent * 1e-4;
    // Alcance da oclusão: contato, não ambiente global. A 25% do tamanho do
    // modelo toda junta vira um buraco preto — a aba de um chapéu escurecia o
    // cone inteiro a 18 cm de distância. Oclusão de ambiente serve para marcar
    // onde as peças SE TOCAM.
    let ao_radius = extent * 0.10;
    let shadow_reach = extent * 3.0;

    let (openness, lit): (Vec<f64>, Vec<f64>) = (0..n)
        .into_par_iter()
        .map(|i| {
            let p = mesh.vertex(i) + normals[i] * bias;
            let open = if o.ambient_occlusion && o.ao_samples > 0 {
                let dirs = hemisphere(normals[i], o.ao_samples);
                if dirs.is_empty() {
                    1.0
                } else {
                    let blocked = dirs
                        .iter()
                        .filter(|d| bvh.occluded(p, **d, ao_radius))
                        .count();
                    1.0 - blocked as f64 / dirs.len() as f64
                }
            } else {
                1.0
            };
            let lit = if o.shadows && sun != V3::ZERO {
                if normals[i].dot(sun) <= 0.0 {
                    // Já está de costas para a luz: a sombra projetada não
                    // acrescenta nada e o raio só custaria tempo.
                    1.0
                } else if bvh.occluded(p, sun, shadow_reach) {
                    0.0
                } else {
                    1.0
                }
            } else {
                1.0
            };
            (open, lit)
        })
        .unzip();
    let (openness, lit) = repair_buried(mesh, normals, &bvh, openness, lit, extent);
    let lit = soften_shadow(mesh, lit, o.shadows);
    Lighting { openness, lit }
}

/// Espalha a sombra pelos vizinhos, uma penumbra estreita.
///
/// A sombra por vértice é binária: um raio, aceso ou apagado. Na borda da
/// sombra isso alterna de um vértice para o seguinte, e o resultado não é uma
/// linha — é PONTILHADO. No baú a sombra da tampa aberta caía sobre a borda
/// interna do fundo e virava uma faixa de pontos.
///
/// Duas passadas de média sobre a vizinhança por aresta. Não é um truque para
/// esconder: sol tem tamanho angular, e sombra de sol tem penumbra. O que era
/// erro de amostragem vira uma borda macia, que é o que se vê no mundo.
///
/// O preço está declarado: sombra aqui não é dura, e detalhe de sombra menor
/// que a distância entre vértices não existe.
fn soften_shadow(mesh: &Mesh, mut lit: Vec<f64>, on: bool) -> Vec<f64> {
    if !on || lit.is_empty() {
        return lit;
    }
    let n = lit.len();
    let idx = mesh.indices();
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); n];
    for f in idx.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (f[k] as usize, f[(k + 1) % 3] as usize);
            if a < n && b < n {
                neighbours[a].push(b as u32);
                neighbours[b].push(f[k]);
            }
        }
    }
    for _ in 0..2 {
        let next: Vec<f64> = (0..n)
            .map(|i| {
                if neighbours[i].is_empty() {
                    return lit[i];
                }
                let sum: f64 = neighbours[i].iter().map(|j| lit[*j as usize]).sum();
                let mean = sum / neighbours[i].len() as f64;
                lit[i] * 0.45 + mean * 0.55
            })
            .collect();
        lit = next;
    }
    lit
}

/// Conserta a iluminação de vértices ENTERRADOS dentro de outra peça.
///
/// Oclusão por vértice é barata, e o preço é este: um vértice enterrado tem
/// todo raio bloqueado, fica preto, e a cor escorre por interpolação pela face
/// inteira. No Corujo o anel da base do cone do chapéu cai dentro da aba — e o
/// chapéu inteiro saiu PRETO, com a geometria perfeita.
///
/// Enterrado não é o mesmo que no fundo de uma fenda: a fenda se vê, e tem de
/// continuar escura. A diferença é geométrica, não de grau, e o teste é de
/// paridade — num conjunto de volumes fechados, dentro dá contagem ímpar.
///
/// O conserto é herdar dos vizinhos visíveis. Um vértice que ninguém enxerga
/// não tem valor próprio de luz a defender.
fn repair_buried(
    mesh: &Mesh,
    normals: &[V3],
    bvh: &Bvh,
    mut openness: Vec<f64>,
    mut lit: Vec<f64>,
    extent: f64,
) -> (Vec<f64>, Vec<f64>) {
    let n = mesh.vertex_count();
    // Quem está muito fechado é candidato; a paridade decide. O corte foi em
    // "abertura exatamente zero" na primeira versão, e era apertado demais:
    // um vértice enterrado com UM raio escapando de 24 ficava de fora e seguia
    // preto. A paridade custa três raios, então pode olhar mais gente.
    const SUSPECT: f64 = 0.5;
    let suspects: Vec<usize> = (0..n).filter(|i| openness[*i] < SUSPECT).collect();
    if suspects.is_empty() {
        return (openness, lit);
    }
    let reach = extent * 4.0;
    let buried_list: Vec<usize> = suspects
        .into_par_iter()
        .filter(|i| {
            // Afasta para FORA da própria superfície, não para dentro. A
            // pergunta é "este ponto está dentro de OUTRA peça", e paridade
            // conta volumes aninhados: empurrado para dentro do próprio cone,
            // o ponto fica dentro de dois volumes, dá par, e o teste responde
            // "fora" — foi exatamente o erro da primeira versão.
            let p = mesh.vertex(*i) + normals[*i] * (extent * 1e-4);
            bvh.inside(p, reach)
        })
        .collect();
    if buried_list.is_empty() {
        return (openness, lit);
    }
    let mut buried = vec![false; n];
    for i in &buried_list {
        buried[*i] = true;
    }

    // Vizinhança por aresta, direto dos índices.
    let idx = mesh.indices();
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); n];
    for f in idx.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (f[k] as usize, f[(k + 1) % 3]);
            neighbours[a].push(b);
            neighbours[b as usize].push(f[k]);
        }
    }

    // Duas passadas: a primeira alcança quem toca a superfície visível, a
    // segunda alcança quem está uma aresta mais fundo.
    for _ in 0..2 {
        let mut next_open = openness.clone();
        let mut next_lit = lit.clone();
        for i in &buried_list {
            let mut sum = (0.0, 0.0, 0usize);
            for j in &neighbours[*i] {
                let j = *j as usize;
                if !buried[j] {
                    sum.0 += openness[j];
                    sum.1 += lit[j];
                    sum.2 += 1;
                }
            }
            if sum.2 > 0 {
                next_open[*i] = sum.0 / sum.2 as f64;
                next_lit[*i] = sum.1 / sum.2 as f64;
            }
        }
        openness = next_open;
        lit = next_lit;
        // Quem já herdou deixa de ser fonte de escuro para o passo seguinte.
        for i in &buried_list {
            if openness[*i] > 1e-9 {
                buried[*i] = false;
            }
        }
    }

    // Rede de segurança: uma peça cujos vértices estão TODOS enterrados não tem
    // de quem herdar.
    //
    // Acontece de verdade, e o Corujo mostrou como: a estrela do chapéu engolia
    // a ponta do cone, e um cone só tem dois anéis de vértice — base dentro da
    // aba, ponta dentro da estrela. Nenhum vértice livre, e o chapéu inteiro
    // saiu preto com a geometria perfeita.
    //
    // Sem informação, o neutro é "aberto", não "fechado". Errar para aberto
    // deixa a peça um pouco chapada; errar para fechado pinta de preto uma
    // peça que se vê inteira. O primeiro é um defeito de grau, o segundo
    // destrói o asset.
    for part in mesh.parts_or_whole() {
        let mut verts: Vec<usize> = Vec::new();
        let mut all_buried = true;
        for t in part.tris.start..part.tris.end {
            for v in idx[t * 3..t * 3 + 3].iter().map(|k| *k as usize) {
                verts.push(v);
                if !buried[v] {
                    all_buried = false;
                }
            }
        }
        if all_buried && !verts.is_empty() {
            for v in verts {
                openness[v] = 1.0;
                lit[v] = 1.0;
            }
        }
    }
    (openness, lit)
}

/// Converte sRGB em linear, mistura, e volta. Em `f64` para não bandear.
#[inline]
fn shade(base: Rgba8, light: f64, style: Style) -> Rgba {
    let c = base.to_srgb();
    let lin = |x: f64| gbx_core::color::to_linear(x);
    let out = |x: f64| (gbx_core::color::to_srgb(x.clamp(0.0, 1.0)) * 255.0).round() as u8;
    match style {
        Style::Mask => [255, 255, 255, 255],
        _ => [
            out(lin(c.r) * light),
            out(lin(c.g) * light),
            out(lin(c.b) * light),
            255,
        ],
    }
}

/// Render de uma vista.
pub fn render(mesh: &Mesh, o: &RenderOptions) -> Image {
    // Máscara é para medir, não para olhar: supersampling deixaria a borda em
    // cinza e tornaria a limiarização ambígua. Amostragem simples, sempre.
    let ss = if o.style == Style::Mask {
        1
    } else {
        o.supersample.clamp(1, 3)
    };
    let (ow, oh) = (o.size.0.clamp(16, 4096), o.size.1.clamp(16, 4096));
    let (w, h) = (ow * ss, oh * ss);
    let mut img = Image::new(w, h, o.background);
    if mesh.is_empty() {
        return finish(img, ss, o, None, 0.0);
    }

    let frame = match o.frame.or_else(|| mesh.used_bounds()) {
        Some(b) if !b.is_empty() => b,
        _ => return finish(img, ss, o, None, 0.0),
    };
    let extent = frame.extent().max(1e-9);
    let normals = vertex_normals(mesh);
    let lighting = light_vertices(mesh, &normals, o, extent);

    // Projeção ortográfica: raio da esfera que contém a caixa, para a escala não
    // depender do ângulo.
    let r = o.camera.world_to_camera();
    let center = frame.center();
    let radius = (frame.size().length() * 0.5).max(1e-9) / o.zoom.clamp(0.1, 10.0);
    let scale = (h.min(w) as f64 * 0.5) / radius;
    let project = |p: V3| {
        let q = r.point(p - center);
        (
            q.x * scale + w as f64 * 0.5,
            h as f64 * 0.5 - q.y * scale,
            q.z,
        )
    };

    let sun = o.sun.normalize_or_zero();
    let mut depth = vec![f64::NEG_INFINITY; w * h];
    let mut nbuf = vec![V3::ZERO; w * h];
    let mut covered = vec![false; w * h];

    for t in 0..mesh.triangle_count() {
        let idx = mesh.tri_indices(t);
        let p = idx.map(|i| project(mesh.vertex(i as usize)));
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
        if area.abs() < 1e-12 {
            continue;
        }
        let lo_x = p.iter().map(|v| v.0).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let hi_x = (p.iter().map(|v| v.0).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
            .clamp(0, w as i64) as usize;
        let lo_y = p.iter().map(|v| v.1).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let hi_y = (p.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max).ceil() as i64)
            .clamp(0, h as i64) as usize;
        let inv = 1.0 / area;
        for y in lo_y..hi_y {
            for x in lo_x..hi_x {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((p[1].0 - px) * (p[2].1 - py) - (p[1].1 - py) * (p[2].0 - px)) * inv;
                let w1 = ((p[2].0 - px) * (p[0].1 - py) - (p[2].1 - py) * (p[0].0 - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * p[0].2 + w1 * p[1].2 + w2 * p[2].2;
                let slot = y * w + x;
                if z <= depth[slot] {
                    continue;
                }
                let bary = [w0, w1, w2];
                let mut normal = V3::ZERO;
                let mut open = 0.0;
                let mut lit = 0.0;
                let mut col = [0.0f64; 3];
                let mut uv = [0.0f64; 2];
                for k in 0..3 {
                    let i = idx[k] as usize;
                    normal += normals[i] * bary[k];
                    open += lighting.openness[i] * bary[k];
                    lit += lighting.lit[i] * bary[k];
                    let c = mesh
                        .colors()
                        .map(|cs| cs[i])
                        .unwrap_or(Srgb::DEFAULT.to_rgba8())
                        .0;
                    for ch in 0..3 {
                        col[ch] += c[ch] as f64 * bary[k];
                    }
                    if let (Some(tex), Some(uvs)) = (o.texture.as_ref(), mesh.uvs()) {
                        let _ = tex;
                        uv[0] += uvs[i][0] as f64 * bary[k];
                        uv[1] += uvs[i][1] as f64 * bary[k];
                    }
                }
                // Textura por cima da cor de vértice.
                //
                // Sem isto eu não consigo VER o que a textura desenhou: o
                // atlas sozinho mostra o desenho, não se ele caiu no lugar
                // certo da malha. Um recurso que o próprio motor não enxerga
                // é um recurso que ninguém revisa.
                //
                // Amostragem por ponto, de propósito: bilinear misturaria o
                // texel de fora do chart na borda, e numa prévia de revisão o
                // serrilhado é informação, não defeito.
                if let (Some(tex), true) = (o.texture.as_ref(), mesh.uvs().is_some()) {
                    let tx = ((uv[0] * tex.width() as f64) as isize)
                        .clamp(0, tex.width() as isize - 1) as usize;
                    // A UV do glTF tem o V crescendo para BAIXO, e a imagem
                    // também — mas o assador grava a linha 0 no topo, então o
                    // índice é direto. Inverter aqui poria o rosto de cabeça
                    // para baixo, que foi o primeiro resultado.
                    let ty = ((uv[1] * tex.height() as f64) as isize)
                        .clamp(0, tex.height() as isize - 1) as usize;
                    let c = tex.get(tx, ty);
                    if c[3] > 0 {
                        for ch in 0..3 {
                            col[ch] = c[ch] as f64;
                        }
                    }
                }
                let normal = normal.normalize_or_zero();
                let lambert = normal.dot(sun).max(0.0);
                let light = match o.style {
                    Style::Mask => 1.0,
                    Style::Studio => {
                        // Ambiente modulado pela abertura, mais a direta com
                        // sombra, mais um toque de preenchimento de cima.
                        0.22 * open + 0.95 * lambert * lit + 0.10 * normal.y.max(0.0) * open
                    }
                    Style::Toon => {
                        let band = if lambert * lit > 0.62 {
                            1.05
                        } else if lambert * lit > 0.2 {
                            0.78
                        } else {
                            0.5
                        };
                        band * (0.55 + 0.45 * open)
                    }
                };
                depth[slot] = z;
                // Normal em espaço de CÂMERA. O produto interno entre normais
                // não muda com rotação, então a quina viva é achada igual; o
                // que se ganha é o `z`, que diz o quanto a superfície está
                // rasante — e disso depende quanto degrau de profundidade por
                // pixel é legítimo.
                nbuf[slot] = r.dir(normal);
                covered[slot] = true;
                let base = Rgba8([col[0] as u8, col[1] as u8, col[2] as u8, 255]);
                img.set(x, y, shade(base, light, o.style));
            }
        }
    }

    if o.outline && o.style != Style::Mask {
        ink(&mut img, &depth, &nbuf, &covered, w, h, extent, 1.0 / scale);
    }
    // Onde a base do modelo caiu na tela: é daí que a régua tem de partir.
    let base_y = h as f64 * 0.5 - (frame.min.y - center.y) * scale;
    finish(img, ss, o, Some((frame, scale, base_y)), extent)
}

// Oito argumentos porque o contorno precisa dos dois buffers, da cobertura, do
// tamanho, da extensão do modelo e da escala do pixel. Agrupar num struct só
// para contar menos esconderia de onde cada número vem.
#[allow(clippy::too_many_arguments)]
/// Contorno de tinta por quebra de profundidade ou de normal.
///
/// Duas causas, e as duas importam: a quebra de profundidade acha a silhueta
/// contra o fundo e contra outra peça; a quebra de normal acha a quina viva
/// dentro da mesma superfície, que profundidade nenhuma revelaria.
fn ink(
    img: &mut Image,
    depth: &[f64],
    normals: &[V3],
    covered: &[bool],
    w: usize,
    h: usize,
    extent: f64,
    world_per_pixel: f64,
) {
    // Limiar de profundidade proporcional à INCLINAÇÃO, não absoluto.
    //
    // Um limiar fixo marca superfície rasante como silhueta: numa tampa
    // cilíndrica vista de lado, dois pixels vizinhos ficam a centímetros um do
    // outro em profundidade sem que haja quebra nenhuma. A primeira versão
    // riscava a tampa do baú inteira com traços finos, e a malha estava
    // estanque — zero aresta aberta. Não era rachadura: era a tinta.
    //
    // O degrau esperado num plano é `pixel * tan(ângulo com a câmera)`, que sai
    // direto da normal em espaço de câmera. Marca-se só o que passa disso com
    // folga. O teto existe porque no limite rasante o esperado vai ao infinito,
    // e aí nenhuma silhueta seria achada.
    let ceiling = extent * 0.05;
    let floor = world_per_pixel * 2.0;
    let mut marks = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !covered[i] {
                continue;
            }
            let mut edge = false;
            for (dx, dy) in [(1isize, 0isize), (0, 1), (-1, 0), (0, -1)] {
                let (nx, ny) = (x as isize + dx, y as isize + dy);
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    edge = true;
                    break;
                }
                let j = ny as usize * w + nx as usize;
                if !covered[j] {
                    edge = true;
                    break;
                }
                let facing = normals[i].z.abs().max(1e-3);
                let slope = (1.0 - facing * facing).max(0.0).sqrt() / facing;
                let z_limit = (floor + world_per_pixel * slope * 3.0).min(ceiling);
                if (depth[i] - depth[j]).abs() > z_limit
                    || normals[i].dot(normals[j]) < 0.55
                {
                    edge = true;
                    break;
                }
            }
            if edge {
                marks.push((x, y));
            }
        }
    }
    for (x, y) in marks {
        img.blend(x, y, [12, 12, 16, 210]);
    }
}

/// Reduz o supersampling e desenha as anotações.
fn finish(
    img: Image,
    ss: usize,
    o: &RenderOptions,
    framing: Option<(Aabb, f64, f64)>,
    extent: f64,
) -> Image {
    let mut out = img.downsample(ss);
    if o.style == Style::Mask {
        return out; // máscara é para medir; anotação sujaria a medida
    }
    let fg = [235, 238, 242, 255];
    let bg = [16, 18, 22, 190];

    // Régua de altura só faz sentido em vista sem inclinação: com a câmera
    // inclinada, o eixo vertical da tela não é a altura do modelo, e uma régua
    // ali mediria outra coisa. Desenhar mesmo assim seria mentir com precisão.
    let upright = o.camera.pitch.abs() < 1.0;
    if let (Some(unit), Some((_, scale, base_y)), true) = (o.ruler, framing, upright) {
        // A escala vem do render em resolução cheia; depois do downsample, divide.
        let px_per_m = scale / ss as f64;
        // A régua parte da BASE DO MODELO, não da borda da imagem: partindo da
        // borda, a marca de 1,00 não fica a um metro dos pés. Só olhando o
        // render dá para ver esse erro.
        let base = base_y / ss as f64;
        if unit > 0.0 && px_per_m * unit >= 4.0 && base > 12.0 {
            let mut k = 0;
            while base - px_per_m * unit * k as f64 > 12.0 && k < 200 {
                let y = (base - px_per_m * unit * k as f64).round() as isize;
                let long = k % 5 == 0;
                let len = if long { 16 } else { 8 };
                out.line((6, y), (6 + len, y), fg);
                if long && k > 0 {
                    out.text(6 + len + 3, y - 4, &format!("{:.2}", unit * k as f64), 1, fg);
                }
                k += 1;
            }
            out.line((6, 12), (6, base as isize), [fg[0], fg[1], fg[2], 120]);
            out.label(6, 2, &format!("{unit:.2}m"), 1, fg, bg);
        }
    }

    if o.dimensions {
        if let Some((frame, _, _)) = framing {
            let s = frame.size();
            let text = format!("{:.3} x {:.3} x {:.3} m", s.x, s.y, s.z);
            // Canto inferior DIREITO: à esquerda ficam os rótulos da régua, e as
            // duas coisas se sobrepunham. Apareceu olhando a imagem, que é o
            // único jeito de achar esse tipo de defeito.
            let x = out.width() as isize - crate::image::text_width(&text, 1) as isize - 8;
            let y = out.height() as isize - 12;
            out.label(x.max(6), y, &text, 1, fg, bg);
        }
    }

    let label = o
        .label
        .clone()
        .unwrap_or_else(|| o.camera.name().to_uppercase());
    if !label.is_empty() {
        let x = out.width() as isize - crate::image::text_width(&label, 1) as isize - 8;
        out.label(x, 4, &label, 1, fg, bg);
    }
    let _ = extent;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_mesh::prims;

    fn model() -> Mesh {
        let body = prims::capsule(0.16, 0.5, 32, 10, Srgb::hex(0x7D5A3C))
            .translated(0.0, 0.5, 0.0)
            .named("corpo");
        let head = prims::sphere(0.14, 32, 16, Srgb::hex(0xE8B58A))
            .translated(0.0, 1.0, 0.0)
            .named("cabeca");
        Mesh::join([&body, &head]).standing()
    }

    fn fast() -> RenderOptions {
        RenderOptions::default().size(96, 96).fast()
    }

    /// Fração de pixels que não são o fundo.
    fn coverage(img: &Image, bg: Rgba) -> f64 {
        let n = img.width() * img.height();
        let painted = (0..img.height())
            .flat_map(|y| (0..img.width()).map(move |x| (x, y)))
            .filter(|(x, y)| img.get(*x, *y) != bg)
            .count();
        painted as f64 / n as f64
    }

    #[test]
    fn a_model_shows_up_on_screen() {
        let o = fast();
        let img = render(&model(), &o);
        assert_eq!((img.width(), img.height()), (96, 96));
        let c = coverage(&img, o.background);
        assert!(c > 0.05 && c < 0.9, "cobertura {c}");
    }

    #[test]
    fn rendering_is_deterministic_to_the_byte() {
        // Sem isso, comparar duas revisões mediria o ruído do renderizador.
        let m = model();
        let o = RenderOptions::default().size(64, 64);
        let a = render(&m, &o);
        for _ in 0..3 {
            assert_eq!(render(&m, &o), a, "dois renders iguais têm de dar os mesmos bytes");
        }
        assert_eq!(a.to_png(), render(&m, &o).to_png());
    }

    #[test]
    fn an_empty_mesh_renders_the_background() {
        // Sem rótulo, para medir só a geometria: com rótulo a imagem sai com a
        // tarja, que é informação útil e não é pixel de modelo.
        let mut o = fast();
        o.label = Some(String::new());
        let img = render(&Mesh::empty(), &o);
        assert_eq!((img.width(), img.height()), (96, 96));
        assert_eq!(coverage(&img, o.background), 0.0);
        // Com rótulo, a tarja aparece — e isso é proposital.
        let labeled = render(&Mesh::empty(), &fast());
        assert!(coverage(&labeled, fast().background) > 0.0);
    }

    #[test]
    fn the_scale_does_not_change_with_the_angle() {
        // A propriedade que faz a folha de contato servir: a mesma altura em
        // metros ocupa a mesma altura em pixels em qualquer vista.
        let m = model();
        let frame = m.used_bounds().unwrap();
        let heights: Vec<usize> = [Camera::FRONT, Camera::LEFT, Camera::BACK, Camera::RIGHT]
            .into_iter()
            .map(|cam| {
                let o = fast().camera(cam).frame(frame);
                let img = render(&m, &o);
                let rows: Vec<usize> = (0..img.height())
                    .filter(|y| {
                        (0..img.width()).any(|x| img.get(x, *y) != o.background)
                    })
                    .collect();
                rows.last().unwrap_or(&0) - rows.first().unwrap_or(&0)
            })
            .collect();
        let lo = *heights.iter().min().unwrap();
        let hi = *heights.iter().max().unwrap();
        assert!(hi - lo <= 2, "alturas em pixel por vista: {heights:?}");
    }

    #[test]
    fn views_differ_from_each_other() {
        let m = model();
        let frame = m.used_bounds().unwrap();
        let front = render(&m, &fast().camera(Camera::FRONT).frame(frame));
        let top = render(&m, &fast().camera(Camera::TOP).frame(frame));
        assert_ne!(front, top, "frente e topo não podem sair iguais");
    }

    #[test]
    fn depth_wins_over_draw_order() {
        // Uma esfera na frente de outra: a de trás não pode aparecer por cima só
        // porque foi desenhada depois.
        let near = prims::sphere(0.3, 32, 16, Srgb::hex(0xFF0000)).translated(0.0, 0.0, 0.5);
        let far = prims::sphere(0.3, 32, 16, Srgb::hex(0x00FF00)).translated(0.0, 0.0, -0.5);
        for order in [[&near, &far], [&far, &near]] {
            let m = Mesh::join(order);
            let o = RenderOptions::default().size(64, 64).fast();
            let img = render(&m, &o);
            let center = img.get(32, 32);
            assert!(
                center[0] > center[1],
                "o vermelho está na frente, saiu {center:?}"
            );
        }
    }

    #[test]
    fn occlusion_darkens_a_crevice() {
        // Duas esferas encostadas: o vale entre elas tem de ficar mais escuro
        // que o topo exposto. É o que a oclusão de ambiente existe para fazer.
        let a = prims::sphere(0.3, 48, 24, Srgb::WHITE).translated(-0.26, 0.0, 0.0);
        let b = prims::sphere(0.3, 48, 24, Srgb::WHITE).translated(0.26, 0.0, 0.0);
        let m = Mesh::join([&a, &b]);
        let mut o = RenderOptions::default().size(128, 128);
        o.shadows = false;
        o.outline = false;
        o.supersample = 1;
        o.ao_samples = 32;
        let with = render(&m, &o);
        o.ambient_occlusion = false;
        let without = render(&m, &o);
        // No centro (o vale), com oclusão tem de estar mais escuro.
        let lum = |img: &Image, x: usize, y: usize| {
            let c = img.get(x, y);
            c[0] as u32 + c[1] as u32 + c[2] as u32
        };
        assert!(
            lum(&with, 64, 64) < lum(&without, 64, 64),
            "vale: com {} contra sem {}",
            lum(&with, 64, 64),
            lum(&without, 64, 64)
        );
        assert_ne!(with, without);
    }

    #[test]
    fn mask_style_is_black_and_white_only() {
        // Supersampling pedido tem de ser ignorado na máscara, senão a borda
        // sai em cinza e não dá para limiarizar.
        let mut o = RenderOptions::default().size(64, 64).style(Style::Mask);
        o.supersample = 3;
        let img = render(&model(), &o);
        for y in 0..img.height() {
            for x in 0..img.width() {
                let c = img.get(x, y);
                let ok = c == [255, 255, 255, 255] || c[0] == o.background[0];
                assert!(ok, "pixel {x},{y} = {c:?}");
            }
        }
    }

    #[test]
    fn annotations_are_drawn_when_asked() {
        let m = model();
        let plain = render(&m, &fast());
        let mut o = fast();
        o.ruler = Some(0.5);
        o.dimensions = true;
        let marked = render(&m, &o);
        assert_ne!(plain, marked, "régua e cotas têm de aparecer");
        // Régua com unidade absurda não desenha nada em vez de encher a imagem.
        let mut o = fast();
        o.ruler = Some(1e-9);
        let tiny = render(&m, &o);
        assert_eq!(tiny, plain, "unidade menor que um pixel é ignorada");
    }

    #[test]
    fn the_ruler_starts_at_the_model_base_and_only_when_upright() {
        // Dois defeitos que só a imagem revela: régua partindo da borda em vez
        // dos pés, e régua de altura numa vista inclinada.
        let m = model();
        let mut o = fast().size(160, 160).ruler(0.5);
        let upright = render(&m, &o);
        o.camera = Camera::THREE_QUARTER;
        let tilted = render(&m, &o);
        let ruler_pixels = |img: &Image| {
            (0..img.height())
                .filter(|y| img.get(7, *y) != o.background && img.get(7, *y) != [0, 0, 0, 0])
                .count()
        };
        assert!(ruler_pixels(&upright) > 10, "a régua tem de aparecer de frente");
        assert!(
            ruler_pixels(&tilted) <= 10,
            "régua de altura em vista inclinada mediria outra coisa"
        );
        // E a régua não desce abaixo da base do modelo.
        let bottom_of_model = (0..upright.height())
            .rev()
            .find(|y| (0..upright.width()).any(|x| upright.get(x, *y) != o.background))
            .unwrap();
        let lowest_tick = (0..upright.height())
            .rev()
            .find(|y| upright.get(7, *y) != o.background)
            .unwrap();
        assert!(
            lowest_tick <= bottom_of_model + 2,
            "a régua desceu até {lowest_tick}, mas o modelo acaba em {bottom_of_model}"
        );
    }

    #[test]
    fn camera_names_round_trip() {
        for (name, cam) in NAMED {
            assert_eq!(Camera::parse(name), Some(**cam), "{name}");
            assert_eq!(cam.name(), *name);
        }
        assert_eq!(Camera::parse("frente"), Some(Camera::FRONT));
        assert_eq!(Camera::parse("30,15"), Some(Camera::new(30.0, 15.0)));
        assert_eq!(Camera::new(30.0, 15.0).name(), "30,15");
        assert_eq!(Camera::parse("banana"), None);
        assert_eq!(Camera::parse("30"), None);
        assert_eq!(Style::parse("TOON"), Some(Style::Toon));
        assert_eq!(Style::parse("pbr"), None);
    }

    #[test]
    fn supersampling_changes_the_edges_not_the_size() {
        let m = model();
        let mut o = RenderOptions::default().size(64, 64);
        o.supersample = 1;
        let hard = render(&m, &o);
        o.supersample = 3;
        let soft = render(&m, &o);
        assert_eq!((hard.width(), hard.height()), (soft.width(), soft.height()));
        assert_ne!(hard, soft, "supersampling tem de suavizar a borda");
    }

    #[test]
    fn hemisphere_samples_stay_on_the_right_side() {
        for n in [V3::Y, V3::X, -V3::Z, V3::new(1.0, 1.0, 1.0)] {
            let dirs = hemisphere(n.normalize(), 32);
            assert_eq!(dirs.len(), 32);
            for d in &dirs {
                assert!(d.dot(n) >= -1e-9, "direção {d:?} do lado errado de {n:?}");
                assert!((d.length() - 1.0).abs() < 1e-9);
            }
        }
        assert!(hemisphere(V3::ZERO, 8).is_empty(), "normal nula não tem hemisfério");
    }

    #[test]
    fn extreme_sizes_are_clamped_instead_of_fatal() {
        let m = model();
        let img = render(&m, &RenderOptions::default().size(1, 1).fast());
        assert_eq!((img.width(), img.height()), (16, 16), "tamanho mínimo");
        let mut o = RenderOptions::default().size(32, 32).fast();
        o.zoom = 1e9;
        let _ = render(&m, &o);
        o.zoom = -5.0;
        let _ = render(&m, &o);
        o.supersample = 99;
        let img = render(&m, &o);
        assert_eq!((img.width(), img.height()), (32, 32));
    }
}

#[cfg(test)]
mod buried_vertices {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    /// Um cone com a base enterrada num disco largo saía PRETO inteiro, com a
    /// geometria perfeita: os vértices da base tinham todo raio bloqueado e a
    /// cor escorria por interpolação até a ponta.
    ///
    /// Mede o mecanismo, não o pixel. A primeira versão deste teste olhava a
    /// parte ALTA do cone, que é clara de qualquer jeito — passava verde com o
    /// defeito intacto.
    #[test]
    fn a_cone_buried_in_a_brim_is_not_painted_black() {
        let c = Srgb::rgb(0.30, 0.23, 0.48);
        let aba = prims::cylinder(0.152, 0.018, 40, c)
            .translated(0.0, 0.396, 0.0)
            .named("aba");
        let copa = prims::cone(0.108, 0.255, 36, c)
            .translated(0.0, 0.522, 0.0)
            .named("copa");
        let mesh = Mesh::join([&aba, &copa]);
        let normals = vertex_normals(&mesh);
        let extent = mesh.bounds().unwrap().size().max_element();
        let o = RenderOptions::default();

        let l = light_vertices(&mesh, &normals, &o, extent);
        // O anel da base do cone: tudo que está na altura da aba e a menos de
        // 0,11 do eixo.
        //
        // Só a LATERAL do cone: a tampa de baixo também fica enterrada, e
        // continuar preta é o certo para ela — ninguém a vê. O defeito era a
        // lateral, que se vê inteira.
        let ring: Vec<f64> = (0..mesh.vertex_count())
            .filter(|i| {
                let p = mesh.vertex(*i);
                let r = (p.x * p.x + p.z * p.z).sqrt();
                let radial = (normals[*i].x * p.x + normals[*i].z * p.z) / r.max(1e-9);
                (0.385..0.406).contains(&p.y) && r > 0.10 && r < 0.112 && radial > 0.5
            })
            .map(|i| l.openness[i])
            .collect();
        assert!(!ring.is_empty(), "o anel da base tinha de existir");
        let worst = ring.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(
            worst > 0.15,
            "o anel enterrado continuou preto: pior abertura {worst:.3} em {} vértices",
            ring.len()
        );
    }

    /// Mas a fenda tem de continuar escura. Dentro de uma peça não se vê;
    /// dentro de uma fenda, sim — e a diferença é geométrica, não de grau.
    #[test]
    fn a_crevice_is_still_dark() {
        let c = Srgb::WHITE;
        let a = prims::cube(0.4, 0.4, 0.4, c).translated(-0.205, 0.2, 0.0);
        let b = prims::cube(0.4, 0.4, 0.4, c).translated(0.205, 0.2, 0.0);
        let mesh = Mesh::join([&a.named("a"), &b.named("b")]);
        let o = RenderOptions {
            size: (200, 200),
            camera: Camera::TOP,
            ..Default::default()
        };
        let img = render(&mesh, &o);
        let (w, h) = (img.width(), img.height());
        let gap = img.get(w / 2, h / 2);
        let face = img.get(w / 2 - w / 5, h / 2);
        assert!(
            (gap[0] as i32) < face[0] as i32 - 15,
            "a fenda {gap:?} tinha de ser mais escura que a face {face:?}"
        );
    }
}
