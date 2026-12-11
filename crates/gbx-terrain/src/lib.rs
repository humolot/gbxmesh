//! Terreno: campo de altura montado por camadas.
//!
//! A ilha da primeira versão era um disco perfeitamente plano, e isso não é
//! estilo — é falta de ferramenta. `.gbx` não tem fórmula nem laço, então não
//! havia como escrever "a altura aqui é o ruído naquela frequência".
//!
//! Este bloco é a ferramenta. A altura de cada ponto é uma PILHA de camadas
//! aplicadas em ordem: somar um nível, somar ruído, multiplicar por uma queda,
//! achatar um platô, cortar em degraus. Cada camada tem uma máscara de peso,
//! então toda ela pode valer só num pedaço do mapa e sumir suavemente na
//! borda.
//!
//! **O terreno é malha, não campo de distância.** Uma grade regular com altura
//! por vértice: duas vezes mais barata que um campo, com normal exata pela
//! derivada do campo de altura em vez de aproximada por diferença finita na
//! malha. O preço é não haver caverna nem balanço — um terreno assim é uma
//! função de (x,z), e dizer isso é melhor que descobrir depois.

pub mod erode;
pub mod mask;

use gbx_core::noise::Fbm;
use gbx_core::{Hasher, Rgba8, Srgb, V2, V3};
use gbx_mesh::{Builder, Mesh};
use gbx_par::prelude::*;
use serde_json::{json, Value};

pub use erode::{ErodeOptions, ErodeReport};
pub use mask::Mask;

/// Como o ruído entra na altura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    /// fBm comum: colina redonda, isótropa.
    Hills,
    /// Cristas: `1 - |ruído|`, com o detalhe concentrado na crista.
    Ridged,
    /// fBm amortecido pela própria inclinação: crista limpa, encosta lisa.
    /// Aparência de terreno gasto — sem simular nada, e sem rio.
    Eroded,
}

/// Uma camada da pilha de altura.
#[derive(Clone, Debug, PartialEq)]
pub enum Layer {
    /// Soma uma altura constante, pesada pela máscara.
    ///
    /// Com um disco de borda macia isto é um morro: o peso É o perfil.
    Add { height: f64, mask: Mask },
    /// Soma ruído fractal.
    Noise {
        amp: f64,
        fbm: Fbm,
        /// Qual das três formas de somar ruído.
        kind: NoiseKind,
        mask: Mask,
    },
    /// Multiplica a altura acumulada. Com fator 0 e máscara "fora do disco",
    /// é a queda que faz a ilha terminar no nível do mar.
    Scale { factor: f64, mask: Mask },
    /// Puxa a altura para um valor. É o platô — com borda macia, uma rampa.
    ///
    /// `height: None` quer dizer "a altura que já existe no centro da
    /// máscara". É quase sempre o que se quer: quem põe um templo num morro
    /// não sabe de cabeça a cota do morro, e escrever um número absoluto ali
    /// produz uma cratera quando o chute erra para baixo. `resolve` troca o
    /// `None` pelo valor medido antes de construir.
    Flatten { height: Option<f64>, mask: Mask },
    /// Corta a altura em degraus de `step`.
    Terrace { step: f64 },
    /// Erosão hidráulica por gotícula.
    ///
    /// **Esta camada muda o regime.** Todo o resto é função pura de (x,z);
    /// erosão move material, e o resultado num ponto depende do caminho que a
    /// água fez. Quando ela aparece, o terreno inteiro passa a ser calculado
    /// sobre uma GRADE, e a normal sai da grade em vez da derivada analítica.
    Erode(Box<ErodeOptions>),
}

/// Uma regra de cor. As regras valem em ordem; a última que casa vence.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub color: Srgb,
    /// Faixa de altura, em metros.
    pub height: (f64, f64),
    /// Faixa de inclinação, em graus.
    pub slope: (f64, f64),
    pub mask: Mask,
}

impl Default for Paint {
    fn default() -> Paint {
        Paint {
            color: Srgb::WHITE,
            height: (f64::NEG_INFINITY, f64::INFINITY),
            slope: (0.0, 90.0),
            mask: Mask::All,
        }
    }
}

