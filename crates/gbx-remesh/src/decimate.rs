//! Decimação por métrica de erro quádrico, com orçamento de triângulos.
//!
//! # A ideia, em uma linha
//!
//! Cada vértice carrega a soma dos quadrados das distâncias aos planos das faces
//! que o cercam — uma forma quadrática. Colapsar uma aresta custa o valor dessa
//! forma no ponto novo, e o ponto novo é o que minimiza esse valor. Colapsa-se
//! sempre a aresta mais barata, até o orçamento.
//!
//! # O que o algoritmo precisa recusar
//!
//! Decimação ingênua destrói a malha de quatro formas, e todas aparecem longe
//! da causa:
//!
//! - **Topologia não-manifold.** A condição de ligação (dois vértices só podem
//!   se juntar se os vizinhos comuns deles forem exatamente os das faces da
//!   aresta) é necessária e suficiente num 2-manifold. Sem ela, duas abas da
//!   superfície se fundem num vértice e nenhuma engine lida bem com isso.
//! - **Face virada.** Um colapso pode inverter a normal de uma face vizinha, o
//!   que aparece como triângulo preto no render.
//! - **Borda comida.** Num pano ou numa peça aberta, a borda é a silhueta. Um
//!   vértice de borda não é colapsado para dentro.
//! - **Parte dissolvida.** As partes são decimadas **separadamente**, então a
//!   fronteira entre elas é preservada exatamente e cada uma respeita o próprio
//!   orçamento. É também o que torna o orçamento por parte possível.
//!
//! # O que não é feito
//!
//! UV e cor são **herdadas do vértice que sobrevive**, não interpoladas. Para
//! uma paleta nomeada isso é o certo: interpolar criaria cores fora da paleta
//! numa fronteira de material. A consequência é que a fronteira pode andar até
//! o comprimento de uma aresta. Quando o desdobramento de UV entrar (fase 6),
//! a costura de UV passa a precisar de tratamento próprio.
//!
//! Normais são **recalculadas no fim**, com limite de quina: a soldagem por
//! posição necessária para a topologia funde os vértices que existiam só para
//! separar normais.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use gbx_core::{Rgba8, V3};
use gbx_mesh::{Mesh, Part};
use glam::DMat3;

/// Forma quadrática de distância a um conjunto de planos.
///
/// Dez coeficientes: é a matriz 4×4 simétrica `[n d]ᵀ[n d]` somada sobre as
/// faces, e só a metade superior precisa ser guardada.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Quadric {
    a2: f64,
    ab: f64,
    ac: f64,
    ad: f64,
    b2: f64,
    bc: f64,
    bd: f64,
    c2: f64,
    cd: f64,
    d2: f64,
}

impl Quadric {
    /// Quadrática do plano `n·x + d = 0`, com peso (usa-se a área da face).
    fn plane(n: V3, d: f64, w: f64) -> Quadric {
        Quadric {
            a2: n.x * n.x * w,
            ab: n.x * n.y * w,
            ac: n.x * n.z * w,
            ad: n.x * d * w,
            b2: n.y * n.y * w,
            bc: n.y * n.z * w,
            bd: n.y * d * w,
            c2: n.z * n.z * w,
            cd: n.z * d * w,
            d2: d * d * w,
        }
    }

    fn add(&mut self, o: &Quadric) {
        self.a2 += o.a2;
        self.ab += o.ab;
        self.ac += o.ac;
        self.ad += o.ad;
        self.b2 += o.b2;
        self.bc += o.bc;
        self.bd += o.bd;
        self.c2 += o.c2;
        self.cd += o.cd;
        self.d2 += o.d2;
    }

    /// Valor da forma no ponto. Nunca negativo a menos de erro numérico, então
    /// é fixado em zero.
    fn eval(&self, v: V3) -> f64 {
        let e = self.a2 * v.x * v.x
            + 2.0 * self.ab * v.x * v.y
            + 2.0 * self.ac * v.x * v.z
            + 2.0 * self.ad * v.x
            + self.b2 * v.y * v.y
            + 2.0 * self.bc * v.y * v.z
            + 2.0 * self.bd * v.y
            + self.c2 * v.z * v.z
            + 2.0 * self.cd * v.z
            + self.d2;
        e.max(0.0)
    }

    /// Ponto que minimiza a forma, quando o sistema é bem condicionado.
    fn optimal(&self) -> Option<V3> {
        let a = DMat3::from_cols_array(&[
            self.a2, self.ab, self.ac, self.ab, self.b2, self.bc, self.ac, self.bc, self.c2,
        ]);
        // Determinante pequeno significa superfície plana ou aresta reta: o
        // mínimo não é um ponto, e qualquer solução "ótima" voaria.
        if a.determinant().abs() < 1e-12 {
            return None;
        }
        let v = a.inverse() * V3::new(-self.ad, -self.bd, -self.cd);
        v.is_finite().then_some(v)
    }
}

