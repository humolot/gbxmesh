//! Dos segmentos para a malha.

use gbx_core::{Hasher, Srgb, V2, V3};
use gbx_curve::{sweep, Profile, SweepOptions};
use gbx_mesh::{Builder, Mesh};
use serde_json::{json, Value};

use crate::turtle::{Leaf, Segment};

#[derive(Clone, Debug, PartialEq)]
pub struct PlantMesh {
    /// Lados do perfil do galho mais grosso. Os finos ganham menos.
    pub sides: usize,
    /// Pontos novos por segmento, para o galho curvar em vez de quebrar.
    pub smooth: usize,
    pub bark: Srgb,
    /// Tamanho da folha. Zero não desenha folha.
    pub leaf_size: f64,
    /// Que forma a folha tem.
    pub leaf_shape: LeafShape,
    pub leaf: Srgb,
    /// Só folhas a partir desta profundidade: folha no tronco fica estranha.
    pub leaf_from_depth: usize,
}

impl Default for PlantMesh {
    fn default() -> PlantMesh {
        PlantMesh {
            sides: 7,
            smooth: 2,
            bark: Srgb::hex(0x7A5230),
            leaf_size: 0.0,
            leaf_shape: LeafShape::Cross,
            leaf: Srgb::hex(0x4E9E3E),
            leaf_from_depth: 1,
        }
    }
}

impl PlantMesh {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.usize(self.sides)
            .usize(self.smooth)
            .f64(self.leaf_size)
            .usize(self.leaf_shape as usize)
            .usize(self.leaf_from_depth)
            .f64(self.bark.r)
            .f64(self.bark.g)
            .f64(self.bark.b)
            .f64(self.leaf.r)
            .f64(self.leaf.g)
            .f64(self.leaf.b);
    }
    pub fn to_json(&self) -> Value {
        json!({
            "sides": self.sides, "smooth": self.smooth,
            "leaf_size": self.leaf_size, "leaf_from_depth": self.leaf_from_depth,
        })
    }
}

/// Junta segmentos que se encadeiam num caminho só.
///
/// Varrer segmento a segmento dá uma COSTURA em cada junta e multiplica a
/// contagem de triângulos por tampa: um galho de seis passos vira seis tubos
/// fechados em vez de um. Encadeando, o galho é uma curva só, e o
/// transporte paralelo mantém o perfil alinhado de ponta a ponta.
/// A forma de uma folha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeafShape {
    /// Duas placas cruzadas. É a folha barata e serve para copa cheia, onde a
    /// folha individual não é lida — só a massa.
    #[default]
    Cross,
    /// Lâmina: tira que afina até a ponta, levemente arqueada.
    ///
    /// É o que a cruz não consegue: agulha de conífera, folha de grama, franja
    /// de palmeira. Nessas plantas a folha É lida uma por uma, e duas placas
    /// cruzadas aparecem como o que são, dois retângulos.
    Blade,
}

pub fn chains(segments: &[Segment]) -> Vec<Vec<Segment>> {
    let mut usado = vec![false; segments.len()];
    // Quem começa onde: índice espacial grosseiro por posição arredondada.
    use std::collections::HashMap;
    let chave = |p: V3| -> [i64; 3] {
        [
            (p.x * 1e6).round() as i64,
            (p.y * 1e6).round() as i64,
            (p.z * 1e6).round() as i64,
        ]
    };
    let mut comeca: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, s) in segments.iter().enumerate() {
        comeca.entry(chave(s.a)).or_default().push(i);
    }

    let mut saida = Vec::new();
    for i in 0..segments.len() {
        if usado[i] {
            continue;
        }
        // Só começa cadeia quem não é continuação de ninguém do mesmo nível.
        let continua = segments.iter().enumerate().any(|(j, s)| {
            j != i && !usado[j] && chave(s.b) == chave(segments[i].a) && s.depth == segments[i].depth
        });
        if continua {
            continue;
        }
        let mut cadeia = vec![segments[i]];
        usado[i] = true;
        let mut atual = i;
        while let Some(lista) = comeca.get(&chave(segments[atual].b)) {
            // Continua pelo segmento do MESMO nível: o que muda de nível é
            // galho novo e começa a própria cadeia.
            let Some(&prox) = lista
                .iter()
                .find(|j| !usado[**j] && segments[**j].depth == segments[atual].depth)
            else {
                break;
            };
            cadeia.push(segments[prox]);
            usado[prox] = true;
            atual = prox;
        }
        saida.push(cadeia);
    }
    saida
}

