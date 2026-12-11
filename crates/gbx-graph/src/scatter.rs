//! Espalhamento: povoar uma superfície com muitas cópias de uma peça.
//!
//! Um mundo não se escreve à mão. Uma ilha tem trezentas árvores, e `.gbx` não
//! tem laço nem fórmula — escrever trezentas linhas de `copy` seria um arquivo
//! que ninguém lê nem edita, e esconderia que o motor não sabia fazer isso.
//!
//! O espalhamento é a operação que faltava. Ele não inventa posição no ar: cada
//! cópia é **pousada na superfície por raio**, de cima para baixo, e herda dali
//! a altura e a inclinação do chão. É por isso que a entrada são duas malhas, a
//! peça e o alvo, e não uma lista de coordenadas.
//!
//! Tudo é determinístico: a mesma semente dá o mesmo resultado, sempre, porque
//! o grafo guarda isso em cache por conteúdo e um mundo que muda a cada
//! execução não se compara com a versão anterior.
//!
//! **O que ele NÃO faz:** não evita que duas peças se cruzem (só mantém a
//! distância entre os centros), não respeita oclusão, e não sabe o que é um
//! caminho — quem quer árvore fora da trilha recorta a área. Cada uma dessas
//! é trabalho próprio, e o relatório diz quantas cópias foram recusadas e por
//! qual motivo em vez de fingir que coube tudo.

use gbx_core::{Axis, Rng, V2, V3, Xform};
use gbx_mesh::Mesh;
use gbx_remesh::Bvh;
use serde_json::{json, Value};

use crate::region::Region;

/// Como espalhar.
#[derive(Clone, Debug, PartialEq)]
pub struct ScatterOptions {
    /// Quantas cópias se quer. O relatório diz quantas couberam.
    pub count: usize,
    pub seed: u64,
    /// Recorte da área. O ponto testado é onde a peça POUSOU, então a região
    /// pode filtrar por altura além de por planta.
    pub area: Option<Region>,
    /// Distância mínima entre centros, em metros. Zero desliga.
    pub spacing: f64,
    /// Faixa de escala por cópia.
    pub scale: (f64, f64),
    /// Giro aleatório em torno de Y.
    pub yaw: bool,
    /// Quanto afundar a peça no chão, para a base não flutuar numa encosta.
    pub sink: f64,
    /// Inclinação máxima do chão que aceita a peça, em graus.
    pub slope_max: f64,
    /// Inclinação aleatória máxima da peça, em graus.
    pub tilt: f64,
    /// Pontos escolhidos à mão. Com a lista cheia, não há sorteio: cada ponto
    /// é pousado onde está, e `count`, `spacing` e `area` não valem.
    ///
    /// É a contrapartida deliberada do espalhamento. Num terreno com relevo,
    /// um templo não pode ser posicionado por altura escrita à mão — a cota
    /// sai do ruído, e ela muda quando a semente muda. Pousar por raio no
    /// ponto resolve isso de uma vez.
    pub points: Vec<V2>,
    /// Giro fixo por ponto, em graus. Vale só no modo de pontos.
    pub yaws: Vec<f64>,
}

impl Default for ScatterOptions {
    fn default() -> ScatterOptions {
        ScatterOptions {
            count: 50,
            seed: 1,
            area: None,
            spacing: 0.0,
            scale: (1.0, 1.0),
            yaw: true,
            sink: 0.0,
            slope_max: 90.0,
            tilt: 0.0,
            points: Vec::new(),
            yaws: Vec::new(),
        }
    }
}

/// O que aconteceu. Nada de reduzir em silêncio.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScatterReport {
    pub asked: usize,
    pub placed: usize,
    pub attempts: usize,
    pub missed_target: usize,
    pub too_steep: usize,
    pub outside_area: usize,
    pub too_close: usize,
    /// Fração da caixa do alvo onde o sorteio foi feito, depois de recortada
    /// pela caixa da área.
    pub sampled_fraction: f64,
}

