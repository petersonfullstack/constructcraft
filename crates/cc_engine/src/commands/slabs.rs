//! Slabs that are not solid (see `cc_core::slab`): their types, what they
//! are made of and their plan; slabs that slope; and beams against the slab
//! they carry, inverted, flush with it or deeper at their ends.

use super::steel::{free_name, ranged, whole};
use super::{edit, ids_json};
use crate::error::{EngineError, Result};
use crate::refs::{self, Point, Ref, point};
use crate::registry::{Command, CommandKind};
use crate::session::Session;
use crate::t;
use cc_core::{
    BeamDepths, BeamVertical, Category, ElementId, ElementKind, ElementType, ElementTypeId, Floor, Layer,
    LayerFunction, MaterialClass, Project, SectionShape, SlabKind, SlabSystem, TypeData,
};
use cc_views::formwork;
use glam::{DVec2, DVec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn label(key: &str) -> String {
    crate::i18n::tr(key)
}

/// `patch` over the sizes a slab of `kind` starts with.
pub(crate) fn system_arg(kind: SlabKind, patch: Option<&Value>) -> Result<SlabSystem> {
    let d = SlabSystem { kind, ..Default::default() };
    let bare = SlabSystem { foot_width: 0.0, foot_height: 0.0, ..d.clone() };
    let start = match kind {
        SlabKind::Joists => d,
        SlabKind::Waffle => SlabSystem {
            fill: 0.20,
            topping: 0.05,
            spacing: 0.80,
            rib: 0.125,
            rib_top: 0.17,
            both: true,
            cross_spacing: 0.80,
            cross_rib: 0.125,
            ..bare
        },
        SlabKind::Panels => {
            SlabSystem { base: 0.04, fill: 0.08, topping: 0.04, spacing: 0.40, rib: 0.10, module: 1.25, ..bare }
        }
        SlabKind::HollowCore => {
            SlabSystem { base: 0.025, fill: 0.15, topping: 0.05, spacing: 0.19, rib: 0.035, module: 1.25, ..bare }
        }
        SlabKind::SteelDeck => SlabSystem {
            fill: 0.075,
            topping: 0.065,
            spacing: 0.274,
            rib: 0.119,
            rib_top: 0.155,
            sheet: 0.0008,
            ..bare
        },
    };
    let Some(patch) = patch else { return Ok(start) };
    let known = serde_json::to_value(&start).map_err(|e| EngineError::invalid(e.to_string()))?;
    let (Value::Object(given), Value::Object(names)) = (patch, &known) else {
        return Err(EngineError::invalid("sizes must be an object"));
    };
    if let Some(bad) = given.keys().find(|k| !names.contains_key(*k) || *k == "kind") {
        return Err(EngineError::invalid(format!("unknown size '{bad}'")));
    }
    super::patch_value(&start, patch)
}

/// A floor type's `data` with its structure layer as deep as its system, or why it makes no slab.
pub(crate) fn fit(data: &mut TypeData) -> Result<()> {
    let TypeData::Floor { layers, system: Some(s) } = data else { return Ok(()) };
    if let Some(why) = s.problem() {
        return Err(EngineError::invalid(why));
    }
    let Some(layer) = layers.iter_mut().find(|l| l.function == LayerFunction::Structure) else {
        return Err(EngineError::invalid("a slab needs a structure layer for its ribs"));
    };
    layer.thickness = s.depth();
    Ok(())
}

/// The type of a slab that is not solid, made when the project has none
/// like it. `sizes` change those its `kind` starts with, meters: `base`,
/// `fill` (the blocks, forms, cores or deck ribs) and `topping`, from the
/// bottom up; `spacing` of the ribs, `rib` and `rib_top` (their width);
/// `cross_spacing` and `cross_rib` (the ribs the other way: ribs of the slab
/// with `both`, else stiffeners at most so far apart); `module` (the width of
/// a panel); `foot_width` and `foot_height` (a joist's precast foot),
/// `web_width` and `web_height` (the web that comes made over it, of a
/// reinforced or prestressed joist), `twin` (two joists side by side in
/// each rib);
/// `lattice` (its girder's name); `filler` (`material`, `length` of a block,
/// 0 when cut, and `weight`, kN/m³); `sheet` (a deck's thickness);
/// `solid_edge` and `solid_column` (solid concrete along the supports and
/// round the columns); `bearing` (of a joist on its support). Returns its
/// `type` and its `depth`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlabTypeCreate {
    /// `joists`, `waffle`, `panels`, `hollow_core` or `steel_deck`.
    pub kind: String,
    /// The sizes that are not those it starts with.
    #[serde(default)]
    pub sizes: Option<Value>,
    /// Type name (default: from its kind and depths).
    #[serde(default)]
    pub name: Option<String>,
    /// Its concrete (default: that of the first floor type's structure).
    #[serde(default)]
    pub material: Option<String>,
}

