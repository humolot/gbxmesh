//! O esqueleto e a pose.

use gbx_core::{Hasher, Xform, V3};
use serde_json::{json, Value};

/// Um osso.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    /// Índice do pai. `None` é raiz.
    pub parent: Option<usize>,
    /// Cabeça do osso, no espaço do MODELO, na pose de bind.
    pub head: V3,
    /// Ponta do osso. Dá comprimento e direção.
    ///
    /// Não é só enfeite: o skinning automático mede distância ao SEGMENTO
    /// cabeça-ponta, não ao ponto. Medir ao ponto faz o antebraço inteiro ser
    /// puxado pelo cotovelo e o pulso ficar sem dono.
    pub tail: V3,
}

impl Joint {
    pub fn length(&self) -> f64 {
        (self.tail - self.head).length()
    }
}

/// Hierarquia de ossos.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub joints: Vec<Joint>,
}

impl Skeleton {
    /// Acrescenta um osso e devolve o índice.
    ///
    /// O pai precisa já existir: um esqueleto é lido de cima para baixo, e
    /// permitir referência para a frente abriria a porta para ciclo.
    pub fn add(&mut self, name: &str, parent: Option<usize>, head: V3, tail: V3) -> usize {
        // `is_none_or` só estabilizou em 1.82 e o MSRV declarado é 1.80.
        debug_assert!(match parent {
            None => true,
            Some(p) => p < self.joints.len(),
        });
        self.joints.push(Joint {
            name: name.to_string(),
            parent,
            head,
            tail,
        });
        self.joints.len() - 1
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Transformação local do osso na pose de bind: só a translação da cabeça
    /// do pai até a sua.
    pub fn local_bind(&self, i: usize) -> Xform {
        let j = &self.joints[i];
        let origem = match j.parent {
            None => V3::ZERO,
            Some(p) => self.joints[p].head,
        };
        Xform::translate(j.head - origem)
    }

    /// Transformação do osso no espaço do modelo, na pose de bind.
    pub fn world_bind(&self, i: usize) -> Xform {
        Xform::translate(self.joints[i].head)
    }

    /// Matriz de bind inversa: leva do espaço do modelo ao espaço do osso.
    pub fn inverse_bind(&self, i: usize) -> Xform {
        Xform::translate(-self.joints[i].head)
    }

    /// Ossos na ordem em que podem ser avaliados: pai antes do filho.
    ///
    /// Como `add` exige o pai existente, a ordem de inserção já serve — mas
    /// depender disso em silêncio é frágil, e verificar custa nada.
    pub fn topological(&self) -> Vec<usize> {
        let mut ordem: Vec<usize> = (0..self.joints.len()).collect();
        ordem.sort_by_key(|i| self.depth(*i));
        ordem
    }

    pub fn depth(&self, mut i: usize) -> usize {
        let mut d = 0;
        while let Some(p) = self.joints[i].parent {
            i = p;
            d += 1;
            if d > self.joints.len() {
                break; // ciclo: não trava
            }
        }
        d
    }

    /// Distância entre dois ossos na hierarquia, contando pelo ancestral
    /// comum. Serve para denunciar peso vazado entre membros distantes.
    pub fn hops(&self, a: usize, b: usize) -> usize {
        let cadeia = |mut i: usize| -> Vec<usize> {
            let mut v = vec![i];
            let mut guarda = 0;
            while let Some(p) = self.joints[i].parent {
                i = p;
                v.push(i);
                guarda += 1;
                if guarda > self.joints.len() {
                    break;
                }
            }
            v
        };
        let (ca, cb) = (cadeia(a), cadeia(b));
        for (da, x) in ca.iter().enumerate() {
            if let Some(db) = cb.iter().position(|y| y == x) {
                return da + db;
            }
        }
        usize::MAX
    }

    pub fn hash_into(&self, h: &mut Hasher) {
        h.usize(self.joints.len());
        for j in &self.joints {
            h.str(&j.name);
            h.usize(j.parent.map(|p| p + 1).unwrap_or(0));
            h.f64(j.head.x).f64(j.head.y).f64(j.head.z);
            h.f64(j.tail.x).f64(j.tail.y).f64(j.tail.z);
        }
    }

    pub fn to_json(&self) -> Value {
        json!(self
            .joints
            .iter()
            .map(|j| json!({
                "name": j.name,
                "parent": j.parent.map(|p| self.joints[p].name.clone()),
                "head": [j.head.x, j.head.y, j.head.z],
                "tail": [j.tail.x, j.tail.y, j.tail.z],
                "length": (j.length() * 10_000.0).round() / 10_000.0,
            }))
            .collect::<Vec<_>>())
    }
}

/// Rotação local por osso, em graus de Euler aplicados em Z, X, Y.
///
/// Euler e não quatérnio na superfície de autoria porque quem escreve o modelo
/// pensa em "dobra o cotovelo 40 graus", não em quatro números. A exportação
/// converte.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    pub euler: Vec<V3>,
}

