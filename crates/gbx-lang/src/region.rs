//! Leitura de máscara: `where <região>`.
//!
//! Gramática, com `or` ligando mais fraco que `and`, e `not` como prefixo:
//!
//! ```text
//! expr  := term ( "or" term )*
//! term  := unary ( "and" unary )*
//! unary := "not" unary | atom
//! atom  := "(" expr ")" | forma
//! forma := "all"
//!        | "sphere"    x,y,z raio
//!        | "ellipsoid" x,y,z rx,ry,rz
//!        | "box"       x,y,z x,y,z
//!        | "slab"      eixo min max
//!        | "above"     eixo valor
//!        | "below"     eixo valor
//!        | "cylinder"  eixo x,y,z raio
//! ```
//!
//! Exemplo, a barriga clara de um mascote:
//!
//! ```text
//! paint barriga where ellipsoid 0,0.30,0.05 0.125,0.145,0.15 and above z 0.01
//! ```

use gbx_graph::Region;

use crate::lex::{Line, Result};

/// Separa parênteses colados em palavra própria, para a gramática não precisar
/// exigir espaço ao redor deles.
fn retokenize(words: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(words.len());
    for w in words {
        let mut cur = String::new();
        for c in w.chars() {
            if c == '(' || c == ')' {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                out.push(c.to_string());
            } else {
                cur.push(c);
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

struct Parser<'a> {
    line: &'a Line,
    t: Vec<String>,
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&str> {
        self.t.get(self.at).map(|s| s.as_str())
    }

    fn eat(&mut self) -> Result<String> {
        match self.t.get(self.at) {
            Some(s) => {
                self.at += 1;
                Ok(s.clone())
            }
            None => self.line.err("the region ended sooner than expected"),
        }
    }

    fn eat_lower(&mut self) -> Result<String> {
        Ok(self.eat()?.to_ascii_lowercase())
    }

    fn expr(&mut self) -> Result<Region> {
        let mut left = self.term()?;
        while self.peek().is_some_and(|w| w.eq_ignore_ascii_case("or")) {
            self.at += 1;
            left = left.or(self.term()?);
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Region> {
        let mut left = self.unary()?;
        while self.peek().is_some_and(|w| w.eq_ignore_ascii_case("and")) {
            self.at += 1;
            left = left.and(self.unary()?);
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Region> {
        if self.peek().is_some_and(|w| w.eq_ignore_ascii_case("not")) {
            self.at += 1;
            return Ok(self.unary()?.negated());
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Region> {
        if self.peek() == Some("(") {
            self.at += 1;
            let inner = self.expr()?;
            if self.peek() != Some(")") {
                return self.line.err("a `)` is missing in the region");
            }
            self.at += 1;
            return Ok(inner);
        }
        let word = self.eat_lower()?;
        let num = |p: &mut Self| -> Result<f64> {
            let t = p.eat()?;
            p.line.number(&t)
        };
        let v3 = |p: &mut Self| -> Result<gbx_core::V3> {
            let t = p.eat()?;
            p.line.vec3(&t)
        };
        let axis = |p: &mut Self| -> Result<gbx_core::Axis> {
            let t = p.eat()?;
            p.line.axis(&t)
        };
        Ok(match word.as_str() {
            "all" => Region::All,
            "sphere" => {
                let center = v3(self)?;
                Region::Sphere {
                    center,
                    radius: num(self)?,
                }
            }
            "ellipsoid" => {
                let center = v3(self)?;
                Region::Ellipsoid {
                    center,
                    radii: v3(self)?,
                }
            }
            "box" => {
                let min = v3(self)?;
                let max = v3(self)?;
                // Cantos trocados são erro de digitação comum; normaliza em vez
                // de devolver uma caixa vazia que não pinta nada em silêncio.
                Region::Box {
                    min: min.min(max),
                    max: min.max(max),
                }
            }
            "slab" => {
                let axis = axis(self)?;
                let a = num(self)?;
                let b = num(self)?;
                Region::Slab {
                    axis,
                    min: a.min(b),
                    max: a.max(b),
                }
            }
            "above" => {
                let axis = axis(self)?;
                Region::Above {
                    axis,
                    value: num(self)?,
                }
            }
            "below" => {
                let axis = axis(self)?;
                Region::Below {
                    axis,
                    value: num(self)?,
                }
            }
            "cylinder" => {
                let axis = axis(self)?;
                let center = v3(self)?;
                Region::Cylinder {
                    axis,
                    center,
                    radius: num(self)?,
                }
            }
            other => {
                return self.line.err(format!(
                    "`{other}` is not a region shape; use all, sphere, ellipsoid, box, slab, \
above, below or cylinder"
                ))
            }
        })
    }
}

/// Lê uma região a partir das palavras que seguem `where`.
pub fn parse(line: &Line, words: &[String]) -> Result<Region> {
    if words.is_empty() {
        return line.err("`where` needs a region");
    }
    let mut p = Parser {
        line,
        t: retokenize(words),
        at: 0,
    };
    let r = p.expr()?;
    if p.at != p.t.len() {
        return line.err(format!("`{}` is left over after the region", p.t[p.at]));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex;
    use gbx_core::{Axis, V3};

    fn region(text: &str) -> Region {
        let src = format!("paint x where {text}");
        let ls = lex::lines(&src);
        let words: Vec<String> = ls[0].rest()[2..].to_vec();
        parse(&ls[0], &words).unwrap()
    }

    fn fails(text: &str) -> String {
        let src = format!("paint x where {text}");
        let ls = lex::lines(&src);
        let words: Vec<String> = ls[0].rest().get(2..).unwrap_or(&[]).to_vec();
        parse(&ls[0], &words).unwrap_err().message
    }

    #[test]
    fn every_shape_parses() {
        assert_eq!(region("all"), Region::All);
        assert_eq!(
            region("sphere 0,1,0 0.5"),
            Region::Sphere { center: V3::new(0.0, 1.0, 0.0), radius: 0.5 }
        );
        assert_eq!(
            region("ellipsoid 0,0.3,0.05 0.125,0.145,0.15"),
            Region::Ellipsoid {
                center: V3::new(0.0, 0.3, 0.05),
                radii: V3::new(0.125, 0.145, 0.15)
            }
        );
        assert_eq!(region("above z 0.01"), Region::Above { axis: Axis::Z, value: 0.01 });
        assert_eq!(region("below y -1"), Region::Below { axis: Axis::Y, value: -1.0 });
        assert_eq!(
            region("cylinder y 0,0,0 1.5"),
            Region::Cylinder { axis: Axis::Y, center: V3::ZERO, radius: 1.5 }
        );
    }

    #[test]
    fn swapped_corners_are_normalized() {
        // Erro de digitação comum: trocar min e max daria uma caixa vazia que
        // não pinta nada e não avisa.
        assert_eq!(
            region("box 1,1,1 0,0,0"),
            Region::Box { min: V3::ZERO, max: V3::ONE }
        );
        assert_eq!(
            region("slab y 2 -2"),
            Region::Slab { axis: Axis::Y, min: -2.0, max: 2.0 }
        );
    }

    #[test]
    fn or_binds_weaker_than_and() {
        // a and b or c  ==  (a and b) or c
        let r = region("above y 1 and below y 2 or above x 5");
        match r {
            Region::Or(ref parts) => {
                assert_eq!(parts.len(), 2);
                assert!(matches!(parts[0], Region::And(_)), "{r:?}");
            }
            _ => panic!("esperava Or no topo: {r:?}"),
        }
        assert!(r.contains(V3::new(0.0, 1.5, 0.0)));
        assert!(r.contains(V3::new(9.0, 0.0, 0.0)));
        assert!(!r.contains(V3::new(0.0, 9.0, 0.0)));
    }

    #[test]
    fn parentheses_override_precedence() {
        let r = region("above y 1 and (below y 2 or above x 5)");
        assert!(matches!(r, Region::And(_)), "{r:?}");
        assert!(r.contains(V3::new(0.0, 1.5, 0.0)));
        assert!(!r.contains(V3::new(9.0, 0.0, 0.0)), "y<1 reprova a conjunção");
        // parêntese colado na palavra também funciona
        let glued = region("above y 1 and (below y 2)");
        assert!(matches!(glued, Region::And(_)));
    }

    #[test]
    fn not_is_prefix_and_stacks() {
        let r = region("not above y 1");
        assert!(r.contains(V3::ZERO));
        assert!(!r.contains(V3::new(0.0, 2.0, 0.0)));
        let d = region("not not above y 1");
        assert_eq!(d, Region::Above { axis: Axis::Y, value: 1.0 });
    }

    #[test]
    fn errors_are_specific() {
        assert!(fails("").contains("needs a region"));
        assert!(fails("banana").contains("is not a region shape"));
        assert!(fails("sphere 0,1,0").contains("ended sooner than expected"));
        assert!(fails("sphere 0,1 0.5").contains("x,y,z"));
        assert!(fails("above w 1").contains("an axis is x, y or z"));
        assert!(fails("(above y 1").contains("a `)` is missing"));
        assert!(fails("above y 1 banana").contains("left over"));
    }
}
