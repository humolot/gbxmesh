//! Colapso de função de onda numa grade: monta kit modular sem desenhar o mapa.
//!
//! A ideia é velha e simples. Cada célula da grade começa podendo ser
//! QUALQUER peça. Escolhe-se a célula mais decidida — a que tem menos opções —
//! e sorteia-se uma peça para ela. Essa escolha elimina opções das vizinhas,
//! que eliminam das vizinhas delas, e assim por diante. Quando sobra uma opção
//! por célula, o mapa está pronto.
//!
//! O que o autor escreve não é o mapa: são os ENCAIXES. "A parede tem pedra na
//! esquerda e madeira na direita" — e a grade descobre sozinha quais peças
//! podem ficar lado a lado. Trocar uma peça muda o mapa inteiro sem que uma
//! linha do mapa tenha sido escrita.
//!
//! O preço é a contradição: a propagação pode encurralar uma célula até ela
//! não poder ser nada. Não há como prever isso sem resolver, então o remédio é
//! recomeçar com outra semente. O relatório diz quantas tentativas foram
//! precisas — muitas querem dizer encaixes apertados demais, não azar.

pub mod place;
pub use place::{postas, Posta};

use gbx_core::hash::Hasher;
use serde_json::{json, Value};

/// As quatro direções no plano, nesta ordem: -X, +X, -Z, +Z.
///
/// A ordem é fixa e vale para tudo: índice de encaixe, vizinhança e rotação.
pub const DIRS: usize = 4;

/// Para onde cada direção aponta, em passos de célula.
pub const PASSO: [(i32, i32); DIRS] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// A direção oposta a cada uma.
pub const OPOSTA: [usize; DIRS] = [1, 0, 3, 2];

/// Como as direções giram num quarto de volta em torno de +Y.
///
/// Girando 90°, +X vira -Z e +Z vira +X. Logo o encaixe que a peça girada
/// mostra numa direção é o que a original mostrava na direção que foi parar
/// ali: `novo[d] = velho[PERM[d]]`.
const PERM: [usize; DIRS] = [2, 3, 1, 0];

/// Uma peça do kit.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// Nome, que é como o modelo liga a peça à geometria.
    pub name: String,
    /// Peso no sorteio. Duas vezes maior aparece cerca de duas vezes mais.
    pub weight: f64,
    /// Encaixe em cada direção, na ordem de [`DIRS`].
    pub sockets: [String; DIRS],
    /// Se a peça pode entrar girada em passos de 90°.
    ///
    /// Uma esquina girada quatro vezes dá as quatro esquinas sem que o autor
    /// precise declarar quatro peças com os encaixes trocados à mão — que é
    /// onde o erro mora.
    pub rotate: bool,
}

impl Default for Tile {
    fn default() -> Self {
        Self {
            name: String::new(),
            weight: 1.0,
            sockets: Default::default(),
            rotate: true,
        }
    }
}

/// Dois encaixes casam?
///
/// Igualdade simples resolve a parede reta, mas não a peça com lado. Um
/// encaixe terminado em `>` casa com o mesmo nome terminado em `<` — é como se
/// escreve encaixe DIRECIONAL, do tipo "este lado é a frente do degrau e só
/// encosta no verso de outro degrau". Sem isso, dois degraus de frente um para
/// o outro passariam.
pub fn casam(a: &str, b: &str) -> bool {
    if let (Some(x), Some(y)) = (a.strip_suffix('>'), b.strip_suffix('<')) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (a.strip_suffix('<'), b.strip_suffix('>')) {
        return x == y;
    }
    // Encaixe sem lado casa consigo mesmo; com lado, nunca casa consigo.
    !a.ends_with('>') && !a.ends_with('<') && a == b
}

/// Uma peça numa rotação: é isto que a grade realmente escolhe.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// Índice da peça na lista declarada.
    pub tile: usize,
    /// Quartos de volta em torno de +Y, de 0 a 3.
    pub turns: u8,
    /// Encaixes já girados.
    pub sockets: [String; DIRS],
    pub weight: f64,
}

