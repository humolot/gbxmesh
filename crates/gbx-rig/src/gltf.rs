//! Ponte para o exportador: esqueleto e pesos viram `SkinData`.

use gbx_core::V3;
use gbx_io::gltf::{Clip as IoClip, SkinData};

use crate::bind::{Skin, MAX_INFLUENCES};
use crate::skeleton::{Pose, Skeleton};

/// Uma animação: quadros com tempo e pose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub name: String,
    pub frames: Vec<(f64, Pose)>,
}

impl Clip {
    pub fn new(name: &str) -> Clip {
        Clip {
            name: name.to_string(),
            frames: Vec::new(),
        }
    }
    pub fn at(mut self, time: f64, pose: Pose) -> Clip {
        self.frames.push((time, pose));
        self
    }
}

/// Euler em graus para quatérnio `[x, y, z, w]`.
///
/// A ordem tem de ser a MESMA de `Pose::local`, que compõe Z, depois X,
/// depois Y — ou seja, a matriz é `Ry · Rx · Rz`. Trocar a ordem aqui daria
/// uma animação que não bate com o que o `pose_mesh` mostra, e o erro só
/// apareceria dentro da engine.
pub fn euler_to_quat(deg: V3) -> [f32; 4] {
    let q = glam::DQuat::from_euler(
        glam::EulerRot::YXZ,
        deg.y.to_radians(),
        deg.x.to_radians(),
        deg.z.to_radians(),
    );
    [q.x as f32, q.y as f32, q.z as f32, q.w as f32]
}

/// Monta o dado que o exportador consome.
pub fn skin_data(skel: &Skeleton, skin: &Skin, clips: &[Clip]) -> SkinData {
    let n = skel.len();
    let mut d = SkinData {
        joint_names: skel.joints.iter().map(|j| j.name.clone()).collect(),
        parents: skel.joints.iter().map(|j| j.parent).collect(),
        translations: Vec::with_capacity(n),
        inverse_bind: Vec::with_capacity(n),
        joints: Vec::with_capacity(skin.len()),
        weights: Vec::with_capacity(skin.len()),
        clips: Vec::new(),
    };
    for i in 0..n {
        let t = skel.local_bind(i).point(V3::ZERO);
        d.translations.push([t.x as f32, t.y as f32, t.z as f32]);
        // Matriz de bind inversa, em ordem de COLUNA. Só translação, então a
        // parte linear é a identidade e a última coluna é -cabeça.
        let h = skel.joints[i].head;
        d.inverse_bind.push([
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            -h.x as f32, -h.y as f32, -h.z as f32, 1.0,
        ]);
    }
    for i in 0..skin.len() {
        let mut j = [0u16; 4];
        let mut w = [0.0f32; 4];
        let fim = MAX_INFLUENCES.min(4);
        j[..fim].copy_from_slice(&skin.joints[i][..fim]);
        w[..fim].copy_from_slice(&skin.weights[i][..fim]);
        d.joints.push(j);
        d.weights.push(w);
    }
    for c in clips {
        if c.frames.is_empty() {
            continue;
        }
        let mut io = IoClip {
            name: c.name.clone(),
            times: c.frames.iter().map(|(t, _)| *t as f32).collect(),
            rotations: vec![Vec::new(); n],
        };
        // Só os ossos que realmente se mexem viram canal: um canal constante
        // por osso parado infla o arquivo e não anima nada.
        for (ji, trilha) in io.rotations.iter_mut().enumerate() {
            let mexe = c
                .frames
                .iter()
                .any(|(_, p)| p.euler.get(ji).copied().unwrap_or(V3::ZERO) != V3::ZERO);
            if !mexe {
                continue;
            }
            *trilha = c
                .frames
                .iter()
                .map(|(_, p)| euler_to_quat(p.euler.get(ji).copied().unwrap_or(V3::ZERO)))
                .collect();
        }
        d.clips.push(io);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Xform;

    /// O quatérnio da animação tem de descrever a MESMA rotação que o
    /// `pose_mesh` aplica. Convenções de Euler diferentes dão um personagem
    /// que posa certo no render e torto na engine.
    #[test]
    fn the_quaternion_matches_the_pose_used_for_rendering() {
        for e in [
            V3::new(0.0, 0.0, -70.0),
            V3::new(30.0, 0.0, 0.0),
            V3::new(0.0, 45.0, 0.0),
            V3::new(12.0, -25.0, 40.0),
        ] {
            let mut pose = Pose::rest(1);
            pose.set(0, e);
            let pelo_xform = pose.local(0);
            let q = euler_to_quat(e);
            let quat = glam::DQuat::from_xyzw(q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
            let pelo_quat = Xform::from_quat(quat);
            for p in [
                V3::new(1.0, 0.0, 0.0),
                V3::new(0.0, 1.0, 0.0),
                V3::new(0.0, 0.0, 1.0),
                V3::new(0.3, -0.7, 0.2),
            ] {
                let a = pelo_xform.point(p);
                let b = pelo_quat.point(p);
                // Tolerância de f32: o quatérnio sai em f32 porque é assim
                // que ele viaja no glTF, e o round-trip custa uns 3e-8.
                assert!(
                    (a - b).length() < 1e-6,
                    "euler {e:?} ponto {p:?}: {a:?} contra {b:?}"
                );
            }
        }
    }

    #[test]
    fn a_still_joint_gets_no_channel() {
        let mut s = Skeleton::default();
        let r = s.add("a", None, V3::ZERO, V3::Y);
        s.add("b", Some(r), V3::Y, V3::new(0.0, 2.0, 0.0));
        let skin = Skin::default();
        let mut p0 = Pose::rest(2);
        let mut p1 = Pose::rest(2);
        p1.set(1, V3::new(0.0, 0.0, 30.0));
        let _ = &mut p0;
        let c = Clip::new("acena").at(0.0, p0).at(1.0, p1);
        let d = skin_data(&s, &skin, &[c]);
        assert_eq!(d.clips.len(), 1);
        assert!(d.clips[0].rotations[0].is_empty(), "osso parado virou canal");
        assert_eq!(d.clips[0].rotations[1].len(), 2);
    }
}
