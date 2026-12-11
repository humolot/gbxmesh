//! L-system: a planta escrita como regra de reescrita.
//!
//! Uma árvore tem centenas de galhos e nenhum deles foi escolhido à mão. O que
//! se escreve é a REGRA — "um galho vira um pedaço de tronco e dois galhos
//! menores" — e a geometria sai de aplicá-la algumas vezes.
//!
//! É a mesma ideia do espalhamento, um degrau acima: lá a repetição era de
//! peças prontas sobre uma superfície, aqui ela é recursiva e cria a própria
//! estrutura.
//!
//! A cadeia é interpretada por uma TARTARUGA em 3D: ela tem posição,
//! orientação, espessura e comprimento de passo, e cada símbolo mexe num
//! desses. `[` guarda o estado e `]` devolve — é isso que faz o galho voltar
//! ao tronco em vez de continuar de onde o anterior parou.
//!
//! **O que isto não é:** não há competição por luz, não há colisão entre
//! galhos, não há resposta a gravidade além do que a regra escrever. Uma
//! planta de verdade cresce para onde há espaço; esta cresce para onde a regra
//! manda. Para silhueta de asset isso basta e é previsível, que é o que um
//! cache por conteúdo exige.

pub mod mesh;
pub mod turtle;

pub use mesh::{chains, mesh_plant, PlantMesh};
pub use turtle::{grow, Leaf, Segment, Turtle, TurtleOptions};

use gbx_core::{Hasher, Rng};
use serde_json::{json, Value};

/// Uma regra: o símbolo e no que ele vira.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub symbol: char,
    /// Alternativas com peso. Com uma só, o sistema é determinístico na
    /// forma; com várias, cada aplicação sorteia — e duas árvores da mesma
    /// regra ficam diferentes sem escrever duas regras.
    pub options: Vec<(f64, String)>,
}

impl Rule {
    pub fn new(symbol: char, body: &str) -> Rule {
        Rule {
            symbol,
            options: vec![(1.0, body.to_string())],
        }
    }
    pub fn or(mut self, weight: f64, body: &str) -> Rule {
        self.options.push((weight.max(0.0), body.to_string()));
        self
    }
}

/// O sistema inteiro.
#[derive(Clone, Debug, PartialEq)]
pub struct LSystem {
    pub axiom: String,
    pub rules: Vec<Rule>,
    /// Quantas vezes reescrever. Cada passo multiplica o tamanho da cadeia,
    /// então isto é exponencial e tem teto.
    pub iterations: usize,
    pub seed: u64,
    /// Teto de símbolos. Uma regra que cresce rápido em seis passos vira
    /// dezenas de milhões de caracteres e trava a máquina; parar e CONTAR é
    /// melhor que travar.
    pub max_symbols: usize,
}

impl Default for LSystem {
    fn default() -> LSystem {
        LSystem {
            axiom: "F".into(),
            rules: Vec::new(),
            iterations: 4,
            seed: 1,
            max_symbols: 200_000,
        }
    }
}

/// O que a expansão fez.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExpandReport {
    pub iterations_done: usize,
    pub symbols: usize,
    /// A expansão parou no teto antes de completar as iterações pedidas.
    pub truncated: bool,
}

impl ExpandReport {
    pub fn to_json(&self) -> Value {
        json!({
            "iterations_done": self.iterations_done,
            "symbols": self.symbols,
            "truncated": self.truncated,
        })
    }
}