/// A slab type's name: what it is, its depth and how that adds up, centimeters.
fn type_name(s: &SlabSystem) -> String {
    let cm = |v: f64| cc_views::format::number(v * 100.0, usize::from((v * 100.0).fract().abs() > 0.05));
    let parts: Vec<String> = [s.base, s.fill, s.topping].iter().filter(|v| **v > 0.0).map(|v| cm(*v)).collect();
    format!("{} {} ({})", label(s.kind.key()), cm(s.depth()), parts.join("+"))
}

impl Command for SlabTypeCreate {
    const NAME: &'static str = "slab_type_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let kind = SlabKind::from_code(&self.kind).ok_or_else(|| {
            let codes: Vec<&str> = SlabKind::ALL.iter().map(|k| k.code()).collect();
            EngineError::invalid(format!("unknown kind '{}' ({})", self.kind, codes.join(", ")))
        })?;
        let mut system = system_arg(kind, self.sizes.as_ref())?;
        if !kind.takes_filler() {
            system.filler = None;
        }
        if let Some(why) = system.problem() {
            return Err(EngineError::invalid(why));
        }
        let p = s.project();
        let concrete = |l: &&Layer| l.function == LayerFunction::Structure;
        let own =
            p.types_of(Category::Floor).find_map(|t| t.layers().iter().find(concrete).map(|l| l.material.clone()));
        let material = match self.material {
            Some(m) => refs::material(p, &Ref::Name(m))?,
            None => own.unwrap_or_default(),
        };
        let depth = system.depth();
        let id = edit(s, t!("tx-slab-type"), |e| {
            // Its filler is a material of the project.
            if let Some(f) = &system.filler
                && !f.material.is_empty()
                && e.project().material(&f.material).is_none()
            {
                let mut m = cc_core::Material::new(f.material.as_str(), [226, 200, 170]);
                cc_core::material::template_properties(&mut m, MaterialClass::Generic);
                e.materials_mut().push(m);
            }
            let layer = Layer {
                material,
                thickness: depth,
                function: LayerFunction::Structure,
                base_offset: 0.0,
                height: None,
            };
            let name = self.name.filter(|n| !n.trim().is_empty());
            let wanted = name.unwrap_or_else(|| type_name(&system));
            let data = TypeData::Floor { layers: vec![layer], system: Some(system) };
            if let Some(t) = e.project().types.values().find(|t| t.data == data && t.name == wanted) {
                return Ok(t.id);
            }
            let id = ElementTypeId(e.alloc_id());
            let name = free_name(e.project(), &wanted);
            Ok(e.add_type(ElementType { id, name, data, info: Default::default(), uid: Default::default() }))
        })?;
        Ok(json!({"type": id.0, "depth": depth}))
    }
}

