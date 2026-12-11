//! Os anéis e a costura.

use gbx_core::{hash::Hasher, Srgb, V2, V3};
use gbx_mesh::{Builder, Mesh};

/// Altura da cabeça como fração da altura total, antes do multiplicador.
pub(crate) const HEAD_FRACTION: f64 = 0.132;
/// Meia-largura de ombro como fração da altura, antes do multiplicador.
pub(crate) const SHOULDER_FRACTION: f64 = 0.115;

/// As medidas de um corpo.
///
/// Todas as larguras são MULTIPLICADORES de uma medida derivada da altura, não
/// metros. Assim `chest = 1.2` quer dizer "peito vinte por cento mais largo
/// que o normal para esta altura", e a mesma ficha serve para uma criança e
/// para um gigante. Largura em metros obrigaria a reescrever tudo a cada
/// mudança de altura, e é aí que um elenco perde a coerência.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proportions {
    pub height: f64,
    pub head: f64,
    pub neck: f64,
    pub shoulders: f64,
    pub chest: f64,
    pub waist: f64,
    pub hips: f64,
    pub arm: f64,
    pub leg: f64,
    /// Profundidade do tronco como fração da largura. Abaixo de 1 é um tronco
    /// achatado, de frente para trás.
    pub depth: f64,
    /// Lados de cada anel. Oito dá o facetado de baixa contagem; vinte e
    /// quatro já é liso.
    pub sides: usize,
    /// Até onde a manga desce no braço, de 0 a 1.
    pub sleeve: f64,
    /// Até onde a calça desce na perna, de 0 a 1.
    pub trouser: f64,
}

impl Default for Proportions {
    fn default() -> Self {
        Self {
            height: 1.75,
            head: 1.0,
            neck: 1.0,
            shoulders: 1.0,
            chest: 1.0,
            waist: 1.0,
            hips: 1.0,
            arm: 1.0,
            leg: 1.0,
            depth: 0.62,
            sides: 10,
            sleeve: 0.45,
            trouser: 0.88,
        }
    }
}

impl Proportions {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.f64(self.height)
            .f64(self.head)
            .f64(self.neck)
            .f64(self.shoulders)
            .f64(self.chest)
            .f64(self.waist)
            .f64(self.hips)
            .f64(self.arm)
            .f64(self.leg)
            .f64(self.depth)
            .usize(self.sides)
            .f64(self.sleeve)
            .f64(self.trouser);
    }

    pub(crate) fn sides(&self) -> usize {
        self.sides.clamp(4, 64)
    }
}

/// As cores de um corpo vestido.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub skin: Srgb,
    pub hair: Srgb,
    pub shirt: Srgb,
    pub trousers: Srgb,
    pub shoes: Srgb,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            skin: Srgb::hex(0xE4BE9C),
            hair: Srgb::hex(0x4A3426),
            shirt: Srgb::hex(0x4F7FC9),
            trousers: Srgb::hex(0x3B4458),
            shoes: Srgb::hex(0x2A2724),
        }
    }
}

/// Um anel de pontos em torno de um centro.
fn ring(centro: V3, direita: V3, frente: V3, rx: f64, rz: f64, lados: usize) -> Vec<V3> {
    (0..lados)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / lados as f64;
            centro + direita * (rx * a.cos()) + frente * (rz * a.sin())
        })
        .collect()
}

/// Costura uma sequência de anéis em quadriláteros.
///
/// Os vértices são COMPARTILHADOS entre anéis vizinhos. Gerar vértice por
/// quadrilátero daria o mesmo desenho e destruiria o motivo de existir deste
/// crate: sem aresta compartilhada não há laço, a pesagem volta a tratar cada
/// face sozinha e a malha deixa de dobrar como membro.
///
/// A normal é a direção radial do próprio anel. Média das faces daria quase o
/// mesmo num tubo e erraria nas pontas, onde um anel degenera.
fn stitch(
    b: &mut Builder,
    aneis: &[Vec<V3>],
    eixos: &[(V3, V3)],
    cores: &[Srgb],
    tampa_inicio: bool,
    tampa_fim: bool,
) {
    if aneis.len() < 2 {
        return;
    }
    let lados = aneis[0].len();
    let mut idx: Vec<Vec<u32>> = Vec::with_capacity(aneis.len());
    for (k, anel) in aneis.iter().enumerate() {
        let centro = anel.iter().fold(V3::ZERO, |a, p| a + *p) / lados as f64;
        let linha: Vec<u32> = anel
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let radial = (*p - centro).normalize_or_zero();
                let n = if radial.length() > 1e-9 {
                    radial
                } else {
                    eixos[k].0
                };
                let u = i as f64 / lados as f64;
                let v = k as f64 / (aneis.len() - 1) as f64;
                b.vertex(*p, n, V2::new(u, v), cores[k])
            })
            .collect();
        idx.push(linha);
    }
    for k in 0..aneis.len() - 1 {
        for i in 0..lados {
            let j = (i + 1) % lados;
            let (a, bb, c, d) = (idx[k][i], idx[k][j], idx[k + 1][j], idx[k + 1][i]);
            b.triangle(a, bb, c).triangle(a, c, d);
        }
    }
    for (tampa, k, inverte) in [(tampa_inicio, 0usize, true), (tampa_fim, aneis.len() - 1, false)] {
        if !tampa {
            continue;
        }
        let anel = &aneis[k];
        let centro = anel.iter().fold(V3::ZERO, |a, p| a + *p) / lados as f64;
        let n = if inverte { -eixos[k].1 } else { eixos[k].1 };
        let c = b.vertex(centro, n, V2::new(0.5, 0.5), cores[k]);
        for i in 0..lados {
            let j = (i + 1) % lados;
            if inverte {
                b.triangle(c, idx[k][j], idx[k][i]);
            } else {
                b.triangle(c, idx[k][i], idx[k][j]);
            }
        }
    }
}