/// Uma célula resolvida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: usize,
    pub z: usize,
    pub tile: usize,
    pub turns: u8,
}

/// O que se fixa antes de resolver.
#[derive(Clone, Debug, PartialEq)]
pub enum Fixo {
    /// Uma célula tem que ser esta peça.
    Celula { x: usize, z: usize, tile: String },
    /// O anel de fora todo tem que ser esta peça.
    ///
    /// É o jeito honesto de fechar um mapa: sem isso a borda fica com encaixe
    /// aberto para o nada, e a grade escolhe o que quiser ali.
    Borda { tile: String },
}

/// A grade a resolver.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub width: usize,
    pub depth: usize,
    /// Tamanho de uma célula em metros.
    pub cell: f64,
    pub seed: u64,
    pub tiles: Vec<Tile>,
    pub fixos: Vec<Fixo>,
    /// Quantas vezes recomeçar quando a propagação se encurrala.
    pub attempts: usize,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            width: 8,
            depth: 8,
            cell: 1.0,
            seed: 1,
            tiles: Vec::new(),
            fixos: Vec::new(),
            attempts: 24,
        }
    }
}

/// O que a resolução conta de si.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WfcReport {
    pub cells: usize,
    pub tiles: usize,
    /// Peças × rotações: o que a grade escolhe de verdade.
    pub variants: usize,
    /// Tentativas gastas. Uma é o esperado.
    pub attempts: usize,
    /// Quantas terminaram em contradição.
    ///
    /// Muitas não é azar: é encaixe apertado demais, ou peça que falta.
    pub contradictions: usize,
    /// Células que a propagação decidiu sozinha, sem sorteio.
    ///
    /// Alta é sinal de kit bem amarrado: a regra está fazendo o trabalho.
    pub propagated: usize,
    /// Células sorteadas.
    pub collapsed: usize,
    pub solved: bool,
    /// Quantas vezes cada peça entrou, por nome.
    pub usage: Vec<(String, usize)>,
}

impl WfcReport {
    pub fn to_json(&self) -> Value {
        json!({
            "cells": self.cells,
            "tiles": self.tiles,
            "variants": self.variants,
            "attempts": self.attempts,
            "contradictions": self.contradictions,
            "propagated": self.propagated,
            "collapsed": self.collapsed,
            "solved": self.solved,
            "usage": self.usage.iter().map(|(n, c)| json!({ "tile": n, "count": c }))
                .collect::<Vec<_>>(),
        })
    }
}

/// Por que a grade não fechou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WfcError {
    /// Nenhuma peça declarada.
    SemPecas,
    /// Um `fix` ou `edge` nomeia peça que não existe.
    PecaDesconhecida(String),
    /// Um `fix` aponta para fora da grade.
    ForaDaGrade { x: usize, z: usize },
    /// Gastou as tentativas sem fechar.
    Encurralou { attempts: usize },
}

impl std::fmt::Display for WfcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SemPecas => write!(f, "the grid has no tiles at all"),
            Self::PecaDesconhecida(n) => write!(f, "unknown tile: `{n}`"),
            Self::ForaDaGrade { x, z } => write!(f, "cell {x},{z} is outside the grid"),
            Self::Encurralou { attempts } => write!(
                f,
                "the grid painted itself into a corner in {attempts} attempts: either a \
                 tile that matches the rest is missing, or the sockets are too tight"
            ),
        }
    }
}

impl std::error::Error for WfcError {}

impl Grid {
    pub fn hash_into(&self, h: &mut Hasher) {
        h.str("wfc")
            .usize(self.width)
            .usize(self.depth)
            .f64(self.cell)
            .u64(self.seed)
            .usize(self.attempts);
        for t in &self.tiles {
            h.str(&t.name).f64(t.weight).usize(t.rotate as usize);
            for s in &t.sockets {
                h.str(s);
            }
        }
        for f in &self.fixos {
            match f {
                Fixo::Celula { x, z, tile } => {
                    h.str("fix").usize(*x).usize(*z).str(tile);
                }
                Fixo::Borda { tile } => {
                    h.str("edge").str(tile);
                }
            }
        }
    }

