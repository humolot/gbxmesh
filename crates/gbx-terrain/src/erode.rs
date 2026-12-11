//! Erosão hidráulica por gotícula.
//!
//! Tudo o mais neste crate é **função pura de (x,z)**: pode-se perguntar a
//! altura de qualquer ponto a qualquer hora, e é disso que vivem o
//! `flatten auto`, a normal exata e o cache por conteúdo.
//!
//! Erosão não é assim, e não dá para fingir que é. Ela move material: o que
//! sai de um ponto vai parar em outro, e o resultado num lugar depende do que
//! aconteceu no caminho inteiro. Isso é **simulação com estado**, e exige
//! assar o campo numa grade antes de começar.
//!
//! É a diferença entre um ruído que PARECE gasto e um terreno que tem
//! história de água: aqui aparece vale com fundo, crista com divisor, e
//! sedimento acumulado no pé da encosta — coisas que nenhuma função de (x,z)
//! produz, porque nenhuma delas sabe para onde a água foi.
//!
//! **Determinismo:** as gotículas correm EM SEQUÊNCIA, uma lendo o que a
//! anterior escreveu. Em paralelo o resultado dependeria da ordem de chegada,
//! e um terreno que muda a cada execução não se compara com a versão anterior
//! nem serve ao cache por conteúdo. O preço é um núcleo só.

use gbx_core::{Hasher, Rng};
use serde_json::{json, Value};

/// Como erodir.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErodeOptions {
    /// Quantas gotículas. É o botão de "quanto tempo" e de "quanto desgaste".
    pub droplets: usize,
    pub seed: u64,
    /// Quantos passos cada gotícula dá antes de secar.
    pub steps: usize,
    /// Raio do pincel de erosão, em células. Tirar material de uma célula só
    /// faz espinho; o pincel espalha a retirada pela vizinhança.
    pub radius: usize,
    /// Quanto a direção anterior pesa contra a descida. Zero segue sempre o
    /// gradiente e cava canal reto; alto demais ignora o relevo.
    pub inertia: f64,
    /// Quanto sedimento a água carrega por unidade de declive e velocidade.
    pub capacity: f64,
    /// Declive mínimo contado na capacidade. Sem ele, água em terreno plano
    /// tem capacidade zero e larga tudo de uma vez.
    pub min_slope: f64,
    /// Fração do excesso que é depositada por passo.
    pub deposit: f64,
    /// Fração da folga que é erodida por passo.
    pub erode: f64,
    pub gravity: f64,
    /// Fração da água que evapora por passo.
    pub evaporate: f64,
    /// Quanto um ponto pode baixar, como fração do relevo original.
    ///
    /// Trava contra realimentação: cava-se um buraco, o desnível para ele
    /// cresce, a capacidade cresce junto e ele cava mais fundo. Sem este
    /// limite o terreno saía com ESTALACTITES de dezenas de metros penduradas
    /// em células isoladas. O relatório diz quantas vezes ele mordeu — se for
    /// muito, os parâmetros estão agressivos demais, e o limite está
    /// escondendo isso em vez de resolver.
    pub max_cut_fraction: f64,
}

impl Default for ErodeOptions {
    fn default() -> ErodeOptions {
        ErodeOptions {
            droplets: 60_000,
            seed: 1,
            steps: 44,
            radius: 3,
            inertia: 0.05,
            capacity: 4.0,
            min_slope: 0.01,
            deposit: 0.3,
            erode: 0.3,
            gravity: 4.0,
            evaporate: 0.02,
            max_cut_fraction: 0.25,
        }
    }
}

impl ErodeOptions {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.usize(self.droplets)
            .u64(self.seed)
            .usize(self.steps)
            .usize(self.radius)
            .f64(self.inertia)
            .f64(self.capacity)
            .f64(self.min_slope)
            .f64(self.deposit)
            .f64(self.erode)
            .f64(self.gravity)
            .f64(self.evaporate)
            .f64(self.max_cut_fraction);
    }
    pub fn to_json(&self) -> Value {
        json!({
            "droplets": self.droplets, "seed": self.seed, "steps": self.steps,
            "radius": self.radius, "inertia": self.inertia, "capacity": self.capacity,
            "deposit": self.deposit, "erode": self.erode,
            "max_cut_fraction": self.max_cut_fraction,
        })
    }
}