/// Um membro: anéis ao longo de uma polilinha, com raio por anel.
#[allow(clippy::too_many_arguments)]
fn limb(
    b: &mut Builder,
    pontos: &[V3],
    raios: &[f64],
    cores: &[Srgb],
    lados: usize,
    achata: f64,
    tampas: bool,
) {
    let n = pontos.len();
    let mut aneis = Vec::with_capacity(n);
    let mut eixos = Vec::with_capacity(n);
    for k in 0..n {
        // Direção do membro no anel: a média das duas arestas vizinhas, para
        // o anel ficar na bissetriz na dobra. Usar só a aresta seguinte faria
        // o anel do joelho ficar perpendicular à coxa e o da panturrilha
        // perpendicular à canela, e o cotovelo sairia com um bico.
        let antes = if k > 0 { pontos[k] - pontos[k - 1] } else { V3::ZERO };
        let depois = if k + 1 < n { pontos[k + 1] - pontos[k] } else { V3::ZERO };
        let eixo = (antes.normalize_or_zero() + depois.normalize_or_zero()).normalize_or_zero();
        let eixo = if eixo.length() > 1e-9 { eixo } else { V3::Y };
        let frente = if eixo.z.abs() < 0.9 { V3::Z } else { V3::X };
        let direita = frente.cross(eixo).normalize_or_zero();
        let frente = eixo.cross(direita).normalize_or_zero();
        aneis.push(ring(
            pontos[k],
            direita,
            frente,
            raios[k],
            raios[k] * achata,
            lados,
        ));
        eixos.push((direita, eixo));
    }
    stitch(b, &aneis, &eixos, cores, tampas, tampas);
}

/// Uma caixa arredondada simples, para mão e pé.
fn block(b: &mut Builder, centro: V3, meia: V3, cor: Srgb) {
    let m = gbx_mesh::prims::cube(meia.x * 2.0, meia.y * 2.0, meia.z * 2.0, cor);
    let pos: Vec<V3> = (0..m.vertex_count()).map(|i| m.vertex(i) + centro).collect();
    let base = b.triangle_count();
    let _ = base;
    let normais = m.normals().map(|n| n.to_vec());
    let mut mapa = Vec::with_capacity(pos.len());
    for (i, p) in pos.iter().enumerate() {
        let n = normais
            .as_ref()
            .map(|ns| V3::new(ns[i][0] as f64, ns[i][1] as f64, ns[i][2] as f64))
            .unwrap_or(V3::Y);
        mapa.push(b.vertex(*p, n, V2::ZERO, cor));
    }
    for t in 0..m.triangle_count() {
        let idx = m.tri_indices(t);
        b.triangle(
            mapa[idx[0] as usize],
            mapa[idx[1] as usize],
            mapa[idx[2] as usize],
        );
    }
}

/// O esqueleto que combina com estas proporções.
pub(crate) fn skeleton_for(p: &Proportions, naming: gbx_rig::Naming) -> gbx_rig::Skeleton {
    // Por ora o esqueleto é o humanoide padrão na altura pedida. As larguras
    // mexem na malha, não nos ossos: um ombro mais largo move o vértice, e o
    // osso do ombro segue sendo o mesmo osso. Quando a diferença passar de
    // uns vinte por cento isto vai precisar acompanhar — e aí será uma
    // mudança consciente, não um descuido herdado.
    gbx_rig::humanoid_named(p.height, naming)
}

