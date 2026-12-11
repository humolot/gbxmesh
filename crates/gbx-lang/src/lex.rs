//! Tokenização por linha e leitura de argumentos.
//!
//! A linguagem é orientada a linha de propósito: cada linha é uma instrução
//! completa, então um erro aponta para uma linha e um agente que edita uma linha
//! não pode quebrar outra. Não há bloco com chaves, não há continuação de linha,
//! não há expressão aritmética — fórmula é trabalho do `.gbxs`, na fase seguinte.
//!
//! Comentário é `//` até o fim da linha.

use gbx_core::{Axis, V2, V3};

/// Erro de leitura, sempre com a linha.
#[derive(Debug, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct LexError {
    pub line: usize,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, LexError>;

/// Uma linha já separada em palavras, com os pares `chave=valor` à parte.
#[derive(Clone, Debug)]
pub struct Line {
    pub number: usize,
    /// Palavras posicionais, na ordem.
    pub words: Vec<String>,
    /// Pares `chave=valor`, em ordem de aparição.
    pub pairs: Vec<(String, String)>,
    /// Quantas colunas de recuo a linha tem. Informativo: o recuo é estético.
    pub indent: usize,
}

/// Separa uma linha em palavras, respeitando `"texto entre aspas"` e cortando
/// o comentário iniciado por `//`.
///
/// O marcador de comentário é `//` e não `#` por um motivo concreto: cor se
/// escreve `#7D5A3C`, e um `#` que inicia comentário obrigaria aspas em toda
/// cor do arquivo. Numa linguagem feita para ser escrita e lida em volume,
/// trocar o marcador é mais barato que aspas em todo lugar.
fn split(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                // Aspas vazias são uma palavra vazia legítima.
                if !quoted {
                    out.push(std::mem::take(&mut cur));
                }
            }
            '/' if !quoted && chars.peek() == Some(&'/') => break,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Quebra o texto em linhas úteis, descartando vazias e comentários.
pub fn lines(src: &str) -> Vec<Line> {
    src.lines()
        .enumerate()
        .filter_map(|(i, raw)| {
            let words = split(raw);
            if words.is_empty() {
                return None;
            }
            let indent = raw.len() - raw.trim_start().len();
            let mut pos = Vec::new();
            let mut pairs = Vec::new();
            for w in words {
                // `color=pelo` é par; `-0.5` e `a=b=c` não podem virar par por acidente,
                // então só o primeiro `=` separa, e a chave precisa ser identificador.
                match w.split_once('=') {
                    Some((k, v))
                        if !k.is_empty()
                            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                    {
                        pairs.push((k.to_ascii_lowercase(), v.to_string()))
                    }
                    _ => pos.push(w),
                }
            }
            Some(Line {
                number: i + 1,
                words: pos,
                pairs,
                indent,
            })
        })
        .collect()
}

