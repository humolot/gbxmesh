//! Desenho autoral na textura: olho, boca, sobrancelha, emblema, listra.
//!
//! O problema que isto resolve não é desenhar — é **onde**. Depois do
//! desdobramento, a UV de uma cabeça é um retalho sem relação óbvia com o
//! rosto: pedir ao autor que escreva "elipse preta em u=0,37 v=0,62" é pedir
//! que ele leia o atlas e adivinhe. Mude o desdobramento e todo o rosto
//! escorrega.
//!
//! Aqui o autor fala em METROS, no mundo: "elipse preta de dois centímetros
//! em 0,04 / 0,58 / 0,12, olhando para +Z". Cada texel do atlas já sabe sua
//! posição e sua normal no mundo — é o que o g-buffer guarda — então o
//! decalque é testado contra o mundo e pintado no atlas. O autor nunca toca
//! numa coordenada de textura, e redesdobrar não move nada.
//!
//! É projeção de adesivo, e tem as duas armadilhas de sempre: o adesivo
//! atravessa a cabeça e aparece na nuca, e gruda em superfície de perfil
//! esticado. `facing` e `depth` são os dois freios, e ambos têm padrão que
//! funciona.

use crate::Gbuffer;
use gbx_core::{color, Srgb, V3};
use gbx_render::Image;
use serde_json::{json, Value};

/// A forma do decalque, no plano do adesivo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Retângulo. `round` arredonda a quina, de 0 a 1.
    Rect { round: f64 },
    Ellipse,
    /// Anel: elipse vazada. `inner` é a fração do raio que fica de fora.
    Ring { inner: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    /// Nome, para o relatório poder dizer qual errou o alvo.
    pub name: String,
    /// Centro, em metros, no mundo.
    pub at: V3,
    /// Para onde o adesivo olha. É a normal que a superfície deve ter ali.
    pub dir: V3,
    /// Qual direção é "para cima" no adesivo. Zero deixa o motor escolher.
    pub up: V3,
    /// Largura e altura, em metros.
    pub size: (f64, f64),
    /// Giro em torno de `dir`, em graus.
    pub rotation: f64,
    pub shape: Shape,
    pub color: Srgb,
    /// Borda macia, de 0 (dura) a 1 (toda a metade do tamanho).
    pub softness: f64,
    /// Cosseno mínimo entre a normal do texel e `dir`.
    ///
    /// Sem isto o olho aparece também na nuca, porque a nuca está dentro da
    /// caixa de projeção. Meio é um bom padrão: pinta o que está voltado para
    /// o adesivo e nada que esteja de lado.
    pub facing: f64,
    /// Meia-espessura da caixa, ao longo de `dir`, em metros.
    ///
    /// É o segundo freio: `facing` sozinho não impede que uma segunda
    /// superfície paralela, atrás, receba o mesmo desenho.
    pub depth: f64,
}

impl Default for Decal {
    fn default() -> Self {
        Self {
            name: String::new(),
            at: V3::ZERO,
            dir: V3::Z,
            up: V3::ZERO,
            size: (0.05, 0.05),
            rotation: 0.0,
            shape: Shape::Ellipse,
            color: Srgb::hex(0x202020),
            softness: 0.15,
            facing: 0.5,
            depth: 0.08,
        }
    }
}

/// O que cada decalque conseguiu pintar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecalReport {
    /// Por decalque: nome e quantos texels ele pintou.
    pub painted: Vec<(String, usize)>,
    /// Texels válidos do atlas.
    pub texels: usize,
}

impl DecalReport {
    /// Decalques que não pintaram nada.
    ///
    /// É o sinal que importa, e o mesmo do kit modular: zero não é "pouco", é
    /// "errou o alvo". Ou o ponto está dentro da malha, ou `dir` aponta para o
    /// lado errado, ou a peça não tem UV ali. Nenhum desses dá erro sozinho —
    /// o build termina, a textura sai, e o rosto simplesmente não tem olho.
    pub fn missed(&self) -> Vec<&str> {
        self.painted
            .iter()
            .filter(|(_, n)| *n == 0)
            .map(|(s, _)| s.as_str())
            .collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "texels": self.texels,
            "decals": self.painted.iter()
                .map(|(n, c)| json!({ "decal": n, "texels": c }))
                .collect::<Vec<_>>(),
            "missed": self.missed(),
            "note": "a decal with zero texels missed its target: the point is inside the \
mesh, `dir` points the wrong way, or the part has no UV there",
        })
    }
}