/// Acha um osso pelo papel, na convenção de nomes dada.
fn osso(
    s: &gbx_rig::Skeleton,
    b: gbx_rig::Bone,
    lado: Option<gbx_rig::Side>,
    naming: gbx_rig::Naming,
) -> Option<&gbx_rig::Joint> {
    let nome = gbx_rig::bone_name(b, lado, naming);
    s.joints.iter().find(|j| j.name == nome)
}

/// Monta o corpo inteiro, **sobre o esqueleto**.
///
/// Os membros seguem os ossos, não uma tabela própria. A primeira versão tinha
/// as duas coisas: a malha saía em pose A e o esqueleto em pose T. Nada
/// reclamava — o modelo abria, o render ficava bonito — e a pesagem teria
/// amarrado o braço a um osso que passa a trinta graus dele. Duas fontes para
/// a mesma verdade é uma a mais.
pub(crate) fn build(p: &Proportions, pal: &Palette, naming: gbx_rig::Naming) -> Mesh {
    use gbx_rig::{Bone, Side};
    let h = p.height.max(0.2);
    let lados = p.sides();
    let esq = skeleton_for(p, naming);
    let j = |b: Bone, l: Option<Side>| {
        osso(&esq, b, l, naming)
            .map(|x| (x.head, x.tail))
            .unwrap_or((V3::ZERO, V3::Y))
    };
    let mut b = Builder::new();

    // As alturas vêm dos OSSOS; só as larguras são da ficha de proporções.
    let (quadril, _) = j(Bone::Hips, None);
    let (_, cintura) = j(Bone::Spine, None);
    let (_, peito) = j(Bone::Chest, None);
    let (pescoco_base, pescoco_topo) = j(Bone::Neck, None);
    let (cabeca_base, cabeca_topo) = j(Bone::Head, None);
    let quadril_y = quadril.y;
    let cintura_y = cintura.y;
    let peito_y = peito.y;
    let ombro_y = j(Bone::Shoulder, Some(Side::Left)).0.y;
    let pescoco_y = pescoco_base.y;
    let r_quadril = 0.098 * h * p.hips;
    let r_cintura = 0.088 * h * p.waist;
    let r_peito = 0.105 * h * p.chest;
    let r_ombro = SHOULDER_FRACTION * h * p.shoulders;
    let r_pescoco = 0.040 * h * p.neck;

    // --- tronco ---
    b.begin("tronco");
    let tronco_y = [
        quadril_y - 0.03 * h,
        quadril_y,
        cintura_y,
        peito_y,
        ombro_y,
        pescoco_y,
    ];
    let tronco_r = [
        r_quadril * 0.92,
        r_quadril,
        r_cintura,
        r_peito,
        r_ombro,
        r_pescoco * 1.5,
    ];
    let tronco_c = [
        pal.trousers,
        pal.trousers,
        pal.shirt,
        pal.shirt,
        pal.shirt,
        pal.shirt,
    ];
    let pontos: Vec<V3> = tronco_y.iter().map(|y| V3::new(0.0, *y, 0.0)).collect();
    limb(
        &mut b,
        &pontos,
        &tronco_r,
        &tronco_c,
        lados,
        p.depth,
        true,
    );

    // --- pescoço e cabeça ---
    b.begin("pescoco");
    // O OSSO da cabeça não é o tamanho da cabeça: ele vai da base do crânio
    // ao topo e ignora a mandíbula, o queixo e tudo o que fica à frente.
    // Tomá-lo como medida deu uma cabeça de treze centímetros num corpo de
    // 1,75 — dezenove cabeças de altura, que não é figura humana nem
    // caricatura, é erro.
    let _ = cabeca_topo;
    let cabeca_h = HEAD_FRACTION * h * p.head;
    let cabeca_c = cabeca_base.y + cabeca_h * 0.40;
    let pescoco: Vec<V3> = [pescoco_base, pescoco_topo].to_vec();
    limb(
        &mut b,
        &pescoco,
        &[r_pescoco, r_pescoco * 0.95],
        &[pal.skin, pal.skin],
        lados,
        0.9,
        false,
    );
    b.begin("cabeca");
    // A cabeça é uma sequência de anéis num meridiano: oito latitudes mais os
    // dois polos. Esfera por subdivisão daria triângulo igual em todo lugar e
    // nenhuma aresta acompanhando a mandíbula.
    const LAT: usize = 8;
    let mut pontos = Vec::with_capacity(LAT);
    let mut raios = Vec::with_capacity(LAT);
    let mut cores = Vec::with_capacity(LAT);
    for k in 0..LAT {
        let t = k as f64 / (LAT - 1) as f64;
        let ang = std::f64::consts::PI * (0.08 + 0.84 * t);
        let y = cabeca_c - cabeca_h * 0.5 * ang.cos();
        let r = cabeca_h * 0.43 * ang.sin().max(0.2);
        pontos.push(V3::new(0.0, y, 0.0));
        raios.push(r);
        // O cabelo cobre a calota: a cor vem da latitude, não de outra peça.
        cores.push(if t < 0.34 { pal.hair } else { pal.skin });
    }
    limb(&mut b, &pontos, &raios, &cores, lados, 1.0, true);

    // --- braços ---
    //
    // O caminho é a cadeia ombro → braço → antebraço → mão, lida do esqueleto.
    for (lado, side) in [("L", Side::Left), ("R", Side::Right)] {
        b.begin(&format!("braco_{lado}"));
        let r_braco = 0.040 * h * p.arm;
        let (ombro_a, ombro_b) = j(Bone::Shoulder, Some(side));
        let (_, cotovelo) = j(Bone::UpperArm, Some(side));
        let (_, punho) = j(Bone::LowerArm, Some(side));
        let (mao_a, mao_b) = j(Bone::Hand, Some(side));
        let _ = ombro_a;
        // CINCO anéis no braço, não sete.
        //
        // A regra do manual é "mais anéis na dobra". Eu segui: pus dois
        // vizinhos flanqueando o cotovelo, primeiro a uma fração do osso e
        // depois à distância do raio. Medidas as duas versões contra a de
        // cinco anéis, no mesmo ângulo e com os mesmos pesos:
        //
        //   cotovelo 85°          5 invertidos com cinco, 10 com sete
        //   joelho 100°          30 invertidos com cinco, 36 com sete
        //   cotovelo 85° + ombro 36 invertidos com cinco, 45 com sete
        //
        // Os anéis extras **pioraram** tudo, e custavam cento e noventa e dois
        // triângulos. O motivo, olhando depois: a mistura linear colapsa numa
        // faixa em volta da junta, e anel a mais dentro dessa faixa é só mais
        // superfície para dobrar sobre si mesma.
        //
        // (A primeira comparação que fiz dizia "idêntico". Era binário velho:
        // o `cargo build` não tinha pegado a edição, e eu medi a versão de
        // sete anéis duas vezes. Conferir que o artefato mudou é parte da
        // medida.)
        let pontos = vec![
            ombro_b,
            ombro_b.lerp(cotovelo, 0.5),
            cotovelo,
            cotovelo.lerp(punho, 0.55),
            punho,
        ];
        let raios = [
            r_braco * 1.25,
            r_braco * 1.04,
            r_braco * 0.92,
            r_braco * 0.82,
            r_braco * 0.76,
        ];
        let cores: Vec<Srgb> = (0..5)
            .map(|k| {
                if k as f64 / 4.0 <= p.sleeve {
                    pal.shirt
                } else {
                    pal.skin
                }
            })
            .collect();
        limb(&mut b, &pontos, &raios, &cores, lados, 0.95, true);
        block(
            &mut b,
            mao_a.lerp(mao_b, 0.5),
            V3::new(0.022 * h, 0.026 * h, 0.016 * h),
            pal.skin,
        );
    }

    // --- pernas ---
    for (lado, side) in [("L", Side::Left), ("R", Side::Right)] {
        b.begin(&format!("perna_{lado}"));
        let r_perna = 0.055 * h * p.leg;
        let (quadril_j, joelho) = j(Bone::UpperLeg, Some(side));
        let (_, tornozelo) = j(Bone::LowerLeg, Some(side));
        let (pe_a, pe_b) = j(Bone::Foot, Some(side));
        let pontos = vec![
            quadril_j,
            quadril_j.lerp(joelho, 0.55),
            joelho,
            joelho.lerp(tornozelo, 0.55),
            tornozelo,
        ];
        let raios = [
            r_perna * 1.12,
            r_perna * 0.95,
            r_perna * 0.80,
            r_perna * 0.74,
            r_perna * 0.60,
        ];
        let cores: Vec<Srgb> = (0..5)
            .map(|k| {
                if k as f64 / 4.0 <= p.trouser {
                    pal.trousers
                } else {
                    pal.skin
                }
            })
            .collect();
        limb(&mut b, &pontos, &raios, &cores, lados, 0.92, true);
        block(
            &mut b,
            pe_a.lerp(pe_b, 0.5) + V3::new(0.0, 0.0, 0.035 * h),
            V3::new(0.032 * h, 0.024 * h, 0.072 * h),
            pal.shoes,
        );
    }

    b.build()
}
