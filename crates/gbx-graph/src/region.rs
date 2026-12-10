//! Regiões do espaço como **dado**, não como função.
//!
//! # Por que isto não é uma closure
//!
//! Pintar uma barriga clara, derrubar a tampa de uma caixa, selecionar a parte
//! de cima de um penhasco: todas essas operações precisam de um teste de
//! posição. A forma natural em Rust é `impl Fn(V3) -> bool`, e é a forma errada
//! aqui por três motivos:
//!
//! - **Não hasheia.** Sem hash não há endereço de conteúdo, e sem endereço não
//!   há cache: cada build reavaliaria tudo.
//! - **Não serializa.** A linguagem `.gbx` precisa escrever a máscara em texto,
//!   e o dump `.gbxg` precisa mostrá-la.
//! - **Não se explica.** Um relatório pode dizer "pintou 412 vértices dentro do
//!   elipsoide centrado em (0, 0.30, 0.05)". Com closure, diria "pintou 412
//!   vértices".
//!
//! O custo é não poder escrever qualquer teste imaginável. Na prática as formas
//! abaixo, compostas com `and`/`or`/`not`, cobrem o trabalho de marcação.

use gbx_core::{Aabb, Axis, Hasher, V3};
use serde_json::{json, Value};

/// Um subconjunto do espaço, testável ponto a ponto.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    /// Todo o espaço.
    All,
    /// Esfera sólida.
    Sphere { center: V3, radius: f64 },
    /// Elipsoide sólido, um raio por eixo. A forma mais útil para marcação
    /// orgânica: barriga, bochecha, peitoral.
    Ellipsoid { center: V3, radii: V3 },
    /// Caixa alinhada aos eixos.
    Box { min: V3, max: V3 },
    /// Fatia entre dois valores de um eixo.
    Slab { axis: Axis, min: f64, max: f64 },
    /// Semiespaço: acima (ou abaixo) de um valor num eixo.
    Above { axis: Axis, value: f64 },
    Below { axis: Axis, value: f64 },
    /// Cilindro infinito ao longo de um eixo.
    Cylinder { axis: Axis, center: V3, radius: f64 },
    /// Complemento.
    Not(Box<Region>),
    /// Interseção. Vazia quando a lista é vazia? Não: `And([])` é todo o espaço,
    /// como a conjunção vazia da lógica.
    And(Vec<Region>),
    /// União. `Or([])` é o conjunto vazio.
    Or(Vec<Region>),
}

impl Region {
    /// Caixa que contém a região, quando existe uma.
    ///
    /// Serve para sortear ponto DENTRO da região em vez de sortear no mundo
    /// inteiro e jogar fora. Num espalhamento sobre uma ilha de 90 metros, uma
    /// área de 27 metros aceita menos de um sorteio em dez — e o espalhamento
    /// devolvia metade das árvores pedidas por esgotar as tentativas.
    ///
    /// Conservadora e sempre correta: `None` quer dizer "não sei limitar", não
    /// "é infinita". Semiespaço e complemento devolvem `None`; a interseção
    /// aproveita o que qualquer lado souber, e a união só sabe quando os dois
    /// sabem.
    pub fn bounds(&self) -> Option<Aabb> {
        let caixa = |c: V3, r: V3| Aabb {
            min: c - r,
            max: c + r,
        };
        match self {
            Region::All | Region::Above { .. } | Region::Below { .. } | Region::Not(_) => None,
            Region::Sphere { center, radius } => Some(caixa(*center, V3::splat(*radius))),
            Region::Ellipsoid { center, radii } => Some(caixa(*center, *radii)),
            Region::Box { min, max } => Some(Aabb {
                min: *min,
                max: *max,
            }),
            Region::Slab { .. } => None,
            Region::Cylinder {
                axis,
                center,
                radius,
            } => {
                // Infinito ao longo do eixo: a caixa fica enorme nessa direção
                // e justa nas outras duas, que é exatamente o que ajuda.
                let mut r = V3::splat(*radius);
                r[axis.index()] = 1e9;
                Some(caixa(*center, r))
            }
            Region::And(parts) => {
                let mut acc: Option<Aabb> = None;
                for p in parts {
                    if let Some(b) = p.bounds() {
                        acc = Some(match acc {
                            None => b,
                            Some(a) => Aabb {
                                min: a.min.max(b.min),
                                max: a.max.min(b.max),
                            },
                        });
                    }
                }
                acc
            }
            Region::Or(parts) => {
                if parts.is_empty() {
                    return None;
                }
                let mut acc: Option<Aabb> = None;
                for p in parts {
                    let b = p.bounds()?;
                    acc = Some(match acc {
                        None => b,
                        Some(a) => Aabb {
                            min: a.min.min(b.min),
                            max: a.max.max(b.max),
                        },
                    });
                }
                acc
            }
        }
    }