impl Line {
    pub fn err<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(LexError {
            line: self.number,
            message: message.into(),
        })
    }

    /// A primeira palavra, em minúsculas: o verbo da instrução.
    /// A primeira palavra COMO FOI ESCRITA.
    ///
    /// `verb` minuscula, e isso é certo para palavra-chave. Dentro de um
    /// `clip` a primeira palavra é NOME DE OSSO, e minusculá-la fazia
    /// `orelha_L` virar `orelha_l` e o esqueleto não reconhecer.
    pub fn head(&self) -> String {
        self.words.first().cloned().unwrap_or_default()
    }

    pub fn verb(&self) -> String {
        self.words
            .first()
            .map(|w| w.to_ascii_lowercase())
            .unwrap_or_default()
    }

    /// Palavras depois do verbo.
    pub fn rest(&self) -> &[String] {
        self.words.get(1..).unwrap_or(&[])
    }

    pub fn pair(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Pares que o chamador não consumiu. Avisar sobre eles evita o pior tipo de
    /// erro de linguagem declarativa: o parâmetro escrito errado que é ignorado
    /// em silêncio e deixa o modelo diferente do que o autor leu.
    pub fn unknown_pairs(&self, known: &[&str]) -> Vec<String> {
        self.pairs
            .iter()
            .filter(|(k, _)| !known.contains(&k.as_str()))
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn number(&self, text: &str) -> Result<f64> {
        let v: f64 = text
            .parse()
            .map_err(|_| self.error(format!("`{text}` is not a number")))?;
        if !v.is_finite() {
            return Err(self.error(format!("`{text}`: a number must be finite")));
        }
        Ok(v)
    }

    pub fn count(&self, text: &str, what: &str) -> Result<usize> {
        let v: usize = text
            .parse()
            .map_err(|_| self.error(format!("{what} must be an integer, got `{text}`")))?;
        Ok(v)
    }

    /// Número de um par, com valor padrão.
    pub fn num_or(&self, key: &str, default: f64) -> Result<f64> {
        match self.pair(key) {
            Some(v) => self.number(v),
            None => Ok(default),
        }
    }

    /// Inteiro de um par, com valor padrão.
    pub fn count_or(&self, key: &str, default: usize) -> Result<usize> {
        match self.pair(key) {
            Some(v) => self.count(v, key),
            None => Ok(default),
        }
    }

    /// Vetor escrito como `x,y,z`.
    pub fn vec3(&self, text: &str) -> Result<V3> {
        let p: Vec<&str> = text.split(',').collect();
        if p.len() != 3 {
            return Err(self.error(format!(
                "`{text}`: a point is written x,y,z with no space"
            )));
        }
        Ok(V3::new(
            self.number(p[0].trim())?,
            self.number(p[1].trim())?,
            self.number(p[2].trim())?,
        ))
    }

    /// Par escrito como `a,b`.
    pub fn vec2(&self, text: &str) -> Result<V2> {
        let p: Vec<&str> = text.split(',').collect();
        if p.len() != 2 {
            return Err(self.error(format!("`{text}`: a pair is written a,b with no space")));
        }
        Ok(V2::new(
            self.number(p[0].trim())?,
            self.number(p[1].trim())?,
        ))
    }

    pub fn axis(&self, text: &str) -> Result<Axis> {
        Axis::parse(text).ok_or_else(|| self.error(format!("`{text}`: an axis is x, y or z")))
    }

    pub fn error(&self, message: impl Into<String>) -> LexError {
        LexError {
            line: self.number,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_blanks_disappear() {
        let src = "// só comentário\n\n   \npart corpo   // resto ignorado\n";
        let ls = lines(src);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].words, vec!["part", "corpo"]);
        assert_eq!(ls[0].number, 4, "a linha reportada é a do arquivo");
    }

    #[test]
    fn pairs_split_from_positionals() {
        let ls = lines("capsule r=0.16 h=0.14 seg=32 color=pelo");
        let l = &ls[0];
        assert_eq!(l.verb(), "capsule");
        assert!(l.rest().is_empty());
        assert_eq!(l.pair("r"), Some("0.16"));
        assert_eq!(l.pair("color"), Some("pelo"));
        assert_eq!(l.pair("nada"), None);
        assert!(l.unknown_pairs(&["r", "h", "seg", "color"]).is_empty());
        assert_eq!(l.unknown_pairs(&["r"]), vec!["h", "seg", "color"]);
    }

    #[test]
    fn negative_numbers_are_not_pairs() {
        let l = &lines("move -0.5 0 1e-3")[0];
        assert_eq!(l.rest(), ["-0.5", "0", "1e-3"]);
        assert!(l.pairs.is_empty());
    }

    #[test]
    fn quoted_strings_keep_spaces() {
        let l = &lines("meta title \"Mascote da guilda\"")[0];
        assert_eq!(l.rest(), ["title", "Mascote da guilda"]);
        let l = &lines("meta title \"\"")[0];
        assert_eq!(l.rest(), ["title", ""]);
        // Cor não precisa de aspas: `#` é um caractere comum.
        let l = &lines("paint #FF8800")[0];
        assert_eq!(l.rest(), ["#FF8800"]);
        // `//` dentro de aspas não é comentário.
        let l = &lines("meta note \"veja http://exemplo\"")[0];
        assert_eq!(l.rest(), ["note", "veja http://exemplo"]);
    }

    #[test]
    fn indent_is_measured_but_not_required() {
        let ls = lines("part a\n    move 0 1 0\n\tmove 0 2 0");
        assert_eq!(ls[0].indent, 0);
        assert_eq!(ls[1].indent, 4);
        assert_eq!(ls[2].indent, 1);
    }

    #[test]
    fn readers_reject_garbage_with_the_line_number() {
        let l = &lines("x\nmove abc 0 0")[1];
        let e = l.number("abc").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.message.contains("is not a number"), "{e}");
        assert!(l.number("inf").is_err(), "infinito não é número útil aqui");
        assert!(l.number("nan").is_err());
        assert!(l.vec3("1,2").is_err());
        assert!(l.vec3("1,2,x").is_err());
        assert!(l.vec2("1,2,3").is_err());
        assert!(l.axis("w").is_err());
        assert_eq!(l.axis("Y").unwrap(), Axis::Y);
        assert_eq!(l.vec3("1,-2,0.5").unwrap(), V3::new(1.0, -2.0, 0.5));
    }

    #[test]
    fn defaults_apply_when_the_pair_is_absent() {
        let l = &lines("sphere r=2")[0];
        assert_eq!(l.num_or("r", 1.0).unwrap(), 2.0);
        assert_eq!(l.num_or("h", 1.5).unwrap(), 1.5);
        assert_eq!(l.count_or("seg", 32).unwrap(), 32);
        assert!(l.count("1.5", "seg").is_err());
    }
}