impl LSystem {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.str(&self.axiom)
            .usize(self.iterations)
            .u64(self.seed)
            .usize(self.max_symbols)
            .usize(self.rules.len());
        for r in &self.rules {
            h.str(&r.symbol.to_string()).usize(r.options.len());
            for (w, body) in &r.options {
                h.f64(*w).str(body);
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "axiom": self.axiom,
            "iterations": self.iterations,
            "seed": self.seed,
            "rules": self.rules.iter().map(|r| json!({
                "symbol": r.symbol.to_string(),
                "options": r.options.iter().map(|(w, b)| json!([w, b])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// Reescreve a cadeia.
    pub fn expand(&self) -> (String, ExpandReport) {
        let mut atual = self.axiom.clone();
        let mut relatorio = ExpandReport::default();
        let mut rng = Rng::stream(self.seed, "lsystem");
        for _ in 0..self.iterations {
            let mut proxima = String::with_capacity(atual.len() * 2);
            for c in atual.chars() {
                match self.rules.iter().find(|r| r.symbol == c) {
                    None => proxima.push(c),
                    Some(r) if r.options.is_empty() => proxima.push(c),
                    Some(r) => {
                        // Sorteio por peso, sempre consumindo UM número do
                        // gerador, mesmo com uma alternativa só: assim
                        // acrescentar uma alternativa a uma regra não
                        // embaralha o resto da planta.
                        let pesos: Vec<f64> = r.options.iter().map(|(w, _)| *w).collect();
                        let i = rng.weighted(&pesos).unwrap_or(0);
                        proxima.push_str(&r.options[i].1);
                    }
                }
                if proxima.len() > self.max_symbols {
                    relatorio.truncated = true;
                    break;
                }
            }
            atual = proxima;
            relatorio.iterations_done += 1;
            if relatorio.truncated {
                break;
            }
        }
        relatorio.symbols = atual.chars().count();
        (atual, relatorio)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewriting_replaces_only_the_symbols_with_rules() {
        let l = LSystem {
            axiom: "F+F".into(),
            rules: vec![Rule::new('F', "FF")],
            iterations: 2,
            ..Default::default()
        };
        let (s, r) = l.expand();
        assert_eq!(s, "FFFF+FFFF");
        assert_eq!(r.iterations_done, 2);
        assert_eq!(r.symbols, 9);
        assert!(!r.truncated);
    }

    /// Mesma semente, mesma planta: é disso que o cache por conteúdo depende.
    #[test]
    fn the_same_seed_gives_the_same_string() {
        let l = LSystem {
            axiom: "X".into(),
            rules: vec![Rule::new('X', "F[+X]F").or(1.0, "F[-X]X")],
            iterations: 5,
            seed: 9,
            ..Default::default()
        };
        assert_eq!(l.expand().0, l.expand().0);
        let outra = LSystem { seed: 10, ..l.clone() };
        assert_ne!(l.expand().0, outra.expand().0, "semente nova, planta nova");
    }

    /// Crescimento exponencial tem de PARAR e contar, não travar a máquina.
    #[test]
    fn runaway_growth_stops_at_the_ceiling_and_says_so() {
        let l = LSystem {
            axiom: "F".into(),
            rules: vec![Rule::new('F', "FFFF")],
            iterations: 20,
            max_symbols: 5_000,
            ..Default::default()
        };
        let (s, r) = l.expand();
        assert!(r.truncated, "{r:?}");
        assert!(r.iterations_done < 20, "{r:?}");
        assert!(s.len() <= 5_000 + 4, "{} símbolos", s.len());
    }

    /// Acrescentar uma alternativa a UMA regra não pode embaralhar a planta
    /// inteira: quem ajusta um galho não quer refazer a árvore.
    #[test]
    fn adding_an_option_to_one_rule_does_not_reshuffle_the_rest() {
        let base = LSystem {
            axiom: "XY".into(),
            rules: vec![Rule::new('X', "FX"), Rule::new('Y', "FY")],
            iterations: 4,
            seed: 3,
            ..Default::default()
        };
        let a = base.expand().0;
        // A regra de X ganha alternativas IGUAIS: o sorteio muda de valor mas
        // o resultado de X é o mesmo, e Y não pode mudar.
        let mut outra = base.clone();
        outra.rules[0] = Rule::new('X', "FX").or(1.0, "FX");
        let b = outra.expand().0;
        assert_eq!(a, b);
    }
}