/// A receita inteira de um terreno.
#[derive(Clone, Debug, PartialEq)]
pub struct Terrain {
    pub width: f64,
    pub depth: f64,
    /// Tamanho da célula em metros.
    pub res: f64,
    pub seed: i64,
    pub base: Srgb,
    pub layers: Vec<Layer>,
    pub paints: Vec<Paint>,
    /// Recorte: célula com peso abaixo de meio é descartada.
    pub clip: Option<Mask>,
    /// Saia vertical descendo até esta altura na borda recortada, para o
    /// terreno não terminar numa folha de papel vista de lado.
    pub skirt: Option<f64>,
}

impl Default for Terrain {
    fn default() -> Terrain {
        Terrain {
            width: 20.0,
            depth: 20.0,
            res: 0.5,
            seed: 1,
            base: Srgb::WHITE,
            layers: Vec::new(),
            paints: Vec::new(),
            clip: None,
            skirt: None,
        }
    }
}

/// O que o terreno tem a contar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainReport {
    pub cells_x: usize,
    pub cells_z: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub clipped_cells: usize,
    pub min_height: f64,
    pub max_height: f64,
    pub max_slope: f64,
    pub erosion: Option<ErodeReport>,
}

impl TerrainReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        json!({
            "kind": "terrain",
            "cells": [self.cells_x, self.cells_z],
            "vertices": self.vertices,
            "triangles": self.triangles,
            "clipped_cells": self.clipped_cells,
            "height_m": [r(self.min_height), r(self.max_height)],
            "max_slope_deg": r(self.max_slope),
            "erosion": self.erosion.as_ref().map(|e| e.to_json()),
            "note": "campo de altura: uma função de (x,z), portanto sem caverna nem balanço",
        })
    }
}

