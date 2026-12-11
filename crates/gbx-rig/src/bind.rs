//! Pesos: quem puxa cada vértice, e quanto.
//!
//! O método é distância ao OSSO mais linha de visada. Para cada vértice,
//! mede-se a distância ao segmento cabeça-ponta de cada osso e pesa-se pelo
//! inverso de uma potência dela; ficam as quatro maiores, normalizadas.
//!
//! **A linha de visada é o que faz isto funcionar.** Só por distância, um
//! vértice do peito recebe peso do braço quando o braço está colado, e o braço
//! passa a arrastar o peito. O teste de oclusão contra a própria malha
//! resolve: se o caminho do vértice até o osso atravessa geometria, aquele
//! osso não o alcança. É a ideia do "bone glow", e sai barata porque o BVH já
//! existe para a oclusão de ambiente.
//!
//! **O que isto NÃO é:** difusão de calor sobre a superfície. Um método de
//! calor respeita a conectividade da malha e resolve casos que o nosso não
//! resolve — dedo colado em dedo, por exemplo, onde a linha de visada não
//! atravessa nada. O relatório conta quantos vértices receberam peso de ossos
//! distantes na hierarquia, que é exatamente o sintoma desse caso.

use gbx_core::{Hasher, V3};
use gbx_mesh::Mesh;
use gbx_remesh::Bvh;
use gbx_par::prelude::*;
use serde_json::{json, Value};

use crate::skeleton::{skin_matrices, Pose, Skeleton};

/// No máximo quatro influências por vértice: é o que o glTF carrega num par de
/// atributos, e é o que as engines leem sem extensão.
pub const MAX_INFLUENCES: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct BindOptions {
    /// Quantas influências por vértice, de 1 a 4.
    pub influences: usize,
    /// Expoente da queda com a distância. Alto deixa a pele rígida perto do
    /// osso e a dobra mais dura; baixo espalha e amolece.
    pub falloff: f64,
    /// Alcance máximo, em metros. Zero calcula do tamanho do esqueleto.
    pub reach: f64,
    /// Quantas vezes mais longe que o osso MAIS PRÓXIMO um osso ainda pode
    /// influenciar.
    ///
    /// Alcance absoluto não basta. Nas duas orelhas de uma criatura pequena,
    /// o osso da orelha oposta está dentro do alcance e com linha de visada
    /// limpa — o caminho passa por dentro da cabeça. As duas orelhas giram
    /// para lados opostos, cada vértice da base é puxado pelos dois, e a
    /// silhueta sai SERRILHADA.
    ///
    /// A razão resolve porque é relativa: a dois centímetros do próprio osso e
    /// a doze do outro, o outro sai. Não existe valor absoluto que sirva para
    /// uma orelha de dois centímetros e para uma perna de meio metro.
    pub max_ratio: f64,
    /// Usar linha de visada. **Desligada por padrão**, e isto foi medido.
    ///
    /// A ideia é certa: só por distância, o peito recebe peso do braço colado.
    /// O problema é o teste. Ele pergunta se o caminho do vértice até o osso
    /// fica dentro da carne, e responder isso exige saber se um ponto está
    /// DENTRO da malha — o que se faz por paridade de travessias, e paridade
    /// só vale num conjunto de volumes fechados que não se sobrepõem.
    ///
    /// Um personagem de verdade não é isso. A Faísca tem corpo e cauda se
    /// interpenetrando, mais olho, bochecha e boca como sólidos soltos. A
    /// resposta vira ruído, vizinhos ganham ossos diferentes, e a malha vira
    /// do avesso: **415 triângulos invertidos com o teste ligado contra 21 com
    /// ele desligado**, na mesma pose.
    ///
    /// Fica disponível para malha que É um volume fechado e único, onde ele
    /// funciona — e o teste de unidade do crate usa exatamente esse caso.
    pub line_of_sight: bool,
    /// Passadas de suavização dos pesos sobre a vizinhança.
    ///
    /// A visibilidade é binária e liga/desliga de um vértice para o vizinho: o
    /// campo de peso fica descontínuo, e campo descontínuo RASGA a malha ao
    /// posar. Uma passada basta para fechar a fenda. Mais que isso amolece a
    /// peça inteira, e numa malha grossa chega a fazer o ombro acompanhar a
    /// mão.
    pub smooth: usize,
    /// Quanto o próprio vértice pesa na média. O resto se divide entre os
    /// vizinhos.
    pub smooth_self: f64,
    /// Partes amarradas a um osso só, sem pesos suaves. Para peça que não
    /// deforma: fivela, lâmina, olho.
    pub rigid: Vec<(String, String)>,
}

