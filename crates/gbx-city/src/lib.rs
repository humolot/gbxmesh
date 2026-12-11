//! Cidade por subdivisão recursiva: do terreno inteiro à casa.
//!
//! O método é um corte repetido. Começa-se com o retângulo todo e passa-se uma
//! rua no meio dele, dividindo-o em dois. Cada metade é cortada de novo, e de
//! novo, até o pedaço ficar pequeno o bastante para ser uma QUADRA. Então cada
//! quadra é dividida em LOTES — sem rua entre eles, só divisa — e cada lote
//! recebe um prédio recuado da divisa.
//!
//! A hierarquia sai de graça e é o que faz a cidade parecer cidade: o primeiro
//! corte é a avenida, porque atravessa tudo; o último é a viela, porque só
//! separa duas casas. Uma malha de ruas todas iguais parece tabuleiro, não
//! cidade, e nenhuma quantidade de ruído conserta isso — o que falta ali é
//! ordem, não desordem.
//!
//! O que este gerador NÃO faz: terreno, curva de nível, rio, praça, rua
//! diagonal. Tudo aqui é paralelo aos eixos. É uma cidade de planície e malha
//! ortogonal, e o relatório não finge o contrário.

mod build;
pub use build::build;

use gbx_core::{hash::Hasher, Srgb};
use serde_json::{json, Value};

/// Um retângulo no plano XZ, em metros.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub z0: f64,
    pub x1: f64,
    pub z1: f64,
}

impl Rect {
    pub fn w(&self) -> f64 {
        self.x1 - self.x0
    }
    pub fn d(&self) -> f64 {
        self.z1 - self.z0
    }
    pub fn area(&self) -> f64 {
        self.w() * self.d()
    }
    pub fn cx(&self) -> f64 {
        (self.x0 + self.x1) * 0.5
    }
    pub fn cz(&self) -> f64 {
        (self.z0 + self.z1) * 0.5
    }
    /// Encolhe por todos os lados. Vazio quando o recuo come o retângulo.
    pub fn inset(&self, m: f64) -> Option<Rect> {
        let r = Rect {
            x0: self.x0 + m,
            z0: self.z0 + m,
            x1: self.x1 - m,
            z1: self.z1 - m,
        };
        (r.w() > 1e-6 && r.d() > 1e-6).then_some(r)
    }
}

/// Uma quadra: o pedaço de cidade cercado de rua por todos os lados.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub rect: Rect,
    /// Em que profundidade de corte ela nasceu. Zero é a quadra que nunca foi
    /// cortada; número alto é miolo de bairro.
    pub depth: usize,
    pub lots: Vec<Lot>,
}

/// Um lote e o prédio que coube nele.
#[derive(Clone, Debug, PartialEq)]
pub struct Lot {
    pub rect: Rect,
    /// Pegada do prédio, já recuada da divisa. Vazia quando o lote é pequeno
    /// demais para construir.
    pub footprint: Option<Rect>,
    pub height: f64,
    /// Altura em que o prédio se estreita, e quanto. `None` é prédio reto.
    pub setback: Option<(f64, f64)>,
}

/// Uma rua: o corte que separou dois pedaços.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Road {
    pub rect: Rect,
    /// 0 é a avenida que cortou a cidade inteira.
    pub level: usize,
}

/// As cores da cidade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub road: Srgb,
    pub pavement: Srgb,
    pub wall_a: Srgb,
    pub wall_b: Srgb,
    pub roof: Srgb,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            road: Srgb::hex(0x3A3B40),
            pavement: Srgb::hex(0x6E6B64),
            wall_a: Srgb::hex(0xA9A094),
            wall_b: Srgb::hex(0x8C7F72),
            roof: Srgb::hex(0x4E525C),
        }
    }
}