impl Pose {
    pub fn rest(n: usize) -> Pose {
        Pose {
            euler: vec![V3::ZERO; n],
        }
    }
    pub fn set(&mut self, i: usize, degrees: V3) {
        if i < self.euler.len() {
            self.euler[i] = degrees;
        }
    }
    /// Rotação local como transformação.
    pub fn local(&self, i: usize) -> Xform {
        let e = self.euler.get(i).copied().unwrap_or(V3::ZERO);
        Xform::rotate(gbx_core::Axis::Z, e.z)
            .then(Xform::rotate(gbx_core::Axis::X, e.x))
            .then(Xform::rotate(gbx_core::Axis::Y, e.y))
    }
}

/// Matrizes de pele: do espaço do modelo em bind para o espaço do modelo
/// posado, uma por osso.
pub fn skin_matrices(skel: &Skeleton, pose: &Pose) -> Vec<Xform> {
    let n = skel.len();
    let mut mundo = vec![Xform::IDENTITY; n];
    for i in skel.topological() {
        // Local = translação de bind, DEPOIS a rotação da pose. A ordem
        // importa: rotacionar depois de transladar gira em torno da cabeça do
        // osso; antes, giraria em torno da cabeça do pai.
        let local = pose.local(i).then(skel.local_bind(i));
        mundo[i] = match skel.joints[i].parent {
            None => local,
            Some(p) => local.then(mundo[p]),
        };
    }
    (0..n)
        .map(|i| skel.inverse_bind(i).then(mundo[i]))
        .collect()
}

/// Qual convenção de nome de osso emitir.
///
/// Nome de osso não é enfeite: é o que faz um personagem cair num rig que já
/// existe sem ninguém renomear nada. A Unity casa o Humanoid pelos nomes dela,
/// o Blender espera o metarig do Rigify, e metade dos pacotes de animação
/// prontos vem com os nomes do Mixamo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    /// `Hips`, `LeftUpperArm`, `LeftToes`. O que o Humanoid da Unity casa.
    Unity,
    /// Metarig do Rigify, do Blender: `spine`, `upper_arm.L`, `toe.L`.
    ///
    /// A cadeia da coluna do metarig tem SETE ossos (`spine` a `spine.006`) e
    /// a nossa tem cinco. Os nomes emitidos são os semanticamente certos, não
    /// os contíguos: `spine`, `spine.001`, `spine.003` (peito), `spine.004`
    /// (pescoço), `spine.006` (cabeça). Pular `.002` e `.005` parece estranho
    /// e é o que faz o retarget acertar — um subconjunto de um rig retargeta,
    /// um osso no lugar errado não.
    Rigify,
    /// `mixamorig:Hips`, `mixamorig:LeftForeArm`, `mixamorig:LeftToeBase`.
    Mixamo,
}

impl Naming {
    pub fn parse(s: &str) -> Option<Naming> {
        match s.to_ascii_lowercase().as_str() {
            "unity" => Some(Naming::Unity),
            "rigify" => Some(Naming::Rigify),
            "mixamo" => Some(Naming::Mixamo),
            _ => None,
        }
    }
}

/// Um osso canônico, independente de convenção.
///
/// A geração produz estes; a convenção só decide como escrevê-los. Assim um
/// esqueleto novo custa uma linha na tabela, e não um gerador por motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bone {
    Hips,
    Spine,
    Chest,
    Neck,
    Head,
    Shoulder,
    UpperArm,
    LowerArm,
    Hand,
    UpperLeg,
    LowerLeg,
    Foot,
    Toes,
}