/// Entrada da fila de colapsos.
///
/// Guarda a versão dos dois vértices: quando um deles muda, a entrada antiga
/// fica obsoleta e é descartada ao ser retirada. É mais barato que remover do
/// meio da fila.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    cost: f64,
    target: V3,
    a: u32,
    b: u32,
    va: u32,
    vb: u32,
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Candidate {}
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        // `BinaryHeap` é máximo; invertendo o custo ela entrega o menor.
        // `total_cmp` em vez de `partial_cmp`: um NaN que escape não pode
        // transformar a ordem num caos silencioso.
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| self.a.cmp(&other.a))
            .then_with(|| self.b.cmp(&other.b))
    }
}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Opções de decimação.
#[derive(Clone, Copy, Debug)]
pub struct DecimateOptions {
    /// Limite de quina para recalcular as normais no fim, em graus.
    pub crease_degrees: f64,
    /// Peso extra na quadrática de vértice de borda. Mantém a silhueta de peça
    /// aberta; não tem efeito em sólido fechado.
    pub boundary_weight: f64,
    /// Recusa colapso que vire uma face vizinha além deste cosseno.
    pub max_flip_cos: f64,
    /// Diferença de cor por canal, de 0 a 255, abaixo da qual duas pontas de
    /// aresta contam como da mesma cor. Acima disso a aresta é uma BORDA e não
    /// colapsa.
    pub color_tolerance: u8,
}

impl Default for DecimateOptions {
    fn default() -> Self {
        DecimateOptions {
            crease_degrees: 45.0,
            boundary_weight: 1_000.0,
            max_flip_cos: 0.0,
            // Oito de 255: absorve ruído de arredondamento de f32 e ainda trava
            // em qualquer borda que alguém tenha pintado de propósito.
            color_tolerance: 8,
        }
    }
}

/// O que a decimação fez.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecimateReport {
    pub triangles_before: usize,
    pub triangles_after: usize,
    pub budget: usize,
    pub collapses: usize,
    /// Colapsos recusados, por motivo. Serve para saber **por que** o orçamento
    /// não foi atingido, em vez de só constatar que não foi.
    pub rejected_link: usize,
    pub rejected_flip: usize,
    /// Colapsos recusados por atravessarem uma borda de cor.
    pub rejected_color: usize,
    pub rejected_boundary: usize,
    /// Verdadeiro quando o orçamento foi atingido.
    pub budget_met: bool,
    /// Partes deixadas intactas por carregarem menos de 0,5% dos triângulos.
    pub exempt_parts: usize,
    /// Triângulos nessas partes.
    pub exempt_triangles: usize,
    /// Orçamento e resultado por parte.
    pub parts: Vec<PartBudget>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartBudget {
    pub name: String,
    pub before: usize,
    pub budget: usize,
    pub after: usize,
    /// A parte foi deixada intacta por ser barata demais para valer o corte.
    pub exempt: bool,
}

/// Por que um colapso foi recusado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reject {
    None,
    Flip,
}

/// Estado de trabalho de uma malha de parte única.
struct Work {
    pos: Vec<V3>,
    color: Vec<Rgba8>,
    uv: Vec<[f32; 2]>,
    faces: Vec<[u32; 3]>,
    alive: Vec<bool>,
    vfaces: Vec<Vec<u32>>,
    quadric: Vec<Quadric>,
    version: Vec<u32>,
    removed: Vec<bool>,
    boundary: Vec<bool>,
    live_faces: usize,
}

impl Work {
    /// Monta o estado a partir da malha **soldada por posição**.
    ///
    /// Soldar por chave completa (posição, normal, UV, cor) seria o reflexo
    /// errado e foi um bug real: numa esfera, a costura de UV mantém dois
    /// vértices no mesmo ponto, e o algoritmo então vê duas bordas coincidentes
    /// e as colapsa independentemente. A malha sai com arestas de três faces,
    /// e o defeito só aparece no relatório de topologia do resultado.
    ///
    /// O preço é que a costura de UV é fundida: a UV do grupo é a do primeiro
    /// vértice dele. Enquanto a UV é marcador de lugar isso não custa nada;
    /// quando o desdobramento entrar (fase 6), a costura precisa de tratamento
    /// próprio aqui.
    fn build(m: &Mesh, o: &DecimateOptions) -> Work {
        let (groups, n) = gbx_mesh::weld::position_groups(m, gbx_core::EPS_M);
        let mut pos = vec![V3::ZERO; n];
        let mut color = vec![Rgba8::WHITE; n];
        let mut uv = vec![[0.0f32, 0.0]; n];
        let mut filled = vec![false; n];
        for i in 0..m.vertex_count() {
            let g = groups[i] as usize;
            if filled[g] {
                continue;
            }
            filled[g] = true;
            pos[g] = m.vertex(i);
            if let Some(c) = m.colors() {
                color[g] = c[i];
            }
            if let Some(u) = m.uvs() {
                uv[g] = u[i];
            }
        }
        let faces: Vec<[u32; 3]> = (0..m.triangle_count())
            .map(|t| m.tri_indices(t).map(|i| groups[i as usize]))
            // Triângulo que degenerou na soldagem não entra: duas faces sobre a
            // mesma aresta estragariam a contagem de manifold.
            .filter(|f| f[0] != f[1] && f[1] != f[2] && f[0] != f[2])
            .collect();

        let mut vfaces = vec![Vec::new(); n];
        for (fi, f) in faces.iter().enumerate() {
            for &v in f {
                vfaces[v as usize].push(fi as u32);
            }
        }

        // Quadrática por vértice: soma dos planos das faces, ponderada pela área.
        let mut quadric = vec![Quadric::default(); n];
        for f in &faces {
            let p = f.map(|i| pos[i as usize]);
            let cross = (p[1] - p[0]).cross(p[2] - p[0]);
            let area = cross.length() * 0.5;
            if area <= 0.0 {
                continue;
            }
            let normal = cross / (area * 2.0);
            let q = Quadric::plane(normal, -normal.dot(p[0]), area);
            for &i in f {
                quadric[i as usize].add(&q);
            }
        }

        // Aresta que pertence a uma face só é borda; seus vértices recebem uma
        // quadrática extra do plano perpendicular à borda, que é o que impede a
        // borda de ser comida para dentro.
        let mut edge_count: std::collections::HashMap<(u32, u32), u32> =
            std::collections::HashMap::new();
        for f in &faces {
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                let key = if a < b { (a, b) } else { (b, a) };
                *edge_count.entry(key).or_insert(0) += 1;
            }
        }
        let mut boundary = vec![false; n];
        for (&(a, b), &count) in &edge_count {
            if count != 1 {
                continue;
            }
            boundary[a as usize] = true;
            boundary[b as usize] = true;
            let dir = (pos[b as usize] - pos[a as usize]).normalize_or_zero();
            if dir == V3::ZERO {
                continue;
            }
            // Plano que contém a aresta e é perpendicular à superfície local.
            let any_face = vfaces[a as usize]
                .iter()
                .find(|fi| faces[**fi as usize].contains(&b));
            if let Some(&fi) = any_face {
                let p = faces[fi as usize].map(|i| pos[i as usize]);
                let fn_ = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                let n = dir.cross(fn_).normalize_or_zero();
                if n != V3::ZERO {
                    let q = Quadric::plane(n, -n.dot(pos[a as usize]), o.boundary_weight);
                    quadric[a as usize].add(&q);
                    quadric[b as usize].add(&q);
                }
            }
        }