/// A cidade a gerar.
#[derive(Clone, Debug, PartialEq)]
pub struct City {
    pub width: f64,
    pub depth: f64,
    pub seed: u64,
    /// Largura da avenida, o primeiro corte.
    pub avenue: f64,
    /// Largura da viela, o último. As intermediárias interpolam.
    pub alley: f64,
    /// Para de cortar quando o pedaço cabe neste tamanho.
    pub block_max: f64,
    /// Lado máximo de um lote antes de ser dividido de novo.
    pub lot_max: f64,
    /// Recuo do prédio em relação à divisa do lote.
    pub setback: f64,
    /// Altura de um andar. A altura sorteada é arredondada para múltiplo
    /// dela, senão metade dos prédios termina no meio de uma janela.
    pub floor: f64,
    /// Andares mínimo e máximo na BORDA da cidade.
    pub floors: (usize, usize),
    /// Quanto o centro cresce em relação à borda.
    ///
    /// Um é cidade plana; três faz centro com o triplo dos andares. É o que
    /// transforma um tapete de caixas em silhueta.
    pub downtown: f64,
    /// Fração de lotes que ficam vazios: praça, pátio, terreno baldio.
    pub empty: f64,
    /// Fração de prédios que destoam em altura.
    ///
    /// Um horizonte onde todo prédio do centro tem a mesma altura parece
    /// gráfico de barras, não cidade. Meia dúzia de torres fora da curva é o
    /// que dá ponto de referência — e é assim que cidade de verdade cresce,
    /// por quem pôde pagar mais alto, não por média.
    pub landmark: f64,
    pub palette: Palette,
}

impl Default for City {
    fn default() -> Self {
        Self {
            width: 200.0,
            depth: 200.0,
            seed: 1,
            avenue: 14.0,
            alley: 5.0,
            block_max: 46.0,
            lot_max: 18.0,
            setback: 1.2,
            floor: 3.2,
            floors: (1, 4),
            downtown: 3.0,
            empty: 0.08,
            landmark: 0.035,
            palette: Palette::default(),
        }
    }
}

/// O que a cidade conta de si.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CityReport {
    pub blocks: usize,
    pub lots: usize,
    pub buildings: usize,
    /// Lotes que ficaram sem prédio: vazios sorteados mais os pequenos demais.
    pub empty_lots: usize,
    /// Lotes que o recuo engoliu. Muitos querem dizer `setback` grande para o
    /// `lot_max`, não cidade com praça.
    pub too_small: usize,
    pub roads: usize,
    pub road_area: f64,
    /// Fração do terreno ocupada por pegada de prédio.
    ///
    /// Cidade real fica entre 0,2 e 0,4. Muito abaixo é subúrbio; muito acima
    /// é maciço sem rua.
    pub coverage: f64,
    pub tallest: f64,
    pub mean_height: f64,
}

impl CityReport {
    pub fn to_json(&self) -> Value {
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        json!({
            "blocks": self.blocks,
            "lots": self.lots,
            "buildings": self.buildings,
            "empty_lots": self.empty_lots,
            "too_small": self.too_small,
            "roads": self.roads,
            "road_area": r(self.road_area),
            "coverage": r(self.coverage),
            "tallest": r(self.tallest),
            "mean_height": r(self.mean_height),
        })
    }
}