impl ScatterReport {
    pub fn to_json(&self) -> Value {
        json!({
            "asked": self.asked,
            "placed": self.placed,
            "attempts": self.attempts,
            "sampled_fraction": (self.sampled_fraction * 1000.0).round() / 1000.0,
            "complete": self.placed >= self.asked,
            "rejected": {
                "missed_target": self.missed_target,
                "too_steep": self.too_steep,
                "outside_area": self.outside_area,
                "too_close": self.too_close,
            },
            "note": "every copy is landed on the target by a vertical ray; scattering does \
not stop two pieces from crossing, it only keeps the distance between centres",
        })
    }
}

/// Grade de busca para a distância mínima.
///
/// Sem ela, a enésima tentativa compara com n-1 pontos e o custo é quadrático:
/// mil árvores viram meio milhão de comparações. Com célula do tamanho da
/// distância mínima, cada teste olha nove células.
struct Spacing {
    cell: f64,
    buckets: std::collections::HashMap<(i64, i64), Vec<(f64, f64)>>,
}

impl Spacing {
    fn new(min: f64) -> Spacing {
        Spacing {
            cell: min.max(1e-6),
            buckets: std::collections::HashMap::new(),
        }
    }
    fn key(&self, x: f64, z: f64) -> (i64, i64) {
        ((x / self.cell).floor() as i64, (z / self.cell).floor() as i64)
    }
    fn free(&self, x: f64, z: f64, min: f64) -> bool {
        let (cx, cz) = self.key(x, z);
        let m2 = min * min;
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some(v) = self.buckets.get(&(cx + dx, cz + dz)) {
                    for (px, pz) in v {
                        let (ex, ez) = (x - px, z - pz);
                        if ex * ex + ez * ez < m2 {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
    fn add(&mut self, x: f64, z: f64) {
        self.buckets.entry(self.key(x, z)).or_default().push((x, z));
    }
}

/// Espalha `prop` sobre `target` e devolve as cópias numa parte só.
///
/// Uma parte só, e não uma por cópia, de propósito: trezentas partes virariam
/// trezentos nós no glTF e trezentas linhas no relatório, para descrever uma
/// coisa que o autor pensa como "a mata".
pub fn scatter(prop: &Mesh, target: &Mesh, o: &ScatterOptions, name: &str) -> (Mesh, ScatterReport) {
    let mut report = ScatterReport {
        asked: o.count,
        ..Default::default()
    };
    if prop.is_empty() || target.is_empty() || o.count == 0 {
        return (Mesh::default(), report);
    }
    let Some(mut bounds) = target.bounds() else {
        return (Mesh::default(), report);
    };
    let bvh = Bvh::build(target);
    let top = bounds.max.y + (bounds.size().y.max(1.0)) * 0.5 + 1.0;
    let reach = top - bounds.min.y + 1.0;
    let down = V3::new(0.0, -1.0, 0.0);
    let cos_limit = o.slope_max.clamp(0.0, 90.0).to_radians().cos();
    // Sorteia DENTRO da área, não no terreno inteiro.
    //
    // Sem isto, espalhar 48 cerejeiras num bosque de 27 m sobre uma ilha de 90
    // aceita um sorteio em dez: as tentativas acabam e o relatório diz 27
    // plantadas de 48 pedidas. A caixa da região é conservadora, então o
    // recorte continua sendo feito pelo teste de verdade — isto só evita
    // sortear onde não tem como dar certo.
    let full_x = bounds.max.x - bounds.min.x;
    let full_z = bounds.max.z - bounds.min.z;
    if let Some(a) = o.area.as_ref().and_then(|a| a.bounds()) {
        bounds.min.x = bounds.min.x.max(a.min.x);
        bounds.max.x = bounds.max.x.min(a.max.x);
        bounds.min.z = bounds.min.z.max(a.min.z);
        bounds.max.z = bounds.max.z.min(a.max.z);
        if bounds.min.x >= bounds.max.x || bounds.min.z >= bounds.max.z {
            return (Mesh::default(), report);
        }
    }
    report.sampled_fraction = ((bounds.max.x - bounds.min.x) * (bounds.max.z - bounds.min.z))
        / (full_x * full_z).max(1e-9);

    // Modo de pontos: nada de sorteio, nada de recorte.
    if !o.points.is_empty() {
        report.asked = o.points.len();
        let mut postas = Vec::with_capacity(o.points.len());
        // Cutuca o ponto quando o raio bate exatamente numa aresta.
        //
        // Quem escreve `at 0,2` escolheu um número redondo, e número redondo
        // cai em cima da linha da grade com frequência desconfortável. Um
        // deslocamento de um décimo de milímetro não muda onde a peça fica e
        // tira o raio da degenerescência.
        let nudge = (bounds.size().x.max(bounds.size().z)) * 1e-5;
        let cutucadas = [
            V2::ZERO,
            V2::new(nudge, nudge),
            V2::new(-nudge, nudge),
            V2::new(nudge, -nudge),
        ];
        for (k, pt) in o.points.iter().enumerate() {
            let Some(hit) = cutucadas
                .iter()
                .find_map(|d| bvh.hit(V3::new(pt.x + d.x, top, pt.y + d.y), down, reach))
            else {
                report.missed_target += 1;
                continue;
            };
            if hit.normal.y < cos_limit {
                report.too_steep += 1;
                continue;
            }
            let size = o.scale.0;
            let giro = o.yaws.get(k).copied().unwrap_or(0.0);
            let xf = Xform::uniform(size).then(Xform::rotate(Axis::Y, giro));
            let drop = V3::new(0.0, o.sink * size, 0.0);
            postas.push(xf.then(Xform::translate(hit.point - drop)));
        }
        report.placed = postas.len();
        report.attempts = o.points.len();
        report.sampled_fraction = 1.0;
        let copies: Vec<Mesh> = postas.iter().map(|x| prop.clone().transformed(x)).collect();
        return (Mesh::join(copies.iter()).named(name), report);
    }

    let mut rng = Rng::stream(o.seed, "scatter");
    let mut grid = Spacing::new(o.spacing);
    let mut placed: Vec<Xform> = Vec::with_capacity(o.count);

    // Teto de tentativas: área cheia ou filtro apertado não podem virar laço
    // infinito. Quarenta por cópia pedida é folgado para dardo aleatório e
    // ainda termina rápido quando não cabe.
    let budget = o.count.saturating_mul(60).max(512);
    while placed.len() < o.count && report.attempts < budget {
        report.attempts += 1;
        let x = rng.range(bounds.min.x, bounds.max.x);
        let z = rng.range(bounds.min.z, bounds.max.z);
        // Sorteia o resto SEMPRE, aceite ou não: assim a sequência não depende
        // de quantas tentativas falharam antes, e mudar o filtro de área não
        // embaralha as árvores que continuaram válidas.
        let turn = rng.unit();
        let size = rng.range(o.scale.0, o.scale.1);
        let lean_a = rng.unit();
        let lean_b = rng.unit();

        let Some(hit) = bvh.hit(V3::new(x, top, z), down, reach) else {
            report.missed_target += 1;
            continue;
        };
        if hit.normal.y < cos_limit {
            report.too_steep += 1;
            continue;
        }
        if let Some(a) = &o.area {
            if !a.contains(hit.point) {
                report.outside_area += 1;
                continue;
            }
        }
        if o.spacing > 0.0 && !grid.free(x, z, o.spacing) {
            report.too_close += 1;
            continue;
        }
        if o.spacing > 0.0 {
            grid.add(x, z);
        }

        let mut xf = Xform::uniform(size);
        if o.yaw {
            xf = xf.then(Xform::rotate(Axis::Y, turn * 360.0));
        }
        if o.tilt > 0.0 {
            xf = xf
                .then(Xform::rotate(Axis::X, (lean_a * 2.0 - 1.0) * o.tilt))
                .then(Xform::rotate(Axis::Z, (lean_b * 2.0 - 1.0) * o.tilt));
        }
        let drop = V3::new(0.0, o.sink * size, 0.0);
        placed.push(xf.then(Xform::translate(hit.point - drop)));
    }
    report.placed = placed.len();

    let copies: Vec<Mesh> = placed.iter().map(|x| prop.clone().transformed(x)).collect();
    let mesh = Mesh::join(copies.iter()).named(name);
    (mesh, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn chao() -> Mesh {
        prims::grid(20.0, 20.0, 24, 24, Srgb::WHITE).named("chao")
    }
    fn pino() -> Mesh {
        prims::cone(0.3, 1.0, 6, Srgb::WHITE).named("pino")
    }

    #[test]
    fn every_copy_lands_on_the_surface() {
        let (m, r) = scatter(
            &pino(),
            &chao(),
            &ScatterOptions {
                count: 60,
                seed: 3,
                sink: 0.0,
                scale: (1.0, 1.0),
                ..Default::default()
            },
            "mata",
        );
        assert_eq!(r.placed, 60, "{r:?}");
        assert_eq!(m.triangle_count(), pino().triangle_count() * 60);
        // O cone nasce centrado, então pousado no plano y=0 a base fica em
        // -0,5 e o topo em +0,5. O que importa é que NENHUMA cópia esteja
        // longe do chão: espalhamento que erra o alvo põe peça flutuando.
        let b = m.bounds().unwrap();
        assert!(b.min.y > -0.51 && b.max.y < 0.51, "{b:?}");
        // E uma parte só, não sessenta.
        assert_eq!(m.parts_or_whole().len(), 1);
        assert_eq!(m.parts_or_whole()[0].name, "mata");
    }

    #[test]
    fn the_same_seed_gives_the_same_world() {
        let o = ScatterOptions {
            count: 40,
            seed: 99,
            spacing: 0.8,
            scale: (0.5, 1.5),
            tilt: 5.0,
            ..Default::default()
        };
        let a = scatter(&pino(), &chao(), &o, "m").0;
        let b = scatter(&pino(), &chao(), &o, "m").0;
        assert_eq!(a.hash(), b.hash());
        let c = scatter(
            &pino(),
            &chao(),
            &ScatterOptions { seed: 100, ..o },
            "m",
        )
        .0;
        assert_ne!(a.hash(), c.hash(), "semente nova, mundo novo");
    }

    #[test]
    fn spacing_is_respected_and_reported_when_it_cannot_be() {
        // Vinte metros de lado com distância mínima de 4 m não cabem 400.
        let (_, r) = scatter(
            &pino(),
            &chao(),
            &ScatterOptions {
                count: 400,
                seed: 7,
                spacing: 4.0,
                ..Default::default()
            },
            "m",
        );
        assert!(r.placed < 400, "não podia caber tudo: {r:?}");
        assert!(r.placed > 10, "mas alguma coisa tinha de caber: {r:?}");
        assert!(r.too_close > 0, "e o motivo tem de estar no relatório: {r:?}");
        assert!(r.attempts >= r.placed);
    }

    #[test]
    fn the_area_cuts_the_scatter_and_the_report_says_so() {
        let area = Region::Cylinder {
            axis: gbx_core::Axis::Y,
            center: V3::ZERO,
            radius: 3.0,
        };
        let (m, r) = scatter(
            &pino(),
            &chao(),
            &ScatterOptions {
                count: 80,
                seed: 5,
                area: Some(area),
                ..Default::default()
            },
            "m",
        );
        assert!(r.outside_area > 0, "{r:?}");
        let b = m.bounds().unwrap();
        // Tudo dentro do círculo de 3 m, com a folga do raio da própria peça.
        assert!(b.min.x > -3.4 && b.max.x < 3.4, "{b:?}");
        assert!(b.min.z > -3.4 && b.max.z < 3.4, "{b:?}");
    }

    #[test]
    fn a_steep_slope_refuses_the_copy() {
        // Rampa de 45 graus: com limite de 30 nada pousa.
        let rampa = prims::grid(10.0, 10.0, 8, 8, Srgb::WHITE)
            .transformed(&Xform::rotate(Axis::X, 45.0))
            .named("rampa");
        let (_, deitado) = scatter(
            &pino(),
            &rampa,
            &ScatterOptions {
                count: 30,
                seed: 1,
                slope_max: 30.0,
                ..Default::default()
            },
            "m",
        );
        assert_eq!(deitado.placed, 0, "{deitado:?}");
        assert!(deitado.too_steep > 0, "{deitado:?}");
        let (_, solto) = scatter(
            &pino(),
            &rampa,
            &ScatterOptions {
                count: 30,
                seed: 1,
                slope_max: 60.0,
                ..Default::default()
            },
            "m",
        );
        assert!(solto.placed > 20, "{solto:?}");
    }
}
