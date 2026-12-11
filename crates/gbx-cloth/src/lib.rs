//! Pano: uma grade de partículas que cai e se acomoda.
//!
//! Capa, bandeira, cortina e toalha são a mesma coisa — um retângulo preso em
//! alguns pontos, que a gravidade e o vento resolvem. Modelar isso à mão é
//! trabalho que a física faz melhor, e o resultado parece pano porque É pano.
//!
//! **Integração de Verlet com relaxação de restrições**, não mola com força.
//! Mola rígida exige passo minúsculo para não explodir; a restrição de
//! distância é resolvida por projeção, converge em poucas passadas e é estável
//! em qualquer rigidez. É o método do Jakobsen, e é o que todo jogo usa.
//!
//! **O resultado é assado**, não simulado em tempo real: a simulação roda aqui
//! e o que sai é uma malha parada. Um pano que balança no jogo é outra coisa,
//! e o motor não promete isso.
//!
//! Determinístico: mesmo pano, mesmas condições, mesma malha — sem isso o
//! cache por conteúdo mente.

use gbx_core::{Hasher, Rng, Srgb, V2, V3};
use gbx_mesh::{Builder, Mesh};
use serde_json::{json, Value};

/// Onde o pano fica preso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// Toda a borda de menor X, maior X, menor Z ou maior Z.
    MinX,
    MaxX,
    MinZ,
    MaxZ,
    /// Só as duas quinas da borda. É o que faz bandeira em vez de cortina.
    CornersMinX,
    CornersMaxZ,
    /// Franzido: prende a borda de cima de tantas em tantas partículas.
    ///
    /// É assim que cortina é pendurada, e é daí que vem a prega. Presa na
    /// borda inteira ela desce lisa como uma placa — fisicamente certo e sem
    /// graça, porque falta a informação de que o pano é mais largo que o
    /// trilho.
    Gathered(usize),
    /// Nada preso: o pano cai inteiro sobre os obstáculos.
    None,
}

impl Pin {
    pub fn parse(s: &str) -> Option<Pin> {
        match s.to_ascii_lowercase().as_str() {
            "-x" | "minx" => Some(Pin::MinX),
            "+x" | "maxx" => Some(Pin::MaxX),
            "-z" | "minz" => Some(Pin::MinZ),
            "+z" | "maxz" => Some(Pin::MaxZ),
            "corners-x" => Some(Pin::CornersMinX),
            "corners-z" => Some(Pin::CornersMaxZ),
            "none" => Some(Pin::None),
            outro => outro
                .strip_prefix("gathered:")
                .and_then(|n| n.parse::<usize>().ok())
                .map(|n| Pin::Gathered(n.max(1))),
        }
    }
}

/// Uma esfera que o pano não atravessa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub center: V3,
    pub radius: f64,
}

/// Quanto o ar agarra o pano, por segundo.
///
/// Alto demais e o pano vira bandeira rigida apontada para o vento; baixo
/// demais e o vento mal o move. Quatro por segundo da tecido leve: caindo no
/// ar parado ele estabiliza perto de 2,5 m/s, que e velocidade de pano e nao
/// de pedra.
const ARRASTO: f64 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Cloth {
    pub width: f64,
    pub depth: f64,
    /// Partículas por lado. Mais dá dobra mais fina e custa mais passos.
    pub nx: usize,
    pub nz: usize,
    /// Altura em que o pano nasce.
    pub height: f64,
    /// Nasce EM PÉ, no plano XY, em vez de deitado no XZ.
    ///
    /// Deitado, prender uma borda dá toalha ou bandeira. Cortina, estandarte e
    /// capa precisam do pano já na vertical: a dobra que a gravidade faz num
    /// pano em pé é outra, e girar o resultado depois daria um pano deitado
    /// virado de lado.
    pub upright: bool,
    pub pin: Pin,
    pub gravity: V3,
    pub wind: V3,
    /// Quanto o vento oscila. Zero dá bandeira parada num vento constante, o
    /// que não parece vento.
    pub gust: f64,
    /// Passos de simulação.
    pub steps: usize,
    /// Passadas de relaxação por passo. Mais deixa o pano menos elástico.
    pub relax: usize,
    /// De 0 a 1: quanto a restrição corrige por passada.
    pub stiffness: f64,
    /// Perda de velocidade por passo.
    pub damping: f64,
    /// Quanto a borda presa é COMPRIMIDA, de 0 a 1.
    ///
    /// É o que faz a prega existir. Uma cortina só tem prega porque o tecido é
    /// mais largo que o trilho: com `gather = 0,65`, os pontos presos ocupam
    /// 65% da largura e sobram 35% de pano para dobrar. Sem isso ela desce
    /// lisa como placa, que é o que a física manda quando não há excesso.
    pub gather: f64,
    /// Atrito contra obstáculo e chão, de 0 a 1.
    ///
    /// Sem ele o pano ESCORREGA: largado sobre uma esfera, ele desliza inteiro
    /// para o chão. Fisicamente correto e inútil — tecido de verdade agarra, e
    /// é o atrito que faz o drapeado existir.
    pub friction: f64,
    pub spheres: Vec<Sphere>,
    /// Chão em y. `None` não tem chão.
    pub floor: Option<f64>,
    pub seed: u64,
    pub color: Srgb,
}

