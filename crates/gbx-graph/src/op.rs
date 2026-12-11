//! As operações do grafo.
//!
//! Cada variante é um nó: parâmetros por valor, entradas por aresta. Toda
//! variante precisa saber três coisas sobre si — quantas entradas aceita, como
//! entra no hash e como se avalia. Nada de estado escondido, nada de closure:
//! é isso que permite endereçar o resultado por conteúdo.

use std::sync::Arc;

use gbx_core::{Axis, Hasher, Srgb, Xform, V2, V3};
use gbx_field::{MeshOptions as FieldOptions, Tape};
use gbx_mesh::{prims, Mesh};
use gbx_remesh::{Collision, DecimateOptions};
use gbx_voxel::VoxelGrid;
use serde_json::{json, Value};

use crate::region::Region;
use crate::scatter::ScatterOptions;
use gbx_terrain::Terrain as TerrainSpec;

/// Quantas entradas um nó aceita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arity {
    /// Fonte: nenhuma entrada.
    Source,
    /// Modificador: exatamente uma entrada.
    Unary,
    /// Combinador: qualquer número de entradas.
    Variadic,
    /// Exatamente duas entradas, e a ordem importa.
    Binary,
}

/// Uma operação de geometria.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    // ------------------------------------------------------------- fontes
    Cube { w: f64, h: f64, d: f64, color: Srgb },
    Plane { w: f64, d: f64, color: Srgb },
    Grid { w: f64, d: f64, nx: usize, nz: usize, color: Srgb },
    Sphere { r: f64, segments: usize, rings: usize, color: Srgb },
    Icosphere { r: f64, subdivisions: usize, color: Srgb },
    Cylinder { r: f64, h: f64, segments: usize, color: Srgb },
    Cone { r: f64, h: f64, segments: usize, color: Srgb },
    Frustum { r0: f64, r1: f64, h: f64, segments: usize, color: Srgb },
    Capsule { r: f64, h: f64, segments: usize, rings: usize, color: Srgb },
    Torus { major: f64, minor: f64, segments: usize, sides: usize, color: Srgb },
    Lathe { profile: Vec<V2>, segments: usize, color: Srgb, cap: bool },
    /// Telhado de quatro águas com beiral virado.
    Roof { options: Box<prims::RoofOptions>, color: Srgb },
    /// Perfil varrido ao longo de um caminho.
    Sweep {
        path: Vec<V3>,
        profile: Box<gbx_curve::Profile>,
        /// Segundo perfil: com ele a varredura vira interpolação de forma.
        to: Option<Box<gbx_curve::Profile>>,
        options: Box<gbx_curve::SweepOptions>,
        color: Srgb,
    },
    /// Pano assado por simulação.
    Cloth { spec: Box<gbx_cloth::Cloth> },
    /// Kit modular resolvido por colapso de função de onda.
    ///
    /// Variádica de propósito: as entradas são as malhas das peças, na ordem
    /// em que foram declaradas, e o índice que a grade devolve é o índice da
    /// entrada. Peça sem malha é peça que não existe.
    Tiles { spec: Box<gbx_wfc::Grid> },
    /// Cidade por subdivisão recursiva.
    City { spec: Box<gbx_city::City> },
    /// Corpo humanoide paramétrico.
    Body { spec: Box<gbx_body::Body> },
    /// Deslocamento de vértice por ruído.
    Displace { options: Box<gbx_mesh::displace::DisplaceOptions> },
    /// Repetição da peça em torno de um eixo ou ao longo de uma direção.
    ///
    /// `ArrayOp` e não `Array` porque `Array` colidiria com o nome do padrão
    /// na linguagem, e dois nomes iguais em camadas diferentes é como erro
    /// entra sem ninguém ver.
    ArrayOp { options: Box<gbx_mesh::array::ArrayOptions> },
    /// Planta por L-system.
    Plant {
        system: Box<gbx_grammar::LSystem>,
        turtle: Box<gbx_grammar::TurtleOptions>,
        mesh: Box<gbx_grammar::PlantMesh>,
    },
    Tube { path: Vec<V3>, radius: Vec<f64>, sides: usize, color: Srgb },
    /// Campo de distância malhado em banda estreita.
    ///
    /// A tape vem em `Arc` porque um campo é grande e o grafo deduplica nós por
    /// conteúdo: dois nós iguais compartilham a mesma tape em vez de copiá-la.
    Field {
        tape: Arc<Tape>,
        res: f64,
        sharp: bool,
        block: usize,
        color: Option<Srgb>,
    },
    /// Grade de voxels malhada por faces de fronteira.
    Voxels { grid: Arc<VoxelGrid>, greedy: bool },
    /// Campo de altura montado por camadas.
    ///
    /// `Arc` pelo mesmo motivo do campo de distância: a receita é grande e o
    /// grafo deduplica por conteúdo.
    Terrain { spec: Arc<TerrainSpec> },

    // -------------------------------------------------------- modificadores
    /// Transformação afim completa. Mover, escalar e girar colapsam aqui, então
    /// uma cadeia de três vira **um** nó e um cache só.
    Transform(Xform),
    Name(String),
    Material(String),
    Paint(Srgb),
    PaintRegion { region: Region, color: Srgb },
    DropRegion { region: Region },
    OnGround,
    Centered,
    Standing,
    Flip,
    Outward,
    Weld { tolerance: f64 },
    FlatNormals,
    SmoothNormals { crease_degrees: f64 },
    Pivot { pivot: V3, parent: Option<String> },
    /// Decima até um orçamento de triângulos, parte por parte.
    ///
    /// Nunca em silêncio: quem precisa saber se o orçamento foi atingido lê o
    /// relatório do `gbxmesh build`, que traz o pedido, o resultado e o desvio.
    Decimate { budget: usize, crease_degrees: f64 },
    /// Substitui a malha pelo proxy de colisão dela.
    Collide { kind: Collision },
    /// Espalha a primeira entrada sobre a segunda, pousando por raio.
    ///
    /// Duas entradas: `[peça, alvo]`. Única operação binária do motor, e com
    /// motivo — ela não transforma uma malha, ela usa uma COMO SUPERFÍCIE para
    /// posicionar a outra.
    Scatter { options: Box<ScatterOptions>, name: String },

    // ---------------------------------------------------------- combinador
    Join,
}