impl Terrain {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.f64(self.width).f64(self.depth).f64(self.res);
        h.i64(self.seed);
        let col = |h: &mut Hasher, c: &Srgb| {
            h.f64(c.r).f64(c.g).f64(c.b);
        };
        col(h, &self.base);
        h.usize(self.layers.len());
        for l in &self.layers {
            match l {
                Layer::Add { height, mask } => {
                    h.str("add").f64(*height);
                    mask.hash_into(h);
                }
                Layer::Noise {
                    amp,
                    fbm,
                    kind,
                    mask,
                } => {
                    h.str("noise").f64(*amp);
                    h.usize(fbm.octaves as usize)
                        .f64(fbm.lacunarity)
                        .f64(fbm.gain)
                        .f64(fbm.frequency)
                        .f64(fbm.damping)
                        .f64(fbm.ridge_weight)
                        .f64(fbm.warp_amount)
                        .f64(fbm.warp_frequency)
                        .usize(*kind as usize);
                    mask.hash_into(h);
                }
                Layer::Scale { factor, mask } => {
                    h.str("scale").f64(*factor);
                    mask.hash_into(h);
                }
                Layer::Flatten { height, mask } => {
                    h.str("flatten");
                    match height {
                        None => h.str("auto"),
                        Some(v) => h.str("fixo").f64(*v),
                    };
                    mask.hash_into(h);
                }
                Layer::Terrace { step } => {
                    h.str("terrace").f64(*step);
                }
                Layer::Erode(o) => {
                    h.str("erode");
                    o.hash_into(h);
                }
            }
        }
        h.usize(self.paints.len());
        for p in &self.paints {
            col(h, &p.color);
            h.f64(p.height.0).f64(p.height.1).f64(p.slope.0).f64(p.slope.1);
            p.mask.hash_into(h);
        }
        match &self.clip {
            None => {
                h.str("sem-clip");
            }
            Some(m) => {
                h.str("clip");
                m.hash_into(h);
            }
        }
        match self.skirt {
            None => {
                h.str("sem-saia");
            }
            Some(v) => {
                h.str("saia").f64(v);
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "size": [self.width, self.depth],
            "res": self.res,
            "seed": self.seed,
            "layers": self.layers.len(),
            "paints": self.paints.len(),
            "clip": self.clip.as_ref().map(|m| m.to_json()),
            "skirt": self.skirt,
        })
    }

    /// Altura num ponto, aplicando a pilha de camadas em ordem.
    pub fn height_at(&self, p: V2) -> f64 {
        let mut h = 0.0;
        for layer in &self.layers {
            match layer {
                Layer::Add { height, mask } => h += height * mask.weight(p),
                Layer::Noise {
                    amp,
                    fbm,
                    kind,
                    mask,
                } => {
                    let w = mask.weight(p);
                    if w > 0.0 {
                        // Centrado em zero: ruído que só soma levanta o terreno
                        // inteiro, e aí a amplitude vira um nível disfarçado.
                        let n = match kind {
                            NoiseKind::Hills => fbm.warped2(p.x, p.y, self.seed),
                            NoiseKind::Ridged => fbm.warped_ridged2(p.x, p.y, self.seed),
                            NoiseKind::Eroded => fbm.warped_eroded2(p.x, p.y, self.seed),
                        };
                        h += amp * (n * 2.0 - 1.0) * w;
                    }
                }
                Layer::Scale { factor, mask } => {
                    let w = mask.weight(p);
                    h *= 1.0 + (factor - 1.0) * w;
                }
                Layer::Flatten { height, mask } => {
                    // `None` aqui é um `resolve` que não aconteceu: trata-se
                    // como camada sem efeito, em vez de inventar uma altura.
                    if let Some(alvo) = height {
                        let w = mask.weight(p);
                        h = h * (1.0 - w) + alvo * w;
                    }
                }
                Layer::Terrace { step } => {
                    if *step > 1e-9 {
                        h = (h / step).floor() * step;
                    }
                }
                // A erosão não é função de (x,z) e não tem resposta aqui.
                // `height_at` devolve a altura ANTES dela; `build` é quem sabe
                // o resultado, porque é quem tem a grade.
                Layer::Erode(_) => {}
            }
        }
        h
    }

    /// Troca todo `flatten` automático pela altura medida no centro da máscara.
    ///
    /// Medida com as camadas ANTERIORES só: um platô não se mede a si mesmo, e
    /// dois platôs sobrepostos têm de se empilhar na ordem escrita.
    pub fn resolve(&self) -> Terrain {
        let mut out = self.clone();
        for i in 0..out.layers.len() {
            let Layer::Flatten { height: None, mask } = &out.layers[i] else {
                continue;
            };
            let centro = mask.center().unwrap_or(V2::ZERO);
            let prefixo = Terrain {
                layers: out.layers[..i].to_vec(),
                ..out.clone()
            };
            let medida = prefixo.height_at(centro);
            if let Layer::Flatten { height, .. } = &mut out.layers[i] {
                *height = Some(medida);
            }
        }
        out
    }

    /// Normal exata pela derivada do campo de altura.
    ///
    /// Diferença central no próprio campo, e não na malha: a malha já é uma
    /// aproximação, e tirar a normal dela aproximaria duas vezes. O passo é um
    /// quarto da célula, pequeno o bastante para o degrau do `terrace` ainda
    /// aparecer como degrau.
    pub fn normal_at(&self, p: V2) -> V3 {
        let e = self.res * 0.25;
        let dx = self.height_at(V2::new(p.x + e, p.y)) - self.height_at(V2::new(p.x - e, p.y));
        let dz = self.height_at(V2::new(p.x, p.y + e)) - self.height_at(V2::new(p.x, p.y - e));
        V3::new(-dx / (2.0 * e), 1.0, -dz / (2.0 * e)).normalize_or_zero()
    }

    /// Cor de um ponto, pelas regras em ordem.
    fn color_at(&self, p: V2, h: f64, slope_deg: f64) -> Srgb {
        let mut c = self.base;
        for rule in &self.paints {
            if h < rule.height.0 || h > rule.height.1 {
                continue;
            }
            if slope_deg < rule.slope.0 || slope_deg > rule.slope.1 {
                continue;
            }
            if rule.mask.weight(p) < 0.5 {
                continue;
            }
            c = rule.color;
        }
        c
    }

    /// Constrói a malha.
    /// Há erosão na pilha?
    pub fn erodes(&self) -> bool {
        self.layers.iter().any(|l| matches!(l, Layer::Erode(_)))
    }

    /// Calcula o campo de altura sobre a grade, camada a camada.
    ///
    /// Caminho usado quando há erosão. Cada camada é aplicada à grade inteira
    /// antes da seguinte — é o que permite a erosão ler o relevo pronto e o
    /// `flatten auto` depois dela medir a cota que a água deixou.
    fn bake(&self, nx: usize, nz: usize) -> (Vec<f64>, Option<ErodeReport>) {
        let (w, d) = (self.width, self.depth);
        let ponto = |i: usize, j: usize| {
            V2::new(
                i as f64 / nx as f64 * w - w * 0.5,
                j as f64 / nz as f64 * d - d * 0.5,
            )
        };
        let (px, pz) = (nx + 1, nz + 1);
        let mut h = vec![0.0f64; px * pz];
        let mut relatorio = None;
        // Amostragem bilinear da grade, para o `flatten auto` pós-erosão.
        let amostra = |h: &[f64], p: V2| -> f64 {
            let fx = ((p.x + w * 0.5) / w * nx as f64).clamp(0.0, nx as f64 - 1e-9);
            let fz = ((p.y + d * 0.5) / d * nz as f64).clamp(0.0, nz as f64 - 1e-9);
            let (i, j) = (fx.floor() as usize, fz.floor() as usize);
            let (tx, tz) = (fx - i as f64, fz - j as f64);
            let k = j * px + i;
            h[k] * (1.0 - tx) * (1.0 - tz)
                + h[k + 1] * tx * (1.0 - tz)
                + h[k + px] * (1.0 - tx) * tz
                + h[k + px + 1] * tx * tz
        };

        for layer in &self.layers {
            match layer {
                Layer::Erode(o) => {
                    relatorio = Some(erode::erode(&mut h, px, pz, self.res.max(1e-3), o));
                }
                Layer::Terrace { step } => {
                    if *step > 1e-9 {
                        for v in h.iter_mut() {
                            *v = (*v / step).floor() * step;
                        }
                    }
                }
                Layer::Flatten { height, mask } => {
                    let alvo = match height {
                        Some(v) => *v,
                        None => amostra(&h, mask.center().unwrap_or(V2::ZERO)),
                    };
                    for j in 0..pz {
                        for i in 0..px {
                            let p = ponto(i, j);
                            let wt = mask.weight(p);
                            let k = j * px + i;
                            h[k] = h[k] * (1.0 - wt) + alvo * wt;
                        }
                    }
                }
                outra => {
                    for j in 0..pz {
                        for i in 0..px {
                            let p = ponto(i, j);
                            let k = j * px + i;
                            h[k] = apply_point(outra, p, h[k], self.seed);
                        }
                    }
                }
            }
        }
        (h, relatorio)
    }

    pub fn build(&self) -> (Mesh, TerrainReport) {
        let me = self.resolve();
        let this = &me;
        let res = self.res.max(1e-3);
        let nx = ((self.width / res).round() as usize).clamp(1, 4096);
        let nz = ((self.depth / res).round() as usize).clamp(1, 4096);
        let (w, d) = (self.width, self.depth);
        let at = |i: usize, j: usize| {
            V2::new(
                i as f64 / nx as f64 * w - w * 0.5,
                j as f64 / nz as f64 * d - d * 0.5,
            )
        };

        // Linha por linha em paralelo: o campo de altura é puro, então não há
        // o que sincronizar.
        let (grade, erode_report) = if this.erodes() {
            let (g, r) = this.bake(nx, nz);
            (Some(g), r)
        } else {
            (None, None)
        };
        let px = nx + 1;
        let rows: Vec<Vec<(V3, V3, Rgba8)>> = (0..=nz)
            .into_par_iter()
            .map(|j| {
                (0..=nx)
                    .map(|i| {
                        let p = at(i, j);
                        let (h, n) = match &grade {
                            None => (this.height_at(p), this.normal_at(p)),
                            Some(g) => {
                                // Normal por diferença central NA GRADE. Com
                                // erosão não existe derivada analítica: o
                                // campo deixou de ser função e virou dado.
                                let hh = g[j * px + i];
                                let dx = g[j * px + (i + 1).min(nx)] - g[j * px + i.saturating_sub(1)];
                                let dz = g[(j + 1).min(nz) * px + i] - g[j.saturating_sub(1) * px + i];
                                let ex = res * if i == 0 || i == nx { 1.0 } else { 2.0 };
                                let ez = res * if j == 0 || j == nz { 1.0 } else { 2.0 };
                                (
                                    hh,
                                    V3::new(-dx / ex, 1.0, -dz / ez).normalize_or_zero(),
                                )
                            }
                        };
                        let slope = n.y.clamp(-1.0, 1.0).acos().to_degrees();
                        let c = this.color_at(p, h, slope);
                        (V3::new(p.x, h, p.y), n, Rgba8::from(c))
                    })
                    .collect()
            })
            .collect();

        let mut report = TerrainReport {
            cells_x: nx,
            cells_z: nz,
            min_height: f64::INFINITY,
            max_height: f64::NEG_INFINITY,
            ..Default::default()
        };

        // Decide as células ANTES de criar vértice.
        //
        // Criar os (nx+1)·(nz+1) pontos e só pular triângulos deixa vértice
        // solto na malha: ele não aparece, mas entra na caixa envolvente, e a
        // ilha recortada em raio 18 media 40 de lado. Vértice que nenhum
        // triângulo usa não é geometria, é lixo com coordenada.
        let keep = |i: usize, j: usize| -> bool {
            match &self.clip {
                None => true,
                Some(m) => {
                    let c = V2::new(
                        (i as f64 + 0.5) / nx as f64 * w - w * 0.5,
                        (j as f64 + 0.5) / nz as f64 * d - d * 0.5,
                    );
                    m.weight(c) >= 0.5
                }
            }
        };
        let mut live = vec![false; nx * nz];
        let mut used = vec![false; (nx + 1) * (nz + 1)];
        for j in 0..nz {
            for i in 0..nx {
                if !keep(i, j) {
                    report.clipped_cells += 1;
                    continue;
                }
                live[j * nx + i] = true;
                for (di, dj) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    used[(j + dj) * (nx + 1) + i + di] = true;
                }
            }
        }

        let mut b = Builder::new();
        let mut ids = vec![u32::MAX; (nx + 1) * (nz + 1)];
        for (j, row) in rows.iter().enumerate() {
            for (i, (p, n, c)) in row.iter().enumerate() {
                let k = j * (nx + 1) + i;
                if !used[k] {
                    continue;
                }
                let (p, n, c) = (*p, *n, *c);
                report.min_height = report.min_height.min(p.y);
                report.max_height = report.max_height.max(p.y);
                report.max_slope = report
                    .max_slope
                    .max(n.y.clamp(-1.0, 1.0).acos().to_degrees());
                ids[k] = b.vertex(p, n, V2::ZERO, c.to_srgb());
            }
        }

        let mut borda: Vec<(usize, usize, usize, usize)> = Vec::new();
        for j in 0..nz {
            for i in 0..nx {
                if !live[j * nx + i] {
                    continue;
                }
                let a = ids[j * (nx + 1) + i];
                let bb = ids[j * (nx + 1) + i + 1];
                let cc = ids[(j + 1) * (nx + 1) + i];
                let dd = ids[(j + 1) * (nx + 1) + i + 1];
                // Diagonal alternada: a diagonal sempre no mesmo sentido deixa
                // uma trama visível em todo o terreno, e ela não é relevo.
                if (i + j) % 2 == 0 {
                    b.triangle(a, cc, bb);
                    b.triangle(bb, cc, dd);
                } else {
                    b.triangle(a, cc, dd);
                    b.triangle(a, dd, bb);
                }
                if self.skirt.is_some() {
                    let fora = |di: isize, dj: isize| -> bool {
                        let (ni, nj) = (i as isize + di, j as isize + dj);
                        ni < 0
                            || nj < 0
                            || ni >= nx as isize
                            || nj >= nz as isize
                            || !live[nj as usize * nx + ni as usize]
                    };
                    // Guarda a aresta pelos ÍNDICES DA GRADE, não pelo id do
                    // vértice: achar a posição procurando o id na lista é uma
                    // busca linear por aresta, e o terreno inteiro vira custo
                    // quadrático.
                    if fora(0, -1) {
                        borda.push((i, j, i + 1, j));
                    }
                    if fora(0, 1) {
                        borda.push((i + 1, j + 1, i, j + 1));
                    }
                    if fora(-1, 0) {
                        borda.push((i, j + 1, i, j));
                    }
                    if fora(1, 0) {
                        borda.push((i + 1, j, i + 1, j + 1));
                    }
                }
            }
        }

        // Saia: dois triângulos por aresta de fronteira, descendo até `skirt`.
        if let Some(fundo) = self.skirt {
            for (i0, j0, i1, j1) in borda {
                let (p0, _, c0) = rows[j0][i0];
                let (p1, _, c1) = rows[j1][i1];
                if p0.y <= fundo && p1.y <= fundo {
                    continue;
                }
                // Cor do próprio chão, não a cor base: a saia é o corte do
                // terreno, e um corte mostra o que estava ali.
                let (c0, c1) = (c0.to_srgb(), c1.to_srgb());
                let n = V3::new(p1.z - p0.z, 0.0, p0.x - p1.x).normalize_or_zero();
                let b0 = b.vertex(V3::new(p0.x, fundo, p0.z), n, V2::ZERO, c0);
                let b1 = b.vertex(V3::new(p1.x, fundo, p1.z), n, V2::ZERO, c1);
                let t0 = b.vertex(p0, n, V2::ZERO, c0);
                let t1 = b.vertex(p1, n, V2::ZERO, c1);
                // Enrolamento virado para FORA. A normal explícita já apontava
                // para fora, então a sombra saía certa e o defeito ficava
                // invisível no render — e quebrava o descarte de face no motor
                // de jogo, que lê o enrolamento e não a normal.
                b.triangle(t0, t1, b0);
                b.triangle(t1, b1, b0);
                report.min_height = report.min_height.min(fundo);
            }
        }

        let mesh = b.build();
        report.vertices = mesh.vertex_count();
        report.triangles = mesh.triangle_count();
        report.erosion = erode_report;
        if !report.min_height.is_finite() {
            report.min_height = 0.0;
            report.max_height = 0.0;
        }
        (mesh, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ilha(res: f64) -> Terrain {
        Terrain {
            width: 40.0,
            depth: 40.0,
            res,
            seed: 7,
            base: Srgb::hex(0x7FB63F),
            layers: vec![
                Layer::Add {
                    height: 3.0,
                    mask: Mask::Disc {
                        center: V2::ZERO,
                        radius: 18.0,
                        soft: 14.0,
                    },
                },
                Layer::Noise {
                    amp: 1.2,
                    fbm: Fbm::default().octaves(4).frequency(0.05),
                    kind: NoiseKind::Hills,
                    mask: Mask::All,
                },
                Layer::Scale {
                    factor: 0.0,
                    mask: Mask::Not(Box::new(Mask::Disc {
                        center: V2::ZERO,
                        radius: 18.0,
                        soft: 4.0,
                    })),
                },
            ],
            paints: Vec::new(),
            clip: Some(Mask::Disc {
                center: V2::ZERO,
                radius: 18.0,
                soft: 0.0,
            }),
            skirt: None,
        }
    }

    /// O terreno é uma FUNÇÃO de (x,z): a mesma receita dá sempre a mesma
    /// altura, e é disso que o cache por conteúdo depende.
    #[test]
    fn the_same_recipe_gives_the_same_ground() {
        let t = ilha(1.0);
        let a = t.build().0;
        let b = t.build().0;
        assert_eq!(a.hash(), b.hash());
        let mut outra = t.clone();
        outra.seed = 8;
        assert_ne!(a.hash(), outra.build().0.hash(), "semente nova, terreno novo");
    }

    /// A queda tem de zerar a altura fora do disco: sem isso a ilha termina
    /// num degrau no ar em vez de encontrar o nível do mar.
    #[test]
    fn the_falloff_brings_the_edge_to_zero() {
        let t = ilha(1.0);
        assert!(t.height_at(V2::new(19.0, 0.0)).abs() < 1e-9);
        assert!(t.height_at(V2::new(0.0, 25.0)).abs() < 1e-9);
        assert!(
            t.height_at(V2::ZERO) > 1.5,
            "mas o meio tinha de subir: {}",
            t.height_at(V2::ZERO)
        );
    }

    /// Um platô é platô: dentro da máscara cheia a altura é a pedida, e a
    /// borda macia faz rampa em vez de parede.
    #[test]
    fn a_plateau_is_flat_inside_and_ramps_at_the_rim() {
        let mut t = ilha(0.5);
        t.layers.push(Layer::Flatten {
            height: Some(1.0),
            mask: Mask::Disc {
                center: V2::ZERO,
                radius: 8.0,
                soft: 3.0,
            },
        });
        for p in [V2::ZERO, V2::new(2.0, 1.0), V2::new(-3.0, 2.0)] {
            assert!((t.height_at(p) - 1.0).abs() < 1e-9, "{p:?}");
        }
        let rampa = t.height_at(V2::new(6.5, 0.0));
        assert!(rampa > 1.0, "a rampa tinha de subir de volta: {rampa}");
        // E a inclinação no meio do platô é zero.
        assert!(t.normal_at(V2::ZERO).y > 0.9999);
    }

    #[test]
    fn the_clip_removes_cells_and_the_report_counts_them() {
        let t = ilha(1.0);
        let (m, r) = t.build();
        assert!(r.clipped_cells > 0, "{r:?}");
        // Disco de raio 18 numa grade de 40: sobra cerca de 64% das células.
        let total = r.cells_x * r.cells_z;
        let vivas = total - r.clipped_cells;
        let frac = vivas as f64 / total as f64;
        assert!((0.55..0.72).contains(&frac), "fração viva {frac:.3}");
        let b = m.bounds().unwrap();
        assert!(b.min.x > -19.0 && b.max.x < 19.0, "{b:?}");
    }

    /// Pintura por inclinação é o que separa rocha de grama sem ninguém
    /// desenhar a borda à mão.
    #[test]
    fn slope_painting_puts_rock_on_the_steep_parts() {
        let mut t = ilha(0.5);
        t.layers.push(Layer::Noise {
            amp: 1.6,
            fbm: Fbm::default().octaves(3).frequency(0.06),
            kind: NoiseKind::Ridged,
            mask: Mask::All,
        });
        let rocha = Srgb::hex(0x9C9689);
        t.paints.push(Paint {
            color: rocha,
            slope: (34.0, 90.0),
            ..Default::default()
        });
        let (m, r) = t.build();
        assert!(r.max_slope > 34.0, "o terreno tinha de ter encosta: {r:?}");
        let alvo = Rgba8::from(rocha);
        let cs = m.colors().expect("terreno sai colorido");
        let n = cs
            .iter()
            .filter(|c| (0..3).all(|k| c.0[k].abs_diff(alvo.0[k]) <= 2))
            .count();
        assert!(n > 20, "pouca rocha: {n} de {}", cs.len());
        assert!(n < cs.len() * 2 / 3, "rocha demais: {n} de {}", cs.len());
    }

    /// Degrau é degrau: entre dois patamares a altura não assume valor
    /// intermediário.
    #[test]
    fn terracing_quantises_the_height() {
        let mut t = ilha(0.5);
        t.layers.push(Layer::Terrace { step: 0.5 });
        for i in 0..400 {
            let p = V2::new(i as f64 * 0.041 - 8.0, i as f64 * -0.037 + 5.0);
            let h = t.height_at(p);
            let resto = (h / 0.5 - (h / 0.5).round()).abs();
            assert!(resto < 1e-6, "altura fora do degrau: {h}");
        }
    }
}