    /// Expande peças em variantes giradas.
    ///
    /// Rotações que repetem o mesmo conjunto de encaixes são descartadas: uma
    /// peça de chão liso tem os quatro lados iguais, e manter as quatro
    /// rotações dela só multiplicaria o trabalho por quatro para dar o mesmo
    /// mapa. Também enviesaria o sorteio, porque ela apareceria com quatro
    /// vezes o peso de uma peça sem simetria.
    pub fn variants(&self) -> Vec<Variant> {
        let mut out: Vec<Variant> = Vec::new();
        for (i, t) in self.tiles.iter().enumerate() {
            let voltas = if t.rotate { 4 } else { 1 };
            let mut s = t.sockets.clone();
            for turns in 0..voltas {
                if !out
                    .iter()
                    .any(|v| v.tile == i && v.sockets == s)
                {
                    out.push(Variant {
                        tile: i,
                        turns,
                        sockets: s.clone(),
                        weight: t.weight.max(1e-9),
                    });
                }
                let mut g: [String; DIRS] = Default::default();
                for d in 0..DIRS {
                    g[d] = s[PERM[d]].clone();
                }
                s = g;
            }
        }
        out
    }

    /// Resolve a grade.
    pub fn solve(&self) -> Result<(Vec<Cell>, WfcReport), WfcError> {
        if self.tiles.is_empty() {
            return Err(WfcError::SemPecas);
        }
        let vars = self.variants();
        let n = vars.len();
        let (w, d) = (self.width.max(1), self.depth.max(1));
        let celulas = w * d;
        let mut report = WfcReport {
            cells: celulas,
            tiles: self.tiles.len(),
            variants: n,
            ..Default::default()
        };

        // Tabela de compatibilidade: `ok[a][d][b]` diz se a variante `b` pode
        // ficar na direção `d` da variante `a`. Calculada uma vez; sem ela a
        // propagação compararia texto milhões de vezes.
        let mut ok = vec![false; n * DIRS * n];
        for a in 0..n {
            for d in 0..DIRS {
                for b in 0..n {
                    ok[(a * DIRS + d) * n + b] = casam(&vars[a].sockets[d], &vars[b].sockets[OPOSTA[d]]);
                }
            }
        }

        // Resolve os fixos para índices de peça.
        let indice = |nome: &str| -> Result<usize, WfcError> {
            self.tiles
                .iter()
                .position(|t| t.name == nome)
                .ok_or_else(|| WfcError::PecaDesconhecida(nome.to_string()))
        };
        let mut travas: Vec<(usize, usize)> = Vec::new(); // (célula, peça)
        for f in &self.fixos {
            match f {
                Fixo::Celula { x, z, tile } => {
                    if *x >= w || *z >= d {
                        return Err(WfcError::ForaDaGrade { x: *x, z: *z });
                    }
                    travas.push((z * w + x, indice(tile)?));
                }
                Fixo::Borda { tile } => {
                    let t = indice(tile)?;
                    for z in 0..d {
                        for x in 0..w {
                            if x == 0 || z == 0 || x == w - 1 || z == d - 1 {
                                travas.push((z * w + x, t));
                            }
                        }
                    }
                }
            }
        }

        for tentativa in 0..self.attempts.max(1) {
            report.attempts = tentativa + 1;
            match self.tentar(&vars, &ok, &travas, tentativa as u64, &mut report) {
                Some(cells) => {
                    report.solved = true;
                    let mut uso = vec![0usize; self.tiles.len()];
                    for c in &cells {
                        uso[c.tile] += 1;
                    }
                    report.usage = self
                        .tiles
                        .iter()
                        .zip(uso)
                        .map(|(t, c)| (t.name.clone(), c))
                        .collect();
                    return Ok((cells, report));
                }
                None => report.contradictions += 1,
            }
        }
        Err(WfcError::Encurralou {
            attempts: report.attempts,
        })
    }

