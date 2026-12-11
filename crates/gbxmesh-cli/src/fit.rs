//! Ajusta as proporções de um corpo contra silhuetas de referência.
//!
//! O que isto é: uma busca. O motor gera um corpo, desenha a silhueta dele nas
//! mesmas vistas das referências, mede a sobreposição e mexe num número de
//! cada vez. Não há modelo treinado, não há inferência de forma a partir de
//! foto — e é por isso que ele acerta largura e altura e não acerta nada que a
//! silhueta não mostre.
//!
//! O que a silhueta não mostra, e o relatório diz: profundidade onde as duas
//! vistas não a cobrem, qualquer detalhe menor que a resolução da máscara, e
//! absolutamente tudo sobre cor.

use anyhow::Result;
use gbx_body::{Body, Proportions};
use serde_json::{json, Value};

/// Um parâmetro ajustável, com o nome que ele tem na linguagem.
struct Knob {
    nome: &'static str,
    ler: fn(&Proportions) -> f64,
    escrever: fn(&mut Proportions, f64),
    min: f64,
    max: f64,
}

const KNOBS: &[Knob] = &[
    Knob { nome: "head", ler: |p| p.head, escrever: |p, v| p.head = v, min: 0.5, max: 2.5 },
    Knob { nome: "neck", ler: |p| p.neck, escrever: |p, v| p.neck = v, min: 0.5, max: 2.0 },
    Knob { nome: "shoulders", ler: |p| p.shoulders, escrever: |p, v| p.shoulders = v, min: 0.5, max: 2.0 },
    Knob { nome: "chest", ler: |p| p.chest, escrever: |p, v| p.chest = v, min: 0.5, max: 2.0 },
    Knob { nome: "waist", ler: |p| p.waist, escrever: |p, v| p.waist = v, min: 0.4, max: 2.2 },
    Knob { nome: "hips", ler: |p| p.hips, escrever: |p, v| p.hips = v, min: 0.5, max: 2.0 },
    Knob { nome: "arm", ler: |p| p.arm, escrever: |p, v| p.arm = v, min: 0.4, max: 2.2 },
    Knob { nome: "leg", ler: |p| p.leg, escrever: |p, v| p.leg = v, min: 0.4, max: 2.2 },
    Knob { nome: "depth", ler: |p| p.depth, escrever: |p, v| p.depth = v, min: 0.3, max: 1.4 },
];

/// Quão bem um corpo cobre as referências.
///
/// A média sozinha deixa uma vista ruim passar escondida atrás de uma boa, e é
/// exatamente o caso de frente certa com perfil errado. A pior entra com peso,
/// e o resultado é um corpo que serve nas duas vistas em vez de brilhar numa.
fn nota(set: &gbx_ref::ReferenceSet, corpo: &Body, size: usize) -> Result<(f64, f64, f64)> {
    Ok(critica(set, corpo, size)?.0)
}

fn critica(
    set: &gbx_ref::ReferenceSet,
    corpo: &Body,
    size: usize,
) -> Result<((f64, f64, f64), Vec<Value>)> {
    let (mesh, _) = corpo.build();
    let r = set
        .critic(&mesh, size)
        .map_err(|e| anyhow::anyhow!("the critique failed: {e}"))?
        .0;
    let vistas = r
        .views
        .iter()
        .map(|v| {
            json!({
                "view": v.label,
                "iou": r4(v.iou),
                "missing": r4(v.missing),
                "extra": r4(v.extra),
            })
        })
        .collect();
    Ok((
        (
            r.mean_iou * 0.6 + r.worst_iou * 0.4,
            r.mean_iou,
            r.worst_iou,
        ),
        vistas,
    ))
}

pub struct FitOptions {
    pub rounds: usize,
    pub size: usize,
    pub step: f64,
    /// Ajusta também a altura. Fora quando o autor a declarou e confia nela.
    pub fit_height: bool,
}

