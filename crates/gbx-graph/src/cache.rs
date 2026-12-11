//! Cache endereçado por conteúdo: memória e disco.
//!
//! # O formato do blob
//!
//! A malha vai para o disco como os próprios fluxos, sem conversão: cabeçalho
//! curto, depois `f32` e `u32` em little-endian. Ler é copiar. Não há
//! compressão de propósito — o custo de descomprimir é maior que o de ler o
//! arquivo, e o ganho real de tamanho vem da soldagem, que já aconteceu.
//!
//! # Por que nem todo nó vai para o disco
//!
//! Guardar o resultado de um `name` custa mais tempo que recalculá-lo. Só vão
//! para o disco os nós que [`crate::Op::is_expensive`] marca, e só quando o
//! resultado passa de um tamanho mínimo. O cache de memória, ao contrário, vale
//! para todo nó: é ele que faz vinte pinheiros com a mesma semente avaliarem uma
//! vez só dentro de um build.
//!
//! # Confiança
//!
//! Um arquivo de cache corrompido não pode virar pânico nem malha inventada.
//! A decodificação valida tamanho, contagem e faixa de índice, e devolve erro:
//! o avaliador então simplesmente recalcula.
//!
//! O blob carrega **a chave do nó** que o produziu, e a leitura confere essa
//! chave contra a que foi pedida. Note que a chave do nó não é o hash da malha:
//! o nó é identificado pela operação e pelas suas entradas, e duas operações
//! diferentes podem produzir a mesma malha. Confundir as duas foi exatamente o
//! bug que fez o cache de disco nunca acertar — gravava certo e recusava tudo
//! na leitura.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gbx_core::{ContentHash, Rgba8, V3};
use gbx_mesh::{Mesh, Part};

const MAGIC: &[u8; 4] = b"GBXM";
const VERSION: u16 = 1;

/// Versão dos ALGORITMOS que produzem geometria.
///
/// A chave do cache é o conteúdo do grafo: fonte, parâmetros, dependências.
/// Isso descreve o que foi PEDIDO, não o que o motor faz com o pedido. Trocar o
/// malhador, a decimação ou o cálculo de normal muda o resultado sem mudar a
/// chave — e o cache continua servindo a malha velha, em silêncio, inclusive
/// depois de atualizar o programa.
///
/// Custou caro descobrir: durante a caça a um defeito de decimação, três
/// experimentos seguidos deram imagens IDÊNTICAS ao byte porque o disco
/// respondia antes do código novo rodar. A conclusão que tirei de cada um
/// estava errada.
///
/// **Suba este número em toda mudança que altere a geometria produzida.** Ele
/// entra no caminho do blob, então versões diferentes nunca se misturam e o
/// cache velho fica inerte em vez de errado.
pub const ALGO_VERSION: u32 = 22;
const F_NORMAL: u16 = 1 << 0;
const F_UV: u16 = 1 << 1;
const F_COLOR: u16 = 1 << 2;

/// Abaixo deste tamanho em bytes, escrever no disco não se paga.
const MIN_DISK_BYTES: usize = 8 * 1024;

/// Caminho do blob dentro da pasta de cache, com a versão do algoritmo à
/// frente: dois motores diferentes nunca leem o blob um do outro.
pub fn blob_subpath(h: &ContentHash) -> PathBuf {
    let hex = h.hex();
    PathBuf::from(format!("a{ALGO_VERSION}"))
        .join(&hex[..2])
        .join(format!("{}.gbxm", &hex[2..]))
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("blob truncado: esperava {expected} bytes, tem {got}")]
    Truncated { expected: usize, got: usize },
    #[error("não é um blob de malha do gbxmesh")]
    BadMagic,
    #[error("versão de blob não suportada: {0}")]
    BadVersion(u16),
    #[error("blob inconsistente: {0}")]
    Inconsistent(String),
}