#[cfg(test)]
mod plateau_auto {
    use super::*;

    /// Platô com altura absoluta vira CRATERA quando o autor chuta baixo: num
    /// morro de quatro metros, `flatten 0.3` escava o morro inteiro. E o autor
    /// não tem como saber a cota local — ela sai de ruído.
    #[test]
    fn an_automatic_plateau_takes_the_height_it_finds() {
        let morro = Terrain {
            width: 40.0,
            depth: 40.0,
            res: 1.0,
            seed: 3,
            base: Srgb::WHITE,
            layers: vec![
                Layer::Add {
                    height: 4.0,
                    mask: Mask::Disc {
                        center: V2::ZERO,
                        radius: 18.0,
                        soft: 16.0,
                    },
                },
                Layer::Noise {
                    amp: 1.0,
                    fbm: Fbm::default().octaves(3).frequency(0.06),
                    kind: NoiseKind::Hills,
                    mask: Mask::All,
                },
            ],
            ..Default::default()
        };
        let centro = V2::new(6.0, -4.0);
        let antes = morro.height_at(centro);
        assert!(antes > 1.0, "o morro tinha de ter altura ali: {antes}");

        let mut com = morro.clone();
        com.layers.push(Layer::Flatten {
            height: None,
            mask: Mask::Disc {
                center: centro,
                radius: 6.0,
                soft: 3.0,
            },
        });
        let pronto = com.resolve();
        // O platô ficou NA cota que existia, não numa cota inventada.
        assert!((pronto.height_at(centro) - antes).abs() < 1e-9);
        for d in [V2::new(1.5, 0.0), V2::new(0.0, -2.0), V2::new(-2.0, 1.0)] {
            assert!(
                (pronto.height_at(centro + d) - antes).abs() < 1e-9,
                "o platô não ficou plano em {d:?}"
            );
        }
        // E fora da máscara o morro continua como era.
        let longe = V2::new(-14.0, 10.0);
        assert!((pronto.height_at(longe) - morro.height_at(longe)).abs() < 1e-9);
    }