        let live_faces = faces.len();
        Work {
            pos,
            color,
            uv,
            faces,
            alive: vec![true; live_faces],
            vfaces,
            quadric,
            version: vec![0; n],
            removed: vec![false; n],
            boundary,
            live_faces,
        }
    }

    /// Vizinhos vivos de um vértice.
    fn neighbors(&self, v: u32) -> Vec<u32> {
        let mut out = Vec::new();
        for &fi in &self.vfaces[v as usize] {
            if !self.alive[fi as usize] {
                continue;
            }
            for &u in &self.faces[fi as usize] {
                if u != v && !out.contains(&u) {
                    out.push(u);
                }
            }
        }
        out
    }

    /// Custo e ponto ótimo de colapsar a aresta.
    fn candidate(&self, a: u32, b: u32) -> Candidate {
        let mut q = self.quadric[a as usize];
        q.add(&self.quadric[b as usize]);
        let (pa, pb) = (self.pos[a as usize], self.pos[b as usize]);
        let mid = (pa + pb) * 0.5;
        // Se o sistema é malcondicionado, escolhe entre as três opções óbvias:
        // é o que evita o vértice voando para longe numa superfície plana.
        //
        // "Malcondicionado" não é binário. Numa parede plana a matriz é QUASE
        // singular: a inversa existe, devolve um ponto a meio metro dali, e o
        // resíduo quadrático é quase zero — porque o ponto continua no plano.
        // Geometricamente o erro é nulo e topologicamente é um desastre: o
        // triângulo resultante atravessa a caixa inteira, as duas faces da
        // parede se cruzam, e a madeira fica pontilhada de z-fighting.
        //
        // Então o ótimo só vale perto da aresta que ele substitui.
        let reach = (pa - pb).length() * 1.5 + f64::EPSILON;
        let fallback = || {
            [pa, pb, mid]
                .into_iter()
                .min_by(|x, y| q.eval(*x).total_cmp(&q.eval(*y)))
                .unwrap_or(mid)
        };
        let target = match q.optimal() {
            Some(v) if (v - mid).length() <= reach => v,
            _ => fallback(),
        };
        Candidate {
            cost: q.eval(target),
            target,
            a,
            b,
            va: self.version[a as usize],
            vb: self.version[b as usize],
        }
    }

    /// Condição de ligação: num 2-manifold, `a` e `b` só podem se juntar se os
    /// vizinhos comuns deles forem exatamente os vértices das faces da aresta.
    fn link_condition(&self, a: u32, b: u32) -> bool {
        let na = self.neighbors(a);
        let nb = self.neighbors(b);
        let shared = na.iter().filter(|v| nb.contains(v)).count();
        let faces_on_edge = self.vfaces[a as usize]
            .iter()
            .filter(|fi| self.alive[**fi as usize] && self.faces[**fi as usize].contains(&b))
            .count();
        shared == faces_on_edge
    }

    /// Verdadeiro se nenhuma face vizinha vira do avesso com o ponto novo.
    /// As duas pontas da aresta têm praticamente a mesma cor?
    ///
    /// Tolerância em vez de igualdade exata: uma malha com cor variando suave
    /// nunca decimaria nada, e o que importa preservar é a BORDA, o degrau.
    fn same_color(&self, a: u32, b: u32, tol: u8) -> bool {
        let (ca, cb) = (self.color[a as usize], self.color[b as usize]);
        (0..4).all(|k| ca.0[k].abs_diff(cb.0[k]) <= tol)
    }

    fn collapse_check(&self, a: u32, b: u32, target: V3, limit: f64) -> Reject {
        for &fi in &self.vfaces[a as usize] {
            if !self.alive[fi as usize] {
                continue;
            }
            let f = self.faces[fi as usize];
            if f.contains(&b) {
                continue; // essa face desaparece no colapso
            }
            let old = f.map(|i| self.pos[i as usize]);
            let new = f.map(|i| if i == a { target } else { self.pos[i as usize] });
            let n_old = (old[1] - old[0]).cross(old[2] - old[0]);
            let n_new = (new[1] - new[0]).cross(new[2] - new[0]);
            if n_new.length_squared() <= 0.0 {
                return Reject::Flip; // face degenerada
            }
            if n_old.normalize_or_zero().dot(n_new.normalize_or_zero()) <= limit {
                return Reject::Flip;
            }
        }
        Reject::None
    }

    /// Executa o colapso `a → b`.
    fn collapse(&mut self, a: u32, b: u32, target: V3) {
        let faces_of_a = std::mem::take(&mut self.vfaces[a as usize]);
        for fi in faces_of_a {
            if !self.alive[fi as usize] {
                continue;
            }
            if self.faces[fi as usize].contains(&b) {
                self.alive[fi as usize] = false;
                self.live_faces -= 1;
                continue;
            }
            for slot in self.faces[fi as usize].iter_mut() {
                if *slot == a {
                    *slot = b;
                }
            }
            self.vfaces[b as usize].push(fi);
        }
        self.pos[b as usize] = target;
        let qa = self.quadric[a as usize];
        self.quadric[b as usize].add(&qa);
        self.boundary[b as usize] |= self.boundary[a as usize];
        self.removed[a as usize] = true;
        self.version[a as usize] += 1;
        self.version[b as usize] += 1;
        // Faces mortas na lista de `b` só gastam tempo; limpa de uma vez.
        let alive = &self.alive;
        self.vfaces[b as usize].retain(|fi| alive[*fi as usize]);
    }

    /// Reconstrói a malha, compactando vértices e descartando faces mortas.
    fn finish(&self, name: &str) -> Mesh {
        let mut remap = vec![u32::MAX; self.pos.len()];
        let mut pos = Vec::new();
        let mut color = Vec::new();
        let mut uv = Vec::new();
        let mut idx = Vec::new();
        for (fi, f) in self.faces.iter().enumerate() {
            if !self.alive[fi] {
                continue;
            }
            for &v in f {
                let i = v as usize;
                if remap[i] == u32::MAX {
                    remap[i] = pos.len() as u32;
                    let p = self.pos[i];
                    pos.push([p.x as f32, p.y as f32, p.z as f32]);
                    color.push(self.color[i]);
                    uv.push(self.uv[i]);
                }
                idx.push(remap[i]);
            }
        }
        if idx.is_empty() {
            return Mesh::empty();
        }
        let count = idx.len() / 3;
        Mesh::new(
            pos,
            idx,
            None,
            Some(uv),
            Some(color),
            vec![Part::new(name, 0..count)],
        )
    }
}