/// Lado do corpo. `None` para os ossos do meio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Escreve o nome de um osso na convenção pedida.
pub fn bone_name(bone: Bone, side: Option<Side>, naming: Naming) -> String {
    use Bone::*;
    use Naming::*;
    let esquerda = side == Some(Side::Left);
    match naming {
        Unity => {
            let lado = match side {
                None => "",
                Some(Side::Left) => "Left",
                Some(Side::Right) => "Right",
            };
            let nucleo = match bone {
                Hips => "Hips",
                Spine => "Spine",
                Chest => "Chest",
                Neck => "Neck",
                Head => "Head",
                Shoulder => "Shoulder",
                UpperArm => "UpperArm",
                LowerArm => "LowerArm",
                Hand => "Hand",
                UpperLeg => "UpperLeg",
                LowerLeg => "LowerLeg",
                Foot => "Foot",
                Toes => "Toes",
            };
            format!("{lado}{nucleo}")
        }
        Rigify => {
            let sufixo = if side.is_none() {
                ""
            } else if esquerda {
                ".L"
            } else {
                ".R"
            };
            let nucleo = match bone {
                Hips => "spine",
                Spine => "spine.001",
                Chest => "spine.003",
                Neck => "spine.004",
                Head => "spine.006",
                Shoulder => "shoulder",
                UpperArm => "upper_arm",
                LowerArm => "forearm",
                Hand => "hand",
                UpperLeg => "thigh",
                LowerLeg => "shin",
                Foot => "foot",
                Toes => "toe",
            };
            format!("{nucleo}{sufixo}")
        }
        Mixamo => {
            let lado = match side {
                None => "",
                Some(Side::Left) => "Left",
                Some(Side::Right) => "Right",
            };
            let nucleo = match bone {
                Hips => "Hips",
                Spine => "Spine",
                Chest => "Spine1",
                Neck => "Neck",
                Head => "Head",
                Shoulder => "Shoulder",
                UpperArm => "Arm",
                LowerArm => "ForeArm",
                Hand => "Hand",
                UpperLeg => "UpLeg",
                LowerLeg => "Leg",
                Foot => "Foot",
                Toes => "ToeBase",
            };
            format!("mixamorig:{lado}{nucleo}")
        }
    }
}

/// Esqueleto humanoide com os nomes que o Humanoid da Unity espera.
///
/// Os nomes são o que faz o mapeamento automático funcionar; a hierarquia e
/// uma pose em T são o resto. **Não verifiquei em Unity** — não tenho Unity
/// aqui —, então isto é "nomeado segundo a documentação", não "testado".
pub fn humanoid(height: f64) -> Skeleton {
    humanoid_named(height, Naming::Unity)
}

/// Esqueleto humanoide na convenção de nomes pedida.
///
/// Mesma geometria, nomes diferentes. A pose é em T, os `.L` ficam em X
/// positivo (a esquerda de quem encara +Z) e a hierarquia é a que os três
/// motores esperam.
///
/// **Não verificado nos motores.** Os nomes vêm da documentação de cada um;
/// nenhum deles existe nesta máquina para conferir.
pub fn humanoid_named(height: f64, naming: Naming) -> Skeleton {
    use Bone::*;
    let h = height.max(0.1);
    let mut s = Skeleton::default();
    let p = |x: f64, y: f64, z: f64| V3::new(x * h, y * h, z * h);
    let n = |b: Bone, lado: Option<Side>| bone_name(b, lado, naming);

    let hips = s.add(&n(Hips, None), None, p(0.0, 0.53, 0.0), p(0.0, 0.60, 0.0));
    let spine = s.add(
        &n(Spine, None),
        Some(hips),
        p(0.0, 0.60, 0.0),
        p(0.0, 0.68, 0.0),
    );
    let chest = s.add(
        &n(Chest, None),
        Some(spine),
        p(0.0, 0.68, 0.0),
        p(0.0, 0.78, 0.0),
    );
    let neck = s.add(
        &n(Neck, None),
        Some(chest),
        p(0.0, 0.82, 0.0),
        p(0.0, 0.88, 0.0),
    );
    s.add(
        &n(Head, None),
        Some(neck),
        p(0.0, 0.88, 0.0),
        p(0.0, 0.97, 0.0),
    );

    for lado in [Side::Left, Side::Right] {
        let sx = if lado == Side::Left { 1.0 } else { -1.0 };
        let l = Some(lado);
        let ombro = s.add(
            &n(Shoulder, l),
            Some(chest),
            p(0.03 * sx, 0.80, 0.0),
            p(0.09 * sx, 0.80, 0.0),
        );
        let braco = s.add(
            &n(UpperArm, l),
            Some(ombro),
            p(0.09 * sx, 0.80, 0.0),
            p(0.22 * sx, 0.80, 0.0),
        );
        let antebraco = s.add(
            &n(LowerArm, l),
            Some(braco),
            p(0.22 * sx, 0.80, 0.0),
            p(0.34 * sx, 0.80, 0.0),
        );
        s.add(
            &n(Hand, l),
            Some(antebraco),
            p(0.34 * sx, 0.80, 0.0),
            p(0.41 * sx, 0.80, 0.0),
        );

        let coxa = s.add(
            &n(UpperLeg, l),
            Some(hips),
            p(0.08 * sx, 0.53, 0.0),
            p(0.08 * sx, 0.29, 0.0),
        );
        let perna = s.add(
            &n(LowerLeg, l),
            Some(coxa),
            p(0.08 * sx, 0.29, 0.0),
            p(0.08 * sx, 0.06, 0.0),
        );
        let pe = s.add(
            &n(Foot, l),
            Some(perna),
            p(0.08 * sx, 0.06, 0.0),
            p(0.08 * sx, 0.02, 0.09),
        );
        s.add(
            &n(Toes, l),
            Some(pe),
            p(0.08 * sx, 0.02, 0.09),
            p(0.08 * sx, 0.01, 0.15),
        );
    }
    s
}