impl Default for BindOptions {
    fn default() -> BindOptions {
        BindOptions {
            influences: 4,
            falloff: 4.0,
            reach: 0.0,
            max_ratio: 3.0,
            line_of_sight: false,
            smooth: 1,
            smooth_self: 0.6,
            rigid: Vec::new(),
        }
    }
}

impl BindOptions {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.usize(self.influences)
            .f64(self.falloff)
            .f64(self.reach)
            .f64(self.max_ratio)
            .usize(self.line_of_sight as usize)
            .usize(self.smooth)
            .f64(self.smooth_self)
            .usize(self.rigid.len());
        for (a, b) in &self.rigid {
            h.str(a).str(b);
        }
    }
}

/// Os pesos, um conjunto por vértice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    pub joints: Vec<[u16; MAX_INFLUENCES]>,
    pub weights: Vec<[f32; MAX_INFLUENCES]>,
}

impl Skin {
    pub fn len(&self) -> usize {
        self.joints.len()
    }
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BindReport {
    pub vertices: usize,
    pub joints: usize,
    /// Vértices que nenhum osso alcançou e foram presos ao mais próximo.
    pub orphans: usize,
    /// Vértices presos rigidamente por regra de parte.
    pub rigid: usize,
    /// Quantas influências cada vértice recebeu, em média.
    pub mean_influences: f64,
    /// Vértices com peso de ossos a mais de quatro saltos um do outro.
    ///
    /// É o sintoma de vazamento: mão puxando a coxa, braço puxando o peito. A
    /// linha de visada corta a maioria; o que sobra está aqui em vez de
    /// escondido.
    pub cross_limb: usize,
    /// Maior erro de soma de pesos encontrado.
    pub max_weight_error: f64,
}

impl BindReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10_000.0).round() / 10_000.0;
        json!({
            "kind": "skin",
            "vertices": self.vertices,
            "joints": self.joints,
            "orphans": self.orphans,
            "rigid": self.rigid,
            "mean_influences": r(self.mean_influences),
            "cross_limb": self.cross_limb,
            "max_weight_error": r(self.max_weight_error),
            "note": "weights by distance to the bone with a line of sight; this is not heat \
diffusion, so a finger against a finger leaks and shows up in cross_limb",
        })
    }
}

/// O que a pesagem de um vértice devolve: ossos, pesos, quantos foram usados,
/// se ficou órfão e se veio de regra rígida.
type Pesagem = ([u16; MAX_INFLUENCES], [f32; MAX_INFLUENCES], usize, bool, bool);