impl Default for Cloth {
    fn default() -> Cloth {
        Cloth {
            width: 1.0,
            depth: 1.0,
            nx: 20,
            nz: 20,
            height: 1.5,
            upright: false,
            pin: Pin::MinX,
            gravity: V3::new(0.0, -9.81, 0.0),
            wind: V3::ZERO,
            gust: 0.0,
            steps: 240,
            relax: 6,
            stiffness: 0.9,
            damping: 0.02,
            gather: 1.0,
            friction: 0.5,
            spheres: Vec::new(),
            floor: None,
            seed: 1,
            color: Srgb::WHITE,
        }
    }
}

/// O que a simulação fez.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClothReport {
    pub particles: usize,
    pub constraints: usize,
    pub steps: usize,
    /// Maior esticada de uma restrição, como fração do repouso.
    ///
    /// Acima de uns 10% o pano está elástico demais e parece borracha: ou
    /// faltam passadas de relaxação, ou a gravidade é grande para o passo.
    ///
    /// **Só das restrições ESTRUTURAIS**, que são as que definem o tecido.
    /// Comprimir não conta: comprimir é dobrar, e pano dobra.
    pub max_stretch: f64,
    /// O estiramento estrutural do percentil 99.
    ///
    /// Este é o número para julgar o tecido: acima de uns 10% ele é elástico
    /// demais de verdade. O máximo pode passar disso numa dobra sem que o pano
    /// esteja errado.
    pub stretch_p99: f64,
    /// Das diagonais, que seguram o cisalhamento.
    pub max_shear: f64,
    /// Das de dobra, que pulam uma partícula. Esta estica bastante num pano
    /// muito dobrado e isso é esperado — por isso ela é reportada à parte.
    pub max_bend: f64,
    /// Quanto o último passo moveu, somado. Perto de zero é pano acomodado.
    pub final_motion: f64,
    /// Passos em que alguma partícula bateu no teto de deslocamento.
    ///
    /// Alguns é normal no começo, quando o pano ainda está caindo. Muitos quer
    /// dizer que as forças são grandes demais para o espaçamento, e o
    /// resultado é o que a trava deixou passar — não o que a física diria.
    pub clamped_steps: usize,
    pub settled: bool,
}

impl ClothReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 100_000.0).round() / 100_000.0;
        json!({
            "kind": "cloth",
            "particles": self.particles,
            "constraints": self.constraints,
            "steps": self.steps,
            "max_stretch": r(self.max_stretch),
            "stretch_p99": r(self.stretch_p99),
            "max_shear": r(self.max_shear),
            "max_bend": r(self.max_bend),
            "final_motion": r(self.final_motion),
            "clamped_steps": self.clamped_steps,
            "settled": self.settled,
            "note": "a BAKED result: the simulation runs here and a still mesh comes out",
        })
    }
}