/// Malha a planta inteira.
pub fn mesh_plant(segments: &[Segment], leaves: &[Leaf], o: &PlantMesh) -> Mesh {
    let mut pedacos: Vec<Mesh> = Vec::new();
    for cadeia in chains(segments) {
        let mut caminho: Vec<V3> = vec![cadeia[0].a];
        for s in &cadeia {
            caminho.push(s.b);
        }
        let r0 = cadeia[0].radius_a;
        let r1 = cadeia[cadeia.len() - 1].radius_b;
        if r0 <= 1e-6 {
            continue;
        }
        // Menos lados no galho fino: oito lados num graveto de dois
        // centímetros é custo que ninguém vê.
        let lados = (o.sides as f64 * (r0 / cadeia[0].radius_a.max(1e-9)).min(1.0))
            .round()
            .max(3.0) as usize;
        let lados = if cadeia[0].depth >= 2 {
            lados.min(5)
        } else {
            lados
        };
        let m = sweep(
            &caminho,
            &Profile::Circle {
                radius: r0,
                sides: lados,
            },
            &SweepOptions {
                smooth: o.smooth,
                scale: (1.0, (r1 / r0).clamp(0.02, 1.0)),
                caps: true,
                ..Default::default()
            },
            o.bark,
        );
        if !m.is_empty() {
            pedacos.push(m);
        }
    }
    if o.leaf_size > 0.0 {
        let folhas = mesh_leaves(leaves, o);
        if !folhas.is_empty() {
            pedacos.push(folhas);
        }
    }
    Mesh::join(pedacos.iter())
}