impl City {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.str("city")
            .f64(self.width)
            .f64(self.depth)
            .u64(self.seed)
            .f64(self.avenue)
            .f64(self.alley)
            .f64(self.block_max)
            .f64(self.lot_max)
            .f64(self.setback)
            .f64(self.floor)
            .usize(self.floors.0)
            .usize(self.floors.1)
            .f64(self.downtown)
            .f64(self.empty)
            .f64(self.landmark);
        for c in [
            self.palette.road,
            self.palette.pavement,
            self.palette.wall_a,
            self.palette.wall_b,
            self.palette.roof,
        ] {
            h.f64(c.r).f64(c.g).f64(c.b);
        }
    }

    /// Traça as ruas e as quadras, sem gerar malha.
    pub fn plan(&self) -> (Vec<Block>, Vec<Road>, CityReport) {
        let mut rng = Rng::new(self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let todo = Rect {
            x0: -self.width * 0.5,
            z0: -self.depth * 0.5,
            x1: self.width * 0.5,
            z1: self.depth * 0.5,
        };
        let mut blocks = Vec::new();
        let mut roads = Vec::new();
        self.cortar(todo, 0, &mut rng, &mut blocks, &mut roads);

        let mut report = CityReport {
            blocks: blocks.len(),
            roads: roads.len(),
            road_area: roads.iter().map(|r| r.rect.area()).sum(),
            ..Default::default()
        };

        let meio = (self.width.min(self.depth)) * 0.5;
        let mut pegada = 0.0;
        let mut soma_h = 0.0;
        for b in &mut blocks {
            let mut lotes = Vec::new();
            self.lotear(b.rect, &mut rng, &mut lotes);
            for rect in lotes {
                let footprint = rect.inset(self.setback);
                let vazio = rng.f64() < self.empty;
                let (footprint, height, setback) = match (footprint, vazio) {
                    (None, _) => {
                        report.too_small += 1;
                        (None, 0.0, None)
                    }
                    (Some(_), true) => (None, 0.0, None),
                    (Some(f), false) => {
                        // Distância ao centro, de 0 (centro) a 1 (borda), pela
                        // norma do máximo: quarteirão é quadrado, e a norma
                        // redonda faria um centro em forma de disco dentro de
                        // uma cidade quadrada.
                        let dx = (f.cx().abs()) / meio.max(1e-6);
                        let dz = (f.cz().abs()) / meio.max(1e-6);
                        let borda = dx.max(dz).clamp(0.0, 1.0);
                        // Platô no miolo, depois queda.
                        //
                        // Queda lisa desde a origem faz o impulso cheio valer
                        // para UM lote, e o resultado é cidade plana com um
                        // prédio alto perdido no meio. Centro é bairro, não
                        // ponto: dentro de `nucleo` todo mundo é alto, e fora
                        // dele a altura cai até a borda.
                        let nucleo = 0.26;
                        let fim = 0.92;
                        let s = ((borda - nucleo) / (fim - nucleo)).clamp(0.0, 1.0);
                        let queda = s * s * (3.0 - 2.0 * s);
                        let impulso = 1.0 + (self.downtown - 1.0).max(0.0) * (1.0 - queda);
                        let (lo, hi) = (self.floors.0.max(1), self.floors.1.max(self.floors.0.max(1)));
                        let sorteio = lo as f64 + rng.f64() * (hi - lo) as f64;
                        // O destaque só acontece onde já é alto: uma torre de
                        // quarenta andares num subúrbio não é referência, é
                        // erro.
                        let destaque = if impulso > 1.6 && rng.f64() < self.landmark {
                            1.7 + rng.f64() * 1.0
                        } else {
                            1.0
                        };
                        let andares = (sorteio * impulso * destaque).round().max(1.0);
                        let h = andares * self.floor;
                        // Prédio alto ganha um estreitamento: é o que dá
                        // silhueta em vez de tapete de caixas.
                        let s = (andares >= 8.0).then(|| {
                            let altura = h * (0.55 + rng.f64() * 0.2);
                            (altura, 0.58 + rng.f64() * 0.18)
                        });
                        (Some(f), h, s)
                    }
                };
                if let Some(f) = footprint {
                    pegada += f.area();
                    soma_h += height;
                    report.buildings += 1;
                } else {
                    report.empty_lots += 1;
                }
                report.tallest = report.tallest.max(height);
                b.lots.push(Lot {
                    rect,
                    footprint,
                    height,
                    setback,
                });
                report.lots += 1;
            }
        }
        report.coverage = pegada / (self.width * self.depth).max(1e-9);
        report.mean_height = if report.buildings > 0 {
            soma_h / report.buildings as f64
        } else {
            0.0
        };
        (blocks, roads, report)
    }

    /// Largura da rua nesta profundidade de corte.
    ///
    /// Cai geometricamente: a avenida vira rua, a rua vira viela. Linear daria
    /// bairros com todas as ruas quase iguais, porque a maioria dos cortes
    /// acontece fundo na recursão.
    pub fn road_width(&self, level: usize) -> f64 {
        let w = self.avenue * 0.62_f64.powi(level as i32);
        w.max(self.alley.min(self.avenue))
    }

    fn cortar(
        &self,
        r: Rect,
        nivel: usize,
        rng: &mut Rng,
        blocks: &mut Vec<Block>,
        roads: &mut Vec<Road>,
    ) {
        let maior = r.w().max(r.d());
        // Para de cortar quando cabe, ou quando a rua não caberia no pedaço.
        let rua = self.road_width(nivel);
        if maior <= self.block_max || maior < rua * 3.0 || nivel > 12 {
            blocks.push(Block {
                rect: r,
                depth: nivel,
                lots: Vec::new(),
            });
            return;
        }
        // Corta sempre o lado MAIOR: cortar o menor produziria quadras cada
        // vez mais compridas e finas, que não viram lote nenhum.
        let horizontal = r.w() >= r.d();
        let t = 0.38 + rng.f64() * 0.24;
        if horizontal {
            let x = r.x0 + r.w() * t;
            let (a, b) = (x - rua * 0.5, x + rua * 0.5);
            roads.push(Road {
                rect: Rect {
                    x0: a,
                    z0: r.z0,
                    x1: b,
                    z1: r.z1,
                },
                level: nivel,
            });
            self.cortar(Rect { x1: a, ..r }, nivel + 1, rng, blocks, roads);
            self.cortar(Rect { x0: b, ..r }, nivel + 1, rng, blocks, roads);
        } else {
            let z = r.z0 + r.d() * t;
            let (a, b) = (z - rua * 0.5, z + rua * 0.5);
            roads.push(Road {
                rect: Rect {
                    x0: r.x0,
                    z0: a,
                    x1: r.x1,
                    z1: b,
                },
                level: nivel,
            });
            self.cortar(Rect { z1: a, ..r }, nivel + 1, rng, blocks, roads);
            self.cortar(Rect { z0: b, ..r }, nivel + 1, rng, blocks, roads);
        }
    }

    /// Divide a quadra em lotes. Sem rua: lote divide com divisa.
    ///
    /// O alvo de tamanho é sorteado A CADA lote, não fixo. Com alvo fixo todos
    /// os lotes saem entre `lot_max/2` e `lot_max`, e a quadra vira tabuleiro
    /// — o olho reconhece a subdivisão na hora. Variar o alvo põe a casa
    /// estreita ao lado do galpão sem nenhuma regra nova.
    fn lotear(&self, r: Rect, rng: &mut Rng, out: &mut Vec<Rect>) {
        let alvo = self.lot_max * (0.55 + rng.f64() * 0.9);
        if r.w().max(r.d()) <= alvo || out.len() > 4096 {
            out.push(r);
            return;
        }
        let horizontal = r.w() >= r.d();
        let t = 0.4 + rng.f64() * 0.2;
        if horizontal {
            let x = r.x0 + r.w() * t;
            self.lotear(Rect { x1: x, ..r }, rng, out);
            self.lotear(Rect { x0: x, ..r }, rng, out);
        } else {
            let z = r.z0 + r.d() * t;
            self.lotear(Rect { z1: z, ..r }, rng, out);
            self.lotear(Rect { z0: z, ..r }, rng, out);
        }
    }
}