/// Tables as `steel_list` gives them.
pub(crate) fn tables_json(tables: &[(&'static str, cc_views::Table)]) -> Value {
    let one = |(title, t): &(&'static str, cc_views::Table)| {
        let rows: Vec<Vec<String>> =
            t.rows.iter().map(|r| r.cells.iter().map(|c| c.raw().to_string()).collect()).collect();
        json!({"title": label(title), "headers": t.header_texts(&label), "rows": rows, "totals": t.totals})
    };
    json!(tables.iter().map(one).collect::<Vec<_>>())
}

/// What the slabs that are not solid are made of (`slabs`): of each its
/// `area`, which way it spans (`span`, degrees), its `concrete`, how much of it is `precast`, the
/// `voids`, its `blocks` or forms, its own `weight` (kN/m², with 25 kN/m³ for
/// the concrete), its `joists` and `panels` by length, and its steel `deck`,
/// m²; and the `tables` of all of them as their plan prints them.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SlabList {
    /// Level id or name (default: the whole project).
    #[serde(default)]
    pub level: Option<Ref>,
}

impl Command for SlabList {
    const NAME: &'static str = "slab_list";
    const KIND: CommandKind = CommandKind::Query;
    fn run(self, s: &mut Session) -> Result<Value> {
        let level = self.level.as_ref().map(|l| refs::level(s.project(), l)).transpose()?;
        let (p, geom) = s.project_and_geometry();
        let slabs = formwork::slabs(p, geom, level);
        let lengths = |all: Vec<f64>| -> Vec<Value> {
            let rows = formwork::by_length(all.into_iter());
            rows.into_iter().map(|(l, n)| json!({"length": l, "count": n})).collect()
        };
        let axes = |all: &[(glam::DVec2, glam::DVec2)]| -> Vec<[f64; 4]> {
            all.iter().map(|(a, b)| [a.x, a.y, b.x, b.y]).collect()
        };
        let rows: Vec<Value> = slabs
            .iter()
            .map(|(e, r)| {
                json!({
                    "id": e.id.0, "mark": e.mark, "type": e.type_id.0, "kind": r.system.kind.code(), "area": r.area,
                    "span": r.span.to_angle().to_degrees(), "concrete": r.concrete, "precast": r.precast(), "cast": r.cast(),
                    "voids": r.void_volume(), "rooms": r.voids.len(), "blocks": r.blocks(), "weight": r.weight(),
                    "joists": lengths(
                        r.joists
                            .iter()
                            .filter(|_| r.system.has_joists())
                            .flat_map(|(a, b)| (0..r.system.joists_in_rib()).map(move |_| r.long(*a, *b)))
                            .collect(),
                    ),
                    "panels": lengths(r.panels.iter().map(|(a, b, _)| r.long(*a, *b)).collect()),
                    "deck": if r.system.kind == SlabKind::SteelDeck { r.area } else { 0.0 },
                    "drawn": r.drawn,
                    // The axes of its ribs in plan, each from end to end.
                    "ribs": axes(&r.joists), "cross": axes(&r.cross),
                })
            })
            .collect();
        Ok(json!({"slabs": rows, "tables": tables_json(&formwork::slab_tables(p, &slabs, &label))}))
    }
}

/// Which way the joists, panels or ribs of slabs run: an `angle` in plan,
/// degrees, or a quarter `turn` from how they are now.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SlabSpanSet {
    /// Floor ids.
    pub floors: Vec<u64>,
    /// Degrees counter-clockwise from the plan's X.
    #[serde(default)]
    pub angle: Option<f64>,
    /// Across what they are now.
    #[serde(default)]
    pub turn: bool,
}

/// The floors of `ids`.
fn floors<'a>(p: &'a Project, ids: &[u64]) -> Result<Vec<(ElementId, &'a Floor)>> {
    let mut out = Vec::new();
    for raw in ids {
        let id = refs::element(p, *raw)?;
        match p.element(id).map(|e| &e.kind) {
            Some(ElementKind::Floor(f)) => out.push((id, f)),
            _ => return Err(EngineError::invalid(format!("element {raw} is not a floor"))),
        }
    }
    if out.is_empty() {
        return Err(EngineError::invalid("give at least one floor"));
    }
    Ok(out)
}