/// Decima uma malha de parte única até um orçamento de triângulos.
///
/// Não garante atingir o orçamento: a topologia pode não permitir. O relatório
/// diz se atingiu e, quando não, quantos colapsos foram recusados por qual
/// motivo — baixar o orçamento em silêncio ou mentir que foi atingido são as
/// duas piores saídas.
pub fn decimate(mesh: &Mesh, budget: usize, o: &DecimateOptions) -> (Mesh, DecimateReport) {
    let name = mesh
        .parts()
        .first()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "part".to_string());
    let before = mesh.triangle_count();
    let mut report = DecimateReport {
        triangles_before: before,
        triangles_after: before,
        budget,
        budget_met: before <= budget,
        ..Default::default()
    };
    if before <= budget || before == 0 {
        return (mesh.clone(), report);
    }

    let mut w = Work::build(mesh, o);

    let mut heap: BinaryHeap<Candidate> = BinaryHeap::new();
    let mut seen: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    for f in &w.faces {
        for k in 0..3 {
            let (a, b) = (f[k], f[(k + 1) % 3]);
            let key = if a < b { (a, b) } else { (b, a) };
            if seen.insert(key) {
                heap.push(w.candidate(key.0, key.1));
            }
        }
    }

    while w.live_faces > budget {
        let Some(c) = heap.pop() else { break };
        if w.removed[c.a as usize] || w.removed[c.b as usize] {
            continue;
        }
        // Entrada obsoleta: algum dos vértices mudou desde que entrou na fila.
        if c.va != w.version[c.a as usize] || c.vb != w.version[c.b as usize] {
            heap.push(w.candidate(c.a, c.b));
            continue;
        }
        // Escolhe quem morre: o de menos faces, para o sobrevivente ser o mais
        // "ancorado". Empate pelo índice, para o resultado não depender da ordem
        // em que a fila devolveu.
        let (mut dead, mut keep) = (c.a, c.b);
        let (fa, fb) = (w.vfaces[c.a as usize].len(), w.vfaces[c.b as usize].len());
        if fb < fa || (fb == fa && c.b < c.a) {
            std::mem::swap(&mut dead, &mut keep);
        }
        if w.boundary[dead as usize] && !w.boundary[keep as usize] {
            report.rejected_boundary += 1;
            continue;
        }
        if !w.link_condition(dead, keep) {
            report.rejected_link += 1;
            continue;
        }
        // Borda de COR antes de qualquer outra coisa.
        //
        // O QEM minimiza erro geométrico e é cego para a cor do vértice. Num
        // terreno plano todo colapso custa zero — o plano é o mesmo — então ele
        // colapsa tudo de graça e apaga as trilhas pintadas, que eram a única
        // informação que aquele chão carregava. No mundo da ilha isso abriu
        // leques pálidos de dezenas de metros atravessando a grama.
        //
        // A regra é simples e exata: aresta que separa duas cores não colapsa.
        // Região de cor uniforme continua colapsando à vontade, que é onde a
        // decimação devia estar trabalhando desde o começo.
        if !w.same_color(dead, keep, o.color_tolerance) {
            report.rejected_color += 1;
            continue;
        }
        match w.collapse_check(dead, keep, c.target, o.max_flip_cos) {
            Reject::Flip => {
                report.rejected_flip += 1;
                continue;
            }
            Reject::None => {}
        }
        w.collapse(dead, keep, c.target);
        report.collapses += 1;
        for n in w.neighbors(keep) {
            heap.push(w.candidate(keep, n));
        }
    }

    let out = w
        .finish(&name)
        .with_smooth_normals(o.crease_degrees)
        .welded(gbx_core::EPS_M);
    report.triangles_after = out.triangle_count();
    report.budget_met = report.triangles_after <= budget;
    (out, report)
}