/// Folhas como cruz de dois quadriláteros.
///
/// Uma folha de um quadrilátero só some vista de trás, porque o motor
/// descarta a face pelo enrolamento. A cruz custa quatro triângulos e resolve
/// de todos os ângulos — é o truque de sempre, e aqui ele é geometria de
/// verdade, não um cartaz que gira com a câmera.
fn mesh_leaves(leaves: &[Leaf], o: &PlantMesh) -> Mesh {
    let mut b = Builder::new();
    let s = o.leaf_size;
    for f in leaves {
        if f.depth < o.leaf_from_depth {
            continue;
        }
        let frente = f.forward.normalize_or_zero();
        let cima = f.up.normalize_or_zero();
        let lado = cima.cross(frente).normalize_or_zero();
        if frente == V3::ZERO || lado == V3::ZERO {
            continue;
        }
        if o.leaf_shape == LeafShape::Blade {
            // Lâmina: quatro seções que afinam até a ponta, com um arco para
            // baixo. Reta e sem afinar ela seria uma tira, e tira não lê como
            // folha — o que o olho reconhece é a ponta.
            const N: usize = 4;
            let mut anel: Vec<[V3; 2]> = Vec::with_capacity(N + 1);
            for k in 0..=N {
                let u = k as f64 / N as f64;
                // Largura: cheia no meio, zero na ponta, estreita na base.
                let larg = s * 0.22 * (1.0 - u * u) * (0.45 + 0.55 * (u * 3.0).min(1.0));
                let arco = -s * 0.34 * u * u;
                let c = f.at + frente * (s * u) + cima * arco;
                anel.push([c - lado * larg, c + lado * larg]);
            }
            let n = cima;
            for k in 0..N {
                let (a, bb) = (anel[k], anel[k + 1]);
                for sinal in [1.0, -1.0] {
                    let nn = n * sinal;
                    let v: Vec<u32> = [a[0], a[1], bb[1], bb[0]]
                        .iter()
                        .map(|p| b.vertex(*p, nn, V2::ZERO, o.leaf))
                        .collect();
                    if sinal > 0.0 {
                        b.triangle(v[0], v[1], v[2]);
                        b.triangle(v[0], v[2], v[3]);
                    } else {
                        b.triangle(v[0], v[2], v[1]);
                        b.triangle(v[0], v[3], v[2]);
                    }
                }
            }
            continue;
        }
        // A folha nasce um pouco à frente da ponta do galho.
        let centro = f.at + frente * (s * 0.5);
        for (eixo, outro) in [(lado, cima), (cima, lado)] {
            let n = frente;
            let q = [
                centro - eixo * (s * 0.5) - outro * (s * 0.5),
                centro + eixo * (s * 0.5) - outro * (s * 0.5),
                centro + eixo * (s * 0.5) + outro * (s * 0.5),
                centro - eixo * (s * 0.5) + outro * (s * 0.5),
            ];
            let v: Vec<u32> = q
                .iter()
                .map(|p| b.vertex(*p, n, V2::ZERO, o.leaf))
                .collect();
            b.triangle(v[0], v[1], v[2]);
            b.triangle(v[0], v[2], v[3]);
            // E o verso, para a folha existir dos dois lados.
            let v2: Vec<u32> = q
                .iter()
                .map(|p| b.vertex(*p, -n, V2::ZERO, o.leaf))
                .collect();
            b.triangle(v2[0], v2[2], v2[1]);
            b.triangle(v2[0], v2[3], v2[2]);
        }
    }
    b.build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turtle::{grow, TurtleOptions};

    /// Um galho reto de seis passos tem de virar UMA cadeia, não seis.
    #[test]
    fn a_straight_branch_becomes_one_chain() {
        let (s, _) = grow("FFFFFF", &TurtleOptions::default());
        let c = chains(&s);
        assert_eq!(c.len(), 1, "{} cadeias", c.len());
        assert_eq!(c[0].len(), 6);
    }

    /// Cada galho é a própria cadeia, e o tronco continua a dele.
    #[test]
    fn each_branch_is_its_own_chain() {
        let (s, _) = grow("FF[+FF][-FF]FF", &TurtleOptions::default());
        let c = chains(&s);
        assert_eq!(c.len(), 3, "{:?}", c.iter().map(|x| x.len()).collect::<Vec<_>>());
        let tamanhos: Vec<usize> = {
            let mut v: Vec<usize> = c.iter().map(|x| x.len()).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(tamanhos, vec![2, 2, 4], "o tronco tinha de ter quatro");
    }

    /// Varrer por cadeia dá UMA peça, não dez tubos encostados.
    ///
    /// A economia de triângulos é real mas modesta — vem das tampas internas.
    /// O que importa mais é a continuidade: dez tubos encostados têm dez
    /// componentes, costura em cada junta, e tampa dentro do galho.
    #[test]
    fn chaining_gives_one_piece_instead_of_a_stack_of_tubes() {
        let (s, _) = grow("FFFFFFFFFF", &TurtleOptions::default());
        let o = PlantMesh::default();
        let junta = mesh_plant(&s, &[], &o);

        let solto: usize = s
            .iter()
            .map(|seg| {
                sweep(
                    &[seg.a, seg.b],
                    &Profile::Circle {
                        radius: seg.radius_a,
                        sides: o.sides,
                    },
                    &SweepOptions {
                        smooth: o.smooth,
                        ..Default::default()
                    },
                    o.bark,
                )
                .triangle_count()
            })
            .sum();
        assert!(
            junta.triangle_count() < solto,
            "cadeia {} contra solto {}",
            junta.triangle_count(),
            solto
        );
        // E o galho é UM componente, não dez.
        let t = junta.topology();
        assert_eq!(t.components, 1, "{t:?}");
        assert_eq!(t.open_edges, 0, "{t:?}");
    }

    /// A árvore inteira sai fechada: galho aberto vira buraco no colisor.
    #[test]
    fn the_whole_plant_is_closed() {
        let (s, l) = grow("F[+F[+FL][-FL]][-F[+FL][-FL]]F", &TurtleOptions::default());
        let m = mesh_plant(
            &s,
            &l,
            &PlantMesh {
                leaf_size: 0.0,
            leaf_shape: LeafShape::Cross,
                ..Default::default()
            },
        );
        let t = m.topology();
        assert_eq!(t.open_edges, 0, "{t:?}");
        assert_eq!(t.flipped_edges, 0, "{t:?}");
    }

    /// Folhas só a partir da profundidade pedida: folha no tronco fica feia.
    #[test]
    fn leaves_only_appear_past_the_requested_depth() {
        let (s, l) = grow("FL[+FL]", &TurtleOptions::default());
        assert_eq!(l.len(), 2);
        let com_tronco = mesh_plant(&s, &l, &PlantMesh {
            leaf_size: 0.1,
            leaf_from_depth: 0,
            ..Default::default()
        });
        let so_galho = mesh_plant(&s, &l, &PlantMesh {
            leaf_size: 0.1,
            leaf_from_depth: 1,
            ..Default::default()
        });
        // Oito triângulos por folha: duas lâminas, frente e verso.
        assert_eq!(
            com_tronco.triangle_count() - so_galho.triangle_count(),
            8,
            "uma folha de diferença"
        );
    }
}