impl Command for SlabSpanSet {
    const NAME: &'static str = "slab_span_set";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        if self.angle.is_some() == self.turn {
            return Err(EngineError::invalid("give an angle or a turn"));
        }
        let angle = self.angle.map(|a| refs::finite(a, "angle")).transpose()?;
        let now = floors(s.project(), &self.floors)?;
        let turned = |f: &Floor| (f.span().to_angle().to_degrees() + 90.0).rem_euclid(180.0);
        let todo: Vec<(ElementId, f64)> = now.iter().map(|(id, f)| (*id, angle.unwrap_or_else(|| turned(f)))).collect();
        edit(s, t!("tx-slab-span"), |e| {
            for (id, a) in &todo {
                if let Some(ElementKind::Floor(f)) = e.element_mut(*id).map(|e| &mut e.kind) {
                    f.span_deg = Some(*a);
                }
            }
            Ok(())
        })?;
        Ok(json!({"changed": self.floors}))
    }
}

/// Slope a slab: through three `points` on its top (`x`, `y` and the height
/// over its level), or rising `rise` from the point `low` to the point
/// `high` and level across; with neither, make it level again at its lowest
/// corner. Its outline in plan stays, and it is as thick across it as before.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct FloorSlopeSet {
    /// Floor id.
    pub id: u64,
    /// Three points of its top, not in line.
    #[serde(default)]
    pub points: Vec<[f64; 3]>,
    /// Where it is as high as it is now.
    #[serde(default)]
    pub low: Option<Point>,
    /// Where it is `rise` higher.
    #[serde(default)]
    pub high: Option<Point>,
    /// Meters (negative: it falls).
    #[serde(default)]
    pub rise: Option<f64>,
}

impl Command for FloorSlopeSet {
    const NAME: &'static str = "floor_slope_set";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (id, f) = floors(s.project(), &[self.id])?[0];
        let first = f.boundary.first().copied().unwrap_or_default();
        let (slope, height) = match (&self.points[..], self.low, self.high, self.rise) {
            ([a, b, c], None, None, None) => {
                let [a, b, c] = [a, b, c].map(|p| DVec3::from_array(*p));
                let n = (b - a).cross(c - a);
                if !n.is_finite() || n.z.abs() < 1e-6 {
                    return Err(EngineError::invalid("the three points must not be in line"));
                }
                let slope = DVec2::new(-n.x / n.z, -n.y / n.z);
                (Some(slope), a.z + slope.dot(first - a.truncate()))
            }
            ([], Some(low), Some(high), Some(rise)) => {
                let (low, high) = (point(low)?, point(high)?);
                let run = high - low;
                if run.length() < 1e-3 {
                    return Err(EngineError::invalid("the two points are the same"));
                }
                let slope = run * (refs::finite(rise, "rise")? / run.length_squared());
                // As high as it is now where it starts.
                let from = f.height_offset + f.rise(low);
                (Some(slope), from + slope.dot(first - low))
            }
            ([], None, None, None) => {
                let lowest = f.boundary.iter().map(|p| f.rise(*p)).fold(f64::INFINITY, f64::min);
                (None, f.height_offset + if lowest.is_finite() { lowest } else { 0.0 })
            }
            _ => return Err(EngineError::invalid("give three points, or low, high and rise")),
        };
        let slope = slope.filter(|s| s.length() > 1e-9);
        if slope.is_some_and(|s| !Floor::slope_is_valid(s)) {
            return Err(EngineError::invalid("a slab slopes 2 up for 1 along at most"));
        }
        edit(s, t!("tx-slab-slope"), |e| {
            if let Some(ElementKind::Floor(f)) = e.element_mut(id).map(|e| &mut e.kind) {
                (f.slope, f.height_offset) = (slope, height);
            }
            Ok(())
        })?;
        let run = slope.map_or(0.0, DVec2::length);
        Ok(json!({"id": id.0, "slope": slope.map(|s| s.to_array()), "percent": run * 100.0}))
    }
}

/// The beams of `ids`.
fn beams(p: &Project, ids: &[u64]) -> Result<Vec<ElementId>> {
    let mut out = Vec::new();
    for raw in ids {
        let id = refs::element(p, *raw)?;
        if p.element(id).map(|e| e.category()) != Some(Category::Beam) {
            return Err(EngineError::invalid(format!("element {raw} is not a beam")));
        }
        out.push(id);
    }
    if out.is_empty() {
        return Err(EngineError::invalid("give at least one beam"));
    }
    Ok(out)
}