/// Gerador simples e determinístico.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(s: u64) -> Self {
        Self(s | 1)
    }
    pub(crate) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub(crate) fn f64(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cidade() -> City {
        City {
            width: 160.0,
            depth: 160.0,
            seed: 5,
            ..Default::default()
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_city() {
        let c = cidade();
        let (a, ra, _) = c.plan();
        let (b, rb, _) = c.plan();
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        let outra = City { seed: 6, ..cidade() };
        let (d, _, _) = outra.plan();
        assert_ne!(a, d, "sementes diferentes deram a mesma cidade");
    }

    #[test]
    fn no_building_crosses_a_street() {
        // O teste que importa: a cidade pode ser feia, mas prédio dentro da
        // rua é erro de geometria, não de gosto.
        let c = cidade();
        let (blocks, roads, _) = c.plan();
        for b in &blocks {
            for lot in &b.lots {
                let Some(f) = lot.footprint else { continue };
                for r in &roads {
                    let cruza = f.x0 < r.rect.x1 - 1e-9
                        && f.x1 > r.rect.x0 + 1e-9
                        && f.z0 < r.rect.z1 - 1e-9
                        && f.z1 > r.rect.z0 + 1e-9;
                    assert!(!cruza, "prédio {f:?} invade a rua {:?}", r.rect);
                }
            }
        }
    }

    #[test]
    fn lots_of_one_block_do_not_overlap_and_fill_it() {
        let c = cidade();
        let (blocks, _, _) = c.plan();
        for b in &blocks {
            let soma: f64 = b.lots.iter().map(|l| l.rect.area()).sum();
            assert!(
                (soma - b.rect.area()).abs() < 1e-6,
                "os lotes não cobrem a quadra: {soma} contra {}",
                b.rect.area()
            );
            for (i, a) in b.lots.iter().enumerate() {
                for bb in &b.lots[i + 1..] {
                    let cruza = a.rect.x0 < bb.rect.x1 - 1e-9
                        && a.rect.x1 > bb.rect.x0 + 1e-9
                        && a.rect.z0 < bb.rect.z1 - 1e-9
                        && a.rect.z1 > bb.rect.z0 + 1e-9;
                    assert!(!cruza, "dois lotes se sobrepõem na mesma quadra");
                }
            }
        }
    }

    #[test]
    fn the_centre_is_taller_than_the_edge() {
        // É o que separa cidade de tapete de caixas. Se o impulso de centro
        // não chegar, o relatório mente sobre ter uma silhueta.
        let c = City {
            downtown: 4.0,
            landmark: 0.0,
            ..cidade()
        };
        let (blocks, _, _) = c.plan();
        let meio = c.width.min(c.depth) * 0.5;
        let (mut centro, mut nc) = (0.0, 0usize);
        let (mut borda, mut nb) = (0.0, 0usize);
        for b in &blocks {
            for l in &b.lots {
                let Some(f) = l.footprint else { continue };
                let r = f.cx().abs().max(f.cz().abs()) / meio;
                if r < 0.25 {
                    centro += l.height;
                    nc += 1;
                } else if r > 0.8 {
                    borda += l.height;
                    nb += 1;
                }
            }
        }
        assert!(nc > 3 && nb > 3, "amostra pequena demais: {nc} e {nb}");
        let (centro, borda) = (centro / nc as f64, borda / nb as f64);
        assert!(
            centro > borda * 2.5,
            "o centro não subiu: {centro:.1} m contra {borda:.1} m na borda"
        );
    }

    #[test]
    fn roads_get_narrower_as_the_cut_gets_deeper() {
        // A hierarquia é o que faz a malha parecer cidade e não tabuleiro.
        let c = cidade();
        assert!(c.road_width(0) > c.road_width(2));
        assert!(c.road_width(2) >= c.road_width(5));
        assert!(
            c.road_width(9) >= c.alley.min(c.avenue) - 1e-9,
            "a viela encolheu abaixo do mínimo"
        );
    }

    #[test]
    fn a_setback_that_eats_the_lot_is_counted_not_hidden() {
        // Recuo grande para lote pequeno não é cidade com praça: é parâmetro
        // errado, e o relatório tem que dizer.
        let c = City {
            lot_max: 6.0,
            setback: 3.2,
            empty: 0.0,
            ..cidade()
        };
        let (_, _, r) = c.plan();
        assert!(
            r.too_small > 0,
            "nenhum lote foi engolido pelo recuo, mas 3,2 m de recuo num lote de 6 não cabe"
        );
        assert_eq!(r.buildings + r.empty_lots, r.lots);
    }

    #[test]
    fn the_mesh_stands_on_the_ground_and_fits_the_plot() {
        let c = cidade();
        let (m, r) = build(&c);
        let b = m.bounds().unwrap();
        assert!(b.min.y >= -0.31, "a cidade afundou: {b:?}");
        assert!(
            (b.max.y - r.tallest).abs() < 1.0,
            "o relatório diz {:.1} m de altura e a malha tem {:.1}",
            r.tallest,
            b.max.y
        );
        assert!(
            b.max.x <= c.width * 0.5 + 1e-6 && b.min.x >= -c.width * 0.5 - 1e-6,
            "a cidade vazou do terreno: {b:?}"
        );
    }
}