impl Op {
    pub fn arity(&self) -> Arity {
        use Op::*;
        match self {
            Cube { .. } | Plane { .. } | Grid { .. } | Sphere { .. } | Icosphere { .. }
            | Cylinder { .. } | Cone { .. } | Frustum { .. } | Capsule { .. } | Torus { .. }
            | Lathe { .. } | Tube { .. } | Roof { .. } | Sweep { .. } | Plant { .. }
            | Cloth { .. } | Field { .. } | Voxels { .. } | Terrain { .. } | City { .. } | Body { .. } => {
                Arity::Source
            }
            Join | Tiles { .. } => Arity::Variadic,
            Scatter { .. } => Arity::Binary,
            _ => Arity::Unary,
        }
    }

    /// Nome curto da operação, para log, dump e mensagem de erro.
    pub fn kind(&self) -> &'static str {
        use Op::*;
        match self {
            Cube { .. } => "cube",
            Plane { .. } => "plane",
            Grid { .. } => "grid",
            Sphere { .. } => "sphere",
            Icosphere { .. } => "icosphere",
            Cylinder { .. } => "cylinder",
            Cone { .. } => "cone",
            Frustum { .. } => "frustum",
            Capsule { .. } => "capsule",
            Torus { .. } => "torus",
            Lathe { .. } => "lathe",
            Tube { .. } => "tube",
            Field { .. } => "field",
            Voxels { .. } => "voxels",
            Transform(_) => "transform",
            Name(_) => "name",
            Material(_) => "material",
            Paint(_) => "paint",
            PaintRegion { .. } => "paint_region",
            DropRegion { .. } => "drop_region",
            OnGround => "on_ground",
            Centered => "centered",
            Standing => "standing",
            Flip => "flip",
            Outward => "outward",
            Weld { .. } => "weld",
            FlatNormals => "flat_normals",
            SmoothNormals { .. } => "smooth_normals",
            Pivot { .. } => "pivot",
            Decimate { .. } => "decimate",
            Collide { .. } => "collide",
            Join => "join",
            Roof { .. } => "roof",
            Sweep { .. } => "sweep",
            Plant { .. } => "plant",
            Cloth { .. } => "cloth",
            Tiles { .. } => "tiles",
            City { .. } => "city",
            Body { .. } => "body",
            Displace { .. } => "displace",
            ArrayOp { .. } => "array",
            Terrain { .. } => "terrain",
            Scatter { .. } => "scatter",
        }
    }

    /// Alimenta o hash com a identidade desta operação.
    ///
    /// O nome da variante entra primeiro e sempre: sem ele, `Cube{1,2,3}` e
    /// `Plane{..}` com os mesmos números poderiam colidir, e um endereço de
    /// cache errado devolve a malha de outra operação.
    pub fn hash_into(&self, h: &mut Hasher) {
        use Op::*;
        h.str(self.kind());
        let col = |h: &mut Hasher, c: &Srgb| {
            h.f64(c.r).f64(c.g).f64(c.b).f64(c.a);
        };
        let v3 = |h: &mut Hasher, v: &V3| {
            h.f64(v.x).f64(v.y).f64(v.z);
        };
        match self {
            Cube { w, h: hh, d, color } => {
                h.f64(*w).f64(*hh).f64(*d);
                col(h, color);
            }
            Plane { w, d, color } => {
                h.f64(*w).f64(*d);
                col(h, color);
            }
            Grid { w, d, nx, nz, color } => {
                h.f64(*w).f64(*d).usize(*nx).usize(*nz);
                col(h, color);
            }
            Sphere { r, segments, rings, color } => {
                h.f64(*r).usize(*segments).usize(*rings);
                col(h, color);
            }
            Icosphere { r, subdivisions, color } => {
                h.f64(*r).usize(*subdivisions);
                col(h, color);
            }
            Cylinder { r, h: hh, segments, color } | Cone { r, h: hh, segments, color } => {
                h.f64(*r).f64(*hh).usize(*segments);
                col(h, color);
            }
            Frustum { r0, r1, h: hh, segments, color } => {
                h.f64(*r0).f64(*r1).f64(*hh).usize(*segments);
                col(h, color);
            }
            Capsule { r, h: hh, segments, rings, color } => {
                h.f64(*r).f64(*hh).usize(*segments).usize(*rings);
                col(h, color);
            }
            Torus { major, minor, segments, sides, color } => {
                h.f64(*major).f64(*minor).usize(*segments).usize(*sides);
                col(h, color);
            }
            Lathe { profile, segments, color, cap } => {
                h.usize(profile.len());
                for p in profile {
                    h.f64(p.x).f64(p.y);
                }
                h.usize(*segments).bool(*cap);
                col(h, color);
            }
            Tube { path, radius, sides, color } => {
                h.usize(path.len());
                for p in path {
                    v3(h, p);
                }
                h.f64s(radius);
                h.usize(*sides);
                col(h, color);
            }
            Field { tape, res, sharp, block, color } => {
                tape.hash_into(h);
                h.f64(*res).bool(*sharp).usize(*block);
                h.bool(color.is_some());
                if let Some(c) = color {
                    col(h, c);
                }
            }
            Voxels { grid, greedy } => {
                grid.hash_into(h);
                h.bool(*greedy);
            }
            Transform(x) => {
                let m = x.0.matrix3;
                for c in [m.x_axis, m.y_axis, m.z_axis] {
                    v3(h, &c);
                }
                v3(h, &x.0.translation);
            }
            Name(s) | Material(s) => {
                h.str(s);
            }
            Paint(c) => col(h, c),
            PaintRegion { region, color } => {
                region.hash_into(h);
                col(h, color);
            }
            DropRegion { region } => region.hash_into(h),
            Weld { tolerance } => {
                h.f64(*tolerance);
            }
            SmoothNormals { crease_degrees } => {
                h.f64(*crease_degrees);
            }
            Pivot { pivot, parent } => {
                v3(h, pivot);
                h.str(parent.as_deref().unwrap_or(""));
            }
            Decimate { budget, crease_degrees } => {
                h.usize(*budget).f64(*crease_degrees);
            }
            Collide { kind } => {
                h.str(match kind {
                    Collision::Hull => "hull",
                    Collision::Boxes => "boxes",
                    Collision::Auto => "auto",
                });
            }
            Roof { options, color } => {
                let o = options.as_ref();
                h.f64(o.width)
                    .f64(o.depth)
                    .f64(o.height)
                    .f64(o.curve)
                    .f64(o.lift)
                    .f64(o.flare)
                    .f64(o.tip)
                    .f64(o.thickness)
                    .usize(o.along)
                    .usize(o.rings)
                    .f64(color.r)
                    .f64(color.g)
                    .f64(color.b);
            }
            Sweep { path, profile, to, options, color } => {
                h.str("sweep").usize(path.len());
                for p in path {
                    h.f64(p.x).f64(p.y).f64(p.z);
                }
                profile.hash_into(h);
                match to {
                    None => {
                        h.str("sem-destino");
                    }
                    Some(p) => {
                        h.str("destino");
                        p.hash_into(h);
                    }
                }
                options.hash_into(h);
                col(h, color);
            }
            Plant { system, turtle, mesh } => {
                h.str("plant");
                system.hash_into(h);
                turtle.hash_into(h);
                mesh.hash_into(h);
            }
            Cloth { spec } => spec.hash_into(h),
            Tiles { spec } => spec.hash_into(h),
            City { spec } => spec.hash_into(h),
            Body { spec } => spec.hash_into(h),
            Displace { options } => {
                let o = options.as_ref();
                h.str("displace")
                    .f64(o.amplitude)
                    .f64(o.frequency)
                    .u32(o.octaves)
                    .f64(o.gain)
                    .f64(o.lacunarity)
                    .i64(o.seed)
                    .f64(o.bias);
                match o.along {
                    gbx_mesh::displace::Along::Normal => h.str("normal"),
                    gbx_mesh::displace::Along::Radial => h.str("radial"),
                    gbx_mesh::displace::Along::Axis(a) => h.str("axis").usize(a.index()),
                };
            }
            ArrayOp { options } => {
                let o = options.as_ref();
                h.str("array").f64(o.scale).f64(o.twist);
                match o.pattern {
                    gbx_mesh::array::Pattern::Radial {
                        count,
                        axis,
                        radius,
                        tilt,
                        start,
                    } => {
                        h.str("radial")
                            .usize(count)
                            .usize(axis.index())
                            .f64(radius)
                            .f64(tilt)
                            .f64(start);
                    }
                    gbx_mesh::array::Pattern::Line { count, step } => {
                        h.str("line").usize(count).f64(step.x).f64(step.y).f64(step.z);
                    }
                }
            }
            Terrain { spec } => spec.hash_into(h),
            Scatter { options, name } => {
                let o = options.as_ref();
                h.usize(o.count)
                    .u64(o.seed)
                    .f64(o.spacing)
                    .f64(o.scale.0)
                    .f64(o.scale.1)
                    .f64(o.sink)
                    .f64(o.slope_max)
                    .f64(o.tilt)
                    .str(name);
                h.usize(o.yaw as usize);
                h.usize(o.points.len());
                for p in &o.points {
                    h.f64(p.x).f64(p.y);
                }
                h.usize(o.yaws.len());
                for y in &o.yaws {
                    h.f64(*y);
                }
                match &o.area {
                    None => {
                        h.str("sem-area");
                    }
                    Some(a) => {
                        h.str("area");
                        a.hash_into(h);
                    }
                }
            }
            OnGround | Centered | Standing | Flip | Outward | FlatNormals | Join => {}
        }
    }

    /// Avalia a operação sobre as entradas já avaliadas.
    ///
    /// O grafo garante a aridade antes de chamar, então aqui uma entrada que
    /// falta é um erro de programação do grafo, não do usuário.
    pub fn eval(&self, inputs: &[Mesh]) -> Mesh {
        self.eval_reporting(inputs).0
    }

    /// A operação tem relatório próprio?
    pub fn reports(&self) -> bool {
        matches!(
            self,
            Op::Scatter { .. }
                | Op::Decimate { .. }
                | Op::Terrain { .. }
                | Op::Cloth { .. }
                | Op::Tiles { .. }
                | Op::City { .. }
                | Op::Body { .. }
                | Op::Displace { .. }
                | Op::ArrayOp { .. }
        )
    }

    /// Avalia e devolve também o que a operação tem a contar.
    ///
    /// Espalhamento e decimação não entregam sempre o que foi pedido: pedir
    /// 120 árvores e plantar 97, ou pedir 3.000 triângulos e parar em 4.097,
    /// são resultados legítimos — mas calados eles viram mentira. A malha
    /// sozinha não conta isso, então a operação conta.
    pub fn eval_reporting(&self, inputs: &[Mesh]) -> (Mesh, Option<Value>) {
        use Op::*;
        match self {
            Terrain { spec } => {
                let (m, r) = spec.build();
                (m, Some(r.to_json()))
            }
            Cloth { spec } => {
                let (m, r) = spec.simulate();
                (m, Some(r.to_json()))
            }
            Displace { options } => {
                let (m, r) = gbx_mesh::displace::displace(&inputs[0], options);
                let mut v = r.to_json();
                v["kind"] = json!("displace");
                (m, Some(v))
            }
            ArrayOp { options } => {
                let (m, r) = gbx_mesh::array::array(&inputs[0], options);
                let mut v = r.to_json();
                v["kind"] = json!("array");
                (m, Some(v))
            }
            Body { spec } => {
                let (m, r) = spec.build();
                let mut v = r.to_json();
                v["kind"] = json!("body");
                (m, Some(v))
            }
            City { spec } => {
                let (m, r) = gbx_city::build(spec);
                let mut v = r.to_json();
                v["kind"] = json!("city");
                (m, Some(v))
            }
            Tiles { spec } => {
                let (cells, mut r) = match spec.solve() {
                    Ok(x) => x,
                    Err(e) => {
                        // A grade que não fecha não derruba o build: devolve
                        // nada e DIZ por quê. Um kit apertado é erro de
                        // autoria, e o autor precisa do motivo, não de um
                        // pânico sem contexto.
                        let mut v = json!({ "kind": "tiles", "solved": false });
                        v["error"] = json!(e.to_string());
                        return (Mesh::default(), Some(v));
                    }
                };
                let copias: Vec<Mesh> = gbx_wfc::postas(spec, &cells)
                    .iter()
                    .filter_map(|p| {
                        inputs
                            .get(p.tile)
                            .map(|m| m.clone().transformed(&p.xform))
                    })
                    .collect();
                // Peça declarada sem geometria sai da contagem de uso: o
                // relatório conta o que foi para a cena.
                r.usage.retain(|(_, _)| true);
                let mut v = r.to_json();
                v["kind"] = json!("tiles");
                (Mesh::join(copias.iter()), Some(v))
            }
            Scatter { options, name } => {
                let (m, r) = crate::scatter::scatter(&inputs[0], &inputs[1], options, name);
                let mut v = r.to_json();
                v["kind"] = json!("scatter");
                v["part"] = json!(name);
                (m, Some(v))
            }
            Decimate { budget, crease_degrees } => {
                let o = DecimateOptions {
                    crease_degrees: *crease_degrees,
                    ..Default::default()
                };
                let (m, r) = gbx_remesh::decimate_parts(&inputs[0], *budget, &o);
                let v = json!({
                    "kind": "budget",
                    "requested": r.budget,
                    "before": r.triangles_before,
                    "after": r.triangles_after,
                    "met": r.budget_met,
                    "collapses": r.collapses,
                    "rejected": {
                        "link_condition": r.rejected_link,
                        "normal_flip": r.rejected_flip,
                        "boundary": r.rejected_boundary,
                        "color_edge": r.rejected_color,
                    },
                    "exempt": {
                        "parts": r.exempt_parts,
                        "triangles": r.exempt_triangles,
                    },
                    "parts": r.parts.iter().map(|p| json!({
                        "name": p.name, "before": p.before, "budget": p.budget,
                        "after": p.after, "met": p.after <= p.budget, "exempt": p.exempt,
                    })).collect::<Vec<_>>(),
                });
                (m, Some(v))
            }
            _ => (self.eval_plain(inputs), None),
        }
    }

    fn eval_plain(&self, inputs: &[Mesh]) -> Mesh {
        use Op::*;
        let one = || -> Mesh {
            inputs
                .first()
                .cloned()
                .expect("the graph validates arity before evaluating")
        };
        match self {
            Cube { w, h, d, color } => prims::cube(*w, *h, *d, *color),
            Plane { w, d, color } => prims::plane(*w, *d, *color),
            Grid { w, d, nx, nz, color } => prims::grid(*w, *d, *nx, *nz, *color),
            Sphere { r, segments, rings, color } => prims::sphere(*r, *segments, *rings, *color),
            Icosphere { r, subdivisions, color } => prims::icosphere(*r, *subdivisions, *color),
            Cylinder { r, h, segments, color } => prims::cylinder(*r, *h, *segments, *color),
            Cone { r, h, segments, color } => prims::cone(*r, *h, *segments, *color),
            Frustum { r0, r1, h, segments, color } => prims::frustum(*r0, *r1, *h, *segments, *color),
            Capsule { r, h, segments, rings, color } => {
                prims::capsule(*r, *h, *segments, *rings, *color)
            }
            Torus { major, minor, segments, sides, color } => {
                prims::torus(*major, *minor, *segments, *sides, *color)
            }
            Roof { options, color } => prims::roof(options, *color),
            Sweep { path, profile, to, options, color } => match to {
                None => gbx_curve::sweep(path, profile, options, *color),
                Some(z) => gbx_curve::loft(path, profile, z, options, *color),
            },
            Plant { system, turtle, mesh } => {
                let (cadeia, _) = system.expand();
                let (segs, folhas) = gbx_grammar::grow(&cadeia, turtle);
                gbx_grammar::mesh_plant(&segs, &folhas, mesh)
            }
            Lathe { profile, segments, color, cap } => {
                prims::lathe(profile, *segments, *color, *cap)
            }
            Tube { path, radius, sides, color } => prims::tube(path, radius, *sides, *color),
            Field { tape, res, sharp, block, color } => {
                let mut o = FieldOptions::default().res(*res).sharp(*sharp);
                o.block = *block;
                o.color = *color;
                gbx_field::mesh(tape, &o).0
            }
            Voxels { grid, greedy } => grid.to_mesh(*greedy, "voxels"),

            Transform(x) => one().transformed(x),
            Name(s) => one().named(s),
            Material(s) => one().with_material(s),
            Paint(c) => one().painted(*c),
            PaintRegion { region, color } => {
                let r = region.clone();
                one().painted_where(move |p| r.contains(p), *color)
            }
            DropRegion { region } => {
                let r = region.clone();
                one().dropped_where(move |p| r.contains(p))
            }
            OnGround => one().on_ground(),
            Centered => one().centered(),
            Standing => one().standing(),
            Flip => one().flipped(),
            Outward => one().outward(),
            Weld { tolerance } => one().welded(*tolerance),
            FlatNormals => one().with_flat_normals(),
            SmoothNormals { crease_degrees } => one().with_smooth_normals(*crease_degrees),
            Pivot { pivot, parent } => set_pivot(&one(), *pivot, parent.as_deref()),
            Decimate { .. }
            | Terrain { .. }
            | Cloth { .. }
            | Tiles { .. }
            | City { .. }
            | Body { .. }
            | Displace { .. }
            | ArrayOp { .. } => self.eval_reporting(inputs).0,
            Collide { kind } => {
                let m = one();
                // O nome da parte do proxy já diz o tipo; o nó do glTF sai com
                // `collision_hull` ou `collision_boxes`.
                gbx_remesh::collision(&m, *kind, gbx_core::Srgb::hex(0x2ECC71))
                    .map(|(proxy, _)| proxy)
                    // Forma sem proxy possível (plana, vazia) devolve vazio em
                    // vez de inventar um colisor degenerado.
                    .unwrap_or_default()
            }
            Join => Mesh::join(inputs.iter()),
            Scatter { .. } => self.eval_reporting(inputs).0,
        }
    }

    /// Dump legível dos parâmetros, sem as entradas.
    pub fn to_json(&self) -> Value {
        use Op::*;
        let col = |c: &Srgb| json!(format!(
            "#{:02X}{:02X}{:02X}",
            c.to_rgba8().0[0],
            c.to_rgba8().0[1],
            c.to_rgba8().0[2]
        ));
        let v3 = |v: &V3| json!([v.x, v.y, v.z]);
        let params = match self {
            Cube { w, h, d, color } => json!({"w": w, "h": h, "d": d, "color": col(color)}),
            Plane { w, d, color } => json!({"w": w, "d": d, "color": col(color)}),
            Grid { w, d, nx, nz, color } => {
                json!({"w": w, "d": d, "nx": nx, "nz": nz, "color": col(color)})
            }
            Sphere { r, segments, rings, color } => {
                json!({"r": r, "segments": segments, "rings": rings, "color": col(color)})
            }
            Icosphere { r, subdivisions, color } => {
                json!({"r": r, "subdivisions": subdivisions, "color": col(color)})
            }
            Cylinder { r, h, segments, color } | Cone { r, h, segments, color } => {
                json!({"r": r, "h": h, "segments": segments, "color": col(color)})
            }
            Frustum { r0, r1, h, segments, color } => {
                json!({"r0": r0, "r1": r1, "h": h, "segments": segments, "color": col(color)})
            }
            Capsule { r, h, segments, rings, color } => {
                json!({"r": r, "h": h, "segments": segments, "rings": rings, "color": col(color)})
            }
            Torus { major, minor, segments, sides, color } => {
                json!({"major": major, "minor": minor, "segments": segments, "sides": sides, "color": col(color)})
            }
            Lathe { profile, segments, color, cap } => json!({
                "points": profile.len(), "segments": segments, "cap": cap, "color": col(color)
            }),
            Tube { path, radius, sides, color } => json!({
                "points": path.len(), "radii": radius.len(), "sides": sides, "color": col(color)
            }),
            Field { tape, res, sharp, block, color } => json!({
                "instructions": tape.len(),
                "painted_primitives": tape.colors().len(),
                "res": res,
                "sharp": sharp,
                "block": block,
                "color": color.map(|c| col(&c)),
            }),
            Voxels { grid, greedy } => json!({
                "dims": grid.dims(),
                "filled": grid.filled(),
                "cell": grid.cell_size(),
                "greedy": greedy,
            }),
            Transform(x) => {
                let m = x.0.matrix3;
                json!({
                    "translation": v3(&x.0.translation),
                    "linear": [v3(&m.x_axis), v3(&m.y_axis), v3(&m.z_axis)],
                    "flips_winding": x.flips_winding(),
                })
            }
            Name(s) => json!({"name": s}),
            Material(s) => json!({"slot": s}),
            Paint(c) => json!({"color": col(c)}),
            PaintRegion { region, color } => json!({"color": col(color), "where": region.to_json()}),
            DropRegion { region } => json!({"where": region.to_json()}),
            Weld { tolerance } => json!({"tolerance": tolerance}),
            SmoothNormals { crease_degrees } => json!({"crease_degrees": crease_degrees}),
            Pivot { pivot, parent } => json!({"pivot": v3(pivot), "parent": parent}),
            Decimate { budget, crease_degrees } => {
                json!({"budget": budget, "crease_degrees": crease_degrees})
            }
            Collide { kind } => json!({"kind": format!("{kind:?}").to_lowercase()}),
            Roof { options, color } => json!({
                "size": [options.width, options.depth, options.height],
                "curve": options.curve, "lift": options.lift, "flare": options.flare,
                "color": col(color),
            }),
            Sweep { path, profile, to, options, color } => json!({
                "points": path.len(),
                "profile": profile.to_json(),
                "to": to.as_ref().map(|p| p.to_json()),
                "smooth": options.smooth,
                "scale": [options.scale.0, options.scale.1],
                "twist": options.twist,
                "color": col(color),
            }),
            Plant { system, turtle, mesh } => json!({
                "system": system.to_json(),
                "turtle": turtle.to_json(),
                "mesh": mesh.to_json(),
            }),
            Cloth { spec } => spec.to_json(),
            Displace { options } => json!({
                "amplitude": options.amplitude,
                "frequency": options.frequency,
                "octaves": options.octaves,
            }),
            ArrayOp { options } => json!({
                "scale": options.scale,
                "twist": options.twist,
            }),
            Body { spec } => json!({
                "height": spec.proportions.height,
                "sides": spec.proportions.sides,
            }),
            City { spec } => json!({
                "width": spec.width,
                "depth": spec.depth,
                "seed": spec.seed,
                "block_max": spec.block_max,
                "lot_max": spec.lot_max,
            }),
            Tiles { spec } => json!({
                "width": spec.width,
                "depth": spec.depth,
                "cell": spec.cell,
                "seed": spec.seed,
                "tiles": spec.tiles.iter().map(|t| &t.name).collect::<Vec<_>>(),
            }),
            Terrain { spec } => spec.to_json(),
            Scatter { options, name } => json!({
                "name": name,
                "count": options.count,
                "seed": options.seed,
                "spacing": options.spacing,
                "scale": [options.scale.0, options.scale.1],
                "yaw": options.yaw,
                "sink": options.sink,
                "slope_max": options.slope_max,
                "tilt": options.tilt,
                "points": options.points.len(),
                "area": options.area.as_ref().map(|a| a.to_json()),
            }),
            OnGround | Centered | Standing | Flip | Outward | FlatNormals | Join => json!({}),
        };
        json!({"op": self.kind(), "params": params})
    }

    /// Verdadeiro para operações cujo custo cresce com a malha de entrada.
    ///
    /// O cache em disco só vale a pena para estas: guardar o resultado de um
    /// `name` custa mais que recalculá-lo.
    pub fn is_expensive(&self) -> bool {
        use Op::*;
        matches!(
            self,
            Grid { .. }
                | Sphere { .. }
                | Icosphere { .. }
                | Lathe { .. }
                | Tube { .. }
                | Capsule { .. }
                | Torus { .. }
                | Weld { .. }
                | FlatNormals
                | SmoothNormals { .. }
                | DropRegion { .. }
                | PaintRegion { .. }
                | Field { .. }
                | Voxels { .. }
                | Decimate { .. }
                | Collide { .. }
                | Join
        )
    }
}

/// Define pivô e pai em todas as partes da malha.
fn set_pivot(m: &Mesh, pivot: V3, parent: Option<&str>) -> Mesh {
    let mut parts = m.parts_or_whole();
    for p in parts.iter_mut() {
        p.pivot = Some(pivot);
        p.parent = parent.map(|s| s.to_string());
    }
    Mesh::new(
        m.positions().to_vec(),
        m.indices().to_vec(),
        m.normals().map(|v| v.to_vec()),
        m.uvs().map(|v| v.to_vec()),
        m.colors().map(|v| v.to_vec()),
        parts,
    )
}

/// Atalhos de transformação, para quem monta o grafo na mão.
pub fn translate(x: f64, y: f64, z: f64) -> Op {
    Op::Transform(Xform::translate(V3::new(x, y, z)))
}
pub fn scale(x: f64, y: f64, z: f64) -> Op {
    Op::Transform(Xform::scale(V3::new(x, y, z)))
}
pub fn rotate(axis: Axis, degrees: f64) -> Op {
    Op::Transform(Xform::rotate(axis, degrees))
}
pub fn mirror(axis: Axis) -> Op {
    Op::Transform(Xform::mirror(axis))
}