    /// Testa um ponto.
    pub fn contains(&self, p: V3) -> bool {
        match self {
            Region::All => true,
            Region::Sphere { center, radius } => (p - *center).length_squared() <= radius * radius,
            Region::Ellipsoid { center, radii } => {
                let d = p - *center;
                // Raio zero em um eixo tornaria a região vazia; trata como
                // "sem restrição nesse eixo", que é o que o autor quis dizer.
                let n = |a: f64, r: f64| if r.abs() < 1e-12 { 0.0 } else { a / r };
                let q = V3::new(n(d.x, radii.x), n(d.y, radii.y), n(d.z, radii.z));
                q.length_squared() <= 1.0
            }
            Region::Box { min, max } => p.cmpge(*min).all() && p.cmple(*max).all(),
            Region::Slab { axis, min, max } => {
                let v = p[axis.index()];
                v >= *min && v <= *max
            }
            Region::Above { axis, value } => p[axis.index()] >= *value,
            Region::Below { axis, value } => p[axis.index()] <= *value,
            Region::Cylinder {
                axis,
                center,
                radius,
            } => {
                let [a, b] = axis.others();
                let (da, db) = (
                    p[a.index()] - center[a.index()],
                    p[b.index()] - center[b.index()],
                );
                da * da + db * db <= radius * radius
            }
            Region::Not(r) => !r.contains(p),
            Region::And(rs) => rs.iter().all(|r| r.contains(p)),
            Region::Or(rs) => rs.iter().any(|r| r.contains(p)),
        }
    }

    /// Interseção com outra região, achatando `And` encadeado.
    pub fn and(self, other: Region) -> Region {
        match (self, other) {
            (Region::And(mut a), Region::And(b)) => {
                a.extend(b);
                Region::And(a)
            }
            (Region::And(mut a), b) => {
                a.push(b);
                Region::And(a)
            }
            (a, Region::And(mut b)) => {
                b.insert(0, a);
                Region::And(b)
            }
            (a, b) => Region::And(vec![a, b]),
        }
    }

    /// União, achatando `Or` encadeado.
    pub fn or(self, other: Region) -> Region {
        match (self, other) {
            (Region::Or(mut a), Region::Or(b)) => {
                a.extend(b);
                Region::Or(a)
            }
            (Region::Or(mut a), b) => {
                a.push(b);
                Region::Or(a)
            }
            (a, Region::Or(mut b)) => {
                b.insert(0, a);
                Region::Or(b)
            }
            (a, b) => Region::Or(vec![a, b]),
        }
    }

    pub fn negated(self) -> Region {
        match self {
            Region::Not(inner) => *inner, // dupla negação se cancela
            other => Region::Not(Box::new(other)),
        }
    }

    /// Alimenta o hash. A etiqueta de variante entra primeiro, para que duas
    /// regiões de formas diferentes com os mesmos números não colidam.
    pub fn hash_into(&self, h: &mut Hasher) {
        let v3 = |h: &mut Hasher, v: &V3| {
            h.f64(v.x).f64(v.y).f64(v.z);
        };
        match self {
            Region::All => {
                h.str("all");
            }
            Region::Sphere { center, radius } => {
                h.str("sphere");
                v3(h, center);
                h.f64(*radius);
            }
            Region::Ellipsoid { center, radii } => {
                h.str("ellipsoid");
                v3(h, center);
                v3(h, radii);
            }
            Region::Box { min, max } => {
                h.str("box");
                v3(h, min);
                v3(h, max);
            }
            Region::Slab { axis, min, max } => {
                h.str("slab");
                h.u8(axis.index() as u8).f64(*min).f64(*max);
            }
            Region::Above { axis, value } => {
                h.str("above");
                h.u8(axis.index() as u8).f64(*value);
            }
            Region::Below { axis, value } => {
                h.str("below");
                h.u8(axis.index() as u8).f64(*value);
            }
            Region::Cylinder {
                axis,
                center,
                radius,
            } => {
                h.str("cylinder");
                h.u8(axis.index() as u8);
                v3(h, center);
                h.f64(*radius);
            }
            Region::Not(r) => {
                h.str("not");
                r.hash_into(h);
            }
            Region::And(rs) | Region::Or(rs) => {
                h.str(if matches!(self, Region::And(_)) { "and" } else { "or" });
                h.usize(rs.len());
                for r in rs {
                    r.hash_into(h);
                }
            }
        }
    }

