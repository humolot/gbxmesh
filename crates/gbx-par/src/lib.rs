//! Paralelismo trocável: rayon quando há thread, serial quando não há.
//!
//! O motor usa rayon em dez arquivos, e sempre no mesmo padrão:
//! `par_iter().map(...).collect()`. No navegador não há thread sem
//! `SharedArrayBuffer`, que por sua vez exige cabeçalhos COOP/COEP no
//! servidor — e exigir configuração de servidor contradiz a promessa de
//! "abrir sem instalar nada".
//!
//! Então o paralelismo vira uma escolha de compilação. Com a *feature*
//! `parallel`, isto é o prelúdio do rayon e nada muda. Sem ela, os mesmos
//! nomes existem e caem em iterador comum.
//!
//! Por que um crate em vez de `#[cfg]` espalhado: são dez arquivos em oito
//! crates. Repetir o `cfg` em cada um é dez lugares para esquecer um, e o
//! esquecimento só aparece no dia em que alguém compila para wasm.
//!
//! **A ordem é preservada nos dois caminhos.** `map` seguido de `collect`
//! num `Vec` devolve a mesma sequência em rayon e em série, então ligar e
//! desligar isto não muda um único byte de geometria. Se mudasse, a troca
//! seria uma bifurcação do motor em vez de uma opção de build.

/// Qual caminho esta build escolheu.
///
/// Existe porque `cargo tree` NÃO responde isso: num workspace ele unifica as
/// features entre os membros e mostra rayon mesmo numa build que não o usa.
/// A única fonte confiável é o próprio artefato, e por isso a resposta sai
/// dele.
pub const PARALELO: bool = cfg!(feature = "parallel");

#[cfg(feature = "parallel")]
pub mod prelude {
    pub use rayon::prelude::*;
}

#[cfg(not(feature = "parallel"))]
pub mod prelude {
    /// O que o rayon chama de "consumir em paralelo"; aqui, consumir.
    pub trait IntoParallelIterator {
        type Iter: Iterator<Item = Self::Item>;
        type Item;
        fn into_par_iter(self) -> Self::Iter;
    }

    impl<T: IntoIterator> IntoParallelIterator for T {
        type Iter = T::IntoIter;
        type Item = T::Item;
        fn into_par_iter(self) -> Self::Iter {
            self.into_iter()
        }
    }

    /// `par_iter()` sobre uma coleção emprestada.
    pub trait IntoParallelRefIterator<'a> {
        type Iter: Iterator<Item = Self::Item>;
        type Item: 'a;
        fn par_iter(&'a self) -> Self::Iter;
    }

    impl<'a, T: 'a, C: ?Sized + 'a> IntoParallelRefIterator<'a> for C
    where
        &'a C: IntoIterator<Item = &'a T>,
    {
        type Iter = <&'a C as IntoIterator>::IntoIter;
        type Item = &'a T;
        fn par_iter(&'a self) -> Self::Iter {
            self.into_iter()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::prelude::*;

    /// O que este crate promete: o mesmo resultado dos dois lados.
    ///
    /// O teste roda no caminho que a build escolheu. Rodar os dois no mesmo
    /// binário é impossível — são a mesma função com `cfg` diferente — então
    /// o que se fixa aqui é a ORDEM, que é onde a troca poderia escapar.
    #[test]
    fn order_survives_the_switch() {
        let v: Vec<usize> = (0..64).collect();
        let dobro: Vec<usize> = v.par_iter().map(|x| x * 2).collect();
        assert_eq!(dobro, (0..64).map(|x| x * 2).collect::<Vec<_>>());

        let consumido: Vec<usize> = (0..64usize).into_par_iter().map(|x| x + 1).collect();
        assert_eq!(consumido, (1..65).collect::<Vec<_>>());
    }

    #[test]
    fn filter_and_collect_behave() {
        let pares: Vec<usize> = (0..32usize).into_par_iter().filter(|x| x % 2 == 0).collect();
        assert_eq!(pares.len(), 16);
        assert_eq!(pares[0], 0);
        assert_eq!(pares[15], 30);
    }
}