#[cfg(test)]
mod nomes {
    use super::*;

    /// A GEOMETRIA é a mesma nas três convenções: só os nomes mudam. Um
    /// esqueleto que muda de forma com o nome seria dois esqueletos.
    #[test]
    fn the_convention_changes_names_and_nothing_else() {
        let u = humanoid_named(1.8, Naming::Unity);
        for conv in [Naming::Rigify, Naming::Mixamo] {
            let o = humanoid_named(1.8, conv);
            assert_eq!(o.len(), u.len(), "{conv:?}");
            for (a, b) in u.joints.iter().zip(&o.joints) {
                assert_eq!(a.head, b.head, "{conv:?}");
                assert_eq!(a.tail, b.tail, "{conv:?}");
                assert_eq!(a.parent, b.parent, "{conv:?}");
                assert_ne!(a.name, b.name, "{conv:?} repetiu o nome da Unity");
            }
        }
    }

    /// Os nomes que cada motor procura, escritos como eles procuram. Errar uma
    /// letra aqui custa o retarget inteiro, e é o único motivo de esta tabela
    /// existir.
    #[test]
    fn the_names_are_the_ones_each_engine_looks_for() {
        let esperado = [
            (Naming::Unity, ["Hips", "Chest", "LeftUpperArm", "RightLowerLeg", "LeftToes"]),
            (Naming::Rigify, ["spine", "spine.003", "upper_arm.L", "shin.R", "toe.L"]),
            (
                Naming::Mixamo,
                [
                    "mixamorig:Hips",
                    "mixamorig:Spine1",
                    "mixamorig:LeftArm",
                    "mixamorig:RightLeg",
                    "mixamorig:LeftToeBase",
                ],
            ),
        ];
        for (conv, nomes) in esperado {
            let s = humanoid_named(1.7, conv);
            for n in nomes {
                assert!(
                    s.index_of(n).is_some(),
                    "{conv:?} has no `{n}`; it has: {:?}",
                    s.joints.iter().map(|j| &j.name).collect::<Vec<_>>()
                );
            }
        }
    }

    /// `.L` fica em X positivo: é a esquerda de quem encara +Z, que é a
    /// convenção do motor inteiro. Trocar os lados dá um personagem que anda
    /// de costas para a animação.
    #[test]
    fn the_left_side_is_at_positive_x() {
        for conv in [Naming::Unity, Naming::Rigify, Naming::Mixamo] {
            let s = humanoid_named(1.8, conv);
            let esq = s.index_of(&bone_name(Bone::Hand, Some(Side::Left), conv)).unwrap();
            let dir = s.index_of(&bone_name(Bone::Hand, Some(Side::Right), conv)).unwrap();
            assert!(s.joints[esq].head.x > 0.0, "{conv:?}");
            assert!(s.joints[dir].head.x < 0.0, "{conv:?}");
        }
    }

    /// A hierarquia é a que os três esperam: mão pende do antebraço, que pende
    /// do braço, que pende do ombro, que pende do peito.
    #[test]
    fn the_chain_hangs_the_way_a_retarget_expects() {
        let s = humanoid_named(1.8, Naming::Rigify);
        let cadeia = ["hand.L", "forearm.L", "upper_arm.L", "shoulder.L", "spine.003"];
        for par in cadeia.windows(2) {
            let filho = s.index_of(par[0]).unwrap();
            let pai = s.index_of(par[1]).unwrap();
            assert_eq!(s.joints[filho].parent, Some(pai), "{par:?}");
        }
        // E o quadril é a raiz, sempre.
        assert_eq!(s.joints[s.index_of("spine").unwrap()].parent, None);
    }

    #[test]
    fn parse_accepts_the_three_and_refuses_the_rest() {
        assert_eq!(Naming::parse("rigify"), Some(Naming::Rigify));
        assert_eq!(Naming::parse("MIXAMO"), Some(Naming::Mixamo));
        assert_eq!(Naming::parse("Unity"), Some(Naming::Unity));
        assert_eq!(Naming::parse("blender"), None);
    }
}