/// Busca as proporções que melhor cobrem as referências.
pub fn fit(set: &gbx_ref::ReferenceSet, base: &Body, o: &FitOptions) -> Result<(Body, Value)> {
    let mut melhor = base.clone();
    let (mut score, mut media, mut pior) = nota(set, &melhor, o.size)?;
    let inicial = json!({ "mean_iou": r4(media), "worst_iou": r4(pior) });
    let mut avaliacoes = 1usize;
    let mut passos = Vec::new();

    for rodada in 0..o.rounds.max(1) {
        // Passo que encolhe ENTRE rodadas, e cada rodada insiste no mesmo
        // passo enquanto estiver ganhando.
        //
        // A primeira versão encolhia a cada rodada, ganhando ou não. Com
        // parâmetros correlacionados — ombro e peito, que trocam largura
        // entre si — um passo só não chega ao fundo do vale, e o passo
        // seguinte já é pequeno demais para sair. Num alvo que o motor mesmo
        // gerou, ombro parou em 1,12 contra 1,32 e peito em 0,99 contra 1,22,
        // com sobreposição de 0,95 e sensibilidade ALTA nos dois: não era
        // parâmetro cego, era ótimo local.
        let passo = o.step * 0.5_f64.powi(rodada as i32);
        let mut mudou_na_rodada = false;
        let mut mudou = true;
        let mut voltas = 0usize;
        while mudou && voltas < 24 {
            mudou = false;
            voltas += 1;

        for k in KNOBS {
            for sinal in [1.0, -1.0] {
                let atual = (k.ler)(&melhor.proportions);
                let novo = (atual + passo * sinal).clamp(k.min, k.max);
                if (novo - atual).abs() < 1e-9 {
                    continue;
                }
                let mut tentativa = melhor.clone();
                (k.escrever)(&mut tentativa.proportions, novo);
                let (s, m, w) = nota(set, &tentativa, o.size)?;
                avaliacoes += 1;
                if s > score + 1e-6 {
                    passos.push(json!({
                        "round": rodada,
                        "knob": k.nome,
                        "from": r4(atual),
                        "to": r4(novo),
                        "mean_iou": r4(m),
                    }));
                    melhor = tentativa;
                    score = s;
                    media = m;
                    pior = w;
                    mudou = true;
                    mudou_na_rodada = true;
                }
            }
        }

        if o.fit_height {
            for sinal in [1.0, -1.0] {
                let atual = melhor.proportions.height;
                let novo = (atual * (1.0 + passo * 0.25 * sinal)).clamp(0.2, 20.0);
                let mut tentativa = melhor.clone();
                tentativa.proportions.height = novo;
                let (s, m, w) = nota(set, &tentativa, o.size)?;
                avaliacoes += 1;
                if s > score + 1e-6 {
                    passos.push(json!({
                        "round": rodada, "knob": "h",
                        "from": r4(atual), "to": r4(novo), "mean_iou": r4(m),
                    }));
                    melhor = tentativa;
                    score = s;
                    media = m;
                    pior = w;
                    mudou = true;
                    mudou_na_rodada = true;
                }
            }
        }
        }

        if !mudou_na_rodada && rodada > 0 {
            break;
        }
    }

    // Sensibilidade por parâmetro: quanto a nota PIORA ao mexer nele.
    //
    // Sem isto o relatório devolve dez números com três casas e todos parecem
    // igualmente apurados. Não são: alguns a silhueta prende com firmeza e
    // outros ela quase não vê.
    //
    // Foi este número que separou dois diagnósticos que pareciam o mesmo.
    // Ombro errava 0,20 e peito 0,25, e a explicação óbvia seria "a silhueta
    // não distingue os dois". Mas a sensibilidade deles era ALTA — mexer
    // doía. Logo não era vale plano, era ótimo local, e o conserto estava na
    // busca e não na expectativa.
    let sonda = 0.12;
    let mut sensibilidade = Vec::new();
    let mut cegos = Vec::new();
    for k in KNOBS {
        let atual = (k.ler)(&melhor.proportions);
        let mut queda: f64 = 0.0;
        for sinal in [1.0, -1.0] {
            let novo = (atual + sonda * sinal).clamp(k.min, k.max);
            if (novo - atual).abs() < 1e-9 {
                continue;
            }
            let mut tentativa = melhor.clone();
            (k.escrever)(&mut tentativa.proportions, novo);
            let (s, _, _) = nota(set, &tentativa, o.size)?;
            avaliacoes += 1;
            queda = queda.max(score - s);
        }
        sensibilidade.push(json!({ "knob": k.nome, "score_drop": r4(queda) }));
        if queda < 0.004 {
            cegos.push(k.nome);
        }
    }

    let (_, vistas) = critica(set, &melhor, o.size)?;
    let p = &melhor.proportions;
    let relatorio = json!({
        "start": inicial,
        "end": { "mean_iou": r4(media), "worst_iou": r4(pior) },
        "evaluations": avaliacoes,
        "accepted": passos,
        "proportions": {
            "h": r4(p.height), "head": r4(p.head), "neck": r4(p.neck),
            "shoulders": r4(p.shoulders), "chest": r4(p.chest), "waist": r4(p.waist),
            "hips": r4(p.hips), "arm": r4(p.arm), "leg": r4(p.leg), "depth": r4(p.depth),
        },
        "views": vistas,
        "sensitivity": sensibilidade,
        "not_identified": cegos,
        "gbx": bloco(&melhor),
        "note": "a coordinate-descent search over the silhouette; this is not shape \
inference from a photo. What the silhouette does not show — depth outside the views, detail \
smaller than the mask, any colour at all — this fit does not get right and does not try to",
        "not_identified_note": "a parameter listed in `not_identified` barely changes the \
overlap: the search left it where it was, and the value returned for it is the starting \
value, not a finding",
        "ceiling_note": "IoU down this path does NOT reach 1 even with the right model: the \
reference goes through mask extraction and registration, and that costs a few hundredths. In \
a test where the target was generated by the engine itself, the target scored 0.959 against \
its own silhouette and the fit reached 0.954 — 0.005 from what is attainable. Read the \
overlap against that ceiling, not against 1",
        "parameters_note": "an optimal overlap does not mean the parameters are right. In the \
same test, shoulders and chest ended up 0.2 away from the target with a practically perfect \
silhouette: the difference they make to the silhouette is smaller than the registration \
noise. What this command delivers is a body that COVERS the references, and that is a \
different thing",
    });
    Ok((melhor, relatorio))
}