    /// Uma tentativa. `None` é contradição.
    fn tentar(
        &self,
        vars: &[Variant],
        ok: &[bool],
        travas: &[(usize, usize)],
        tentativa: u64,
        report: &mut WfcReport,
    ) -> Option<Vec<Cell>> {
        let n = vars.len();
        let (w, d) = (self.width.max(1), self.depth.max(1));
        let celulas = w * d;
        let mut onda = vec![true; celulas * n];
        let mut quantas = vec![n; celulas];

        let mut fila: Vec<usize> = Vec::new();
        let corta = |onda: &mut Vec<bool>,
                         quantas: &mut Vec<usize>,
                         fila: &mut Vec<usize>,
                         c: usize,
                         v: usize|
         -> bool {
            if !onda[c * n + v] {
                return true;
            }
            onda[c * n + v] = false;
            quantas[c] -= 1;
            if quantas[c] == 0 {
                return false;
            }
            if !fila.contains(&c) {
                fila.push(c);
            }
            true
        };

        // Consistência INICIAL: a fila começa com a grade toda.
        //
        // Sem isto a propagação só rodava depois de uma trava ou de um
        // sorteio, e uma grade sem nenhum dos dois passava direto. Com uma
        // peça só, que não casa nem consigo mesma, ela "fechava" com dezesseis
        // células que não encaixam em nada — resposta errada dada com
        // confiança, que é o pior tipo.
        fila.extend(0..celulas);

        for (c, t) in travas {
            for (v, var) in vars.iter().enumerate() {
                if var.tile != *t && !corta(&mut onda, &mut quantas, &mut fila, *c, v) {
                    return None;
                }
            }
        }
        if !self.propagar(vars, ok, &mut onda, &mut quantas, &mut fila) {
            return None;
        }

        let mut rng = Rng::new(
            self.seed
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add(tentativa.wrapping_mul(0xBF58_476D_1CE4_E5B9))
                .wrapping_add(1),
        );
        let mut sorteadas = 0usize;
        loop {
            // Célula mais decidida: menor entropia, que com pesos é a soma
            // ponderada e não a contagem. Duas peças de peso muito diferente
            // são menos incerteza que duas de peso igual, e atacar primeiro o
            // que está quase resolvido é o que torna a contradição rara.
            let mut alvo = None;
            let mut melhor = f64::INFINITY;
            for c in 0..celulas {
                if quantas[c] <= 1 {
                    continue;
                }
                let mut soma = 0.0;
                let mut soma_log = 0.0;
                for (v, var) in vars.iter().enumerate() {
                    if onda[c * n + v] {
                        soma += var.weight;
                        soma_log += var.weight * var.weight.ln();
                    }
                }
                // Ruído minúsculo e determinístico desempata; sem ele a grade
                // escolheria sempre a primeira célula e o mapa sairia listrado.
                let e = soma.ln() - soma_log / soma + rng.f64() * 1e-6;
                if e < melhor {
                    melhor = e;
                    alvo = Some(c);
                }
            }
            let Some(c) = alvo else { break };

            let total: f64 = (0..n).filter(|v| onda[c * n + v]).map(|v| vars[v].weight).sum();
            let mut tiro = rng.f64() * total;
            let mut escolhida = usize::MAX;
            for (v, var) in vars.iter().enumerate() {
                if onda[c * n + v] {
                    tiro -= var.weight;
                    if tiro <= 0.0 {
                        escolhida = v;
                        break;
                    }
                }
            }
            if escolhida == usize::MAX {
                escolhida = (0..n).find(|v| onda[c * n + v])?;
            }
            sorteadas += 1;
            for v in 0..n {
                if v != escolhida && !corta(&mut onda, &mut quantas, &mut fila, c, v) {
                    return None;
                }
            }
            if !self.propagar(vars, ok, &mut onda, &mut quantas, &mut fila) {
                return None;
            }
        }

        report.collapsed = sorteadas;
        report.propagated = celulas.saturating_sub(sorteadas);
        let mut saida = Vec::with_capacity(celulas);
        for z in 0..d {
            for x in 0..w {
                let c = z * w + x;
                let v = (0..n).find(|v| onda[c * n + v])?;
                saida.push(Cell {
                    x,
                    z,
                    tile: vars[v].tile,
                    turns: vars[v].turns,
                });
            }
        }
        Some(saida)
    }