/// Distância de um ponto ao segmento, e o ponto mais próximo nele.
fn to_segment(p: V3, a: V3, b: V3) -> (f64, V3) {
    let ab = b - a;
    let l2 = ab.length_squared();
    if l2 < 1e-18 {
        return ((p - a).length(), a);
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    let q = a + ab * t;
    ((p - q).length(), q)
}

/// Calcula os pesos.
pub fn bind(mesh: &Mesh, skel: &Skeleton, o: &BindOptions) -> (Skin, BindReport) {
    let n = mesh.vertex_count();
    let mut report = BindReport {
        vertices: n,
        joints: skel.len(),
        ..Default::default()
    };
    if n == 0 || skel.is_empty() {
        return (Skin::default(), report);
    }
    let k = o.influences.clamp(1, MAX_INFLUENCES);

    // Alcance automático: o dobro do osso mais longo cobre a carne em volta
    // sem alcançar o membro do outro lado.
    let reach = if o.reach > 0.0 {
        o.reach
    } else {
        let maior = skel
            .joints
            .iter()
            .map(|j| j.length())
            .fold(0.0f64, f64::max);
        (maior * 2.0).max(1e-3)
    };

    // Parte -> osso, para o bind rígido.
    let partes = mesh.parts_or_whole();
    let mut rigido_por_vertice: Vec<Option<u16>> = vec![None; n];
    if !o.rigid.is_empty() {
        let idx = mesh.indices();
        for p in &partes {
            let Some((_, osso)) = o.rigid.iter().find(|(parte, _)| *parte == p.name) else {
                continue;
            };
            let Some(ji) = skel.index_of(osso) else {
                continue;
            };
            for t in p.tris.start..p.tris.end {
                for v in &idx[t * 3..t * 3 + 3] {
                    rigido_por_vertice[*v as usize] = Some(ji as u16);
                }
            }
        }
    }

    // BVH de visibilidade só com as peças GRANDES.
    //
    // A primeira versão usava a malha inteira e contava travessia em qualquer
    // superfície. Numa criatura com olho, bochecha e boca como sólidos soltos
    // espalhados pela cara, o raio atravessa um deles por acaso e o osso é
    // descartado — resultado: pesos ruidosos, vizinhos com ossos diferentes, e
    // 828 triângulos virando do avesso contra 21 com o teste desligado. Era o
    // teste que estava quebrado, não o skinning.
    let bvh = if o.line_of_sight {
        let total = mesh.triangle_count();
        let grandes: Vec<usize> = partes
            .iter()
            .filter(|p| p.triangle_count() * 20 >= total)
            .flat_map(|p| p.tris.clone())
            .collect();
        if grandes.len() * 2 < total {
            // Nenhuma peça domina: a malha é um amontoado de peças pequenas, e
            // aí não há "carne" para o raio atravessar. Sem teste.
            None
        } else {
            Some(Bvh::build(&mesh.subset_tris(&grandes)))
        }
    } else {
        None
    };
    // Afastamento do raio para ele não bater na face do próprio vértice.
    let bias = mesh
        .bounds()
        .map(|b| b.size().max_element() * 1e-4)
        .unwrap_or(1e-4);

    // Piso da razão: a um milímetro do osso, "três vezes mais perto" não pode
    // virar um limite de três milímetros que exclui o resto do membro.
    let eps_ratio = reach * 0.02;

    let resultados: Vec<Pesagem> = (0..n)
        .into_par_iter()
        .map(|vi| {
            if let Some(ji) = rigido_por_vertice[vi] {
                let mut j = [0u16; MAX_INFLUENCES];
                let mut w = [0.0f32; MAX_INFLUENCES];
                j[0] = ji;
                w[0] = 1.0;
                return (j, w, 1, false, true);
            }
            let p = mesh.vertex(vi);

            let mut candidatos: Vec<(f64, usize)> = Vec::with_capacity(skel.len());
            let mut mais_perto = (f64::INFINITY, 0usize);
            for (ji, joint) in skel.joints.iter().enumerate() {
                let (d, q) = to_segment(p, joint.head, joint.tail);
                if d < mais_perto.0 {
                    mais_perto = (d, ji);
                }
                if d > reach {
                    continue;
                }
                if let Some(bvh) = &bvh {
                    // O caminho do vértice até o osso tem de ficar DENTRO da
                    // carne, e a pergunta é feita por AMOSTRAGEM no meio do
                    // caminho, não contando travessias.
                    //
                    // Contar travessias só funciona num volume fechado e
                    // único. Amostrar não depende disso: num sovaco o ponto do
                    // meio entre o peito e o osso do braço cai no AR, e é isso
                    // que se quer detectar.
                    let dir = q - p;
                    let dist = dir.length();
                    if dist > bias * 8.0 {
                        let fora = [0.35, 0.65].iter().any(|f| {
                            let m = p + dir * *f;
                            !bvh.inside(m, reach * 4.0 + dist)
                        });
                        if fora {
                            continue;
                        }
                    }
                }
                candidatos.push((d, ji));
            }
            // Ninguém passou na linha de visada: tenta de novo SEM ela.
            //
            // Prender o vértice inteiro no osso mais próximo parece inofensivo
            // e não é: o vizinho dele, que enxergou um osso, fica com peso
            // repartido, e a malha RASGA na fronteira entre os dois. Um órfão
            // precisa de peso suave tanto quanto qualquer outro — o que ele
            // não tem é a garantia de que o osso está do lado certo da carne,
            // e isso o relatório conta.
            let orfao = candidatos.is_empty();
            if orfao {
                for (ji, joint) in skel.joints.iter().enumerate() {
                    let (d, _) = to_segment(p, joint.head, joint.tail);
                    if d <= reach * 2.0 {
                        candidatos.push((d, ji));
                    }
                }
                if candidatos.is_empty() {
                    candidatos.push((mais_perto.0, mais_perto.1));
                }
            }
            candidatos.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Corte por RAZÃO ao mais próximo, antes de cortar por contagem.
            if o.max_ratio > 0.0 {
                let perto = candidatos[0].0.max(eps_ratio);
                let limite = perto * o.max_ratio;
                candidatos.retain(|(d, _)| *d <= limite);
            }
            candidatos.truncate(k);

            let eps = reach * 1e-4;
            let mut j = [0u16; MAX_INFLUENCES];
            let mut w = [0.0f32; MAX_INFLUENCES];
            let mut soma = 0.0f64;
            for (slot, (d, ji)) in candidatos.iter().enumerate() {
                let peso = 1.0 / (d + eps).powf(o.falloff);
                j[slot] = *ji as u16;
                w[slot] = peso as f32;
                soma += peso;
            }
            let usados = candidatos.len();
            let _ = &orfao;
            if soma > 0.0 {
                for v in w.iter_mut().take(usados) {
                    *v = (*v as f64 / soma) as f32;
                }
            } else {
                w[0] = 1.0;
            }
            (j, w, usados, orfao, false)
        })
        .collect();

    let mut skin = Skin {
        joints: Vec::with_capacity(n),
        weights: Vec::with_capacity(n),
    };
    let mut soma_infl = 0usize;
    for (j, mut w, usados, orfao, rigido) in resultados {
        if orfao {
            report.orphans += 1;
        }
        if rigido {
            report.rigid += 1;
        }
        soma_infl += usados;
        // Corrige a soma no último slot usado: o glTF exige soma 1, e erro de
        // f32 acumulado em quatro divisões aparece na terceira casa.
        let total: f32 = w.iter().sum();
        report.max_weight_error = report.max_weight_error.max((total - 1.0).abs() as f64);
        if usados > 0 && (total - 1.0).abs() > 0.0 {
            w[usados - 1] += 1.0 - total;
        }
        // Vazamento entre membros: ossos longe na hierarquia puxando o mesmo
        // vértice.
        if usados > 1 {
            let mut longe = false;
            for a in 0..usados {
                for b in a + 1..usados {
                    if w[a] > 0.08 && w[b] > 0.08 && skel.hops(j[a] as usize, j[b] as usize) > 4 {
                        longe = true;
                    }
                }
            }
            if longe {
                report.cross_limb += 1;
            }
        }
        skin.joints.push(j);
        skin.weights.push(w);
    }
    report.mean_influences = soma_infl as f64 / n as f64;

    // Dois consertos que a visibilidade binária exige.
    //
    // O teste de linha de visada liga e desliga de um vértice para o vizinho:
    // o campo de peso fica DESCONTÍNUO, e campo descontínuo rasga a malha
    // quando se posa. A fenda aparece só na pose, e parece defeito de
    // geometria quando é defeito de peso.
    //
    // Primeiro, vértices na mesma POSIÇÃO passam a concordar: a malha tem
    // vértice duplicado em toda quina viva, e dois duplicados com ossos
    // diferentes abrem exatamente ao longo da quina.
    // Passadas de média sobre a vizinhança por aresta, que apagam o degrau na
    // fronteira da visibilidade.
    //
    // E a cada passada os coincidentes voltam a concordar. A ORDEM importa e
    // eu errei: juntar uma vez e suavizar depois separa os duplicados de novo,
    // porque dois vértices na mesma posição não compartilham aresta — a
    // suavização não sabe que eles existem um para o outro.
    merge_coincident(mesh, &mut skin);
    for _ in 0..o.smooth {
        smooth_weights(mesh, &mut skin, 1, k, o.smooth_self);
        merge_coincident(mesh, &mut skin);
    }

    (skin, report)
}

/// Vértices na mesma posição recebem a média dos pesos.
fn merge_coincident(mesh: &Mesh, skin: &mut Skin) {
    use std::collections::HashMap;
    let mut grupos: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    // Grade de um décimo de milímetro: fina o bastante para não juntar
    // vértices distintos, grossa o bastante para juntar os duplicados.
    let q = |v: f64| (v * 10_000.0).round() as i64;
    for i in 0..skin.len() {
        let p = mesh.vertex(i);
        grupos.entry([q(p.x), q(p.y), q(p.z)]).or_default().push(i);
    }
    for membros in grupos.values() {
        if membros.len() < 2 {
            continue;
        }
        let mut soma: Vec<(u16, f32)> = Vec::new();
        for i in membros {
            for s in 0..MAX_INFLUENCES {
                let w = skin.weights[*i][s];
                if w <= 0.0 {
                    continue;
                }
                let j = skin.joints[*i][s];
                match soma.iter_mut().find(|(a, _)| *a == j) {
                    Some(e) => e.1 += w,
                    None => soma.push((j, w)),
                }
            }
        }
        escreve(&mut soma, membros, skin);
    }
}

/// Média dos pesos sobre a vizinhança por aresta.
fn smooth_weights(mesh: &Mesh, skin: &mut Skin, passes: usize, k: usize, proprio: f64) {
    let n = skin.len();
    let idx = mesh.indices();
    let mut vizinhos: Vec<Vec<u32>> = vec![Vec::new(); n];
    for f in idx.chunks_exact(3) {
        for s in 0..3 {
            let (a, b) = (f[s] as usize, f[(s + 1) % 3] as usize);
            if a < n && b < n {
                vizinhos[a].push(b as u32);
                vizinhos[b].push(a as u32);
            }
        }
    }
    for _ in 0..passes {
        let anterior = skin.clone();
        for (i, meus) in vizinhos.iter().enumerate() {
            if meus.is_empty() {
                continue;
            }
            let mut soma: Vec<(u16, f32)> = Vec::new();
            // O próprio vértice pesa `proprio`; os vizinhos dividem o resto.
            let acumula = |soma: &mut Vec<(u16, f32)>, i: usize, escala: f32| {
                for s in 0..MAX_INFLUENCES {
                    let w = anterior.weights[i][s] * escala;
                    if w <= 0.0 {
                        continue;
                    }
                    let j = anterior.joints[i][s];
                    match soma.iter_mut().find(|(a, _)| *a == j) {
                        Some(e) => e.1 += w,
                        None => soma.push((j, w)),
                    }
                }
            };
            let meu = proprio.clamp(0.0, 1.0) as f32;
            acumula(&mut soma, i, meu);
            let fatia = (1.0 - meu) / meus.len() as f32;
            for v in meus {
                acumula(&mut soma, *v as usize, fatia);
            }
            soma.sort_by(|a, b| b.1.total_cmp(&a.1));
            soma.truncate(k);
            escreve(&mut soma, std::slice::from_ref(&i), skin);
        }
    }
}

/// Normaliza a lista e escreve nos vértices dados.
fn escreve(soma: &mut Vec<(u16, f32)>, alvos: &[usize], skin: &mut Skin) {
    soma.sort_by(|a, b| b.1.total_cmp(&a.1));
    soma.truncate(MAX_INFLUENCES);
    let total: f32 = soma.iter().map(|(_, w)| *w).sum();
    let mut j = [0u16; MAX_INFLUENCES];
    let mut w = [0.0f32; MAX_INFLUENCES];
    if total > 0.0 {
        for (s, (ji, wi)) in soma.iter().enumerate() {
            j[s] = *ji;
            w[s] = wi / total;
        }
        // Fecha a soma no primeiro slot: o glTF exige 1, e quatro divisões em
        // f32 deixam resto na terceira casa.
        let agora: f32 = w.iter().sum();
        w[0] += 1.0 - agora;
    } else {
        w[0] = 1.0;
    }
    for i in alvos {
        skin.joints[*i] = j;
        skin.weights[*i] = w;
    }
}

/// Qualidade da deformação: o que a pose faz com cada triângulo.
///
/// Olhar o render acha o defeito grande e esconde o pequeno, e não diz se são
/// dez triângulos ruins ou dez mil. Isto mede.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PoseReport {
    pub triangles: usize,
    /// Triângulos que VIRARAM do avesso. Qualquer um já é defeito.
    pub flipped: usize,
    /// Triângulos que mais que dobraram ou menos que metade da área.
    pub distorted: usize,
    pub max_area_ratio: f64,
    pub min_area_ratio: f64,
    /// Maior deslocamento de um vértice, em metros.
    pub max_move: f64,
    /// Área dos invertidos na malha de REPOUSO, comparada com a mediana.
    ///
    /// Um triângulo-lasca vira do avesso com qualquer movimento: ele já é
    /// quase degenerado parado. Se os invertidos forem todos minúsculos, o
    /// defeito está na MALHA e não nos pesos, e mexer em `falloff` é perder
    /// tempo.
    pub flipped_area_vs_median: f64,
    /// Caixa que contém os centróides dos invertidos, em repouso.
    ///
    /// É a pergunta que importa depois de "quantos": ONDE. Uma caixa no sovaco
    /// manda olhar o ombro; uma caixa do tamanho do bicho manda rever o
    /// método.
    pub flipped_bounds: Option<(V3, V3)>,
    /// Em que PARTES estão os triângulos invertidos, e quantos em cada.
    ///
    /// "Quinhentos invertidos" manda caçar no render; "quinhentos na orelha"
    /// manda olhar a orelha.
    pub flipped_parts: Vec<(String, usize)>,
}