/// Decima cada parte separadamente, dividindo o orçamento total pela contagem
/// de triângulos de cada uma.
///
/// Decimar parte por parte não é só conveniência: é o que preserva a fronteira
/// entre peças (ela é borda na submalha) e o que torna o orçamento por parte
/// verificável.
pub fn decimate_parts(mesh: &Mesh, budget: usize, o: &DecimateOptions) -> (Mesh, DecimateReport) {
    let parts = mesh.parts_or_whole();
    let total = mesh.triangle_count();
    let mut report = DecimateReport {
        triangles_before: total,
        triangles_after: total,
        budget,
        budget_met: total <= budget,
        ..Default::default()
    };
    if total <= budget || total == 0 {
        report.parts = parts
            .iter()
            .map(|p| PartBudget {
                name: p.name.clone(),
                before: p.triangle_count(),
                budget: p.triangle_count(),
                after: p.triangle_count(),
                exempt: false,
            })
            .collect();
        return (mesh.clone(), report);
    }

    // Piso de doze triângulos por parte: é o que uma caixa fechada custa. Abaixo
    // disso a parte deixa de ser um volume e vira lixo com nome — e uma peça
    // pequena num asset grande cai nesse buraco por aritmética, não por
    // decisão. O relatório mostra o piso aplicado em `budget`.
    const FLOOR: usize = 12;

    // Isenção por custo. Divisão estritamente proporcional pune a peça que já
    // está na densidade certa: num baú de 280 mil triângulos, um monte de ouro
    // de 320 recebe 34 e uma moeda de 40 recebe 12 — deixa de ser cilindro.
    // E o corte não economizou nada: ela carregava 0,1% do custo.
    //
    // Então uma parte abaixo de `MIN_SHARE` do total passa intacta, e o que ela
    // ocupa sai do orçamento antes de dividir o resto entre as caras. O
    // relatório marca cada isenta, porque reduzir em silêncio é o que esta
    // regra existe para evitar.
    const MIN_SHARE: f64 = 0.005;
    let cheap_cut = (total as f64 * MIN_SHARE).ceil() as usize;
    let exempt_total: usize = parts
        .iter()
        .map(|p| p.triangle_count())
        .filter(|c| *c <= cheap_cut)
        .sum();
    // Se as isentas sozinhas já estouram o orçamento, a isenção não cabe:
    // nesse caso todas entram na divisão, e dizer isso é melhor que fingir.
    let exempt_fits = exempt_total * 2 <= budget;
    let payable_total = if exempt_fits {
        total.saturating_sub(exempt_total)
    } else {
        total
    };
    let payable_budget = if exempt_fits {
        budget.saturating_sub(exempt_total)
    } else {
        budget
    };
    report.exempt_parts = 0;
    report.exempt_triangles = 0;

    let mut pieces = Vec::with_capacity(parts.len());
    for p in &parts {
        let count = p.triangle_count();
        let exempt = exempt_fits && count <= cheap_cut;
        let part_budget = if exempt {
            report.exempt_parts += 1;
            report.exempt_triangles += count;
            count
        } else {
            let share = count as f64 / payable_total.max(1) as f64;
            ((payable_budget as f64 * share).round() as usize).max(FLOOR)
        };
        let tris: Vec<usize> = (p.tris.start..p.tris.end).collect();
        let sub = mesh.subset_tris(&tris).named(&p.name);
        let (out, sub_report) = decimate(&sub, part_budget, o);
        report.collapses += sub_report.collapses;
        report.rejected_link += sub_report.rejected_link;
        report.rejected_flip += sub_report.rejected_flip;
        report.rejected_color += sub_report.rejected_color;
        report.rejected_boundary += sub_report.rejected_boundary;
        report.parts.push(PartBudget {
            name: p.name.clone(),
            before: count,
            budget: part_budget,
            after: out.triangle_count(),
            exempt,
        });
        let out = match &p.material {
            Some(slot) => out.with_material(slot),
            None => out,
        };
        pieces.push(out);
    }
    let joined = Mesh::join(pieces.iter());
    report.triangles_after = joined.triangle_count();
    report.budget_met = report
        .parts
        .iter()
        .all(|p| p.after <= p.budget.max(FLOOR));
    (joined, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deviation::measure;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn opts() -> DecimateOptions {
        DecimateOptions::default()
    }

    #[test]
    fn budget_is_respected_and_the_sphere_survives() {
        let m = prims::sphere(0.5, 64, 32, Srgb::hex(0x33406B));
        let before = m.triangle_count();
        assert!(before > 3_000);
        for budget in [2_000usize, 800, 200] {
            let (out, r) = decimate(&m, budget, &opts());
            assert!(
                out.triangle_count() <= budget,
                "orçamento {budget}, saiu {} ({r:?})",
                out.triangle_count()
            );
            assert!(r.budget_met, "{r:?}");
            assert!(r.collapses > 0);
            let t = out.topology();
            assert_eq!(t.open_edges, 0, "orçamento {budget}: {t:?}");
            assert_eq!(t.nonmanifold_edges, 0, "orçamento {budget}: {t:?}");
            assert_eq!(t.components, 1, "orçamento {budget}: {t:?}");
            assert!(out.volume() > 0.0, "normais viraram para dentro");
        }
    }

    #[test]
    fn deviation_grows_as_the_budget_shrinks() {
        let m = prims::sphere(0.5, 64, 32, Srgb::WHITE);
        let mut last = 0.0;
        for budget in [3_000usize, 1_000, 300, 100] {
            let (out, _) = decimate(&m, budget, &opts());
            let d = measure(&m, &out, 2_000);
            assert!(
                d.max >= last,
                "orçamento {budget}: desvio {} não cresceu de {last}",
                d.max
            );
            last = d.max;
        }
        // Mesmo no orçamento mais apertado, a esfera de raio 0,5 não pode ter
        // perdido mais de alguns centímetros de forma.
        assert!(last < 0.08, "desvio final {last}");
    }

    #[test]
    fn a_modest_reduction_barely_moves_the_surface() {
        let m = prims::sphere(0.5, 64, 32, Srgb::WHITE);
        let (out, r) = decimate(&m, m.triangle_count() / 2, &opts());
        assert!(r.budget_met);
        let d = measure(&m, &out, 4_000);
        assert!(d.max < 0.005, "metade dos triângulos moveu {} m", d.max);
        assert!(d.mean < 0.001, "{d:?}");
    }

    #[test]
    fn boundary_vertices_are_not_eaten() {
        // Uma grade é uma folha: a borda é a silhueta dela.
        let m = prims::grid(2.0, 2.0, 24, 24, Srgb::WHITE);
        let before = m.used_bounds().unwrap();
        let (out, r) = decimate(&m, 200, &opts());
        assert!(r.budget_met, "{r:?}");
        let after = out.used_bounds().unwrap();
        // A caixa não pode encolher: isso significaria borda comida para dentro.
        assert!(
            (after.size() - before.size()).length() < 1e-6,
            "{:?} contra {:?}",
            after.size(),
            before.size()
        );
        // Continua uma folha, com borda fechada.
        let t = out.topology();
        assert!(t.open_edges > 0, "a grade tem borda: {t:?}");
        assert_eq!(t.components, 1, "{t:?}");
        assert_eq!(t.nonmanifold_edges, 0, "{t:?}");
    }

    #[test]
    fn no_face_is_left_flipped() {
        let m = prims::icosphere(0.5, 4, Srgb::WHITE);
        let (out, _) = decimate(&m, 300, &opts());
        assert!(
            out.topology().is_consistently_oriented(),
            "{:?}",
            out.topology()
        );
        // Toda face com área positiva e nenhuma degenerada.
        for t in 0..out.triangle_count() {
            assert!(out.tri_cross(t).length() > 1e-12, "face {t} degenerada");
        }
    }

    #[test]
    fn a_budget_above_the_count_changes_nothing() {
        let m = prims::sphere(0.5, 16, 8, Srgb::WHITE);
        let (out, r) = decimate(&m, m.triangle_count() + 100, &opts());
        assert_eq!(out.hash(), m.hash(), "não pode nem recalcular normais");
        assert_eq!(r.collapses, 0);
        assert!(r.budget_met);
    }

    #[test]
    fn empty_input_is_safe() {
        let (out, r) = decimate(&Mesh::empty(), 10, &opts());
        assert!(out.is_empty());
        assert_eq!(r.triangles_before, 0);
        assert!(r.budget_met);
        let (out, r) = decimate_parts(&Mesh::empty(), 10, &opts());
        assert!(out.is_empty());
        assert!(r.parts.is_empty() || r.parts.iter().all(|p| p.before == 0));
    }

    #[test]
    fn per_part_budgets_are_proportional_and_respected() {
        let big = prims::sphere(0.5, 48, 24, Srgb::hex(0x33406B)).named("grande");
        let small = prims::sphere(0.2, 16, 8, Srgb::hex(0xE8B58A))
            .translated(2.0, 0.0, 0.0)
            .named("pequena")
            .with_material("pele");
        let m = Mesh::join([&big, &small]);
        let total = m.triangle_count();
        let budget = total / 4;
        let (out, r) = decimate_parts(&m, budget, &opts());

        assert_eq!(r.parts.len(), 2);
        let g = r.parts.iter().find(|p| p.name == "grande").unwrap();
        let s = r.parts.iter().find(|p| p.name == "pequena").unwrap();
        // Orçamento proporcional à contagem original.
        assert!(g.budget > s.budget, "{g:?} contra {s:?}");
        for p in &r.parts {
            assert!(p.after <= p.budget, "parte {} passou do orçamento: {p:?}", p.name);
        }
        assert!(r.budget_met, "{r:?}");
        // As partes continuam separadas e nomeadas, e o material sobrevive.
        let names: Vec<&str> = out.parts().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["grande", "pequena"]);
        assert_eq!(
            out.part("pequena").unwrap().material.as_deref(),
            Some("pele")
        );
        assert_eq!(out.topology().components, 2, "as duas peças não se fundiram");
    }

    #[test]
    fn parts_keep_their_own_shape() {
        // A fronteira entre partes é preservada porque cada parte é decimada
        // sozinha: nenhuma aresta cruza de uma para a outra.
        let a = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE).named("a");
        // Separados: cubos que se tocam viram um componente só na soldagem por
        // posição, e o teste mediria outra coisa.
        let b = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE)
            .translated(2.0, 0.0, 0.0)
            .named("b");
        let m = Mesh::join([&a, &b]);
        let (out, _) = decimate_parts(&m, 24, &opts());
        // Dois cubos de 12 triângulos já estão no orçamento: nada muda.
        assert_eq!(out.triangle_count(), 24);
        assert_eq!(out.topology().components, 2);
    }

    #[test]
    fn decimation_is_deterministic() {
        let m = prims::sphere(0.5, 48, 24, Srgb::WHITE);
        let first = decimate(&m, 500, &opts()).0;
        for _ in 0..3 {
            assert_eq!(decimate(&m, 500, &opts()).0.hash(), first.hash());
        }
    }

    #[test]
    fn rejections_are_counted_not_hidden() {
        // Orçamento impossível: quatro triângulos num sólido fechado. O
        // relatório tem de dizer que não atingiu e por que motivo.
        let m = prims::sphere(0.5, 16, 8, Srgb::WHITE);
        let (out, r) = decimate(&m, 4, &opts());
        assert!(out.triangle_count() >= 4);
        if !r.budget_met {
            let rejected = r.rejected_link + r.rejected_flip + r.rejected_boundary;
            assert!(rejected > 0, "não atingiu o orçamento sem recusar nada: {r:?}");
        }
        // E o que sobrou continua sendo uma superfície utilizável.
        let t = out.topology();
        assert_eq!(t.nonmanifold_edges, 0, "{t:?}");
    }

    #[test]
    fn quadric_math_is_right() {
        // A quadrática de um plano vale zero em cima do plano e a distância ao
        // quadrado fora dele.
        let n = V3::new(0.0, 1.0, 0.0);
        let q = Quadric::plane(n, 0.0, 1.0);
        assert!(q.eval(V3::new(5.0, 0.0, -3.0)).abs() < 1e-12);
        assert!((q.eval(V3::new(0.0, 2.0, 0.0)) - 4.0).abs() < 1e-12);
        // Três planos ortogonais têm mínimo único na origem.
        let mut sum = Quadric::plane(V3::X, 0.0, 1.0);
        sum.add(&Quadric::plane(V3::Y, 0.0, 1.0));
        sum.add(&Quadric::plane(V3::Z, 0.0, 1.0));
        let v = sum.optimal().expect("sistema bem condicionado");
        assert!(v.length() < 1e-9, "{v:?}");
        // Um plano só é singular: o mínimo é um plano inteiro, não um ponto.
        assert!(Quadric::plane(V3::Y, 0.0, 1.0).optimal().is_none());
    }
}