    /// Espalha o corte: uma opção some aqui, e some o que dependia dela ali.
    fn propagar(
        &self,
        vars: &[Variant],
        ok: &[bool],
        onda: &mut [bool],
        quantas: &mut [usize],
        fila: &mut Vec<usize>,
    ) -> bool {
        let n = vars.len();
        let (w, d) = (self.width.max(1), self.depth.max(1));
        while let Some(c) = fila.pop() {
            let (cx, cz) = ((c % w) as i32, (c / w) as i32);
            for dir in 0..DIRS {
                let (dx, dz) = PASSO[dir];
                let (nx, nz) = (cx + dx, cz + dz);
                if nx < 0 || nz < 0 || nx >= w as i32 || nz >= d as i32 {
                    continue;
                }
                let viz = nz as usize * w + nx as usize;
                for b in 0..n {
                    if !onda[viz * n + b] {
                        continue;
                    }
                    // `b` sobrevive se AINDA existe aqui alguma opção que o
                    // aceite ao lado.
                    let serve = (0..n)
                        .any(|a| onda[c * n + a] && ok[(a * DIRS + dir) * n + b]);
                    if !serve {
                        onda[viz * n + b] = false;
                        quantas[viz] -= 1;
                        if quantas[viz] == 0 {
                            return false;
                        }
                        if !fila.contains(&viz) {
                            fila.push(viz);
                        }
                    }
                }
            }
        }
        true
    }
}

/// Gerador simples e determinístico.
struct Rng(u64);