/// O referencial do adesivo: direita e cima, já com o giro aplicado.
fn frame(d: &Decal) -> (V3, V3, V3) {
    let dir = if d.dir.length() > 1e-9 {
        d.dir.normalize()
    } else {
        V3::Z
    };
    // Um "cima" que não seja paralelo à direção. Y serve para quase tudo, e
    // quando a direção É Y — um decalque no chão ou no topo da cabeça — Z
    // assume. Sem esta troca o referencial degenera exatamente no caso de
    // quem desenha a careca.
    let cima = if d.up.length() > 1e-9 {
        d.up.normalize()
    } else if dir.y.abs() < 0.9 {
        V3::Y
    } else {
        V3::Z
    };
    let mut direita = cima.cross(dir);
    if direita.length() < 1e-9 {
        direita = V3::X;
    }
    let direita = direita.normalize();
    let cima = dir.cross(direita).normalize();
    let a = d.rotation.to_radians();
    let (s, c) = (a.sin(), a.cos());
    (dir, direita * c + cima * s, cima * c - direita * s)
}

/// Quanto o decalque cobre o ponto `(u, v)`, ambos de -1 a 1.
fn cobertura(forma: Shape, u: f64, v: f64, macio: f64) -> f64 {
    // Distância à borda, normalizada: 0 na borda, 1 no centro.
    let dentro = match forma {
        Shape::Rect { round } => {
            let r = round.clamp(0.0, 1.0);
            if r <= 1e-6 {
                (1.0 - u.abs()).min(1.0 - v.abs())
            } else {
                // Quina arredondada: fora do miolo, a distância é a do canto.
                let (qx, qy) = ((u.abs() - (1.0 - r)).max(0.0), (v.abs() - (1.0 - r)).max(0.0));
                if qx > 0.0 && qy > 0.0 {
                    (r - (qx * qx + qy * qy).sqrt()) / r.max(1e-9)
                } else {
                    (1.0 - u.abs()).min(1.0 - v.abs()) / r.max(1e-9)
                }
            }
        }
        Shape::Ellipse => 1.0 - (u * u + v * v).sqrt(),
        Shape::Ring { inner } => {
            let d = (u * u + v * v).sqrt();
            let i = inner.clamp(0.0, 0.98);
            (1.0 - d).min((d - i) / (1.0 - i).max(1e-9))
        }
    };
    if dentro <= 0.0 {
        return 0.0;
    }
    let m = macio.clamp(0.0, 1.0);
    if m <= 1e-6 {
        1.0
    } else {
        (dentro / m).min(1.0)
    }
}