#[cfg(test)]
mod budget_exemption {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    /// Um asset real tem peças caras e peças baratas. A divisão proporcional
    /// pura mandava as baratas para o piso de doze, destruindo detalhe para
    /// economizar nada.
    #[test]
    fn a_cheap_part_is_not_crushed_to_pay_for_an_expensive_one() {
        let c = Srgb::WHITE;
        let caro = prims::sphere(0.5, 128, 64, c).named("caro");
        let moeda = prims::cylinder(0.04, 0.01, 20, c).named("moeda");
        let gema = prims::icosphere(0.03, 1, c).named("gema");
        let mesh = Mesh::join([&caro, &moeda, &gema]);

        let before_moeda = moeda.triangle_count();
        let before_gema = gema.triangle_count();
        assert!(mesh.triangle_count() > before_moeda * 100);

        let (out, r) = decimate_parts(&mesh, 2000, &DecimateOptions::default());
        assert!(r.budget_met, "{:?}", r.triangles_after);

        let by = |n: &str| r.parts.iter().find(|p| p.name == n).unwrap().clone();
        let m = by("moeda");
        let g = by("gema");
        assert!(m.exempt && g.exempt, "moeda {m:?} gema {g:?}");
        assert_eq!(m.after, before_moeda, "a moeda tinha de passar intacta");
        assert_eq!(m.after, m.before);
        assert_eq!(g.after, before_gema);
        assert_eq!(r.exempt_parts, 2);

        // E a cara pagou a conta inteira.
        let big = by("caro");
        assert!(!big.exempt);
        assert!(big.after < big.before / 5, "{big:?}");
        assert_eq!(out.triangle_count(), r.triangles_after);
    }