/// Put beams against the slab they carry, the one of their level that is
/// over them: `under` (their top at the slab's, as usual), `inverted` (their
/// underside at the slab's, rising over it) or `flush` (as deep as the slab:
/// their type becomes one of that depth, made when missing). Returns the
/// beams `changed`, and those with `no_slab` over them.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BeamsFitSlab {
    /// Beam ids.
    pub beams: Vec<u64>,
    /// `under`, `inverted` or `flush`.
    pub place: String,
}

impl Command for BeamsFitSlab {
    const NAME: &'static str = "beams_fit_slab";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        if !["under", "inverted", "flush"].contains(&self.place.as_str()) {
            return Err(EngineError::invalid(format!("unknown place '{}' (under, inverted, flush)", self.place)));
        }
        let p = s.project();
        let ids = beams(p, &self.beams)?;
        // Each beam's slab: the one whose outline it is in or along, by its top at
        // the beam's two ends and its depth.
        let mut todo: Vec<(ElementId, ElementTypeId, (f64, f64), f64)> = Vec::new();
        let mut none = Vec::new();
        for id in ids {
            let Some(e) = p.element(id) else { continue };
            let ElementKind::Beam(b) = &e.kind else { continue };
            let mid = (b.start + b.end) / 2.0;
            let (_, z) = p.beam_z(e, b);
            let near = |f: &Floor| {
                let n = f.boundary.len();
                let side = |i: usize| {
                    let (q, _) = cc_geom::polygon::closest_on_segment(f.boundary[i], f.boundary[(i + 1) % n], mid);
                    q.distance(mid)
                };
                cc_geom::polygon::contains(&f.boundary, mid) || (0..n).any(|i| side(i) < 0.35)
            };
            let slab = p
                .elements
                .values()
                .filter_map(|x| match &x.kind {
                    ElementKind::Floor(f) if near(f) => {
                        let ty = p.element_type(x.type_id)?;
                        // Its structure, without what is laid on it.
                        let over: f64 = ty
                            .layers()
                            .iter()
                            .take_while(|l| l.function != LayerFunction::Structure)
                            .map(|l| l.thickness)
                            .sum();
                        let deep: f64 = ty
                            .layers()
                            .iter()
                            .filter(|l| l.function == LayerFunction::Structure)
                            .map(|l| l.thickness)
                            .sum();
                        let top = p.level_elevation(x.level) + f.height_offset - over * f.stretch();
                        let ends = (top + f.rise(b.start), top + f.rise(b.end));
                        // An arc beam is level: it follows no slope.
                        let follows = b.arc().is_none() || (ends.0 - ends.1).abs() < 1e-6;
                        (deep > 1e-3 && follows).then_some((ends, deep))
                    }
                    _ => None,
                })
                .map(|(ends, deep)| ((ends.0 + ends.1) / 2.0, ends, deep))
                .min_by(|a, b| (a.0 - z).abs().total_cmp(&(b.0 - z).abs()))
                .filter(|(top, _, deep)| z > top - deep - 1.0 && z < top + 1.5);
            match slab {
                Some((_, ends, deep)) => todo.push((id, e.type_id, ends, deep)),
                None => none.push(id),
            }
        }
        if todo.is_empty() {
            return Ok(json!({"changed": [], "no_slab": ids_json(&none)}));
        }
        whole(s, t!("tx-beams-slab"), |s| {
            // Types as deep as their slab, one for each depth.
            let mut made: Vec<((ElementTypeId, i64), ElementTypeId)> = Vec::new();
            let mut changed = Vec::new();
            for (id, ty, ends, deep) in todo {
                let mut kind = ty;
                if self.place == "flush" {
                    let key = (ty, (deep * 1e4).round() as i64);
                    kind = match made.iter().find(|m| m.0 == key) {
                        Some(m) => m.1,
                        None => {
                            let new = as_deep(s, ty, deep)?;
                            made.push((key, new));
                            new
                        }
                    };
                }
                edit(s, t!("tx-beams-slab"), |e| {
                    let project = e.project();
                    let depth = match project.element_type(kind).map(|t| &t.data) {
                        Some(TypeData::Beam { height, .. }) => *height,
                        _ => 0.0,
                    };
                    let level = project.element(id).map_or(0.0, |x| project.level_elevation(x.level));
                    if let Some(x) = e.element_mut(id) {
                        x.type_id = kind;
                        if let ElementKind::Beam(b) = &mut x.kind {
                            // Plumb, a beam that slopes is deeper than its section.
                            let rise = ends.1 - ends.0;
                            let k = (1.0 + (rise / b.length().max(1e-9)).powi(2)).sqrt();
                            let own = match b.vertical {
                                BeamVertical::Top => 0.0,
                                BeamVertical::Center => depth * k / 2.0,
                                BeamVertical::Bottom => depth * k,
                            };
                            let up = if self.place == "inverted" { (depth - deep) * k } else { 0.0 };
                            b.top_offset = ends.0 + up - own - level;
                            b.end_offset = (rise.abs() > 1e-6).then_some(ends.1 + up - own - level);
                            if self.place == "flush" {
                                b.depths = None;
                            }
                        }
                    }
                    Ok(())
                })?;
                changed.push(id);
            }
            Ok(json!({"changed": ids_json(&changed), "no_slab": ids_json(&none)}))
        })
    }
}