    /// Dump legível, para o `.gbxg` e para o relatório.
    pub fn to_json(&self) -> Value {
        let v3 = |v: &V3| json!([v.x, v.y, v.z]);
        let ax = |a: &Axis| ["x", "y", "z"][a.index()];
        match self {
            Region::All => json!("all"),
            Region::Sphere { center, radius } => {
                json!({"sphere": {"center": v3(center), "radius": radius}})
            }
            Region::Ellipsoid { center, radii } => {
                json!({"ellipsoid": {"center": v3(center), "radii": v3(radii)}})
            }
            Region::Box { min, max } => json!({"box": {"min": v3(min), "max": v3(max)}}),
            Region::Slab { axis, min, max } => {
                json!({"slab": {"axis": ax(axis), "min": min, "max": max}})
            }
            Region::Above { axis, value } => json!({"above": {"axis": ax(axis), "value": value}}),
            Region::Below { axis, value } => json!({"below": {"axis": ax(axis), "value": value}}),
            Region::Cylinder {
                axis,
                center,
                radius,
            } => json!({"cylinder": {"axis": ax(axis), "center": v3(center), "radius": radius}}),
            Region::Not(r) => json!({"not": r.to_json()}),
            Region::And(rs) => json!({"and": rs.iter().map(|r| r.to_json()).collect::<Vec<_>>()}),
            Region::Or(rs) => json!({"or": rs.iter().map(|r| r.to_json()).collect::<Vec<_>>()}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(r: &Region) -> gbx_core::ContentHash {
        let mut hs = Hasher::with_domain("test");
        r.hash_into(&mut hs);
        hs.finish()
    }

    #[test]
    fn shapes_contain_what_they_should() {
        let s = Region::Sphere {
            center: V3::new(0.0, 1.0, 0.0),
            radius: 0.5,
        };
        assert!(s.contains(V3::new(0.0, 1.0, 0.0)));
        assert!(s.contains(V3::new(0.0, 1.5, 0.0)), "a borda está dentro");
        assert!(!s.contains(V3::new(0.0, 1.51, 0.0)));

        let e = Region::Ellipsoid {
            center: V3::ZERO,
            radii: V3::new(2.0, 0.5, 1.0),
        };
        assert!(e.contains(V3::new(1.9, 0.0, 0.0)));
        assert!(!e.contains(V3::new(0.0, 0.6, 0.0)));

        let b = Region::Box {
            min: V3::ZERO,
            max: V3::ONE,
        };
        assert!(b.contains(V3::splat(0.5)) && b.contains(V3::ZERO) && b.contains(V3::ONE));
        assert!(!b.contains(V3::new(1.1, 0.5, 0.5)));

        let c = Region::Cylinder {
            axis: Axis::Y,
            center: V3::ZERO,
            radius: 1.0,
        };
        assert!(c.contains(V3::new(0.9, 1000.0, 0.0)), "é infinito no eixo");
        assert!(!c.contains(V3::new(1.1, 0.0, 0.0)));

        assert!(Region::Above { axis: Axis::Y, value: 2.0 }.contains(V3::new(0.0, 2.0, 0.0)));
        assert!(Region::Below { axis: Axis::Z, value: -1.0 }.contains(V3::new(0.0, 0.0, -5.0)));
        assert!(Region::Slab { axis: Axis::X, min: -1.0, max: 1.0 }.contains(V3::ZERO));
    }

    #[test]
    fn ellipsoid_with_zero_radius_ignores_that_axis() {
        let e = Region::Ellipsoid {
            center: V3::ZERO,
            radii: V3::new(1.0, 0.0, 1.0),
        };
        assert!(e.contains(V3::new(0.0, 99.0, 0.0)), "Y sem restrição");
        assert!(!e.contains(V3::new(2.0, 0.0, 0.0)));
    }

    #[test]
    fn combinators_and_empty_cases() {
        assert!(Region::All.contains(V3::ZERO));
        assert!(Region::And(vec![]).contains(V3::ZERO), "conjunção vazia é tudo");
        assert!(!Region::Or(vec![]).contains(V3::ZERO), "disjunção vazia é nada");
        assert!(!Region::All.clone().negated().contains(V3::ZERO));

        let left = Region::Below { axis: Axis::X, value: 0.0 };
        let up = Region::Above { axis: Axis::Y, value: 0.0 };
        let both = left.clone().and(up.clone());
        assert!(both.contains(V3::new(-1.0, 1.0, 0.0)));
        assert!(!both.contains(V3::new(1.0, 1.0, 0.0)));
        let either = left.or(up);
        assert!(either.contains(V3::new(1.0, 1.0, 0.0)));
        assert!(!either.contains(V3::new(1.0, -1.0, 0.0)));
    }

    #[test]
    fn and_or_flatten_instead_of_nesting() {
        let a = Region::All.and(Region::All).and(Region::All);
        assert!(matches!(&a, Region::And(v) if v.len() == 3), "{a:?}");
        let o = Region::All.or(Region::All).or(Region::All);
        assert!(matches!(&o, Region::Or(v) if v.len() == 3), "{o:?}");
    }

    #[test]
    fn double_negation_cancels() {
        let r = Region::Sphere { center: V3::ZERO, radius: 1.0 };
        assert_eq!(r.clone().negated().negated(), r);
    }

    #[test]
    fn hash_distinguishes_variants_with_the_same_numbers() {
        let above = Region::Above { axis: Axis::X, value: 1.0 };
        let below = Region::Below { axis: Axis::X, value: 1.0 };
        assert_ne!(h(&above), h(&below), "a etiqueta de variante precisa entrar");
        let sphere = Region::Sphere { center: V3::ZERO, radius: 1.0 };
        assert_eq!(h(&sphere), h(&sphere.clone()));
        assert_ne!(h(&sphere), h(&Region::Sphere { center: V3::ZERO, radius: 1.001 }));
        // And e Or com os mesmos filhos têm de diferir
        let kids = vec![above.clone(), below.clone()];
        assert_ne!(h(&Region::And(kids.clone())), h(&Region::Or(kids)));
    }

    #[test]
    fn json_is_self_describing() {
        let r = Region::Ellipsoid {
            center: V3::new(0.0, 0.3, 0.05),
            radii: V3::new(0.125, 0.145, 0.15),
        }
        .and(Region::Above { axis: Axis::Z, value: 0.01 });
        let j = r.to_json();
        let s = serde_json::to_string(&j).unwrap();
        assert!(s.contains("ellipsoid") && s.contains("above") && s.contains("\"and\""), "{s}");
    }
}

#[cfg(test)]
mod bounds_tests {
    use super::*;

    #[test]
    fn an_intersection_takes_the_tightest_side_it_knows() {
        // Ilha inteira menos o miolo, mais um bosque pequeno: a caixa tem de
        // ser a do bosque, não a da ilha.
        let r = Region::And(vec![
            Region::Cylinder {
                axis: Axis::Y,
                center: V3::ZERO,
                radius: 40.0,
            },
            Region::Not(Box::new(Region::Cylinder {
                axis: Axis::Y,
                center: V3::ZERO,
                radius: 10.0,
            })),
            Region::Cylinder {
                axis: Axis::Y,
                center: V3::new(-24.0, 0.0, -15.0),
                radius: 13.0,
            },
        ]);
        let b = r.bounds().expect("a interseção conhece um lado");
        assert!((b.min.x - -37.0).abs() < 1e-9, "{b:?}");
        assert!((b.max.x - -11.0).abs() < 1e-9, "{b:?}");
        assert!((b.min.z - -28.0).abs() < 1e-9, "{b:?}");
        assert!((b.max.z - -2.0).abs() < 1e-9, "{b:?}");
    }

    #[test]
    fn a_half_space_and_a_complement_admit_no_box() {
        assert!(Region::All.bounds().is_none());
        assert!(Region::Above {
            axis: Axis::Z,
            value: 0.0
        }
        .bounds()
        .is_none());
        assert!(Region::Not(Box::new(Region::Sphere {
            center: V3::ZERO,
            radius: 1.0
        }))
        .bounds()
        .is_none());
    }

    /// União só sabe quando TODOS os lados sabem: um lado ilimitado torna a
    /// união ilimitada, e devolver a caixa do outro lado perderia pontos.
    #[test]
    fn a_union_with_one_unbounded_side_knows_nothing() {
        let r = Region::Or(vec![
            Region::Sphere {
                center: V3::ZERO,
                radius: 2.0,
            },
            Region::Above {
                axis: Axis::Y,
                value: 5.0,
            },
        ]);
        assert!(r.bounds().is_none());

        let só_limitadas = Region::Or(vec![
            Region::Sphere {
                center: V3::new(-10.0, 0.0, 0.0),
                radius: 2.0,
            },
            Region::Sphere {
                center: V3::new(10.0, 0.0, 0.0),
                radius: 3.0,
            },
        ]);
        let b = só_limitadas.bounds().unwrap();
        assert!((b.min.x - -12.0).abs() < 1e-9 && (b.max.x - 13.0).abs() < 1e-9, "{b:?}");
    }
}