    /// Mas isenção que estoura o orçamento não é isenção: se as baratas
    /// sozinhas já ocupam metade do que foi pedido, todas entram na divisão.
    #[test]
    fn the_exemption_steps_aside_when_the_cheap_parts_fill_the_budget() {
        let c = Srgb::WHITE;
        let parts: Vec<_> = (0..40)
            .map(|i| prims::icosphere(0.02, 2, c).named(&format!("p{i}")))
            .collect();
        let mesh = Mesh::join(parts.iter());
        let (_, r) = decimate_parts(&mesh, 600, &DecimateOptions::default());
        assert_eq!(r.exempt_parts, 0, "nenhuma pode ser isenta aqui");
        assert!(r.triangles_after <= 600 + 40 * 12, "{:?}", r.triangles_after);
    }
}

#[cfg(test)]
mod color_edges {
    use super::*;
    use gbx_core::Srgb;

    /// Num chão plano o QEM não cobra NADA por colapsar: o plano é o mesmo.
    /// Sem olhar a cor, ele apaga a trilha pintada de graça — e a trilha era a
    /// única informação que aquele chão carregava.
    #[test]
    fn a_painted_path_survives_an_aggressive_budget() {
        let trilha = chao_com_trilha(40.0, 60);
        let antes = conta_trilha(&trilha);
        assert!(antes > 300, "o chão tinha de ter trilha: {antes}");

        let (out, r) = decimate(&trilha, 2_000, &DecimateOptions::default());
        assert!(out.triangle_count() <= 2_400, "{}", out.triangle_count());

        // O que tem de sobreviver é a FORMA da trilha, não a densidade de
        // vértices dentro dela: o miolo pode e deve afinar. Então mede-se o
        // anel — raio e volta completa —, não a contagem.
        let (raios, quadrantes) = anel(&out);
        assert!(!raios.is_empty(), "a trilha sumiu de vez");
        let lo = raios.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = raios.iter().cloned().fold(0.0f64, f64::max);
        assert!(
            lo > 9.0 && hi < 14.0,
            "a cor da trilha escorreu para fora do anel: {lo:.2} a {hi:.2}"
        );
        assert_eq!(quadrantes, 0b1111, "a trilha deixou de dar a volta");
        assert!(
            raios.len() > 60,
            "sobrou pouco para desenhar o anel: {}",
            raios.len()
        );
        assert!(r.rejected_color > 0, "e o relatório tem de dizer: {r:?}");
        let _ = antes;
    }