/// The rectangular type `like` with another depth: one there is, or a new one.
fn as_deep(s: &mut Session, like: ElementTypeId, depth: f64) -> Result<ElementTypeId> {
    match s.project().element_type(like).map(|t| &t.data) {
        Some(TypeData::Beam { width, shape: SectionShape::Solid, .. }) => {
            let width = *width;
            beam_of(s, like, width, depth, "type-flush-beam")
        }
        _ => Err(EngineError::invalid("only a rectangular beam is made flush with its slab")),
    }
}

/// A rectangular beam type of `width` and `depth`, of the material of
/// `like`: one there is, or a new one called by the message `name`.
pub(crate) fn beam_of(
    s: &mut Session,
    like: ElementTypeId,
    width: f64,
    depth: f64,
    name: &'static str,
) -> Result<ElementTypeId> {
    let p = s.project();
    let Some(TypeData::Beam { material, .. }) = p.element_type(like).map(|t| &t.data) else {
        return Err(EngineError::invalid("the type is no beam's"));
    };
    let same = p.types_of(Category::Beam).find(|x| {
        matches!(&x.data, TypeData::Beam { width: w, height: h, material: m, shape: SectionShape::Solid, .. }
            if (w - width).abs() < 1e-6 && (h - depth).abs() < 1e-6 && m == material)
    });
    if let Some(x) = same {
        return Ok(x.id);
    }
    let cm = |v: f64| cc_views::format::number(v * 100.0, usize::from((v * 100.0).fract().abs() > 0.05));
    let size = format!("{}x{}", cm(width), cm(depth));
    let name = free_name(p, &crate::i18n::tr_args(name, &[("size", size)]));
    let made = s.execute("type_duplicate", json!({"type": like.0, "name": name}))?;
    let id = made["id"].as_u64().unwrap_or_default();
    s.execute("type_set", json!({"type": id, "params": {"width": width, "height": depth}}))?;
    Ok(ElementTypeId(id))
}

/// Make rectangular beams deeper or shallower at their ends, their tops as
/// they are: `start` and `end` are the depths there, meters, and
/// `start_run` and `end_run` the lengths over which they go back to their
/// type's depth (both 0: one straight line from an end to the other). With
/// neither depth they are of one depth again.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct BeamDepthsSet {
    /// Beam ids.
    pub beams: Vec<u64>,
    /// Depth at their start (default: their type's).
    #[serde(default)]
    pub start: Option<f64>,
    /// Depth at their end (default: their type's).
    #[serde(default)]
    pub end: Option<f64>,
    /// Length of the haunch at their start.
    #[serde(default)]
    pub start_run: f64,
    /// Length of the haunch at their end.
    #[serde(default)]
    pub end_run: f64,
}