    /// Dois platôs se empilham na ordem escrita: o segundo mede o terreno
    /// DEPOIS do primeiro, senão a ordem não significaria nada.
    #[test]
    fn plateaus_stack_in_the_order_written() {
        let base = Terrain {
            width: 30.0,
            depth: 30.0,
            res: 1.0,
            layers: vec![Layer::Add {
                height: 5.0,
                mask: Mask::All,
            }],
            ..Default::default()
        };
        let mut t = base.clone();
        t.layers.push(Layer::Flatten {
            height: Some(2.0),
            mask: Mask::Disc {
                center: V2::ZERO,
                radius: 8.0,
                soft: 0.0,
            },
        });
        t.layers.push(Layer::Flatten {
            height: None,
            mask: Mask::Disc {
                center: V2::new(2.0, 0.0),
                radius: 3.0,
                soft: 0.0,
            },
        });
        let r = t.resolve();
        // O segundo mediu 2,0 — a cota deixada pelo primeiro —, não 5,0.
        assert!((r.height_at(V2::new(2.0, 0.0)) - 2.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod skirt_tests {
    use super::*;

    fn com_saia() -> Terrain {
        Terrain {
            width: 30.0,
            depth: 30.0,
            res: 1.0,
            seed: 5,
            base: Srgb::hex(0x7FB63F),
            layers: vec![
                Layer::Add {
                    height: 3.0,
                    mask: Mask::Disc {
                        center: V2::ZERO,
                        radius: 12.0,
                        soft: 8.0,
                    },
                },
                Layer::Noise {
                    amp: 0.8,
                    fbm: Fbm::default().octaves(3).frequency(0.08),
                    kind: NoiseKind::Hills,
                    mask: Mask::All,
                },
            ],
            paints: Vec::new(),
            clip: Some(Mask::Disc {
                center: V2::ZERO,
                radius: 12.0,
                soft: 0.0,
            }),
            skirt: Some(-3.0),
        }
    }

    /// A saia tinha a normal apontando para fora e o ENROLAMENTO para dentro.
    /// O render saía certo — ele usa a normal — e o descarte de face no motor
    /// de jogo, que lê o enrolamento, apagaria a borda da ilha inteira.
    #[test]
    fn the_skirt_faces_outward_by_winding_not_only_by_normal() {
        let (m, _) = com_saia().build();
        let idx = m.indices();
        let mut conferidas = 0usize;
        for f in idx.chunks_exact(3) {
            let (a, b, c) = (
                m.vertex(f[0] as usize),
                m.vertex(f[1] as usize),
                m.vertex(f[2] as usize),
            );
            // Só os triângulos da saia: os três vértices fora do miolo e a
            // face quase vertical.
            let n = (b - a).cross(c - a).normalize_or_zero();
            if n.y.abs() > 0.25 {
                continue;
            }
            let centro = (a + b + c) / 3.0;
            let radial = V3::new(centro.x, 0.0, centro.z).normalize_or_zero();
            assert!(
                n.dot(radial) > 0.2,
                "face da saia virada para dentro: normal {n:?} contra radial {radial:?}"
            );
            conferidas += 1;
        }
        assert!(conferidas > 40, "poucas faces de saia: {conferidas}");
    }

    /// E a saia sobe até o chão: sem ela o terreno recortado é uma folha de
    /// papel vista de lado.
    #[test]
    fn the_skirt_closes_the_clipped_rim() {
        let sem = Terrain {
            skirt: None,
            ..com_saia()
        };
        let (a, _) = sem.build();
        let (b, _) = com_saia().build();
        assert!(b.triangle_count() > a.triangle_count());
        let ba = a.bounds().unwrap();
        let bb = b.bounds().unwrap();
        assert!(ba.min.y > -0.5, "sem saia o fundo é o próprio chão: {ba:?}");
        assert!((bb.min.y - -3.0).abs() < 1e-9, "com saia desce ao fundo: {bb:?}");
    }
}

/// Aplica uma camada a um ponto, dada a altura acumulada.
///
/// Só as camadas que SÃO função de (ponto, altura). `Flatten`, `Terrace` e
/// `Erode` têm tratamento próprio em `bake` porque dependem da grade inteira.
fn apply_point(layer: &Layer, p: V2, h: f64, seed: i64) -> f64 {
    match layer {
        Layer::Add { height, mask } => h + height * mask.weight(p),
        Layer::Noise {
            amp,
            fbm,
            kind,
            mask,
        } => {
            let w = mask.weight(p);
            if w <= 0.0 {
                return h;
            }
            let n = match kind {
                NoiseKind::Hills => fbm.warped2(p.x, p.y, seed),
                NoiseKind::Ridged => fbm.warped_ridged2(p.x, p.y, seed),
                NoiseKind::Eroded => fbm.warped_eroded2(p.x, p.y, seed),
            };
            h + amp * (n * 2.0 - 1.0) * w
        }
        Layer::Scale { factor, mask } => h * (1.0 + (factor - 1.0) * mask.weight(p)),
        Layer::Flatten { .. } | Layer::Terrace { .. } | Layer::Erode(_) => h,
    }
}
