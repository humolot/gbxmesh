//! `gbxmesh` para Python: o mesmo núcleo, sem reimplementar nada.
//!
//! A superfície é estreita de propósito. O motor tem trinta operações e dez
//! blocos de linguagem; espelhar isso aqui significaria manter a mesma coisa
//! em dois lugares, e toda operação nova viraria duas edições — das quais uma
//! seria esquecida.
//!
//! Então o que atravessa é **`.gbx` em texto**, mais um atalho para o corpo
//! paramétrico, que é o que o portão da fase pede. Quem quiser uma operação
//! nova escreve `.gbx`, não uma função nova em duas linguagens.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use gbx_graph::Cache;

/// Um ponto como o Python o vê: tupla simples, sem classe nova.
///
/// Devolver um tipo próprio aqui obrigaria quem usa a importá-lo para
/// desempacotar uma caixa envolvente, e tupla já é o que um script faria.
type Ponto = (f64, f64, f64);
use gbx_mesh::Mesh;

fn erro(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// Um modelo avaliado.
#[pyclass(module = "gbxmesh")]
struct Model {
    mesh: Mesh,
    meta: serde_json::Value,
    /// O GLB já montado, com textura, esqueleto, animação e morphs.
    ///
    /// Montado na construção e não na hora de exportar: `assemble` roda uma
    /// vez, e pedir o GLB duas vezes não desdobra a UV duas vezes.
    glb: Option<Vec<u8>>,
}

#[pymethods]
impl Model {
    #[getter]
    fn triangles(&self) -> usize {
        self.mesh.triangle_count()
    }

    #[getter]
    fn vertices(&self) -> usize {
        self.mesh.vertex_count()
    }

    /// Nome e contagem de triângulos de cada parte.
    #[getter]
    fn parts(&self) -> Vec<(String, usize)> {
        self.mesh
            .parts()
            .iter()
            .map(|p| (p.name.clone(), p.triangle_count()))
            .collect()
    }

    /// Caixa envolvente: `(min, max)`, em metros.
    #[getter]
    fn bounds(&self) -> Option<(Ponto, Ponto)> {
        self.mesh
            .bounds()
            .map(|b| ((b.min.x, b.min.y, b.min.z), (b.max.x, b.max.y, b.max.z)))
    }

    /// Relatório em JSON, como texto.
    fn inspect(&self) -> String {
        serde_json::json!({
            "triangles": self.mesh.triangle_count(),
            "vertices": self.mesh.vertex_count(),
            "parts": self.parts().into_iter()
                .map(|(n, t)| serde_json::json!({"name": n, "triangles": t}))
                .collect::<Vec<_>>(),
            "meta": self.meta,
        })
        .to_string()
    }

    /// Os bytes de um GLB.
    fn glb<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self
            .glb
            .as_deref()
            .ok_or_else(|| erro("o modelo não pôde ser exportado como GLB"))?;
        Ok(PyBytes::new(py, bytes))
    }

    /// Os bytes de um PNG.
    ///
    /// `view` aceita `front`, `back`, `left`, `right`, `top`, `3q`, `game` ou
    /// um par `"graus,graus"`. Nome desconhecido é ERRO, não um padrão
    /// silencioso: cair num padrão daria uma imagem que ninguém pediu.
    #[pyo3(signature = (view = "3q", size = 512))]
    fn render<'py>(&self, py: Python<'py>, view: &str, size: u32) -> PyResult<Bound<'py, PyBytes>> {
        let camera = gbx_render::Camera::parse(view)
            .ok_or_else(|| erro(format!("vista desconhecida: {view}")))?;
        let lado = size.clamp(16, 4096) as usize;
        let mut o = gbx_render::RenderOptions::default().size(lado, lado);
        o.camera = camera;
        // Solta o GIL: renderizar é trabalho de CPU que não toca em objeto
        // Python nenhum, e segurar o bloqueio aqui impediria qualquer outra
        // thread do processo de rodar.
        let img = py.allow_threads(|| gbx_render::render(&self.mesh, &o));
        Ok(PyBytes::new(py, &img.to_png()))
    }

    fn __repr__(&self) -> String {
        format!(
            "<gbxmesh.Model {} triângulos, {} partes>",
            self.mesh.triangle_count(),
            self.mesh.parts().len()
        )
    }
}

/// Lê e avalia uma fonte `.gbx`.
#[pyfunction]
fn build(py: Python<'_>, source: &str) -> PyResult<Model> {
    let fonte = source.to_string();
    let (mesh, meta, glb) = py.allow_threads(move || -> Result<_, String> {
        let m = gbx_lang::parse(&fonte).map_err(|e| e.to_string())?;
        // Cache só em memória: a biblioteca não decide onde o processo que a
        // chamou pode escrever, e criar `.gbxcache` no diretório atual de um
        // script alheio seria uma surpresa.
        //
        // E `assemble`, não `eval_main`: é ele que aplica textura, esqueleto,
        // animação e morphs. Antes esta função exportava a malha crua e
        // descartava tudo isso em silêncio.
        let montado = m.assemble(&Cache::memory_only()).map_err(|e| e.to_string())?;
        let mut meta = m.meta.to_json();
        meta["reports"] = montado.reports.clone();
        let glb = montado.to_glb().ok();
        Ok((montado.mesh, meta, glb))
    })
    .map_err(erro)?;
    Ok(Model { mesh, meta, glb })
}

/// Um corpo humanoide paramétrico.
///
/// É o atalho que o portão da fase pede: morfologia sobre o núcleo Rust, sem
/// escrever `.gbx` à mão para variar uma medida.
#[pyfunction]
#[pyo3(signature = (
    height = 1.75, sides = 12, head = 1.0, neck = 1.0, shoulders = 1.0,
    chest = 1.0, waist = 1.0, hips = 1.0, arm = 1.0, leg = 1.0, depth = 0.62,
    sleeve = 0.45, trouser = 0.88,
))]
#[allow(clippy::too_many_arguments)]
fn body(
    py: Python<'_>,
    height: f64,
    sides: usize,
    head: f64,
    neck: f64,
    shoulders: f64,
    chest: f64,
    waist: f64,
    hips: f64,
    arm: f64,
    leg: f64,
    depth: f64,
    sleeve: f64,
    trouser: f64,
) -> PyResult<Model> {
    let spec = gbx_body::Body {
        proportions: gbx_body::Proportions {
            height: height.clamp(0.2, 20.0),
            sides: sides.clamp(4, 64),
            head,
            neck,
            shoulders,
            chest,
            waist,
            hips,
            arm,
            leg,
            depth,
            sleeve,
            trouser,
        },
        ..Default::default()
    };
    let (mesh, relatorio) = py.allow_threads(move || {
        let (m, r) = spec.build();
        (m, r.to_json())
    });
    let glb = gbx_io::gltf::to_glb(&mesh, &gbx_io::gltf::GlbOptions::default()).ok();
    Ok(Model {
        mesh,
        meta: serde_json::json!({ "body": relatorio }),
        glb,
    })
}

/// Versão do motor.
#[pyfunction]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Se esta build usa thread.
#[pyfunction]
fn parallel() -> bool {
    cfg!(feature = "parallel")
}

#[pymodule]
fn gbxmesh(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Model>()?;
    m.add_function(wrap_pyfunction!(build, m)?)?;
    m.add_function(wrap_pyfunction!(body, m)?)?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(parallel, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
