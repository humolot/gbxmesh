//! Corpo humanoide paramétrico: anéis costurados ao longo do esqueleto.
//!
//! O motor já sabia fazer corpo por campo de distância, e o resultado deforma
//! mal. Contorno dual entrega malha ISOTRÓPICA: triângulos do mesmo tamanho em
//! todo lugar, sem relação com onde o corpo dobra. Um cotovelo precisa de
//! anéis **em volta** do braço, juntos perto da dobra — e isso não é um ajuste
//! do contorno dual, é outra coisa.
//!
//! Aqui o corpo nasce do esqueleto. Cada osso vira uma sequência de anéis; os
//! anéis viram quadriláteros; o quadrilátero segue o membro. A topologia de
//! laço sai de graça, e com ela a pesagem fica limpa: um vértice do anel do
//! cotovelo tem dois ossos por perto e nenhum outro.
//!
//! O que este gerador **não** é: um corpo orgânico sem costura. Braço e tronco
//! são peças separadas que se interpenetram no ombro, como num boneco de
//! baixa contagem. Para pele contínua — ombro que amassa, axila fechada — o
//! caminho é outro, e este bloco não finge o contrário.
//!
//! A ordem dos vértices depende só das CONTAGENS, nunca das proporções. Dois
//! corpos de medidas diferentes têm a mesma malha vértice a vértice, e é isso
//! que permite tirar a diferença entre eles e chamar de morph.

mod rings;
pub use rings::{Palette, Proportions};

use gbx_core::{hash::Hasher, Srgb};
use gbx_mesh::Mesh;
use serde_json::{json, Value};

/// O que o corpo conta de si.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyReport {
    pub triangles: usize,
    pub vertices: usize,
    pub parts: usize,
    /// Altura medida da malha, em metros.
    ///
    /// Separada da altura PEDIDA de propósito: o sapato e o cabelo somam, e
    /// um corpo de 1,80 pedido que mede 1,84 não é erro, mas também não é o
    /// que o autor escreveu. O número diz a diferença em vez de escondê-la.
    pub measured_height: f64,
    pub asked_height: f64,
    /// Largura de ombro a ombro.
    pub shoulder_span: f64,
    /// Razão entre a altura e a altura da cabeça.
    ///
    /// Sete e meio é adulto realista; cinco é heroico estilizado; três é
    /// caricatura. É o número que diz, de longe, que tipo de figura saiu.
    pub heads_tall: f64,
}

impl BodyReport {
    pub fn to_json(&self) -> Value {
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        json!({
            "triangles": self.triangles,
            "vertices": self.vertices,
            "parts": self.parts,
            "measured_height": r(self.measured_height),
            "asked_height": r(self.asked_height),
            "shoulder_span": r(self.shoulder_span),
            "heads_tall": r(self.heads_tall),
        })
    }
}

/// Um corpo a gerar.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub proportions: Proportions,
    pub palette: Palette,
    /// Convenção de nome dos ossos do esqueleto que acompanha o corpo.
    pub naming: gbx_rig::Naming,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            proportions: Proportions::default(),
            palette: Palette::default(),
            naming: gbx_rig::Naming::Unity,
        }
    }
}