type Result<T> = std::result::Result<T, CacheError>;

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or(CacheError::Truncated {
            expected: usize::MAX,
            got: self.b.len(),
        })?;
        if end > self.b.len() {
            return Err(CacheError::Truncated {
                expected: end,
                got: self.b.len(),
            });
        }
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn f64(&mut self) -> Result<f64> {
        let s = self.take(8)?;
        Ok(f64::from_le_bytes(s.try_into().unwrap()))
    }
    fn f32s(&mut self, n: usize) -> Result<Vec<f32>> {
        let s = self.take(n * 4)?;
        Ok(s.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect())
    }
    fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let s = self.take(n)?;
        String::from_utf8(s.to_vec())
            .map_err(|_| CacheError::Inconsistent("nome não é UTF-8".into()))
    }
}

fn push_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

/// Serializa uma malha no blob de cache, marcada com a chave do nó.
pub fn encode(m: &Mesh, key: &ContentHash) -> Vec<u8> {
    let mut flags = 0u16;
    if m.normals().is_some() {
        flags |= F_NORMAL;
    }
    if m.uvs().is_some() {
        flags |= F_UV;
    }
    if m.colors().is_some() {
        flags |= F_COLOR;
    }
    let v = m.vertex_count();
    let mut out = Vec::with_capacity(16 + v * 32 + m.indices().len() * 4);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(key.bytes());
    out.extend_from_slice(&(v as u32).to_le_bytes());
    out.extend_from_slice(&(m.indices().len() as u32).to_le_bytes());
    out.extend_from_slice(&(m.parts().len() as u32).to_le_bytes());
    for p in m.positions() {
        for c in p {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    for i in m.indices() {
        out.extend_from_slice(&i.to_le_bytes());
    }
    if let Some(ns) = m.normals() {
        for n in ns {
            for c in n {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    if let Some(uv) = m.uvs() {
        for u in uv {
            for c in u {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    if let Some(cs) = m.colors() {
        for c in cs {
            out.extend_from_slice(&c.0);
        }
    }
    for p in m.parts() {
        push_string(&mut out, &p.name);
        out.extend_from_slice(&(p.tris.start as u32).to_le_bytes());
        out.extend_from_slice(&(p.tris.end as u32).to_le_bytes());
        match &p.material {
            Some(s) => {
                out.push(1);
                push_string(&mut out, s);
            }
            None => out.push(0),
        }
        match p.pivot {
            Some(v) => {
                out.push(1);
                for c in [v.x, v.y, v.z] {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            None => out.push(0),
        }
        match &p.parent {
            Some(s) => {
                out.push(1);
                push_string(&mut out, s);
            }
            None => out.push(0),
        }
    }
    out
}

/// Lê um blob. Devolve a chave do nó gravada e a malha.
///
/// Valida tudo: um arquivo corrompido vira erro, nunca pânico nem malha parcial.
pub fn decode(bytes: &[u8]) -> Result<(ContentHash, Mesh)> {
    let mut r = Reader { b: bytes, at: 0 };
    if r.take(4)? != MAGIC {
        return Err(CacheError::BadMagic);
    }
    let version = r.u16()?;
    if version != VERSION {
        return Err(CacheError::BadVersion(version));
    }
    let flags = r.u16()?;
    let key = ContentHash::from_bytes(
        r.take(32)?
            .try_into()
            .map_err(|_| CacheError::Inconsistent("chave de nó truncada".into()))?,
    );
    let v = r.u32()? as usize;
    let ni = r.u32()? as usize;
    let np = r.u32()? as usize;
    if ni % 3 != 0 {
        return Err(CacheError::Inconsistent(format!(
            "{ni} índices não formam trios"
        )));
    }

    let pos: Vec<[f32; 3]> = r
        .f32s(v * 3)?
        .chunks_exact(3)
        .map(|c| [c[0], c[1], c[2]])
        .collect();
    let mut idx = Vec::with_capacity(ni);
    for _ in 0..ni {
        idx.push(r.u32()?);
    }
    if idx.iter().any(|&i| (i as usize) >= v) {
        return Err(CacheError::Inconsistent("índice fora da faixa".into()));
    }
    let normal = if flags & F_NORMAL != 0 {
        Some(
            r.f32s(v * 3)?
                .chunks_exact(3)
                .map(|c| [c[0], c[1], c[2]])
                .collect(),
        )
    } else {
        None
    };
    let uv = if flags & F_UV != 0 {
        Some(r.f32s(v * 2)?.chunks_exact(2).map(|c| [c[0], c[1]]).collect())
    } else {
        None
    };
    let color = if flags & F_COLOR != 0 {
        let raw = r.take(v * 4)?;
        Some(
            raw.chunks_exact(4)
                .map(|c| Rgba8([c[0], c[1], c[2], c[3]]))
                .collect(),
        )
    } else {
        None
    };

    let tris = ni / 3;
    let mut parts = Vec::with_capacity(np);
    for _ in 0..np {
        let name = r.string()?;
        let start = r.u32()? as usize;
        let end = r.u32()? as usize;
        if start > end || end > tris {
            return Err(CacheError::Inconsistent(format!(
                "faixa de parte {start}..{end} fora de 0..{tris}"
            )));
        }
        let material = (r.u8()? == 1).then(|| r.string()).transpose()?;
        let pivot = if r.u8()? == 1 {
            Some(V3::new(r.f64()?, r.f64()?, r.f64()?))
        } else {
            None
        };
        let parent = (r.u8()? == 1).then(|| r.string()).transpose()?;
        parts.push(Part {
            name,
            tris: start..end,
            material,
            pivot,
            parent,
        });
    }
    Ok((key, Mesh::new(pos, idx, normal, uv, color, parts)))
}

/// Contadores de uma sessão de cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub memory_hits: usize,
    pub disk_hits: usize,
    pub misses: usize,
    pub disk_writes: usize,
    /// Arquivos que estavam no disco e não pudemos ler (corrompidos ou de outra versão).
    pub disk_rejects: usize,
}

/// Cache de duas camadas. Compartilhável entre threads.
pub struct Cache {
    memory: Mutex<HashMap<ContentHash, Mesh>>,
    root: Option<PathBuf>,
    stats: Mutex<CacheStats>,
}

impl Cache {
    /// Cache só de memória: vive durante um build.
    pub fn memory_only() -> Cache {
        Cache {
            memory: Mutex::new(HashMap::new()),
            root: None,
            stats: Mutex::new(CacheStats::default()),
        }
    }

    /// Cache com persistência numa pasta (por convenção, `.gbxcache`).
    pub fn with_dir(root: impl Into<PathBuf>) -> Cache {
        Cache {
            memory: Mutex::new(HashMap::new()),
            root: Some(root.into()),
            stats: Mutex::new(CacheStats::default()),
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Caminho do blob. Dois níveis de prefixo evitam uma pasta com centenas de
    /// milhares de arquivos, que é lenta em qualquer sistema de arquivos.
    fn path_of(&self, h: &ContentHash) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        Some(root.join(blob_subpath(h)))
    }

    /// Busca em memória e, se não achar, no disco.
    pub fn get(&self, h: &ContentHash) -> Option<Mesh> {
        if let Some(m) = self.memory.lock().ok()?.get(h) {
            self.stats.lock().unwrap().memory_hits += 1;
            return Some(m.clone());
        }
        let path = self.path_of(h)?;
        let bytes = std::fs::read(&path).ok()?;
        match decode(&bytes) {
            Ok((key, m)) => {
                // A chave gravada tem de ser a pedida. Se não for, o arquivo foi
                // trocado ou escrito por outra versão: recalcular é mais seguro.
                if key != *h {
                    self.stats.lock().unwrap().disk_rejects += 1;
                    let _ = std::fs::remove_file(&path);
                    return None;
                }
                self.stats.lock().unwrap().disk_hits += 1;
                self.memory.lock().ok()?.insert(*h, m.clone());
                Some(m)
            }
            Err(_) => {
                self.stats.lock().unwrap().disk_rejects += 1;
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Guarda em memória sempre; no disco só quando vale a pena.
    pub fn put(&self, h: ContentHash, mesh: &Mesh, worth_disk: bool) {
        if let Ok(mut mem) = self.memory.lock() {
            mem.insert(h, mesh.clone());
        }
        if !worth_disk {
            return;
        }
        let Some(path) = self.path_of(&h) else { return };
        let bytes = encode(mesh, &h);
        if bytes.len() < MIN_DISK_BYTES {
            return;
        }
        if let Some(dir) = path.parent() {
            if std::fs::create_dir_all(dir).is_err() {
                return;
            }
        }
        // Escreve num temporário e renomeia: um build interrompido não deixa
        // blob meio escrito para o próximo build ler.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            self.stats.lock().unwrap().disk_writes += 1;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    pub fn record_miss(&self) {
        self.stats.lock().unwrap().misses += 1;
    }

    pub fn stats(&self) -> CacheStats {
        *self.stats.lock().unwrap()
    }

    /// Quantos blobs e quantos bytes há no disco.
    pub fn disk_usage(&self) -> (usize, u64) {
        let Some(root) = &self.root else {
            return (0, 0);
        };
        let mut files = 0;
        let mut bytes = 0;
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(e.path());
                } else if e.path().extension().is_some_and(|x| x == "gbxm") {
                    files += 1;
                    bytes += meta.len();
                }
            }
        }
        (files, bytes)
    }

    /// Apaga o cache de disco. Devolve quantos blobs saíram.
    pub fn clear_disk(&self) -> std::io::Result<usize> {
        let Some(root) = &self.root else { return Ok(0) };
        let (files, _) = self.disk_usage();
        if root.exists() {
            std::fs::remove_dir_all(root)?;
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbx_core::Srgb;
    use gbx_mesh::prims;

    fn model() -> Mesh {
        let a = prims::capsule(0.2, 0.5, 32, 10, Srgb::hex(0x7D5A3C)).named("corpo");
        let b = prims::sphere(0.15, 32, 16, Srgb::hex(0xE8B58A))
            .translated(0.0, 0.5, 0.0)
            .named("cabeca")
            .with_material("pele");
        let mut parts = Mesh::join([&a, &b]).parts_or_whole();
        parts[0].pivot = Some(V3::new(0.0, 0.1, 0.0));
        parts[1].parent = Some("corpo".into());
        let j = Mesh::join([&a, &b]);
        Mesh::new(
            j.positions().to_vec(),
            j.indices().to_vec(),
            j.normals().map(|v| v.to_vec()),
            j.uvs().map(|v| v.to_vec()),
            j.colors().map(|v| v.to_vec()),
            parts,
        )
    }

    fn key(tag: &str) -> ContentHash {
        ContentHash::of(tag.as_bytes())
    }

    #[test]
    fn blob_round_trips_exactly() {
        let m = model();
        let k = key("no-exemplo");
        let (got_key, back) = decode(&encode(&m, &k)).unwrap();
        assert_eq!(got_key, k, "a chave do nó volta igual");
        assert_eq!(back.hash(), m.hash(), "o endereço de conteúdo tem de bater");
        assert_eq!(back.parts(), m.parts());
        assert_eq!(back.positions(), m.positions());
        assert_eq!(back.indices(), m.indices());
        assert_eq!(back.normals(), m.normals());
        assert_eq!(back.uvs(), m.uvs());
        assert_eq!(back.colors(), m.colors());
    }

    #[test]
    fn blob_round_trips_without_optional_streams() {
        let bare = Mesh::new(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![0, 1, 2],
            None,
            None,
            None,
            vec![],
        );
        let k = key("nu");
        let (_, back) = decode(&encode(&bare, &k)).unwrap();
        assert_eq!(back.hash(), bare.hash());
        assert!(back.normals().is_none() && back.uvs().is_none() && back.colors().is_none());
        let e = Mesh::empty();
        assert_eq!(decode(&encode(&e, &k)).unwrap().1.hash(), e.hash());
    }

    #[test]
    fn corrupt_blobs_are_errors_not_panics() {
        let good = encode(&model(), &key("bom"));
        // Menos que o cabeçalho: truncado. Exatamente 4 bytes já passa do
        // `take` e falha na magia, que é outro erro.
        assert!(matches!(decode(b"jun").unwrap_err(), CacheError::Truncated { .. }));
        assert!(matches!(decode(b"junk").unwrap_err(), CacheError::BadMagic));
        assert!(matches!(decode(b"XXXXxxxx").unwrap_err(), CacheError::BadMagic));
        // versão errada
        let mut v = good.clone();
        v[4] = 99;
        assert!(matches!(decode(&v).unwrap_err(), CacheError::BadVersion(_)));
        // truncado em vários pontos
        for cut in [16, 40, good.len() / 2, good.len() - 1] {
            assert!(decode(&good[..cut]).is_err(), "aceitou corte em {cut}");
        }
        // índice fora da faixa: reduz a contagem de vértices para 1
        let mut bad = good.clone();
        bad[40..44].copy_from_slice(&1u32.to_le_bytes());
        assert!(decode(&bad).is_err());
    }

    #[test]
    fn memory_cache_hits() {
        let c = Cache::memory_only();
        let m = model();
        let h = m.hash();
        assert!(c.get(&h).is_none());
        c.put(h, &m, true);
        assert_eq!(c.get(&h).unwrap().hash(), h);
        assert_eq!(c.stats().memory_hits, 1);
        assert_eq!(c.stats().disk_writes, 0, "sem pasta, nada vai ao disco");
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gbxmesh-cache-{}-{tag}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        d
    }

    #[test]
    fn disk_cache_survives_a_new_cache_object() {
        let dir = tmp_dir("disk");
        let m = prims::grid(10.0, 10.0, 60, 60, Srgb::WHITE); // grande o bastante para ir ao disco
        let h = m.hash();
        {
            let c = Cache::with_dir(&dir);
            c.put(h, &m, true);
            assert_eq!(c.stats().disk_writes, 1);
            let (files, bytes) = c.disk_usage();
            assert_eq!(files, 1);
            assert!(bytes > 8 * 1024);
        }
        {
            let c = Cache::with_dir(&dir);
            let got = c.get(&h).expect("devia estar no disco");
            assert_eq!(got.hash(), h);
            assert_eq!(c.stats().disk_hits, 1);
            // segunda leitura vem da memória
            c.get(&h).unwrap();
            assert_eq!(c.stats().memory_hits, 1);
            assert_eq!(c.clear_disk().unwrap(), 1);
            assert_eq!(Cache::with_dir(&dir).disk_usage(), (0, 0));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiny_results_do_not_reach_the_disk() {
        let dir = tmp_dir("tiny");
        let c = Cache::with_dir(&dir);
        let m = prims::cube(1.0, 1.0, 1.0, Srgb::WHITE);
        c.put(m.hash(), &m, true);
        assert_eq!(c.stats().disk_writes, 0, "cubo é menor que o mínimo");
        assert_eq!(c.disk_usage(), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cheap_ops_are_not_written_even_when_big() {
        let dir = tmp_dir("cheap");
        let c = Cache::with_dir(&dir);
        let m = prims::grid(10.0, 10.0, 60, 60, Srgb::WHITE);
        c.put(m.hash(), &m, false);
        assert_eq!(c.stats().disk_writes, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blob_that_does_not_match_its_name_is_discarded() {
        let dir = tmp_dir("mismatch");
        let big = prims::grid(10.0, 10.0, 60, 60, Srgb::WHITE);
        let other = prims::grid(10.0, 10.0, 61, 61, Srgb::WHITE);
        let c = Cache::with_dir(&dir);
        // grava o blob de `other` sob o endereço de `big`
        let h = big.hash();
        let path = c.path_of(&h).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, encode(&other, &other.hash())).unwrap();
        assert!(c.get(&h).is_none(), "não pode servir malha de outro endereço");
        assert_eq!(c.stats().disk_rejects, 1);
        assert!(!path.exists(), "o blob suspeito é removido");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod algo_version {
    use super::*;

    /// O cache é indexado pelo que foi PEDIDO. Trocar o malhador muda o que o
    /// motor ENTREGA sem mudar o pedido, e sem a versão no caminho o disco
    /// responderia com a malha velha depois de qualquer atualização.
    #[test]
    fn the_blob_path_carries_the_algorithm_version() {
        let h = ContentHash::from_bytes([7u8; 32]);
        let p = blob_subpath(&h);
        let head = p.iter().next().unwrap().to_string_lossy().to_string();
        assert_eq!(head, format!("a{ALGO_VERSION}"));
        // E o resto segue sendo o prefixo de dois dígitos, para a pasta não
        // acumular centenas de milhares de arquivos num nível só.
        let parts: Vec<String> = p.iter().map(|s| s.to_string_lossy().into()).collect();
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(parts[1].len(), 2, "{parts:?}");
        assert!(parts[2].ends_with(".gbxm"));
    }
}