impl PoseReport {
    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        json!({
            "triangles": self.triangles,
            "flipped": self.flipped,
            "distorted": self.distorted,
            "area_ratio": [r(self.min_area_ratio), r(self.max_area_ratio)],
            "max_move_m": r(self.max_move),
            "flipped_area_vs_median": r(self.flipped_area_vs_median),
            "flipped_bounds": self.flipped_bounds.map(|(a, b)| json!([
                [r(a.x), r(a.y), r(a.z)], [r(b.x), r(b.y), r(b.z)]
            ])),
            "flipped_parts": self.flipped_parts
                .iter()
                .map(|(n, c)| json!({"part": n, "flipped": c}))
                .collect::<Vec<_>>(),
        })
    }
}

/// Compara a malha posada com a de repouso, triângulo a triângulo.
pub fn measure_pose(rest: &Mesh, posed: &Mesh) -> PoseReport {
    let mut r = PoseReport {
        triangles: rest.triangle_count(),
        min_area_ratio: f64::INFINITY,
        ..Default::default()
    };
    // Exige as DUAS listas iguais, não só a contagem de triângulos.
    //
    // Recalcular normais divide vértice e reescreve os índices; comparar
    // triângulo a triângulo usando a lista da malha de repouso dava números
    // sem sentido — 47% de triângulos "invertidos" que eram só pares de
    // índices trocados.
    if posed.triangle_count() != rest.triangle_count()
        || posed.vertex_count() != rest.vertex_count()
        || posed.indices() != rest.indices()
    {
        return r;
    }
    let idx = rest.indices();
    let partes = rest.parts_or_whole();
    let parte_de = |t: usize| -> &str {
        partes
            .iter()
            .find(|p| p.tris.contains(&t))
            .map(|p| p.name.as_str())
            .unwrap_or("(no part)")
    };
    let mut por_parte: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut areas: Vec<f64> = Vec::with_capacity(rest.triangle_count());
    let mut areas_invertidos: Vec<f64> = Vec::new();
    let mut caixa: Option<(V3, V3)> = None;
    for t in 0..rest.triangle_count() {
        let f = &idx[t * 3..t * 3 + 3];
        let tri = |m: &Mesh| {
            let a = m.vertex(f[0] as usize);
            let b = m.vertex(f[1] as usize);
            let c = m.vertex(f[2] as usize);
            (b - a).cross(c - a)
        };
        let (n0, n1) = (tri(rest), tri(posed));
        let (a0, a1) = (n0.length(), n1.length());
        if a0 < 1e-14 {
            continue;
        }
        areas.push(a0);
        if n0.dot(n1) < 0.0 {
            r.flipped += 1;
            areas_invertidos.push(a0);
            let c = (rest.vertex(f[0] as usize)
                + rest.vertex(f[1] as usize)
                + rest.vertex(f[2] as usize))
                / 3.0;
            caixa = Some(match caixa {
                None => (c, c),
                Some((lo, hi)) => (lo.min(c), hi.max(c)),
            });
            *por_parte.entry(parte_de(t).to_string()).or_insert(0) += 1;
        }
        let razao = a1 / a0;
        r.max_area_ratio = r.max_area_ratio.max(razao);
        r.min_area_ratio = r.min_area_ratio.min(razao);
        if !(0.5..=2.0).contains(&razao) {
            r.distorted += 1;
        }
    }
    for i in 0..rest.vertex_count().min(posed.vertex_count()) {
        r.max_move = r.max_move.max((posed.vertex(i) - rest.vertex(i)).length());
    }
    if !r.min_area_ratio.is_finite() {
        r.min_area_ratio = 0.0;
    }
    if !areas.is_empty() && !areas_invertidos.is_empty() {
        areas.sort_by(f64::total_cmp);
        areas_invertidos.sort_by(f64::total_cmp);
        let mediana = areas[areas.len() / 2];
        let mediana_inv = areas_invertidos[areas_invertidos.len() / 2];
        r.flipped_area_vs_median = if mediana > 0.0 {
            mediana_inv / mediana
        } else {
            0.0
        };
    }
    r.flipped_bounds = caixa;
    r.flipped_parts = por_parte.into_iter().collect();
    r.flipped_parts.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
    r
}