/// Why a beam cannot have the depths `d`.
pub(crate) fn check_depths(p: &Project, ty: ElementTypeId, b: &cc_core::Beam, d: &BeamDepths) -> Result<()> {
    if b.arc().is_some() {
        return Err(EngineError::invalid("an arc beam is of one depth"));
    }
    if !matches!(p.element_type(ty).map(|t| &t.data), Some(TypeData::Beam { shape: SectionShape::Solid, .. })) {
        return Err(EngineError::invalid("only a rectangular beam changes of depth"));
    }
    if !d.fits(b.length()) {
        return Err(EngineError::invalid("depths go from 5 cm to 10 m, and the haunches must fit along the beam"));
    }
    Ok(())
}

impl Command for BeamDepthsSet {
    const NAME: &'static str = "beam_depths_set";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        let ids = beams(p, &self.beams)?;
        let mut todo = Vec::new();
        for id in ids {
            let Some(e) = p.element(id) else { continue };
            let ElementKind::Beam(b) = &e.kind else { continue };
            let height = match p.element_type(e.type_id).map(|t| &t.data) {
                Some(TypeData::Beam { height, .. }) => *height,
                _ => 0.0,
            };
            // One haunch has a length and the other end another depth: over what?
            let lost = |deep: Option<f64>, run: f64, other: f64| {
                other > 0.0 && run <= 0.0 && deep.is_some_and(|d| (d - height).abs() > 1e-6)
            };
            if lost(self.start, self.start_run, self.end_run) || lost(self.end, self.end_run, self.start_run) {
                return Err(EngineError::invalid("say over what length each end changes of depth"));
            }
            let depths = (self.start.is_some() || self.end.is_some()).then(|| BeamDepths {
                start: self.start.unwrap_or(height),
                end: self.end.unwrap_or(height),
                start_run: self.start_run,
                end_run: self.end_run,
            });
            if let Some(d) = &depths {
                check_depths(p, e.type_id, b, d)?;
            }
            todo.push((id, depths));
        }
        let changed: Vec<ElementId> = todo.iter().map(|t| t.0).collect();
        edit(s, t!("tx-beam-depths"), |e| {
            for (id, depths) in todo {
                if let Some(ElementKind::Beam(b)) = e.element_mut(id).map(|e| &mut e.kind) {
                    b.depths = depths;
                }
            }
            Ok(())
        })?;
        Ok(json!({"changed": ids_json(&changed)}))
    }
}

/// A type of pad footing, made when the project has none like it: flat, or
/// with `edge` a truncated pyramid whose sides rise straight to it and whose
/// top slopes up to a flat of `top_width` by `top_length`. Returns its `type`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FootingTypeCreate {
    /// Meters, 0.1 to 30.
    pub width: f64,
    /// Meters, 0.1 to 30.
    pub length: f64,
    /// Depth at its middle, meters, 0.05 to 10.
    pub thickness: f64,
    /// Height of its straight sides (default: a flat pad).
    #[serde(default)]
    pub edge: Option<f64>,
    /// The flat at its top, across (default: a third of the pad).
    #[serde(default)]
    pub top_width: Option<f64>,
    /// The flat at its top, along (default: a third of the pad).
    #[serde(default)]
    pub top_length: Option<f64>,
    /// Type name (default: from its sizes).
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for FootingTypeCreate {
    const NAME: &'static str = "footing_type_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (w, l) = (ranged("width", self.width, 0.1, 30.0)?, ranged("length", self.length, 0.1, 30.0)?);
        let h = ranged("thickness", self.thickness, 0.05, 10.0)?;
        let taper = self.edge.map(|edge| cc_core::PadTaper {
            edge,
            top_width: self.top_width.unwrap_or(w / 3.0),
            top_length: self.top_length.unwrap_or(l / 3.0),
        });
        if taper.is_some_and(|t| !t.fits(w, l, h)) {
            return Err(EngineError::invalid(
                "the straight sides must be lower than the pad, and the flat at its top no wider",
            ));
        }
        let name = self.name;
        let id =
            edit(s, t!("tx-footing-type"), |e| Ok(super::foundation::pad_type(e, (w, l, h), taper, name.as_deref())))?;
        Ok(json!({"type": id.0}))
    }
}