impl Rng {
    fn new(s: u64) -> Self {
        Self(s | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f64(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peca(nome: &str, s: [&str; 4]) -> Tile {
        Tile {
            name: nome.into(),
            sockets: [s[0].into(), s[1].into(), s[2].into(), s[3].into()],
            ..Default::default()
        }
    }

    /// Um kit mínimo que fecha: chão, parede e esquina.
    fn kit() -> Vec<Tile> {
        vec![
            // Chão: aberto nos quatro lados.
            peca("chao", ["a", "a", "a", "a"]),
            // Parede: fechada de um lado, aberta do outro, e as pontas casam
            // com parede ou esquina.
            peca("parede", ["p", "p", "a", "f"]),
            // Esquina: duas faces fechadas.
            peca("esquina", ["f", "p", "a", "p"]),
            peca("solido", ["f", "f", "f", "f"]),
        ]
    }

    #[test]
    fn directed_sockets_do_not_match_themselves() {
        // Encaixe sem lado casa consigo. Com lado, não: é o que impede dois
        // degraus de ficarem de frente um para o outro.
        assert!(casam("a", "a"));
        assert!(!casam("a", "b"));
        assert!(casam("deg>", "deg<"));
        assert!(casam("deg<", "deg>"));
        assert!(!casam("deg>", "deg>"));
        assert!(!casam("deg<", "deg<"));
    }

    #[test]
    fn rotating_a_symmetric_tile_does_not_multiply_it() {
        // Chão liso tem os quatro lados iguais: manter as quatro rotações dele
        // quadruplicaria o trabalho e, pior, o peso dele no sorteio.
        let g = Grid {
            tiles: vec![peca("chao", ["a", "a", "a", "a"])],
            ..Default::default()
        };
        assert_eq!(g.variants().len(), 1);

        let g = Grid {
            tiles: vec![peca("esquina", ["f", "p", "a", "p"])],
            ..Default::default()
        };
        assert_eq!(g.variants().len(), 4, "esquina tem quatro rotações distintas");
    }

    #[test]
    fn a_solved_grid_has_every_neighbour_fitting() {
        // O teste que importa: não é "terminou", é "o que saiu encaixa".
        let g = Grid {
            width: 10,
            depth: 10,
            seed: 7,
            tiles: kit(),
            fixos: vec![Fixo::Borda {
                tile: "solido".into(),
            }],
            ..Default::default()
        };
        let (cells, r) = g.solve().expect("a grade tinha que fechar");
        assert_eq!(cells.len(), 100);
        assert!(r.solved);

        let vars = g.variants();
        let achar = |c: &Cell| {
            vars.iter()
                .find(|v| v.tile == c.tile && v.turns == c.turns)
                .expect("variante da célula")
        };
        let em = |x: usize, z: usize| cells.iter().find(|c| c.x == x && c.z == z).unwrap();
        for z in 0..10 {
            for x in 0..10 {
                let a = achar(em(x, z));
                for (dir, (dx, dz)) in PASSO.iter().enumerate() {
                    let (nx, nz) = (x as i32 + dx, z as i32 + dz);
                    if nx < 0 || nz < 0 || nx >= 10 || nz >= 10 {
                        continue;
                    }
                    let b = achar(em(nx as usize, nz as usize));
                    assert!(
                        casam(&a.sockets[dir], &b.sockets[OPOSTA[dir]]),
                        "em {x},{z} o encaixe `{}` não casa com `{}` de {nx},{nz}",
                        a.sockets[dir],
                        b.sockets[OPOSTA[dir]]
                    );
                }
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_grid() {
        let g = Grid {
            width: 8,
            depth: 8,
            seed: 3,
            tiles: kit(),
            ..Default::default()
        };
        let (a, _) = g.solve().unwrap();
        let (b, _) = g.solve().unwrap();
        assert_eq!(a, b, "a mesma semente tem que dar a mesma grade");

        let outra = Grid { seed: 4, ..g };
        let (c, _) = outra.solve().unwrap();
        assert_ne!(a, c, "sementes diferentes deram a mesma grade");
    }

    #[test]
    fn the_border_lock_really_holds() {
        let g = Grid {
            width: 9,
            depth: 7,
            seed: 11,
            tiles: kit(),
            fixos: vec![Fixo::Borda {
                tile: "solido".into(),
            }],
            ..Default::default()
        };
        let (cells, _) = g.solve().unwrap();
        let solido = g.tiles.iter().position(|t| t.name == "solido").unwrap();
        for c in &cells {
            if c.x == 0 || c.z == 0 || c.x == 8 || c.z == 6 {
                assert_eq!(c.tile, solido, "a borda vazou em {},{}", c.x, c.z);
            }
        }
    }

    #[test]
    fn impossible_sockets_say_so_instead_of_looping() {
        // Duas peças que não casam com ninguém, nem consigo. A grade não pode
        // travar nem devolver lixo: tem que dizer que se encurralou.
        let g = Grid {
            width: 4,
            depth: 4,
            tiles: vec![peca("a", ["x>", "x>", "x>", "x>"])],
            attempts: 3,
            ..Default::default()
        };
        match g.solve() {
            Err(WfcError::Encurralou { attempts }) => assert_eq!(attempts, 3),
            outro => panic!("devia ter se encurralado, deu {outro:?}"),
        }
    }

    #[test]
    fn an_unknown_tile_in_a_lock_is_named() {
        let g = Grid {
            tiles: kit(),
            fixos: vec![Fixo::Borda {
                tile: "muralha".into(),
            }],
            ..Default::default()
        };
        match g.solve() {
            Err(WfcError::PecaDesconhecida(n)) => assert_eq!(n, "muralha"),
            outro => panic!("devia nomear a peça, deu {outro:?}"),
        }
    }
}