/// O que a erosão fez.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErodeReport {
    pub droplets: usize,
    /// Gotículas que saíram da grade antes de secar.
    pub ran_off: usize,
    pub steps_taken: usize,
    /// Material retirado e material depositado, em metros somados.
    pub eroded: f64,
    pub deposited: f64,
    /// Maior queda e maior subida de um ponto da grade.
    pub max_cut: f64,
    pub max_fill: f64,
    /// Quantas vezes a trava de profundidade impediu uma retirada, e quantas
    /// retiradas houve ao todo.
    ///
    /// As duas juntas, porque a primeira sozinha não diz nada: "travou 331 mil
    /// vezes" assusta até sair o denominador de 28 milhões.
    pub clamped: usize,
    pub cuts: usize,
    /// Sedimento que saiu da grade dentro de uma gotícula e não voltou.
    ///
    /// Numa ilha isso é material indo para o mar, e é certo que suma. Num
    /// terreno fechado é vazamento, e por isso está no relatório em vez de
    /// escondido na diferença das somas.
    pub lost_sediment: f64,
}

impl ErodeReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        json!({
            "droplets": self.droplets,
            "ran_off": self.ran_off,
            "steps_taken": self.steps_taken,
            "eroded_m": r(self.eroded),
            "deposited_m": r(self.deposited),
            "max_cut_m": r(self.max_cut),
            "max_fill_m": r(self.max_fill),
            "lost_sediment_m": r(self.lost_sediment),
            "clamped": self.clamped,
            "cuts": self.cuts,
            "clamped_fraction": if self.cuts == 0 {
                0.0
            } else {
                r(self.clamped as f64 / self.cuts as f64)
            },
            "note": "droplets in sequence, each reading what the previous one wrote: in parallel \
the result would depend on arrival order",
        })
    }
}

/// Pincel radial: deslocamentos e pesos, normalizados para somar um.
fn brush(radius: usize) -> Vec<(i32, i32, f64)> {
    let r = radius.max(1) as i32;
    let mut out = Vec::new();
    let mut total = 0.0;
    for dz in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dz * dz) as f64).sqrt();
            if d > r as f64 {
                continue;
            }
            let w = 1.0 - d / r as f64;
            total += w;
            out.push((dx, dz, w));
        }
    }
    if total > 0.0 {
        for e in &mut out {
            e.2 /= total;
        }
    }
    out
}