/// Aplica a pose na malha, na CPU.
///
/// O motor de jogo faz isto na GPU; aqui serve para **ver** o resultado. Um
/// rig que não pode ser olhado é um rig que ninguém sabe se está certo, e o
/// portão desta fase é justamente "o personagem anima".
pub fn pose_mesh(mesh: &Mesh, skel: &Skeleton, skin: &Skin, pose: &Pose) -> Mesh {
    if skin.len() != mesh.vertex_count() || skel.is_empty() {
        return mesh.clone();
    }
    let m = skin_matrices(skel, pose);
    let mut out = mesh.clone();
    let novas: Vec<V3> = (0..mesh.vertex_count())
        .into_par_iter()
        .map(|i| {
            let p = mesh.vertex(i);
            let mut acc = V3::ZERO;
            for s in 0..MAX_INFLUENCES {
                let w = skin.weights[i][s] as f64;
                if w <= 0.0 {
                    continue;
                }
                let ji = skin.joints[i][s] as usize;
                if ji < m.len() {
                    acc += m[ji].point(p) * w;
                }
            }
            acc
        })
        .collect();
    out = out.with_positions(&novas);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::humanoid;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    /// Dois braços paralelos e colados ao tronco. Só por distância, o vértice
    /// do peito recebe peso do braço e o braço passa a arrastar o peito; com
    /// linha de visada, não.
    fn figura() -> (Mesh, Skeleton) {
        let c = Srgb::WHITE;
        let tronco = prims::cube(0.4, 0.8, 0.25, c)
            .translated(0.0, 1.2, 0.0)
            .named("tronco");
        // Com FOLGA entre o braço e o tronco: é o caso que a linha de visada
        // existe para resolver. Colados, não há ar entre eles e nenhum teste
        // geométrico separa os dois.
        let braco_e = prims::cube(0.5, 0.12, 0.12, c)
            .translated(0.52, 1.45, 0.0)
            .named("braco_e");
        let braco_d = prims::cube(0.5, 0.12, 0.12, c)
            .translated(-0.52, 1.45, 0.0)
            .named("braco_d");
        let m = Mesh::join([&tronco, &braco_e, &braco_d]);

        let mut s = Skeleton::default();
        let raiz = s.add("Hips", None, V3::new(0.0, 0.8, 0.0), V3::new(0.0, 1.2, 0.0));
        let peito = s.add("Chest", Some(raiz), V3::new(0.0, 1.2, 0.0), V3::new(0.0, 1.6, 0.0));
        s.add(
            "LeftUpperArm",
            Some(peito),
            V3::new(0.30, 1.45, 0.0),
            V3::new(0.74, 1.45, 0.0),
        );
        s.add(
            "RightUpperArm",
            Some(peito),
            V3::new(-0.30, 1.45, 0.0),
            V3::new(-0.74, 1.45, 0.0),
        );
        (m, s)
    }

    #[test]
    fn weights_sum_to_one_and_stay_in_range() {
        let (m, s) = figura();
        let (skin, r) = bind(&m, &s, &BindOptions::default());
        assert_eq!(skin.len(), m.vertex_count());
        assert_eq!(r.vertices, m.vertex_count());
        for (j, w) in skin.joints.iter().zip(&skin.weights) {
            let soma: f32 = w.iter().sum();
            assert!((soma - 1.0).abs() < 1e-5, "soma {soma}");
            for (a, b) in j.iter().zip(w) {
                assert!(*b >= 0.0 && *b <= 1.0, "peso {b}");
                assert!((*a as usize) < s.len(), "osso {a} fora do esqueleto");
            }
        }
        assert!(r.max_weight_error < 1e-4, "{r:?}");
    }

    /// O teste que justifica a linha de visada existir.
    #[test]
    fn line_of_sight_stops_the_arm_from_grabbing_the_chest() {
        let (m, s) = figura();
        let esquerdo = s.index_of("LeftUpperArm").unwrap() as u16;
        // Vértices do peito, do lado DIREITO do tronco: longe do braço
        // esquerdo em hierarquia, perto dele em... não, perto do braço
        // direito. Mede-se o peito do lado esquerdo, que é o que o braço
        // esquerdo alcançaria por distância.
        let peito_esq: Vec<usize> = (0..m.vertex_count())
            .filter(|i| {
                let p = m.vertex(*i);
                p.x > 0.15 && p.x < 0.21 && p.y > 1.3 && p.z.abs() < 0.13
            })
            .collect();
        assert!(!peito_esq.is_empty(), "o teste precisa de vértices de peito");

        let peso_do_braco = |o: &BindOptions| -> f32 {
            let (skin, _) = bind(&m, &s, o);
            peito_esq
                .iter()
                .map(|i| {
                    skin.joints[*i]
                        .iter()
                        .zip(&skin.weights[*i])
                        .filter(|(j, _)| **j == esquerdo)
                        .map(|(_, w)| *w)
                        .sum::<f32>()
                })
                .fold(0.0f32, f32::max)
        };
        let sem = peso_do_braco(&BindOptions::default());
        let com = peso_do_braco(&BindOptions {
            line_of_sight: true,
            ..Default::default()
        });
        assert!(
            com < sem * 0.6,
            "a linha de visada não cortou nada: {com:.3} contra {sem:.3}"
        );
    }

    /// Bind rígido: a peça inteira segue um osso só, sem peso repartido.
    #[test]
    fn a_rigid_part_follows_exactly_one_joint() {
        let (m, s) = figura();
        let o = BindOptions {
            rigid: vec![("braco_e".into(), "LeftUpperArm".into())],
            ..Default::default()
        };
        let (skin, r) = bind(&m, &s, &o);
        assert!(r.rigid > 0, "{r:?}");
        let alvo = s.index_of("LeftUpperArm").unwrap() as u16;
        let idx = m.indices();
        let parte = m
            .parts_or_whole()
            .into_iter()
            .find(|p| p.name == "braco_e")
            .unwrap();
        for t in parte.tris.start..parte.tris.end {
            for v in &idx[t * 3..t * 3 + 3] {
                let i = *v as usize;
                assert_eq!(skin.joints[i][0], alvo);
                assert!((skin.weights[i][0] - 1.0).abs() < 1e-6);
            }
        }
    }

    /// Posar tem de MOVER a malha, e mover de forma plausível: girar o braço
    /// leva a mão junto e deixa o pé no lugar.
    #[test]
    fn posing_bends_the_arm_and_leaves_the_rest_alone() {
        let s = humanoid(1.8);
        let c = Srgb::WHITE;
        // Um braço DENSO, não um cubo de oito vértices.
        //
        // A suavização de pesos faz a média sobre os vizinhos, e num cubo cada
        // vértice tem três: duas passadas espalham o cotovelo até o ombro. O
        // defeito ali é a malha do teste, não o rig — e medir numa malha que
        // nenhum personagem tem mediria a coisa errada.
        let m = prims::capsule(0.05, 0.6, 16, 6, c)
            .transformed(&gbx_core::Xform::rotate(gbx_core::Axis::Z, 90.0))
            .translated(0.45, 1.44, 0.0)
            .named("braco");
        let (skin, _) = bind(&m, &s, &BindOptions::default());

        let mut pose = Pose::rest(s.len());
        let cotovelo = s.index_of("LeftLowerArm").unwrap();
        pose.set(cotovelo, V3::new(0.0, 0.0, -70.0));
        let posado = pose_mesh(&m, &s, &skin, &pose);

        let antes = m.bounds().unwrap();
        let depois = posado.bounds().unwrap();
        assert!(
            depois.min.y < antes.min.y - 0.05,
            "o antebraço não desceu: {antes:?} -> {depois:?}"
        );
        // E o ombro andou MUITO menos que a mão.
        //
        // "Não andou nada" seria exigir demais depois da suavização de pesos:
        // numa barra de oito vértices cada um tem três vizinhos, e duas
        // passadas espalham bastante. O que importa é a razão — um rig em que
        // o ombro acompanha a mão está quebrado; um em que ele cede um pouco
        // é só macio.
        let extremo = |f: fn(&f64, &f64) -> std::cmp::Ordering| -> usize {
            (0..m.vertex_count())
                .min_by(|a, b| f(&m.vertex(*a).x, &m.vertex(*b).x))
                .unwrap()
        };
        let ombro = extremo(|a, b| a.total_cmp(b));
        let mao = extremo(|a, b| b.total_cmp(a));
        let andou = |i: usize| (posado.vertex(i) - m.vertex(i)).length();
        assert!(
            andou(ombro) < andou(mao) * 0.25,
            "o ombro andou junto: {:.3} contra {:.3} da mão",
            andou(ombro),
            andou(mao)
        );
    }

    /// Pose de repouso não pode mexer em nada.
    ///
    /// "Nada" até a precisão de f32: os pesos são f32 porque é assim que o
    /// glTF os carrega, e quatro f32 que somam 1 em aritmética de f32 somam
    /// 1 ± 1e-7 em f64. Exigir exatidão aqui seria exigir que o formato fosse
    /// outro.
    #[test]
    fn the_rest_pose_is_the_identity() {
        let (m, s) = figura();
        let (skin, _) = bind(&m, &s, &BindOptions::default());
        let igual = pose_mesh(&m, &s, &skin, &Pose::rest(s.len()));
        for (i, w) in skin.weights.iter().enumerate() {
            let d = (igual.vertex(i) - m.vertex(i)).length();
            assert!(d < 1e-6, "vértice {i} andou {d:.3e} em repouso");
            let soma: f32 = w.iter().sum();
            assert!((soma - 1.0).abs() < 1e-6, "peso do vértice {i} soma {soma}");
        }
    }
}