fn r4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// O bloco `.gbx` pronto para colar.
///
/// A saída útil de um ajuste não é um arquivo binário: é o texto que o autor
/// passa a manter. Entregar só a malha faria do ajuste um beco sem saída.
fn bloco(b: &Body) -> String {
    let p = &b.proportions;
    let mut s = format!("body ajustado h={:.3} sides={}\n", p.height, p.sides);
    for (nome, v) in [
        ("head", p.head),
        ("neck", p.neck),
        ("shoulders", p.shoulders),
        ("chest", p.chest),
        ("waist", p.waist),
        ("hips", p.hips),
        ("arm", p.arm),
        ("leg", p.leg),
        ("depth", p.depth),
    ] {
        s.push_str(&format!("  {nome} {v:.3}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gera referências a partir de um corpo conhecido e volta atrás.
    ///
    /// É o único jeito honesto de testar um ajuste sem fotos: o alvo é feito
    /// pelo próprio motor, então existe gabarito. E o gabarito revelou o que
    /// importa saber sobre este comando — ver o teste de baixo.
    fn referencias_de(corpo: &Body, dir: &std::path::Path) -> gbx_ref::ReferenceSet {
        let (mesh, _) = corpo.build();
        let mut refs = Vec::new();
        for (rotulo, vista) in [("front", "front"), ("right", "right")] {
            let camera = gbx_render::Camera::parse(vista).unwrap();
            let o = gbx_render::RenderOptions {
                camera,
                style: gbx_render::Style::Mask,
                outline: false,
                ..gbx_render::RenderOptions::default().size(256, 256)
            };
            let caminho = dir.join(format!("{rotulo}.png"));
            gbx_render::render(&mesh, &o).save(&caminho).unwrap();
            refs.push(
                gbx_ref::ReferenceSet::load(
                    &caminho,
                    rotulo,
                    vista,
                    "gerada pelo próprio motor, no teste",
                    &gbx_ref::MaskOptions::default(),
                )
                .unwrap(),
            );
        }
        gbx_ref::ReferenceSet::new(refs, corpo.proportions.height).unwrap()
    }

    fn pasta(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gbxfit-{nome}"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn alvo() -> Body {
        Body {
            proportions: Proportions {
                height: 1.8,
                sides: 12,
                shoulders: 1.32,
                chest: 1.22,
                waist: 0.78,
                arm: 1.28,
                leg: 0.86,
                head: 1.15,
                depth: 0.52,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn fitting_improves_the_overlap() {
        let dir = pasta("melhora");
        let set = referencias_de(&alvo(), &dir);
        let base = Body {
            proportions: Proportions {
                height: 1.8,
                sides: 12,
                ..Default::default()
            },
            ..Default::default()
        };
        let o = FitOptions {
            rounds: 4,
            size: 160,
            step: 0.24,
            fit_height: false,
        };
        let (_, rel) = fit(&set, &base, &o).unwrap();
        let antes = rel["start"]["mean_iou"].as_f64().unwrap();
        let depois = rel["end"]["mean_iou"].as_f64().unwrap();
        assert!(
            depois > antes + 0.05,
            "o ajuste não melhorou: {antes} para {depois}"
        );
        assert!(depois > 0.9, "sobreposição final baixa: {depois}");
    }

    #[test]
    fn the_fit_recovers_the_figure_and_not_the_parameters() {
        // O resultado que define este comando, e que só apareceu porque o
        // alvo tinha gabarito.
        //
        // O ajuste chega a 0,95 de sobreposição — a cinco milésimos do que o
        // PRÓPRIO ALVO pontua contra a própria silhueta, que é 0,96. A busca
        // está no ótimo do que ela otimiza.
        //
        // E mesmo assim ombro e peito ficam uns 0,2 longe do gabarito. Não é
        // falha da busca: a diferença que esses dois fazem na silhueta, com o
        // braço em pose T cobrindo o ombro, é menor que o ruído da extração e
        // do registro. O corpo que sai é visualmente o mesmo; os números não
        // são os mesmos.
        //
        // Este teste fixa as duas metades: a sobreposição tem de chegar perto
        // do teto, e ele NÃO exige que os parâmetros batam — exigir isso
        // seria escrever no teste uma promessa que o método não faz.
        let dir = pasta("figura");
        let a = alvo();
        let set = referencias_de(&a, &dir);

        let teto = nota(&set, &a, 160).unwrap().1;
        assert!(teto < 0.995, "o teto deu {teto}: era para o registro custar algo");

        let base = Body {
            proportions: Proportions {
                height: 1.8,
                sides: 12,
                ..Default::default()
            },
            ..Default::default()
        };
        let (achado, rel) = fit(
            &set,
            &base,
            &FitOptions {
                rounds: 4,
                size: 160,
                step: 0.24,
                fit_height: false,
            },
        )
        .unwrap();
        let fim = rel["end"]["mean_iou"].as_f64().unwrap();
        assert!(
            fim > teto - 0.03,
            "o ajuste parou longe do teto: {fim} contra {teto}"
        );
        // A figura: altura e envergadura medidas batem, que é o que a
        // silhueta de fato carrega.
        let (ma, _) = a.build();
        let (mb, _) = achado.build();
        let (ba, bb) = (ma.bounds().unwrap(), mb.bounds().unwrap());
        assert!(
            (ba.size().y - bb.size().y).abs() < 0.06,
            "alturas diferentes: {:.3} e {:.3}",
            ba.size().y,
            bb.size().y
        );
        assert!(
            (ba.size().x - bb.size().x).abs() < 0.08,
            "envergaduras diferentes: {:.3} e {:.3}",
            ba.size().x,
            bb.size().x
        );
    }

    #[test]
    fn the_report_names_what_the_silhouette_could_not_see() {
        let dir = pasta("cegos");
        let set = referencias_de(&alvo(), &dir);
        let (_, rel) = fit(
            &set,
            &alvo(),
            &FitOptions {
                rounds: 2,
                size: 128,
                step: 0.2,
                fit_height: false,
            },
        )
        .unwrap();
        // Sensibilidade para todos os botões, e a lista dos que a silhueta
        // quase não mexe. Dez números com três casas, todos parecendo
        // igualmente apurados, seria o relatório mentindo por formatação.
        assert_eq!(rel["sensitivity"].as_array().unwrap().len(), KNOBS.len());
        assert!(rel["not_identified"].is_array());
        assert!(rel["ceiling_note"].as_str().unwrap().contains("0.959"));
    }

    #[test]
    fn the_output_block_is_valid_gbx() {
        // A saída útil de um ajuste é o texto que o autor passa a manter, não
        // um binário. Se ele não compilar, o comando é um beco sem saída.
        let texto = bloco(&alvo());
        let fonte = format!("{texto}model weld\n");
        let m = gbx_lang::parse(&fonte).expect("o bloco gerado não compila");
        let malha = m
            .graph
            .eval_main(&gbx_graph::Cache::memory_only())
            .expect("o bloco gerado não avalia")
            .mesh;
        assert!(malha.triangle_count() > 0);
    }
}
