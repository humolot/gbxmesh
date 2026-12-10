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

/// Esqueleto humanoide com os nomes que o Humanoid da Unity espera.
///
/// Os nomes são o que faz o mapeamento automático funcionar; a hierarquia e
/// uma pose em T são o resto. **Não verifiquei em Unity** — não tenho Unity
/// aqui —, então isto é "nomeado segundo a documentação", não "testado".
pub fn humanoid(height: f64) -> Skeleton {
    let h = height.max(0.1);
    let mut s = Skeleton::default();
    let p = |x: f64, y: f64, z: f64| V3::new(x * h, y * h, z * h);

    let hips = s.add("Hips", None, p(0.0, 0.53, 0.0), p(0.0, 0.60, 0.0));
    let spine = s.add("Spine", Some(hips), p(0.0, 0.60, 0.0), p(0.0, 0.68, 0.0));
    let chest = s.add("Chest", Some(spine), p(0.0, 0.68, 0.0), p(0.0, 0.78, 0.0));
    let neck = s.add("Neck", Some(chest), p(0.0, 0.82, 0.0), p(0.0, 0.88, 0.0));
    s.add("Head", Some(neck), p(0.0, 0.88, 0.0), p(0.0, 0.97, 0.0));

    for (lado, sx) in [("Left", 1.0), ("Right", -1.0)] {
        let ombro = s.add(
            &format!("{lado}Shoulder"),
            Some(chest),
            p(0.03 * sx, 0.80, 0.0),
            p(0.09 * sx, 0.80, 0.0),
        );
        let braco = s.add(
            &format!("{lado}UpperArm"),
            Some(ombro),
            p(0.09 * sx, 0.80, 0.0),
            p(0.22 * sx, 0.80, 0.0),
        );
        let antebraco = s.add(
            &format!("{lado}LowerArm"),
            Some(braco),
            p(0.22 * sx, 0.80, 0.0),
            p(0.34 * sx, 0.80, 0.0),
        );
        s.add(
            &format!("{lado}Hand"),
            Some(antebraco),
            p(0.34 * sx, 0.80, 0.0),
            p(0.41 * sx, 0.80, 0.0),
        );

        let coxa = s.add(
            &format!("{lado}UpperLeg"),
            Some(hips),
            p(0.08 * sx, 0.53, 0.0),
            p(0.08 * sx, 0.29, 0.0),
        );
        let perna = s.add(
            &format!("{lado}LowerLeg"),
            Some(coxa),
            p(0.08 * sx, 0.29, 0.0),
            p(0.08 * sx, 0.06, 0.0),
        );
        s.add(
            &format!("{lado}Foot"),
            Some(perna),
            p(0.08 * sx, 0.06, 0.0),
            p(0.08 * sx, 0.02, 0.09),
        );
    }
    s
}