impl Body {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.str("body");
        self.proportions.hash_into(h);
        let c = |h: &mut Hasher, s: Srgb| {
            h.f64(s.r).f64(s.g).f64(s.b);
        };
        for s in [
            self.palette.skin,
            self.palette.hair,
            self.palette.shirt,
            self.palette.trousers,
            self.palette.shoes,
        ] {
            c(h, s);
        }
        h.usize(self.naming as usize);
    }

    /// O esqueleto que combina com estas proporções.
    pub fn skeleton(&self) -> gbx_rig::Skeleton {
        rings::skeleton_for(&self.proportions, self.naming)
    }

    pub fn build(&self) -> (Mesh, BodyReport) {
        let mesh = rings::build(&self.proportions, &self.palette, self.naming);
        let b = mesh.bounds();
        let altura = b.map(|b| b.max.y - b.min.y).unwrap_or(0.0);
        let p = &self.proportions;
        let cabeca = p.height * rings::HEAD_FRACTION * p.head;
        let report = BodyReport {
            triangles: mesh.triangle_count(),
            vertices: mesh.vertex_count(),
            parts: mesh.parts().len(),
            measured_height: altura,
            asked_height: p.height,
            shoulder_span: p.height * rings::SHOULDER_FRACTION * p.shoulders * 2.0,
            heads_tall: if cabeca > 1e-9 { altura / cabeca } else { 0.0 },
        };
        (mesh, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rings::Proportions;

    fn corpo(p: Proportions) -> Body {
        Body {
            proportions: p,
            ..Default::default()
        }
    }

    #[test]
    fn two_bodies_of_different_sizes_have_the_same_mesh_vertex_for_vertex() {
        // É o que permite chamar a diferença entre dois corpos de morph. Se a
        // contagem ou a ordem mudasse com a medida, o delta seria lixo — e
        // lixo que o glTF aceita sem reclamar.
        let a = corpo(Proportions::default()).build().0;
        let b = corpo(Proportions {
            height: 2.4,
            shoulders: 1.6,
            waist: 0.5,
            head: 1.8,
            ..Default::default()
        })
        .build()
        .0;
        assert_eq!(a.vertex_count(), b.vertex_count());
        assert_eq!(a.indices(), b.indices());
        assert_eq!(a.parts().len(), b.parts().len());
        // E são corpos DIFERENTES: iguais seria o pior dos dois mundos.
        assert_ne!(a.positions(), b.positions());
    }

    #[test]
    fn the_mesh_follows_the_skeleton_it_ships_with() {
        // A primeira versão tinha duas fontes para a mesma verdade: a malha
        // saía em pose A e o esqueleto em pose T. Nada reclamava, e a pesagem
        // teria amarrado o braço a um osso a trinta graus dele.
        let c = corpo(Proportions::default());
        let (m, _) = c.build();
        let s = c.skeleton();
        let mao = s
            .joints
            .iter()
            .find(|j| j.name.contains("LeftHand"))
            .expect("sem mão esquerda");
        let b = m.bounds().unwrap();
        // A mão do esqueleto tem de cair dentro da malha, com a folga de um
        // punho. Em pose A ela ficaria vinte centímetros abaixo.
        assert!(
            (mao.head.y - b.max.y).abs() < 0.6 && mao.head.x < b.max.x + 0.05,
            "o osso da mão saiu da malha: {mao:?} contra {b:?}"
        );
        let ponta = m
            .positions()
            .iter()
            .map(|p| p[0] as f64)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (ponta - mao.tail.x).abs() < 0.08,
            "a ponta da malha ({ponta:.3}) não bate com a ponta do osso ({:.3})",
            mao.tail.x
        );
    }

    #[test]
    fn the_report_separates_asked_height_from_measured() {
        // Sapato e cabelo somam. Um corpo de 1,80 pedido que mede 1,84 não é
        // erro, mas também não é o que o autor escreveu.
        let (_, r) = corpo(Proportions {
            height: 1.8,
            ..Default::default()
        })
        .build();
        assert_eq!(r.asked_height, 1.8);
        assert!((r.measured_height - 1.8).abs() < 0.15, "{r:?}");
        assert!(r.measured_height != r.asked_height);
    }

    #[test]
    fn heads_tall_tells_what_kind_of_figure_came_out() {
        // Sete e meio é adulto; três é caricatura. É o número que diz, de
        // longe, se as proporções saíram do que o autor queria.
        let adulto = corpo(Proportions::default()).build().1;
        let caricato = corpo(Proportions {
            head: 2.2,
            ..Default::default()
        })
        .build()
        .1;
        assert!(
            (6.5..8.5).contains(&adulto.heads_tall),
            "adulto deu {} cabeças",
            adulto.heads_tall
        );
        assert!(
            caricato.heads_tall < adulto.heads_tall * 0.6,
            "cabeça dobrada não encolheu a contagem: {}",
            caricato.heads_tall
        );
    }

    #[test]
    fn the_body_is_made_of_named_parts() {
        let (m, r) = corpo(Proportions::default()).build();
        let nomes: Vec<&str> = m.parts().iter().map(|p| p.name.as_str()).collect();
        for esperado in ["tronco", "cabeca", "braco_L", "braco_R", "perna_L", "perna_R"] {
            assert!(nomes.contains(&esperado), "falta a parte `{esperado}`: {nomes:?}");
        }
        assert_eq!(r.parts, m.parts().len());
    }
}