    /// Constrói a grade E a pintura numa passada só.
    ///
    /// Reconstruir uma malha existente vértice a vértice não serve: o
    /// `Builder` devolve o índice dele, que não precisa coincidir com o da
    /// malha original, e reusar os índices antigos embaralha tudo.
    fn chao_com_trilha(lado: f64, n: usize) -> Mesh {
        let grama = Srgb::hex(0x7FB63F);
        let trilha = Srgb::hex(0xC9B183);
        let mut b = gbx_mesh::Builder::new();
        let mut ids = vec![0u32; (n + 1) * (n + 1)];
        for j in 0..=n {
            for i in 0..=n {
                let x = (i as f64 / n as f64 - 0.5) * lado;
                let z = (j as f64 / n as f64 - 0.5) * lado;
                let r = (x * x + z * z).sqrt();
                let c = if (10.0..13.0).contains(&r) { trilha } else { grama };
                ids[j * (n + 1) + i] =
                    b.vertex(V3::new(x, 0.0, z), V3::Y, gbx_core::V2::ZERO, c);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let (a, bb) = (ids[j * (n + 1) + i], ids[j * (n + 1) + i + 1]);
                let (c, d) = (ids[(j + 1) * (n + 1) + i], ids[(j + 1) * (n + 1) + i + 1]);
                b.triangle(a, c, bb);
                b.triangle(bb, c, d);
            }
        }
        b.build().named("chao")
    }

    /// Raios dos vértices da trilha e máscara de quadrantes ocupados.
    fn anel(m: &Mesh) -> (Vec<f64>, u8) {
        let cor = Rgba8::from(Srgb::hex(0xC9B183));
        let Some(cs) = m.colors() else {
            return (Vec::new(), 0);
        };
        let mut raios = Vec::new();
        let mut q = 0u8;
        for (i, c) in cs.iter().enumerate() {
            if (0..3).any(|k| c.0[k].abs_diff(cor.0[k]) > 4) {
                continue;
            }
            let p = m.vertex(i);
            raios.push((p.x * p.x + p.z * p.z).sqrt());
            q |= 1 << (((p.x > 0.0) as u8) | (((p.z > 0.0) as u8) << 1));
        }
        (raios, q)
    }

    fn conta_trilha(m: &Mesh) -> usize {
        let cor = Rgba8::from(Srgb::hex(0xC9B183));
        m.colors()
            .map(|cs| {
                cs.iter()
                    .filter(|c| (0..3).all(|k| c.0[k].abs_diff(cor.0[k]) <= 4))
                    .count()
            })
            .unwrap_or(0)
    }
}