impl Cloth {
    pub fn hash_into(&self, h: &mut Hasher) {
        let v = |h: &mut Hasher, p: &V3| {
            h.f64(p.x).f64(p.y).f64(p.z);
        };
        h.f64(self.width).f64(self.depth).usize(self.nx).usize(self.nz);
        h.f64(self.height).usize(self.upright as usize);
        // Com uma variante que carrega dado, o enum deixou de poder virar
        // número: a discriminante sozinha perderia o passo do franzido.
        match self.pin {
            Pin::Gathered(n) => {
                h.str("gathered").usize(n);
            }
            outro => {
                h.str(match outro {
                    Pin::MinX => "minx",
                    Pin::MaxX => "maxx",
                    Pin::MinZ => "minz",
                    Pin::MaxZ => "maxz",
                    Pin::CornersMinX => "cantos-x",
                    Pin::CornersMaxZ => "cantos-z",
                    _ => "solto",
                });
            }
        }
        v(h, &self.gravity);
        v(h, &self.wind);
        h.f64(self.gust)
            .usize(self.steps)
            .usize(self.relax)
            .f64(self.stiffness)
            .f64(self.damping)
            .f64(self.friction)
            .f64(self.gather)
            .u64(self.seed);
        h.usize(self.spheres.len());
        for s in &self.spheres {
            v(h, &s.center);
            h.f64(s.radius);
        }
        match self.floor {
            None => {
                h.str("sem-chao");
            }
            Some(y) => {
                h.str("chao").f64(y);
            }
        }
        h.f64(self.color.r).f64(self.color.g).f64(self.color.b);
    }

    pub fn to_json(&self) -> Value {
        json!({
            "size": [self.width, self.depth],
            "grid": [self.nx, self.nz],
            "pin": format!("{:?}", self.pin),
            "steps": self.steps,
            "spheres": self.spheres.len(),
        })
    }