/// Pinta os decalques sobre uma imagem já existente.
pub fn paint(base: &Image, g: &Gbuffer, decals: &[Decal]) -> (Image, DecalReport) {
    let mut img = base.clone();
    let mut report = DecalReport {
        painted: decals.iter().map(|d| (d.name.clone(), 0)).collect(),
        texels: g.covered(),
    };
    let size = g.size;
    for (di, d) in decals.iter().enumerate() {
        let (dir, direita, cima) = frame(d);
        let (mx, my) = ((d.size.0 * 0.5).max(1e-9), (d.size.1 * 0.5).max(1e-9));
        let mut contados = 0usize;
        for (i, (&p, &n)) in g.position.iter().zip(g.normal.iter()).enumerate() {
            if !g.valid[i] || n.dot(dir) < d.facing {
                continue;
            }
            let rel = p - d.at;
            if rel.dot(dir).abs() > d.depth {
                continue;
            }
            let (u, v) = (rel.dot(direita) / mx, rel.dot(cima) / my);
            if u.abs() > 1.0 || v.abs() > 1.0 {
                continue;
            }
            let a = cobertura(d.shape, u, v, d.softness);
            if a <= 0.0 {
                continue;
            }
            let (x, y) = (i % size, i / size);
            let antes = img.get(x, y);
            // Mistura em linear: misturar em sRGB escurece a transição, e numa
            // borda macia isso aparece como halo.
            let mut saida = [0u8; 4];
            for k in 0..3 {
                let b = color::to_linear(antes[k] as f64 / 255.0);
                // A cor do decalque é de autoria, em sRGB: converte para
                // linear antes de misturar, como tudo mais no motor.
                let n = color::to_linear([d.color.r, d.color.g, d.color.b][k]);
                saida[k] = (color::to_srgb(b * (1.0 - a) + n * a).clamp(0.0, 1.0) * 255.0).round()
                    as u8;
            }
            saida[3] = antes[3].max((a * 255.0).round() as u8);
            img.set(x, y, saida);
            contados += 1;
        }
        report.painted[di].1 = contados;
    }
    (img, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um g-buffer sintético: uma parede plana em z = 0, olhando para +Z.
    ///
    /// Montado à mão de propósito. Testar decalque através de desdobramento e
    /// assamento misturaria três coisas, e quando falhasse eu não saberia
    /// qual.
    fn parede(size: usize, normal: V3) -> Gbuffer {
        let mut g = Gbuffer {
            size,
            position: vec![V3::ZERO; size * size],
            normal: vec![normal; size * size],
            valid: vec![true; size * size],
        };
        for (i, p) in g.position.iter_mut().enumerate() {
            let (x, y) = (i % size, i / size);
            // Um metro de parede, centrada na origem.
            *p = V3::new(
                x as f64 / (size - 1) as f64 - 0.5,
                0.5 - y as f64 / (size - 1) as f64,
                0.0,
            );
        }
        g
    }

    fn adesivo() -> Decal {
        Decal {
            name: "alvo".into(),
            at: V3::ZERO,
            dir: V3::Z,
            size: (0.4, 0.2),
            softness: 0.0,
            color: Srgb::hex(0xFF0000),
            ..Default::default()
        }
    }

    #[test]
    fn a_decal_paints_where_it_was_told_in_metres() {
        let g = parede(64, V3::Z);
        let base = Image::new(64, 64, [255, 255, 255, 255]);
        let (img, r) = paint(&base, &g, &[adesivo()]);
        assert!(r.painted[0].1 > 0, "não pintou nada");
        assert!(r.missed().is_empty());

        // No centro é vermelho; a dois décimos de metro para cima, fora da
        // elipse de 0,2 de altura, continua branco.
        assert_eq!(img.get(32, 32)[0], 255);
        assert!(img.get(32, 32)[1] < 40, "o centro não ficou vermelho");
        assert!(img.get(32, 2)[1] > 200, "pintou fora da forma");
    }

    #[test]
    fn a_decal_facing_the_wrong_way_is_named_instead_of_silently_missing() {
        // ESTE é o sinal que importa. Ponto errado, direção invertida ou peça
        // sem UV não dão erro: o build termina, a textura sai, e o rosto
        // simplesmente não tem olho. O relatório tem que dizer qual.
        let g = parede(32, V3::Z);
        let base = Image::new(32, 32, [255, 255, 255, 255]);
        let invertido = Decal {
            dir: -V3::Z,
            ..adesivo()
        };
        let (_, r) = paint(&base, &g, &[invertido]);
        assert_eq!(r.painted[0].1, 0);
        assert_eq!(r.missed(), vec!["alvo"]);
        assert!(r.to_json()["missed"].as_array().unwrap().len() == 1);
    }

    #[test]
    fn the_depth_box_keeps_the_sticker_off_the_back_of_the_head() {
        // `facing` sozinho não basta: duas superfícies paralelas voltadas para
        // o mesmo lado — o rosto e uma mecha de cabelo atrás — passariam as
        // duas no teste de normal.
        let mut g = parede(32, V3::Z);
        for p in g.position.iter_mut() {
            p.z = 0.5; // a parede inteira meio metro atrás do adesivo
        }
        let base = Image::new(32, 32, [255, 255, 255, 255]);
        let (_, perto) = paint(
            &base,
            &g,
            &[Decal {
                depth: 1.0,
                ..adesivo()
            }],
        );
        let (_, longe) = paint(
            &base,
            &g,
            &[Decal {
                depth: 0.1,
                ..adesivo()
            }],
        );
        assert!(perto.painted[0].1 > 0, "a caixa funda devia alcançar");
        assert_eq!(longe.painted[0].1, 0, "a caixa rasa não devia alcançar");
    }

    #[test]
    fn a_decal_pointing_up_does_not_degenerate() {
        // Quem desenha a careca aponta o adesivo para +Y, e aí o "cima"
        // padrão é paralelo à direção. Sem a troca para Z o referencial
        // colapsa e a forma some.
        let g = parede(32, V3::Y);
        let base = Image::new(32, 32, [255, 255, 255, 255]);
        let (_, r) = paint(
            &base,
            &g,
            &[Decal {
                dir: V3::Y,
                size: (2.0, 2.0),
                ..adesivo()
            }],
        );
        assert!(r.painted[0].1 > 0, "o referencial degenerou com dir = +Y");
    }

    #[test]
    fn rotation_turns_the_shape_and_not_the_place() {
        let g = parede(64, V3::Z);
        let base = Image::new(64, 64, [255, 255, 255, 255]);
        let largo = Decal {
            shape: Shape::Rect { round: 0.0 },
            size: (0.5, 0.06),
            ..adesivo()
        };
        let (a, _) = paint(&base, &g, std::slice::from_ref(&largo));
        let (b, _) = paint(
            &base,
            &g,
            &[Decal {
                rotation: 90.0,
                ..largo
            }],
        );
        // Deitado pinta longe no eixo horizontal e não no vertical; em pé, o
        // contrário. O centro continua pintado nos dois.
        // Meia largura de 0,25 m cobre até o pixel 47; 0,03 m de meia altura
        // não chega ao pixel 8.
        assert!(a.get(44, 32)[1] < 40, "deitado não pintou na horizontal");
        assert!(a.get(32, 20)[1] > 200, "deitado pintou na vertical");
        assert!(b.get(44, 32)[1] > 200, "em pé pintou na horizontal");
        assert!(b.get(32, 20)[1] < 40, "em pé não pintou na vertical");
    }
}