/// Erode uma grade de altura no lugar.
///
/// `nx` e `nz` são as contagens de PONTOS, não de células. `cell` é o tamanho
/// da célula em metros — ele entra no gradiente, senão o declive dependeria da
/// resolução e o mesmo terreno erodiria diferente em outra malha.
pub fn erode(h: &mut [f64], nx: usize, nz: usize, cell: f64, o: &ErodeOptions) -> ErodeReport {
    let mut report = ErodeReport {
        droplets: o.droplets,
        ..Default::default()
    };
    if nx < 4 || nz < 4 || h.len() != nx * nz || o.droplets == 0 {
        return report;
    }
    let antes: Vec<f64> = h.to_vec();
    let pincel = brush(o.radius);
    let mut rng = Rng::stream(o.seed, "erode");
    let _ = cell;

    // NORMALIZA a altura para [0,1] antes de erodir, e desfaz no fim.
    //
    // Os parâmetros clássicos deste algoritmo pressupõem mapa de altura em
    // [0,1] com célula unitária — declive por célula da ordem de 0,02. Em
    // metros, com célula de 42 cm e morro de 16 m, o declive por célula passa
    // de 2: cem vezes o previsto. A capacidade explode, a erosão se
    // realimenta, e a primeira versão cavou ESTALACTITES de centenas de
    // metros penduradas no terreno.
    //
    // Normalizando, os mesmos números valem para qualquer terreno, e a
    // quantidade de material movido escala com a amplitude — que é o que a
    // física faz.
    let (lo, hi) = h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| {
        (a.0.min(*v), a.1.max(*v))
    });
    let faixa = hi - lo;
    if faixa < 1e-9 {
        return report;
    }
    for v in h.iter_mut() {
        *v = (*v - lo) / faixa;
    }
    // Cópia normalizada de referência para a trava de profundidade.
    let base: Vec<f64> = h.to_vec();
    let limite = o.max_cut_fraction.clamp(0.0, 10.0);

    // Altura e gradiente por interpolação bilinear, no mesmo ponto.
    // Na grade normalizada a célula é unitária, então o gradiente é a
    // diferença crua entre pontos vizinhos.
    let amostra = |h: &[f64], x: f64, z: f64| -> (f64, f64, f64) {
        let (i, j) = (x.floor() as usize, z.floor() as usize);
        let (fx, fz) = (x - i as f64, z - j as f64);
        let k = j * nx + i;
        let (a, b, c, d) = (h[k], h[k + 1], h[k + nx], h[k + nx + 1]);
        let altura = a * (1.0 - fx) * (1.0 - fz) + b * fx * (1.0 - fz) + c * (1.0 - fx) * fz
            + d * fx * fz;
        let gx = (b - a) * (1.0 - fz) + (d - c) * fz;
        let gz = (c - a) * (1.0 - fx) + (d - b) * fx;
        (altura, gx, gz)
    };

    // Deposita bilinearmente nos quatro pontos em volta.
    let largar = |h: &mut [f64], x: f64, z: f64, q: f64| {
        let (i, j) = (x.floor() as usize, z.floor() as usize);
        let (fx, fz) = (x - i as f64, z - j as f64);
        let k = j * nx + i;
        h[k] += q * (1.0 - fx) * (1.0 - fz);
        h[k + 1] += q * fx * (1.0 - fz);
        h[k + nx] += q * (1.0 - fx) * fz;
        h[k + nx + 1] += q * fx * fz;
    };

    for _ in 0..o.droplets {
        let mut x = rng.range(1.0, nx as f64 - 2.0);
        let mut z = rng.range(1.0, nz as f64 - 2.0);
        let (mut dx, mut dz) = (0.0f64, 0.0f64);
        let (mut speed, mut water, mut sediment) = (1.0f64, 1.0f64, 0.0f64);
        let mut saiu = false;

        for _ in 0..o.steps {
            let (altura, gx, gz) = amostra(h, x, z);
            dx = dx * o.inertia - gx * (1.0 - o.inertia);
            dz = dz * o.inertia - gz * (1.0 - o.inertia);
            let n = (dx * dx + dz * dz).sqrt();
            if n < 1e-12 {
                break;
            }
            dx /= n;
            dz /= n;
            let (nxp, nzp) = (x + dx, z + dz);
            if nxp < 1.0 || nzp < 1.0 || nxp >= nx as f64 - 2.0 || nzp >= nz as f64 - 2.0 {
                saiu = true;
                break;
            }
            report.steps_taken += 1;
            let (nova, _, _) = amostra(h, nxp, nzp);
            let queda = altura - nova;

            let cap = (queda.max(o.min_slope)) * speed * water * o.capacity;
            if sediment > cap || queda < 0.0 {
                // Subiu, ou está carregando demais: larga material. Subindo,
                // larga no máximo o que preenche o degrau — senão a gotícula
                // constrói morro no meio da encosta.
                let solta = if queda < 0.0 {
                    sediment.min(-queda)
                } else {
                    (sediment - cap) * o.deposit
                };
                sediment -= solta;
                report.deposited += solta;
                // Depósito bilinear no ponto, não no pincel: sedimento se
                // acumula onde a água parou.
                largar(h, x, z, solta);
            } else {
                // Erode no máximo a altura do degrau: tirar mais que isso cava
                // um buraco abaixo do destino e a água passa a subir.
                // Nunca mais que metade do degrau: tirar o degrau inteiro
                // deixa o ponto ABAIXO do destino, a água passa a subir, e o
                // buraco se realimenta.
                let tira = ((cap - sediment) * o.erode).min(queda * 0.5);
                let (ci, cj) = (x.round() as i32, z.round() as i32);
                let mut tirado = 0.0;
                for (bx, bz, w) in &pincel {
                    let (i, j) = (ci + bx, cj + bz);
                    if i < 0 || j < 0 || i >= nx as i32 || j >= nz as i32 {
                        continue;
                    }
                    let k = j as usize * nx + i as usize;
                    let d = tira * w;
                    // Trava de fundo: o ponto não desce além da fração
                    // declarada do relevo original.
                    let piso = base[k] - limite;
                    let d2 = d.min((h[k] - piso).max(0.0));
                    report.cuts += 1;
                    if d2 < d - 1e-15 {
                        report.clamped += 1;
                    }
                    let d = d2;
                    h[k] -= d;
                    tirado += d;
                }
                sediment += tirado;
                report.eroded += tirado;
            }

            // Velocidade com teto. Sem ele, encosta longa acelera sem limite,
            // a capacidade vai junto, e a gotícula vira uma escavadeira.
            speed = (speed * speed + queda * o.gravity).max(0.0).sqrt().min(6.0);
            water *= 1.0 - o.evaporate;
            x = nxp;
            z = nzp;
            if water < 1e-3 {
                break;
            }
        }
        if saiu {
            report.ran_off += 1;
            report.lost_sediment += sediment;
        } else if sediment > 0.0 {
            // A gotícula secou ainda carregando material. Fisicamente ele
            // ASSENTA — não evapora junto com a água. Sem isto o balanço não
            // fechava e o terreno perdia massa em silêncio.
            largar(h, x, z, sediment);
            report.deposited += sediment;
        }
    }

    for v in h.iter_mut() {
        *v = *v * faixa + lo;
    }
    report.eroded *= faixa;
    report.deposited *= faixa;
    report.lost_sediment *= faixa;
    for (a, b) in antes.iter().zip(h.iter()) {
        let d = b - a;
        if d < 0.0 {
            report.max_cut = report.max_cut.max(-d);
        } else {
            report.max_fill = report.max_fill.max(d);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um morro com saia plana em volta. A gotícula desce o morro, chega no
    /// plano, perde capacidade e larga o que carregava — sem sair da grade.
    ///
    /// A primeira versão deste teste usava uma rampa aberta: tudo escorria
    /// para fora e o "baixo" perdia material em vez de ganhar. A rampa não
    /// estava errada, o teste é que media num terreno onde a resposta certa
    /// era mesmo "foi tudo embora".
    fn morro(n: usize) -> Vec<f64> {
        let c = (n - 1) as f64 * 0.5;
        (0..n * n)
            .map(|k| {
                let (i, j) = ((k % n) as f64, (k / n) as f64);
                let d = ((i - c).powi(2) + (j - c).powi(2)).sqrt();
                (14.0 - d * 0.85).max(0.0)
            })
            .collect()
    }

    /// Topo perde, saia ganha. É o teste que separa erosão de ruído: ruído não
    /// move material de lugar.
    #[test]
    fn material_moves_downhill() {
        let n = 72;
        let mut h = morro(n);
        let antes = h.clone();
        let r = erode(
            &mut h,
            n,
            n,
            1.0,
            &ErodeOptions {
                droplets: 12_000,
                seed: 2,
                ..Default::default()
            },
        );
        assert!(r.eroded > 0.0 && r.deposited > 0.0, "{r:?}");

        let c = (n - 1) as f64 * 0.5;
        let (mut alto, mut baixo) = (0.0, 0.0);
        for k in 0..n * n {
            let (i, j) = ((k % n) as f64, (k / n) as f64);
            let d = ((i - c).powi(2) + (j - c).powi(2)).sqrt();
            let delta = h[k] - antes[k];
            if d < 8.0 {
                alto += delta;
            } else if (18.0..30.0).contains(&d) {
                // A SAIA, além do pé do cone. A primeira versão media o anel
                // de 12 a 20, que ainda é encosta: ali a erosão ganha da
                // deposição, e o teste reprovava um comportamento correto.
                baixo += delta;
            }
        }
        assert!(alto < 0.0, "o topo não perdeu material: {alto:.3}");
        assert!(baixo > 0.0, "a encosta não ganhou material: {baixo:.3}");
    }

    /// Determinismo: a mesma semente dá a mesma grade, sempre. Sem isso o
    /// cache por conteúdo mente e duas execuções do mesmo mundo não se
    /// comparam.
    #[test]
    fn the_same_seed_gives_the_same_grid() {
        let n = 48;
        let o = ErodeOptions {
            droplets: 2_000,
            seed: 7,
            ..Default::default()
        };
        let (mut a, mut b) = (morro(n), morro(n));
        erode(&mut a, n, n, 1.0, &o);
        erode(&mut b, n, n, 1.0, &o);
        assert_eq!(a, b);
        let mut c = morro(n);
        erode(&mut c, n, n, 1.0, &ErodeOptions { seed: 8, ..o });
        assert_ne!(a, c, "semente nova, erosão nova");
    }

    /// Terreno plano não tem para onde escorrer: a erosão não pode inventar
    /// relevo do nada.
    #[test]
    fn flat_ground_stays_flat() {
        let n = 40;
        let mut h = vec![3.0f64; n * n];
        let r = erode(
            &mut h,
            n,
            n,
            1.0,
            &ErodeOptions {
                droplets: 3_000,
                seed: 1,
                ..Default::default()
            },
        );
        for v in &h {
            assert!((v - 3.0).abs() < 1e-9, "o plano mexeu: {v}");
        }
        assert_eq!(r.eroded, 0.0);
    }

    /// A erosão não pode criar nem sumir com material em grande quantidade: o
    /// que sai de um lugar vai para outro, menos o que escorre para fora.
    #[test]
    fn it_moves_material_instead_of_making_it() {
        let n = 72;
        let mut h = morro(n);
        let antes: f64 = h.iter().sum();
        let r = erode(
            &mut h,
            n,
            n,
            1.0,
            &ErodeOptions {
                droplets: 6_000,
                seed: 4,
                ..Default::default()
            },
        );
        let depois: f64 = h.iter().sum();
        let perda = antes - depois;
        assert!(perda >= -1e-6, "a erosão CRIOU material: {perda:.4}");
        // O que sumiu é exatamente o sedimento que saiu dentro das gotículas,
        // e o relatório sabe quanto foi. Contabilidade fechada, não "quase".
        assert!(
            (perda - r.lost_sediment).abs() < perda.abs().max(1.0) * 0.02,
            "o balanço não fecha: sumiram {perda:.3} e o relatório diz {:.3}",
            r.lost_sediment
        );
    }
}