    /// Simula e devolve a malha acomodada.
    pub fn simulate(&self) -> (Mesh, ClothReport) {
        let nx = self.nx.clamp(2, 400);
        let nz = self.nz.clamp(2, 400);
        let n = nx * nz;
        let mut report = ClothReport {
            particles: n,
            steps: self.steps,
            ..Default::default()
        };

        let em = |i: usize, j: usize| -> V3 {
            let u = i as f64 / (nx - 1) as f64 * self.width - self.width * 0.5;
            let v = j as f64 / (nz - 1) as f64 * self.depth;
            if self.upright {
                // O eixo da profundidade desce: a linha j=0 é o alto.
                V3::new(u, self.height - v, 0.0)
            } else {
                V3::new(u, self.height, v - self.depth * 0.5)
            }
        };
        let mut pos: Vec<V3> = (0..n).map(|k| em(k % nx, k / nx)).collect();
        let mut antes = pos.clone();

        // Preso: estas partículas não se movem.
        let mut fixa = vec![false; n];
        for j in 0..nz {
            for i in 0..nx {
                let k = j * nx + i;
                fixa[k] = match self.pin {
                    Pin::None => false,
                    Pin::MinX => i == 0,
                    Pin::MaxX => i == nx - 1,
                    Pin::MinZ => j == 0,
                    Pin::MaxZ => j == nz - 1,
                    Pin::CornersMinX => i == 0 && (j == 0 || j == nz - 1),
                    Pin::CornersMaxZ => j == nz - 1 && (i == 0 || i == nx - 1),
                    Pin::Gathered(passo) => j == 0 && i % passo.max(1) == 0,
                };
            }
        }

        // Comprime a borda presa, DEPOIS de medir as restrições em repouso.
        //
        // A ordem importa: o comprimento de repouso de cada restrição é o do
        // pano esticado, e é o excesso entre esse comprimento e a borda
        // comprimida que vira prega. Comprimir antes mediria o pano já
        // franzido e não sobraria nada.
        let franze = self.gather.clamp(0.05, 1.0);

        // Restrições: estrutural, diagonal e de dobra.
        //
        // Só as estruturais dão um pano que se dobra sobre si como papel
        // amassado; as diagonais seguram o cisalhamento e as de dobra, que
        // pulam uma partícula, impedem vinco de noventa graus.
        let mut restr: Vec<(usize, usize, f64, u8)> = Vec::new();
        // O tipo entra na lista porque a MEDIDA precisa dele: uma restrição
        // de dobra esticada 40% num pano dobrado é esperado; uma estrutural
        // esticada 40% é borracha. Somar as duas numa métrica só esconde qual
        // é qual — e foi o que a primeira versão fez, acusando a bandeira de
        // esticar 230%.
        let liga = |a: usize, b: usize, k: u8, p: &[V3], v: &mut Vec<(usize, usize, f64, u8)>| {
            v.push((a, b, (p[a] - p[b]).length(), k));
        };
        for j in 0..nz {
            for i in 0..nx {
                let k = j * nx + i;
                if i + 1 < nx {
                    liga(k, k + 1, 0, &pos, &mut restr);
                }
                if j + 1 < nz {
                    liga(k, k + nx, 0, &pos, &mut restr);
                }
                if i + 1 < nx && j + 1 < nz {
                    liga(k, k + nx + 1, 1, &pos, &mut restr);
                    liga(k + 1, k + nx, 1, &pos, &mut restr);
                }
                if i + 2 < nx {
                    liga(k, k + 2, 2, &pos, &mut restr);
                }
                if j + 2 < nz {
                    liga(k, k + 2 * nx, 2, &pos, &mut restr);
                }
            }
        }
        report.constraints = restr.len();
        if franze < 1.0 {
            // Comprime o pano INTEIRO, não só os pinos.
            //
            // Mover só os pinos deixava o vizinho livre lá atrás, na largura
            // cheia: a primeira aresta já nascia esticada quatro vezes, e o
            // solucionador passava a simulação toda remendando um rasgo que eu
            // mesmo tinha feito. Comprimindo tudo, nada nasce esticado — o
            // excesso fica guardado nos comprimentos de repouso, que foram
            // medidos antes, e sai como prega.
            //
            // E quebra a simetria: um pano comprimido num plano perfeito não
            // tem por que dobrar para a frente em vez de para trás, então ele
            // fica plano e só comprime — sem prega nenhuma. Tecido real não é
            // plano. A onda de semente abaixo é esse "não é plano", e sem ela
            // a prega só aparecia quando havia vento para escolher o lado.
            let folga = (1.0 - franze) * self.width * 0.12;
            let eixo = if self.upright { 2 } else { 1 };
            for (k, p) in pos.iter_mut().enumerate() {
                p.x *= franze;
                let i = (k % nx) as f64;
                let onda = (i * 1.7 + self.seed as f64 * 0.37).sin()
                    + 0.6 * (i * 4.1 + self.seed as f64 * 0.91).sin();
                p[eixo] += folga * onda * 0.5;
            }
            // Em bloco, não dentro do laço: intercalado, isto é cópia de
            // fatia escrita à mão.
            antes.copy_from_slice(&pos);
        }

        let dt = 1.0 / 60.0;
        // Teto de deslocamento por passo, em fração do espaçamento.
        //
        // A relaxação só conserta erro MENOR que o espaçamento: além disso ela
        // embaralha em vez de resolver. Com vento de 13 m/s² a partícula anda
        // três espaçamentos por passo, e o pano esticou 230% — borracha, não
        // tecido. Oito décimos do espaçamento é o que a relaxação ainda
        // conserta; com o arrasto no lugar, o pano quase nunca chega lá. A trava é o equivalente a uma condição de Courant: ela
        // limita o passo em vez de deixar o usuário descobrir sozinho que
        // havia um limite.
        let espacamento = (self.width / (nx - 1) as f64).min(self.depth / (nz - 1) as f64);
        let teto = espacamento * 0.8;
        let rigidez = self.stiffness.clamp(0.05, 1.0);
        let amortece = 1.0 - self.damping.clamp(0.0, 0.5);
        let mut rng = Rng::stream(self.seed, "cloth");
        // Fase de rajada por partícula, sorteada UMA vez: sortear a cada passo
        // daria ruído branco em vez de vento.
        let fase: Vec<f64> = (0..n).map(|_| rng.range(0.0, std::f64::consts::TAU)).collect();

        // Amarração de longo alcance.
        //
        // A relaxação de restrições transmite tensão UMA aresta por passada:
        // um pano pendurado em duas quinas, com trinta e quatro células de
        // largura, precisaria de trinta e quatro passadas só para a tensão
        // chegar do pino à ponta. Com sete, ele estica como mola — a bandeira
        // esticou 92% mesmo com o teto de deslocamento.
        //
        // A cura conhecida é esta: para cada partícula, a distância até o pino
        // MAIS PRÓXIMO não pode passar do caminho que existe sobre o tecido.
        // É uma restrição só por partícula, e ela torna o pano inextensível na
        // direção que importa sem depender do número de passadas.
        let (pino_de, alcance) = {
            let mut dist = vec![f64::INFINITY; n];
            let mut pino = vec![usize::MAX; n];
            let mut fila: std::collections::VecDeque<usize> = Default::default();
            for k in 0..n {
                if fixa[k] {
                    dist[k] = 0.0;
                    pino[k] = k;
                    fila.push_back(k);
                }
            }
            // Busca em largura pelas arestas estruturais, somando o
            // comprimento de repouso de cada uma.
            while let Some(k) = fila.pop_front() {
                let (i, j) = (k % nx, k / nx);
                let vizinhos = [
                    (i > 0).then(|| k - 1),
                    (i + 1 < nx).then(|| k + 1),
                    (j > 0).then(|| k - nx),
                    (j + 1 < nz).then(|| k + nx),
                ];
                for v in vizinhos.into_iter().flatten() {
                    let passo = (em(v % nx, v / nx) - em(i, j)).length();
                    if dist[k] + passo < dist[v] - 1e-12 {
                        dist[v] = dist[k] + passo;
                        pino[v] = pino[k];
                        fila.push_back(v);
                    }
                }
            }
            (pino, dist)
        };

        let mut ultimo_movimento = 0.0;
        for passo in 0..self.steps {
            let mut travou = false;
            let t = passo as f64 * dt;
            // Verlet: a velocidade está na diferença entre posições.
            for k in 0..n {
                if fixa[k] {
                    continue;
                }
                let mut forca = self.gravity;
                {
                    let r = if self.gust > 0.0 {
                        1.0 + self.gust * (t * 3.1 + fase[k]).sin()
                    } else {
                        1.0
                    };
                    // Arrasto, não empurrão.
                    //
                    // Somar o vento como aceleração constante acelera o pano
                    // para sempre: só o teto de deslocamento o segurava, e ele
                    // travava em um terço dos passos. Vento de verdade empurra
                    // o que está PARADO em relação ao ar e larga o que já o
                    // acompanha, então a força é a diferença de velocidade. O
                    // pano chega à velocidade do ar e fica — sem teto, sem
                    // estiramento.
                    //
                    // Por isso `wind` é velocidade do ar em m/s, não
                    // aceleração: 5 é brisa, 15 é vendaval.
                    //
                    // E o arrasto vale SEMPRE, não só quando venta: ar parado
                    // também resiste. Sem ele o pano cai como pedra, bate no
                    // teto de deslocamento em um terço dos passos e o teto
                    // acaba fazendo o papel do ar — mal, e sem dizer que está
                    // fazendo.
                    let do_ar = self.wind * r;
                    let do_pano = (pos[k] - antes[k]) / dt;
                    forca += (do_ar - do_pano) * ARRASTO;
                }
                let mut velocidade = (pos[k] - antes[k]) * amortece;
                let v = velocidade.length();
                if v > teto {
                    velocidade *= teto / v;
                    travou = true;
                }
                let nova = pos[k] + velocidade + forca * (dt * dt);
                antes[k] = pos[k];
                pos[k] = nova;
            }

            for passada in 0..self.relax.clamp(1, 64) {
                // Alterna o SENTIDO da varredura a cada passada.
                //
                // Resolver sempre na mesma ordem é Gauss-Seidel, e Gauss-Seidel
                // tem viés direcional: a correção de uma restrição já conta na
                // seguinte, então o erro escorre para um lado. Num pano
                // largado no centro de uma esfera isso vira deriva, e ele
                // escorrega inteiro para o chão — com forças perfeitamente
                // simétricas. Alternar cancela o viés entre pares de passadas.
                let ordem: Box<dyn Iterator<Item = &(usize, usize, f64, u8)>> = if passada % 2 == 0 {
                    Box::new(restr.iter())
                } else {
                    Box::new(restr.iter().rev())
                };
                for (a, b, repouso, _) in ordem {
                    let d = pos[*b] - pos[*a];
                    let l = d.length();
                    if l < 1e-12 {
                        continue;
                    }
                    let correcao = d * ((l - repouso) / l * 0.5 * rigidez);
                    let (fa, fb) = (fixa[*a], fixa[*b]);
                    match (fa, fb) {
                        (true, true) => {}
                        (true, false) => pos[*b] -= correcao * 2.0,
                        (false, true) => pos[*a] += correcao * 2.0,
                        (false, false) => {
                            pos[*a] += correcao;
                            pos[*b] -= correcao;
                        }
                    }
                }
                // Amarração de longo alcance, antes das colisões.
                for k in 0..n {
                    if fixa[k] || pino_de[k] == usize::MAX || !alcance[k].is_finite() {
                        continue;
                    }
                    let origem = pos[pino_de[k]];
                    let d = pos[k] - origem;
                    let l = d.length();
                    if l > alcance[k] && l > 1e-12 {
                        pos[k] = origem + d * (alcance[k] / l);
                    }
                }
                // Colisões depois das distâncias: resolver a distância por
                // último empurraria o pano para dentro da esfera de novo.
                let atrito = self.friction.clamp(0.0, 1.0);
                for k in 0..n {
                    if fixa[k] {
                        continue;
                    }
                    // Atrito em Verlet: puxar `antes` na direção de `pos`
                    // reduz a velocidade, porque a velocidade É a diferença
                    // entre os dois. Só a parte TANGENCIAL — frear também a
                    // normal faria o pano grudar sem poder assentar.
                    let mut encostou: Option<V3> = None;
                    for s in &self.spheres {
                        let d = pos[k] - s.center;
                        let l = d.length();
                        if l < s.radius && l > 1e-12 {
                            // Um fio de folga: projetar EXATAMENTE no raio
                            // deixa pano e esfera coplanares, e os dois brigam
                            // pelo pixel. Aparece como salpico da cor de baixo.
                            pos[k] = s.center + d * ((s.radius * 1.004 + 1e-4) / l);
                            encostou = Some(d / l);
                        }
                    }
                    if let Some(y) = self.floor {
                        if pos[k].y < y {
                            pos[k].y = y + 1e-4;
                            encostou = Some(V3::Y);
                        }
                    }
                    if let (Some(nrm), true) = (encostou, atrito > 0.0) {
                        // Atrito de POSIÇÃO, não só de velocidade.
                        //
                        // Frear a velocidade não segura o pano: o que o
                        // escorrega não é inércia, é o próprio solucionador de
                        // restrições. Uma folha plana forçada sobre uma esfera
                        // precisa esticar, e a relaxação alivia o estiramento
                        // deslizando a folha morro abaixo. Com 700 passos a
                        // bola acaba nua.
                        //
                        // Desfazer parte do deslocamento TANGENCIAL enquanto há
                        // contato é o que tecido faz contra a superfície. E
                        // como a velocidade em Verlet é a diferença de
                        // posições, isto também a reduz — um gesto, dois
                        // efeitos.
                        let v = pos[k] - antes[k];
                        let tangencial = v - nrm * v.dot(nrm);
                        pos[k] -= tangencial * atrito;
                    }
                }
            }

            if travou {
                report.clamped_steps += 1;
            }
            ultimo_movimento = (0..n)
                .filter(|k| !fixa[*k])
                .map(|k| (pos[k] - antes[k]).length())
                .sum::<f64>();
        }
        report.final_motion = ultimo_movimento;
        report.settled = ultimo_movimento < n as f64 * 1e-4;
        let mut estruturais: Vec<f64> = Vec::new();
        for (a, b, repouso, tipo) in &restr {
            if *repouso > 1e-12 {
                let l = (pos[*b] - pos[*a]).length();
                // Só ESTICAR conta: comprimir é dobrar, e pano dobra.
                let e = ((l - repouso) / repouso).max(0.0);
                match tipo {
                    0 => {
                        report.max_stretch = report.max_stretch.max(e);
                        estruturais.push(e);
                    }
                    1 => report.max_shear = report.max_shear.max(e),
                    _ => report.max_bend = report.max_bend.max(e),
                }
            }
        }
        // O máximo sozinho julga o pano por uma aresta.
        //
        // Franzir é comprimir, e um pano comprimido FLAMBA: a dobra concentra
        // tensão em poucas arestas. Uma delas esticada 50% num tecido de mil e
        // quinhentas não é borracha, é a dobra. O percentil diz como está o
        // tecido; o máximo diz onde está o pior ponto. Os dois juntos, não um.
        if !estruturais.is_empty() {
            estruturais.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let i = ((estruturais.len() as f64 * 0.99).ceil() as usize)
                .saturating_sub(1)
                .min(estruturais.len() - 1);
            report.stretch_p99 = estruturais[i];
        }

        // Malha com normais da própria grade.
        let mut b = Builder::new();
        let mut ids = vec![0u32; n];
        for j in 0..nz {
            for i in 0..nx {
                let k = j * nx + i;
                let dx = pos[j * nx + (i + 1).min(nx - 1)] - pos[j * nx + i.saturating_sub(1)];
                let dz = pos[(j + 1).min(nz - 1) * nx + i] - pos[j.saturating_sub(1) * nx + i];
                let nrm = dz.cross(dx).normalize_or_zero();
                ids[k] = b.vertex(
                    pos[k],
                    if nrm == V3::ZERO { V3::Y } else { nrm },
                    V2::new(i as f64 / (nx - 1) as f64, j as f64 / (nz - 1) as f64),
                    self.color,
                );
            }
        }
        for j in 0..nz - 1 {
            for i in 0..nx - 1 {
                let (a, bb) = (ids[j * nx + i], ids[j * nx + i + 1]);
                let (c, d) = (ids[(j + 1) * nx + i], ids[(j + 1) * nx + i + 1]);
                b.triangle(a, c, bb);
                b.triangle(bb, c, d);
            }
        }
        (b.build(), report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pano preso numa borda tem de CAIR: a borda fica onde estava e o resto
    /// desce. É o teste mais simples que separa pano de plano.
    #[test]
    fn a_pinned_cloth_hangs_from_its_edge() {
        let c = Cloth {
            width: 1.0,
            depth: 1.0,
            nx: 12,
            nz: 12,
            height: 2.0,
            pin: Pin::MinX,
            steps: 200,
            ..Default::default()
        };
        let (m, r) = c.simulate();
        assert_eq!(r.particles, 144);
        let b = m.bounds().unwrap();
        // A borda presa continua em y = 2.
        assert!((b.max.y - 2.0).abs() < 1e-6, "{b:?}");
        // E a ponta solta desceu bastante.
        assert!(b.min.y < 1.2, "o pano não caiu: {b:?}");
    }

    /// Mesma semente e mesmas condições, mesma malha. Sem isso o cache mente.
    #[test]
    fn the_same_cloth_settles_the_same_way() {
        let c = Cloth {
            nx: 10,
            nz: 10,
            steps: 120,
            wind: V3::new(2.0, 0.0, 0.5),
            gust: 0.4,
            seed: 5,
            ..Default::default()
        };
        assert_eq!(c.simulate().0.hash(), c.simulate().0.hash());
        let outra = Cloth { seed: 6, ..c.clone() };
        assert_ne!(c.simulate().0.hash(), outra.simulate().0.hash());
    }

    /// O pano não pode virar borracha. Acima de uns 10% de esticada ele
    /// deixou de parecer tecido, e o relatório tem de denunciar.
    #[test]
    fn the_constraints_keep_the_cloth_from_stretching_like_rubber() {
        let c = Cloth {
            nx: 16,
            nz: 16,
            steps: 300,
            relax: 8,
            stiffness: 1.0,
            ..Default::default()
        };
        let (_, r) = c.simulate();
        assert!(r.max_stretch < 0.1, "esticou {:.3}", r.max_stretch);
    }

    /// Esfera é obstáculo: o pano cai EM CIMA dela, não através.
    #[test]
    fn the_cloth_drapes_over_a_sphere_instead_of_through_it() {
        let esfera = Sphere {
            center: V3::new(0.0, 0.5, 0.0),
            radius: 0.45,
        };
        let c = Cloth {
            width: 1.6,
            depth: 1.6,
            nx: 24,
            nz: 24,
            height: 1.2,
            pin: Pin::None,
            floor: Some(0.0),
            spheres: vec![esfera],
            steps: 700,
            ..Default::default()
        };
        let (m, r) = c.simulate();
        let mut dentro = 0;
        for i in 0..m.vertex_count() {
            if (m.vertex(i) - esfera.center).length() < esfera.radius - 1e-6 {
                dentro += 1;
            }
        }
        assert_eq!(dentro, 0, "{dentro} vértices atravessaram a esfera");
        // E o pano POUSOU nela: o topo fica na altura do polo, com a folga de
        // uma dobra. Exigir o polo exato seria exigir um pano sem espessura
        // aparente, que pano não tem.
        let b = m.bounds().unwrap();
        let polo = esfera.center.y + esfera.radius;
        assert!(
            (b.max.y - polo).abs() < 0.12,
            "o pano não pousou na esfera: topo {} contra polo {polo}",
            b.max.y
        );
        assert!(b.min.y >= -1e-9, "atravessou o chão: {b:?}");
        // E ele desceu até o chão dos dois lados: 1,9 m de pano sobre uma
        // esfera de 0,9 de diâmetro sobra.
        assert!(b.min.y < 0.02, "o pano não chegou ao chão: {b:?}");
        assert!(r.max_stretch < 0.12, "esticou {:.3}", r.max_stretch);
    }

    /// Vento empurra. Sem vento o pano cai reto; com vento ele sai de baixo
    /// da borda presa.
    #[test]
    fn wind_pushes_the_cloth_sideways() {
        let base = Cloth {
            width: 1.2,
            depth: 0.8,
            nx: 14,
            nz: 10,
            height: 2.0,
            pin: Pin::CornersMinX,
            steps: 300,
            ..Default::default()
        };
        let parado = base.simulate().0.bounds().unwrap();
        let ventando = Cloth {
            wind: V3::new(0.0, 0.0, 14.0),
            ..base
        }
        .simulate()
        .0
        .bounds()
        .unwrap();
        assert!(
            ventando.max.z > parado.max.z + 0.1,
            "o vento não empurrou: {} contra {}",
            ventando.max.z,
            parado.max.z
        );
    }
    #[test]
    fn an_upright_cloth_hangs_in_a_plane_instead_of_lying_flat() {
        // Deitado, prender uma borda dá toalha. O pano em pé tem que ocupar
        // altura, não profundidade — era o que faltava para existir cortina.
        let em_pe = Cloth {
            width: 1.0,
            depth: 1.2,
            nx: 16,
            nz: 18,
            height: 2.0,
            upright: true,
            pin: Pin::MinZ,
            steps: 200,
            ..Default::default()
        };
        let (m, _) = em_pe.simulate();
        let b = m.bounds().unwrap();
        let altura = b.max.y - b.min.y;
        let fundo = b.max.z - b.min.z;
        assert!(
            altura > 1.0,
            "o pano em pé não ocupou altura: {altura:.3} m"
        );
        assert!(
            fundo < altura * 0.5,
            "o pano em pé ficou gordo em z ({fundo:.3}) para {altura:.3} de altura"
        );
    }

    #[test]
    fn gathering_the_top_edge_is_what_makes_folds() {
        // Prega não vem de parâmetro de rigidez: vem de haver mais tecido que
        // trilho. Sem franzir, a mesma cortina desce lisa como placa.
        let base = Cloth {
            width: 1.4,
            depth: 1.6,
            nx: 28,
            nz: 24,
            height: 2.2,
            upright: true,
            pin: Pin::Gathered(4),
            steps: 320,
            relax: 12,
            ..Default::default()
        };
        let lisa = Cloth {
            gather: 1.0,
            ..base.clone()
        };
        let franzida = Cloth {
            gather: 0.7,
            ..base
        };
        let fundo = |c: Cloth| {
            let (m, _) = c.simulate();
            let b = m.bounds().unwrap();
            b.max.z - b.min.z
        };
        let (a, b) = (fundo(lisa), fundo(franzida));
        assert!(
            b > a * 2.0,
            "franzir não criou prega: lisa ocupa {a:.4} em z, franzida {b:.4}"
        );
    }

    #[test]
    fn a_long_hanging_cloth_does_not_stretch_like_a_spring() {
        // A relaxação transmite tensão uma aresta por passada: num pano de
        // quarenta células, com doze passadas, a tensão nem chega à ponta e o
        // pano estica como mola. A amarração de longo alcance é o que o
        // segura, e é ela que este teste cobra.
        let c = Cloth {
            width: 0.9,
            depth: 2.4,
            nx: 14,
            nz: 40,
            height: 3.0,
            upright: true,
            pin: Pin::MinZ,
            steps: 400,
            relax: 10,
            ..Default::default()
        };
        let (_, r) = c.simulate();
        assert!(
            r.stretch_p99 < 0.1,
            "o pano esticou como mola: p99 {:.3}",
            r.stretch_p99
        );
        // E o comprimento ficou perto do que o tecido tem: um pano de 2,4 m
        // pendurado não pode medir três.
        assert!(
            r.max_stretch < 0.25,
            "pior aresta esticou {:.3}",
            r.max_stretch
        );
    }
}
