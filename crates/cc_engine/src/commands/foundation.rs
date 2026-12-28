//! Foundations: pads under columns, strips (ground beams) under walls and
//! slabs, placed one by one or under existing columns and walls.

use super::create::{SketchArgs, arc_bulge};
use super::{add_element, created, edit, ids_json};
use crate::error::{EngineError, Result};
use crate::refs::{self, Point, Ref, finite, point};
use crate::registry::{Command, CommandKind};
use crate::session::Session;
use crate::t;
use cc_core::pile::CapOutline;
use cc_core::{
    Beam, BeamDepths, Category, Column, EditCtx, ElementId, ElementKind, ElementType, ElementTypeId, Foundation,
    FoundationKind, FoundationShape, LevelId, PadTaper, Project, StripHaunch, TypeData,
};
use cc_geom::ModelGeometry;
use glam::DVec2;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Points closer than this are the same place (1 cm).
const SAME: f64 = 0.01;

/// The foundation type named by `r` (which must be of `kind`), or the first type of that kind.
fn foundation_type(p: &Project, kind: FoundationKind, r: Option<&Ref>) -> Result<ElementTypeId> {
    let of_kind = |id: ElementTypeId| matches!(p.element_type(id).map(|t| &t.data), Some(TypeData::Foundation { kind: k, .. }) if *k == kind);
    match r {
        Some(r) => {
            let id = refs::type_of(p, Category::Foundation, Some(r))?;
            if of_kind(id) {
                Ok(id)
            } else {
                Err(EngineError::invalid(t!("msg-foundation-kind", "kind" => crate::i18n::tr(kind.key()))))
            }
        }
        None => p
            .types_of(Category::Foundation)
            .map(|t| t.id)
            .find(|id| of_kind(*id))
            .ok_or_else(|| EngineError::rejected(t!("msg-foundation-kind", "kind" => crate::i18n::tr(kind.key())))),
    }
}

fn foundation(shape: FoundationShape, top_offset: Option<f64>) -> Result<ElementKind> {
    Ok(ElementKind::Foundation(Foundation::new(shape, finite(top_offset.unwrap_or(0.0), "top_offset")?)))
}

/// Foundations of `level` with their shapes.
fn foundations_on(p: &Project, level: LevelId) -> Vec<&FoundationShape> {
    p.elements
        .values()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            ElementKind::Foundation(f) => Some(&f.shape),
            _ => None,
        })
        .collect()
}

/// Create foundations in one undo step; returns the new ids and how many were skipped.
fn create_all(
    s: &mut Session,
    type_id: ElementTypeId,
    todo: Vec<(LevelId, ElementKind)>,
    skipped: usize,
) -> Result<Value> {
    if todo.is_empty() {
        return Ok(json!({"created": [], "skipped": skipped}));
    }
    let created = edit(s, t!("tx-create-foundation"), |e| {
        Ok(todo.into_iter().map(|(level, kind)| add_element(e, level, type_id, kind)).collect::<Vec<_>>())
    })?;
    Ok(json!({"created": ids_json(&created), "skipped": skipped}))
}

/// Place a pad footing centered at `position`; its top is `top_offset` above the level (default 0).
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct FootingCreate {
    /// Center of the pad in plan.
    pub position: Point,
    /// Rotation in plan, degrees.
    #[serde(default)]
    pub rotation: Option<f64>,
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Pad footing type id or name (default: the first pad type).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
    /// Top above the level, meters (default 0).
    #[serde(default)]
    pub top_offset: Option<f64>,
}

impl Command for FootingCreate {
    const NAME: &'static str = "footing_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        let level = refs::level_or_first(p, self.level.as_ref())?;
        let type_id = foundation_type(p, FoundationKind::Pad, self.type_ref.as_ref())?;
        let shape = FoundationShape::Pad {
            position: point(self.position)?,
            rotation_deg: finite(self.rotation.unwrap_or(0.0), "rotation")?,
        };
        let kind = foundation(shape, self.top_offset)?;
        let id = edit(s, t!("tx-create-foundation"), |e| Ok(add_element(e, level, type_id, kind)))?;
        Ok(created(s, id))
    }
}

/// Half the width of the strip type `type_id` (0 for other types).
fn strip_half(p: &Project, type_id: ElementTypeId) -> f64 {
    match p.element_type(type_id).map(|t| &t.data) {
        Some(TypeData::Foundation { kind: FoundationKind::Strip, width, .. }) => width / 2.0,
        _ => 0.0,
    }
}

/// An arc strip must leave room inside its curve for its width.
pub(crate) fn check_strip_arc(p: &Project, type_id: ElementTypeId, shape: &FoundationShape) -> Result<()> {
    let Some(arc) = shape.arc() else { return Ok(()) };
    if arc.radius <= strip_half(p, type_id) + 1e-3 {
        return Err(EngineError::rejected(t!("msg-strip-arc-tight")));
    }
    Ok(())
}

/// Place a strip footing (a ground beam) centered on the line `start`-`end`,
/// or on an arc through `mid` (or with a `bulge` or a `radius`); its top is
/// `top_offset` above the level (default 0). Strips meet at corners and tees
/// like beams, arcs at the true crossings of their faces.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct StripFootingCreate {
    /// Start of the strip's center line.
    pub start: Point,
    /// End of the strip's center line.
    pub end: Point,
    /// A point on the arc between the ends: makes an arc strip through the three points.
    #[serde(default)]
    pub mid: Option<Point>,
    /// Arc strips: tan(sweep / 4), positive when the arc turns counter-clockwise from `start`
    /// to `end` (1 is a half circle; at most 10 either way). Ignored when `mid` is given.
    #[serde(default)]
    pub bulge: Option<f64>,
    /// Arc strips: the radius in meters, positive when the arc turns counter-clockwise from
    /// `start` to `end`, negative clockwise; at least half the distance between the ends.
    /// Ignored when `mid` or `bulge` is given.
    #[serde(default)]
    pub radius: Option<f64>,
    /// With `radius`: take the longer of the two arcs (default: the shorter).
    #[serde(default)]
    pub major_arc: Option<bool>,
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Strip footing type id or name (default: the first strip type).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
    /// Top above the level, meters (default 0).
    #[serde(default)]
    pub top_offset: Option<f64>,
}

impl Command for StripFootingCreate {
    const NAME: &'static str = "strip_footing_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (start, end) = (point(self.start)?, point(self.end)?);
        if start.distance(end) < 1e-3 {
            return Err(EngineError::invalid("the strip has no length"));
        }
        let bulge = arc_bulge(start, end, self.mid, self.bulge, self.radius, self.major_arc)?;
        let p = s.project();
        let level = refs::level_or_first(p, self.level.as_ref())?;
        let type_id = foundation_type(p, FoundationKind::Strip, self.type_ref.as_ref())?;
        let shape = FoundationShape::Strip { start, end, bulge };
        check_strip_arc(p, type_id, &shape)?;
        let kind = foundation(shape, self.top_offset)?;
        let id = edit(s, t!("tx-create-foundation"), |e| Ok(add_element(e, level, type_id, kind)))?;
        Ok(created(s, id))
    }
}

/// Create a foundation slab (a raft) from an outline, from `curves` (lines,
/// arcs, circles: a circular raft keeps its true curve, area and volume) or
/// under the loop of walls of the level; `offset` is its top above the level
/// (default 0).
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct FoundationSlabCreate {
    #[serde(flatten)]
    pub sketch: SketchArgs,
}

impl Command for FoundationSlabCreate {
    const NAME: &'static str = "foundation_slab_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (level, profile, drawn) = super::create::sketched(s, &self.sketch, Category::Floor)?;
        if !profile.openings.is_empty() {
            return Err(EngineError::invalid("a foundation slab takes one outline, with no openings"));
        }
        let type_id = foundation_type(s.project(), FoundationKind::Slab, self.sketch.type_ref.as_ref())?;
        let mut kind = foundation(FoundationShape::Slab { boundary: profile.outline }, self.sketch.offset)?;
        if let ElementKind::Foundation(f) = &mut kind {
            f.sketch = drawn;
        }
        let id = edit(s, t!("tx-create-foundation"), |e| Ok(add_element(e, level, type_id, kind)))?;
        Ok(created(s, id))
    }
}

/// Place a pad footing under each column (default: every column of the
/// level), centered and turned with it, its top at the column's base.
/// Columns that already stand on a pad are skipped.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct FootingsUnderColumns {
    /// Column ids (default: every column of `level`).
    #[serde(default)]
    pub columns: Vec<u64>,
    /// Level id or name, when no columns are given (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Pad footing type id or name (default: the first pad type).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
}

impl Command for FootingsUnderColumns {
    const NAME: &'static str = "footings_under_columns";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (p, geom) = s.project_and_geometry();
        let type_id = foundation_type(p, FoundationKind::Pad, self.type_ref.as_ref())?;
        let ids: Vec<ElementId> = if self.columns.is_empty() {
            let level = refs::level_or_first(p, self.level.as_ref())?;
            p.elements.values().filter(|e| e.level == level && e.category() == Category::Column).map(|e| e.id).collect()
        } else {
            refs::elements(p, &self.columns)?
        };
        let (mut todo, mut skipped) = (Vec::new(), 0);
        for id in ids {
            let Some(e) = p.element(id) else { continue };
            let ElementKind::Column(c) = &e.kind else {
                return Err(EngineError::invalid(format!("element {} is not a column", id.0)));
            };
            let planned = todo.iter().any(|(l, k): &(LevelId, ElementKind)| {
                *l == e.level
                    && matches!(k, ElementKind::Foundation(f) if f.shape.points().first().is_some_and(|q| q.distance(c.position) < SAME))
            });
            if planned || carrier(p, geom, stand(p, e.level, c)).is_some() {
                skipped += 1;
                continue;
            }
            let shape = FoundationShape::Pad { position: c.position, rotation_deg: c.rotation_deg };
            todo.push((e.level, foundation(shape, Some(c.base_offset))?));
        }
        create_all(s, type_id, todo, skipped)
    }
}

/// Place a strip footing under each wall (default: every wall of the level),
/// along its body's centerline (an arc under an arc wall), its top at the
/// wall's base. Walls that already have a strip, and arc walls too tight for
/// the strip's width, are skipped; strips meet at corners like beams.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct StripFootingsUnderWalls {
    /// Wall ids (default: every wall of `level`).
    #[serde(default)]
    pub walls: Vec<u64>,
    /// Level id or name, when no walls are given (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Strip footing type id or name (default: the first strip type).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
}

impl Command for StripFootingsUnderWalls {
    const NAME: &'static str = "strip_footings_under_walls";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        let type_id = foundation_type(p, FoundationKind::Strip, self.type_ref.as_ref())?;
        let ids: Vec<ElementId> = if self.walls.is_empty() {
            let level = refs::level_or_first(p, self.level.as_ref())?;
            p.walls().filter(|(e, _)| e.level == level).map(|(e, _)| e.id).collect()
        } else {
            refs::elements(p, &self.walls)?
        };
        // The same line or arc, drawn either way (a reversed arc turns the other way).
        let same = |a: (DVec2, DVec2, f64), b: (DVec2, DVec2, f64)| {
            (a.0.distance(b.0) < SAME && a.1.distance(b.1) < SAME && (a.2 - b.2).abs() < 1e-6)
                || (a.0.distance(b.1) < SAME && a.1.distance(b.0) < SAME && (a.2 + b.2).abs() < 1e-6)
        };
        let half = strip_half(p, type_id);
        let (mut todo, mut skipped) = (Vec::new(), 0);
        let mut planned: Vec<(LevelId, (DVec2, DVec2, f64))> = Vec::new();
        for id in ids {
            let Some(e) = p.element(id) else { continue };
            let ElementKind::Wall(w) = &e.kind else {
                return Err(EngineError::invalid(format!("element {} is not a wall", id.0)));
            };
            // A strip follows lines and arcs: a spline wall gets none yet.
            if w.spline.is_some() {
                skipped += 1;
                continue;
            }
            // Along the body's centerline: concentric with an arc wall's location line, with its bulge.
            let (start, end) = p.wall_axis(e, w);
            let bulge = if w.arc().is_some() { w.bulge } else { 0.0 };
            let shape = FoundationShape::Strip { start, end, bulge };
            // A strip wider than the curve of its wall allows is left out.
            if shape.arc().is_some_and(|a| a.radius <= half + 1e-3) {
                skipped += 1;
                continue;
            }
            let line = (start, end, bulge);
            let existing = foundations_on(p, e.level).into_iter().any(|f| match f {
                FoundationShape::Strip { start, end, bulge } => same((*start, *end, *bulge), line),
                _ => false,
            });
            if existing || planned.iter().any(|(l, x)| *l == e.level && same(*x, line)) {
                skipped += 1;
                continue;
            }
            planned.push((e.level, line));
            todo.push((e.level, foundation(shape, Some(w.base_offset))?));
        }
        create_all(s, type_id, todo, skipped)
    }
}

// ---- Pads of their own sizes, under several columns and at a boundary ------------

/// The concrete new foundation types are made of: the first foundation type's.
fn concrete(p: &Project) -> String {
    p.types_of(Category::Foundation).next().map(|t| t.main_material().to_string()).unwrap_or_default()
}

/// A foundation type with this `data`: one there is, or a new one called `name`.
fn type_like(e: &mut EditCtx, data: TypeData, name: &str, named: bool) -> ElementTypeId {
    let same = |t: &&ElementType| t.data == data && (!named || t.name == name);
    if let Some(t) = e.project().types.values().find(same) {
        return t.id;
    }
    let id = ElementTypeId(e.alloc_id());
    let name = super::steel::free_name(e.project(), name);
    e.add_type(ElementType { id, name, data, info: Default::default(), uid: Default::default() })
}

/// The type of a pad `(width, length, thickness)`, made when the project has none like it.
pub(crate) fn pad_type(
    e: &mut EditCtx,
    (width, length, thickness): (f64, f64, f64),
    taper: Option<PadTaper>,
    name: Option<&str>,
) -> ElementTypeId {
    let material = concrete(e.project());
    // The same sizes are one type wherever the pad is worked out from.
    let tidy = |v: f64| (v * 1e6).round() / 1e6;
    let (width, length, thickness) = (tidy(width), tidy(length), tidy(thickness));
    let taper =
        taper.map(|t| PadTaper { edge: tidy(t.edge), top_width: tidy(t.top_width), top_length: tidy(t.top_length) });
    let data = TypeData::Foundation {
        kind: FoundationKind::Pad,
        width,
        length,
        thickness,
        material,
        haunch: None,
        pile_cap: None,
        taper,
    };
    let cm = |v: f64| cc_views::format::number(v * 100.0, 0);
    let size = format!("{}x{}x{}", cm(width), cm(length), cm(thickness));
    let own = name.filter(|n| !n.trim().is_empty());
    let name = own.map_or_else(|| t!("type-pad", "size" => size), str::to_string);
    type_like(e, data, &name, own.is_some())
}

/// The structural columns of `ids`: their level, their type's outline in plan and their base.
fn columns_of(p: &Project, ids: &[u64]) -> Result<Vec<Under>> {
    let mut out = Vec::new();
    for raw in ids {
        let id = refs::element(p, *raw)?;
        let Some(e) = p.element(id) else { continue };
        let (ElementKind::Column(c), Some(ty)) = (&e.kind, p.element_type(e.type_id)) else {
            return Err(EngineError::invalid(format!("element {raw} is not a column")));
        };
        out.push((id, e.level, c.clone(), cc_geom::column_outline(p, &ty.data, c.position, c.rotation_deg)));
    }
    Ok(out)
}

/// How far the points reach along `u`: from, to.
fn reach<'a>(points: impl Iterator<Item = &'a DVec2>, u: DVec2) -> (f64, f64) {
    points.map(|p| p.dot(u)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)))
}

/// Up to the next 5 cm, as pads are formed.
fn up(v: f64) -> f64 {
    (v / 0.05 - 1e-6).ceil() / 20.0
}

/// The line of several columns: from the first to the second of the two
/// farthest apart, and how far their faces reach along it and across it.
#[derive(Clone, Copy)]
struct Line {
    u: DVec2,
    v: DVec2,
    along: (f64, f64),
    across: (f64, f64),
}

impl Line {
    fn middle(&self) -> DVec2 {
        self.u * ((self.along.0 + self.along.1) / 2.0) + self.v * ((self.across.0 + self.across.1) / 2.0)
    }
}

type Under = (ElementId, LevelId, Column, Vec<DVec2>);

/// The line of `columns`: two or more, that stand at one height.
fn line_of(p: &Project, columns: &[Under]) -> Result<Line> {
    let mut far: Option<(DVec2, DVec2)> = None;
    for (i, a) in columns.iter().enumerate() {
        for b in &columns[i + 1..] {
            let (a, b) = (a.2.position, b.2.position);
            if far.is_none_or(|(p, q)| a.distance(b) > p.distance(q) + 1e-6) {
                far = Some((a, b));
            }
        }
    }
    let Some((a, b)) = far.filter(|(a, b)| a.distance(*b) > 0.05) else {
        return Err(EngineError::invalid("a combined footing goes under two columns or more"));
    };
    let z = |c: &Under| stand(p, c.1, &c.2).1;
    if columns.iter().any(|c| (z(c) - z(&columns[0])).abs() > 0.01) {
        return Err(EngineError::invalid("the columns do not stand at one height"));
    }
    let u = (b - a).normalize();
    let v = u.perp();
    let faces = || columns.iter().flat_map(|c| &c.3);
    Ok(Line { u, v, along: reach(faces(), u), across: reach(faces(), v) })
}

/// Place one footing under two or more columns: a pad along the line of the
/// two farthest apart, past their faces by `margin` (or `width` and `length`
/// as given, centered on them), or with `beam` a strip of that width with a
/// beam along the columns over it, or with `end_width` a trapezoid. Its top is
/// at their base, the beam's too. Its center is that of the columns' outlines: where their loads are not
/// alike it moves with the design. The footings already under those columns
/// alone go away. One undo step; returns its `id` and `type`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CombinedFootingCreate {
    /// Column ids, two or more.
    pub columns: Vec<u64>,
    /// Past the columns' faces, meters, 0 to 10 (default 0.5).
    #[serde(default)]
    pub margin: Option<f64>,
    /// Across the line of the columns, meters.
    #[serde(default)]
    pub width: Option<f64>,
    /// Along it, meters.
    #[serde(default)]
    pub length: Option<f64>,
    /// Depth of the pad, meters, 0.05 to 10 (default 0.5).
    #[serde(default)]
    pub thickness: Option<f64>,
    /// The beam over it: how wide it is and how high it rises over the slab, meters.
    #[serde(default)]
    pub beam: Option<[f64; 2]>,
    /// Its width at the far end, meters: a trapezoid, `width` wide past the
    /// first column and this past the last, for loads that are not alike.
    #[serde(default)]
    pub end_width: Option<f64>,
}

impl Command for CombinedFootingCreate {
    const NAME: &'static str = "combined_footing_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        use super::steel::ranged;
        let (p, geom) = s.project_and_geometry();
        let columns = columns_of(p, &self.columns)?;
        let line = line_of(p, &columns)?;
        let Line { u, v, along, across } = line;
        let level = columns[0].1;
        let z = stand(p, level, &columns[0].2).1;
        let margin = ranged("margin", self.margin.unwrap_or(0.5), 0.0, 10.0)?;
        let thickness = ranged("thickness", self.thickness.unwrap_or(0.5), 0.05, 10.0)?;
        let length = self.length.unwrap_or_else(|| up(along.1 - along.0 + 2.0 * margin));
        let width = self.width.unwrap_or_else(|| up(across.1 - across.0 + 2.0 * margin));
        let (length, width) = (ranged("length", length, 0.1, 100.0)?, ranged("width", width, 0.1, 30.0)?);
        if length < along.1 - along.0 - 1e-6 || width < across.1 - across.0 - 1e-6 {
            return Err(EngineError::invalid("the footing is smaller than the columns on it"));
        }
        let center = line.middle();
        let end_width = self.end_width.map(|w| ranged("end_width", w, 0.1, 30.0)).transpose()?;
        if let Some(end) = end_width {
            if self.beam.is_some() {
                return Err(EngineError::invalid("a trapezoid has no beam over it: give one or the other"));
            }
            // Wide enough where each column stands.
            let half = |q: DVec2| (width + (end - width) * ((q - center).dot(u) / length + 0.5)) / 2.0;
            if columns.iter().flat_map(|c| &c.3).any(|q| (*q - center).dot(v).abs() > half(*q) + 1e-6) {
                return Err(EngineError::invalid("the footing is smaller than the columns on it"));
            }
        }
        let haunch = self.beam.map(|[w, h]| StripHaunch { edge_thickness: thickness, beam_width: w, beam_height: h });
        if haunch.is_some_and(|h| !h.fits(width, thickness)) {
            return Err(EngineError::invalid("the beam must be narrower than the footing, and at most 10 m high"));
        }
        let top = z - p.level_elevation(level);
        let stands: Vec<Stand> = columns.iter().map(|c| stand(p, c.1, &c.2)).collect();
        let old = replaced(p, geom, &stands);
        let (id, type_id) = edit(s, t!("tx-combined-footing"), |e| {
            old.clear(e);
            let (type_id, shape) = match haunch {
                None if end_width.is_some() => {
                    let end = end_width.unwrap_or(width);
                    let cm = |v: f64| cc_views::format::number(v * 100.0, 0);
                    let size = format!("{}/{}x{}x{}", cm(width), cm(end), cm(length), cm(thickness));
                    let data = TypeData::Foundation {
                        kind: FoundationKind::Slab,
                        width,
                        length,
                        thickness,
                        material: concrete(e.project()),
                        haunch: None,
                        pile_cap: None,
                        taper: None,
                    };
                    let ty = type_like(e, data, &t!("type-combined-footing", "size" => size), true);
                    let at = |side: f64, w: f64| center + u * (side * length / 2.0) + v * (w / 2.0);
                    let boundary = vec![at(-1.0, -width), at(1.0, -end), at(1.0, end), at(-1.0, width)];
                    (ty, FoundationShape::Slab { boundary })
                }
                None => {
                    // The pad's width along the line, as its rotation has it.
                    let ty = pad_type(e, (length, width, thickness), None, None);
                    (ty, FoundationShape::Pad { position: center, rotation_deg: u.to_angle().to_degrees() })
                }
                Some(h) => {
                    let cm = |v: f64| cc_views::format::number(v * 100.0, 0);
                    let size = format!("{}x{} + {}x{}", cm(width), cm(thickness), cm(h.beam_width), cm(h.beam_height));
                    let data = TypeData::Foundation {
                        kind: FoundationKind::Strip,
                        width,
                        length: 1.0,
                        thickness,
                        material: concrete(e.project()),
                        haunch: Some(h),
                        pile_cap: None,
                        taper: None,
                    };
                    let ty = type_like(e, data, &t!("type-combined-footing", "size" => size), false);
                    let half = u * (length / 2.0);
                    (ty, FoundationShape::Strip { start: center - half, end: center + half, bulge: 0.0 })
                }
            };
            let id = add_element(e, level, type_id, ElementKind::Foundation(Foundation::new(shape, top)));
            old.join(e, id, None, &[]);
            Ok((id, type_id))
        })?;
        Ok(json!({"id": id.0, "type": type_id.0, "length": length, "width": width, "removed": ids_json(&old.gone)}))
    }
}

/// Where a column stands: its place in plan and the elevation of its base.
pub(crate) type Stand = (DVec2, f64);

pub(crate) fn stand(p: &Project, level: LevelId, c: &Column) -> Stand {
    (c.position, p.level_elevation(level) + c.base_offset)
}

/// Whether the foundation `id` is under a column that stands `at`: a pad, a
/// strip, a slab or a pile cap whose top is where the column's base is.
fn carries(geom: &ModelGeometry, id: ElementId, at: Stand) -> bool {
    geom.foundations.get(&id).is_some_and(|g| {
        (g.z_range.1 - at.1).abs() < 0.05
            && cc_geom::polygon::contains(&g.footprint, at.0)
            && !g.holes.iter().any(|h| cc_geom::polygon::contains(h, at.0))
    })
}

/// What carries a column that stands `at`, if anything does. A grade beam or
/// a wall's strip that goes by under it does not: only one with a beam over it.
pub(crate) fn carrier(p: &Project, geom: &ModelGeometry, at: Stand) -> Option<ElementId> {
    let goes_by = |id: ElementId| {
        let Some(e) = p.element(id) else { return true };
        let strip = matches!(&e.kind, ElementKind::Foundation(f) if matches!(f.shape, FoundationShape::Strip { .. }));
        strip && !is_footing(p, e, 2)
    };
    geom.foundations.keys().copied().find(|id| carries(geom, *id, at) && !goes_by(*id))
}

/// Whether a foundation is one made for the columns on it, not for a wall or
/// for all that stands there: a pad, a pile cap, a strip with a beam over it
/// under two columns or more, or a trapezoid.
fn is_footing(p: &Project, e: &cc_core::Element, columns: usize) -> bool {
    let ElementKind::Foundation(f) = &e.kind else { return false };
    let Some(TypeData::Foundation { width, length, haunch, .. }) = p.element_type(e.type_id).map(|t| &t.data) else {
        return false;
    };
    match &f.shape {
        FoundationShape::Pad { .. } => true,
        FoundationShape::Strip { .. } => columns > 1 && haunch.is_some_and(|h| h.beam_height > 0.0),
        FoundationShape::Slab { boundary } => match &boundary[..] {
            // As a combined footing writes it.
            [a, b, c, d] => {
                let long = ((*b + *c) / 2.0).distance((*a + *d) / 2.0);
                (a.distance(*d) - width).abs() < 1e-6 && (long - length).abs() < 1e-6
            }
            _ => false,
        },
    }
}

/// What new footings under some columns take the place of.
#[derive(Default)]
struct Replaced {
    /// The footings under those columns and under no other, and the strap
    /// beams that start in them.
    gone: Vec<ElementId>,
    /// The strap beams that end in one of them, and where: they go on to the new one.
    kept: Vec<(ElementId, DVec2)>,
}

fn replaced(p: &Project, geom: &ModelGeometry, places: &[Stand]) -> Replaced {
    let same = |a: &Stand, b: &Stand| a.0.distance(b.0) < SAME && (a.1 - b.1).abs() < 0.05;
    let others: Vec<Stand> = p
        .elements
        .values()
        .filter_map(|e| match &e.kind {
            ElementKind::Column(c) => Some(stand(p, e.level, c)),
            _ => None,
        })
        .filter(|q| !places.iter().any(|r| same(q, r)))
        .collect();
    let mut out = Replaced::default();
    for e in p.elements.values() {
        let on = places.iter().filter(|q| carries(geom, e.id, **q)).count();
        if on == 0 || !is_footing(p, e, on) || others.iter().any(|q| carries(geom, e.id, *q)) {
            continue;
        }
        out.gone.push(e.id);
        let Some(g) = geom.foundations.get(&e.id) else { continue };
        for id in p.joined_with(e.id) {
            // A strap beam runs from column to column, framed into neither.
            let Some(ElementKind::Beam(b)) = p.element(id).map(|e| &e.kind) else { continue };
            if b.join_start || b.join_end {
                continue;
            }
            // Just inside: it may start on the very side of the footing.
            let start = b.start + (b.end - b.start).normalize_or_zero() * 0.05;
            if cc_geom::polygon::contains(&g.footprint, start) {
                out.gone.push(id);
            } else {
                out.kept.push((id, b.end));
            }
        }
    }
    out.gone.sort();
    out.gone.dedup();
    let gone = out.gone.clone();
    out.kept.retain(|(id, _)| !gone.contains(id));
    out
}

impl Replaced {
    fn clear(&self, e: &mut EditCtx) {
        self.gone.iter().for_each(|id| e.remove_element(*id));
    }

    /// Join the beams that stay to the new footing `id` under the column at
    /// `place`, or under all of them: each beam comes to the nearest of `all`.
    fn join(&self, e: &mut EditCtx, id: ElementId, place: Option<DVec2>, all: &[DVec2]) {
        for (beam, end) in &self.kept {
            let nearest = all.iter().min_by(|a, b| a.distance(*end).total_cmp(&b.distance(*end)));
            if place.is_none() || place.as_ref() == nearest {
                e.set_joined(id, *beam, true);
            }
        }
    }
}

/// Place one pile cap under two or more columns, in the middle of them and
/// turned along the two farthest apart, its top at their base and its piles
/// made with it. It is refused when a column is not wholly on it. The
/// footings already under those columns alone go away. One undo step;
/// returns its `id` and its `piles`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SharedPileCapCreate {
    /// Column ids, two or more.
    pub columns: Vec<u64>,
    /// Pile cap type id or name (default: the first pile cap type).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
}

impl Command for SharedPileCapCreate {
    const NAME: &'static str = "shared_pile_cap_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (p, geom) = s.project_and_geometry();
        let Some(type_id) = super::piles::cap_type(p, self.type_ref.as_ref())? else {
            return Err(EngineError::rejected("the project has no pile cap type"));
        };
        let columns = columns_of(p, &self.columns)?;
        let line = line_of(p, &columns)?;
        let center = line.middle();
        let outline = p.element_type(type_id).and_then(|t| cc_core::pile::cap_of_type(&t.data)).map(|c| c.0.outline());
        let on = |q: &DVec2| {
            let q = DVec2::new((*q - center).dot(line.u), (*q - center).dot(line.v));
            match &outline {
                Some(CapOutline::Polygon(ring)) => {
                    ring.iter().zip(ring.iter().cycle().skip(1)).all(|(a, b)| (*b - *a).perp_dot(q - *a) > -1e-6)
                }
                Some(CapOutline::Disk { radius }) => q.length() <= radius + 1e-6,
                Some(CapOutline::Ring { inner, outer }) => (inner - 1e-6..=outer + 1e-6).contains(&q.length()),
                None => false,
            }
        };
        if !columns.iter().flat_map(|c| &c.3).all(on) {
            return Err(EngineError::invalid("the cap does not reach all the columns: more piles, or farther apart"));
        }
        let (level, base) = (columns[0].1, columns[0].2.base_offset);
        let stands: Vec<Stand> = columns.iter().map(|c| stand(p, c.1, &c.2)).collect();
        let old = replaced(p, geom, &stands);
        let turn = line.u.to_angle().to_degrees();
        let id = edit(s, t!("tx-create-pile-cap"), |e| {
            old.clear(e);
            let shape = FoundationShape::Pad { position: center, rotation_deg: turn };
            let id = add_element(e, level, type_id, ElementKind::Foundation(Foundation::new(shape, base)));
            old.join(e, id, None, &[]);
            Ok(id)
        })?;
        let piles: Vec<ElementId> = s.project().piles_of(id).map(|(e, _)| e.id).collect();
        Ok(json!({"id": id.0, "piles": ids_json(&piles), "removed": ids_json(&old.gone)}))
    }
}

/// Place a pad under each column that goes a different way past each of its
/// faces: an eccentric footing, as at the boundary of a lot or beside
/// another building. Flat, or with `edge` a truncated pyramid whose flat top
/// is round the column. Its top is at the column's base; the footings already
/// under those columns alone go away. One undo step; returns their `created` ids
/// and `types`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EccentricFootingCreate {
    /// Column ids.
    pub columns: Vec<u64>,
    /// How far it goes past the column's faces in plan: to the left, to the
    /// right, down and up, meters, 0 to 30. Of a column that is turned, along
    /// its own sides nearest to those.
    pub past: [f64; 4],
    /// Depth at the column, meters, 0.05 to 10 (default 0.5).
    #[serde(default)]
    pub thickness: Option<f64>,
    /// Height of its straight sides (default: a flat pad).
    #[serde(default)]
    pub edge: Option<f64>,
    /// With `edge`, how far the flat at the top goes past the column, at
    /// most to the pad's sides, meters (default 0.03).
    #[serde(default)]
    pub lip: Option<f64>,
}

impl Command for EccentricFootingCreate {
    const NAME: &'static str = "eccentric_footing_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        use super::steel::ranged;
        let (p, geom) = s.project_and_geometry();
        let columns = columns_of(p, &self.columns)?;
        if columns.is_empty() {
            return Err(EngineError::invalid("give at least one column"));
        }
        for v in self.past {
            ranged("past", v, 0.0, 30.0)?;
        }
        let [left, right, down, up] = self.past;
        let thickness = ranged("thickness", self.thickness.unwrap_or(0.5), 0.05, 10.0)?;
        let lip = ranged("lip", self.lip.unwrap_or(0.03), 0.0, 5.0)?;
        let mut todo = Vec::new();
        for (_, level, c, ring) in &columns {
            // Its own axes, turned by quarters to those of the plan.
            let turn = (c.rotation_deg + 45.0).rem_euclid(90.0) - 45.0;
            let u = DVec2::from_angle(turn.to_radians());
            let v = u.perp();
            let (x, y) = (reach(ring.iter(), u), reach(ring.iter(), v));
            let (px, py) = ((x.0 - left, x.1 + right), (y.0 - down, y.1 + up));
            let size = (px.1 - px.0, py.1 - py.0, thickness);
            let middle = |a: (f64, f64)| (a.0 + a.1) / 2.0;
            let center = u * middle(px) + v * middle(py);
            let (mut taper, mut flat) = (None, DVec2::ZERO);
            if let Some(edge) = self.edge {
                let fx = ((x.0 - lip).max(px.0), (x.1 + lip).min(px.1));
                let fy = ((y.0 - lip).max(py.0), (y.1 + lip).min(py.1));
                let t = PadTaper { edge, top_width: fx.1 - fx.0, top_length: fy.1 - fy.0 };
                if !t.fits(size.0, size.1, thickness) {
                    return Err(EngineError::invalid("the straight sides must be lower than the pad"));
                }
                (taper, flat) = (Some(t), DVec2::new(middle(fx) - middle(px), middle(fy) - middle(py)));
            }
            let shape = FoundationShape::Pad { position: center, rotation_deg: turn };
            let pad = Foundation { flat, ..Foundation::new(shape, c.base_offset) };
            todo.push((*level, size, taper, pad, c.position));
        }
        let stands: Vec<Stand> = columns.iter().map(|c| stand(p, c.1, &c.2)).collect();
        let old = replaced(p, geom, &stands);
        let places: Vec<DVec2> = stands.iter().map(|q| q.0).collect();
        let (made, types) = edit(s, t!("tx-eccentric-footing"), |e| {
            old.clear(e);
            let (mut made, mut types) = (Vec::new(), Vec::new());
            for (level, size, taper, f, under) in todo {
                let ty = pad_type(e, size, taper, None);
                if !types.contains(&ty.0) {
                    types.push(ty.0);
                }
                let id = add_element(e, level, ty, ElementKind::Foundation(f));
                old.join(e, id, Some(under), &places);
                made.push(id);
            }
            Ok((made, types))
        })?;
        Ok(json!({"created": ids_json(&made), "types": types, "removed": ids_json(&old.gone)}))
    }
}

/// Place the footing of a column at the boundary of the lot: a pad that
/// starts at the boundary, on the far side of the `column` from the inner
/// column `to`, and the strap beam from one to the other that keeps it from
/// turning. The boundary is `gap` past the column's face. With `also`, a
/// second inner column square to the first, it is the footing of a corner of
/// the lot: the pad starts at both boundaries and a strap beam goes to each.
/// The pad and the beams have their tops at the column's base. Under an inner
/// column goes a pad when it has none (`inner`: false leaves it). The beams
/// are cut by the pads, so their concrete counts once. One undo step;
/// returns the `pad`, the `beam` and the `inner` pad, and all `beams` and
/// `inners`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrapFootingCreate {
    /// The column at the boundary.
    pub column: u64,
    /// The inner column the strap beam goes to.
    pub to: u64,
    /// At a corner of the lot, the inner column the other strap beam goes to.
    #[serde(default)]
    pub also: Option<u64>,
    /// From the boundary to the column's face, meters, 0 to 2 (default 0.025).
    #[serde(default)]
    pub gap: Option<f64>,
    /// Of the pad, from the boundary in, meters (default 1).
    #[serde(default)]
    pub width: Option<f64>,
    /// Of the pad, along the boundary, meters (default 2); at a corner, from the other boundary in.
    #[serde(default)]
    pub length: Option<f64>,
    /// Of the pad, meters (default 0.6).
    #[serde(default)]
    pub thickness: Option<f64>,
    /// Width of the strap beam, meters (default: the column's, across it).
    #[serde(default)]
    pub beam_width: Option<f64>,
    /// Its depth, meters (default: the pad's).
    #[serde(default)]
    pub beam_height: Option<f64>,
    /// Its depth at the inner column, meters (default: the same).
    #[serde(default)]
    pub beam_end: Option<f64>,
    /// A pad under the inner column when it has none (default true).
    #[serde(default)]
    pub inner: Option<bool>,
}

impl Command for StrapFootingCreate {
    const NAME: &'static str = "strap_footing_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        use super::steel::{ranged, whole};
        let (p, geom) = s.project_and_geometry();
        let ids: Vec<u64> = [self.column, self.to].into_iter().chain(self.also).collect();
        let all = columns_of(p, &ids)?;
        let [(_, level, c, ring), inner @ ..] = &all[..] else {
            return Err(EngineError::invalid("give two columns"));
        };
        if inner.iter().any(|i| i.2.position.distance(c.position) < 0.5) {
            return Err(EngineError::invalid("the two columns are too near"));
        }
        let away: Vec<DVec2> = inner.iter().map(|i| (c.position - i.2.position).normalize()).collect();
        let u = away[0];
        // Along the boundary; at a corner, to the other one.
        let v = match away.get(1) {
            Some(w) if w.dot(u).abs() > 0.26 => {
                return Err(EngineError::invalid("the inner columns of a corner lie square to one another"));
            }
            Some(w) => u.perp() * w.dot(u.perp()).signum(),
            None => u.perp(),
        };
        let level = *level;
        let gap = ranged("gap", self.gap.unwrap_or(0.025), 0.0, 2.0)?;
        let width = ranged("width", self.width.unwrap_or(1.0), 0.1, 30.0)?;
        let length = ranged("length", self.length.unwrap_or(2.0), 0.1, 30.0)?;
        let thickness = ranged("thickness", self.thickness.unwrap_or(0.6), 0.05, 10.0)?;
        let (face, side) = (reach(ring.iter(), u), reach(ring.iter(), v));
        let wide = |w: DVec2| {
            let across = reach(ring.iter(), w.perp());
            ranged("beam_width", self.beam_width.unwrap_or(across.1 - across.0), 0.05, 5.0)
        };
        let widths = away.iter().map(|w| wide(*w)).collect::<Result<Vec<f64>>>()?;
        let beam_height = ranged("beam_height", self.beam_height.unwrap_or(thickness), 0.05, 10.0)?;
        let beam_end = ranged("beam_end", self.beam_end.unwrap_or(beam_height), 0.05, 10.0)?;
        let corner = away.len() > 1;
        if width < face.1 - face.0 + gap || (corner && length < side.1 - side.0 + gap) {
            return Err(EngineError::invalid("the pad does not reach past the column"));
        }
        // On the strap beam's line, or from the other boundary in.
        let along = if corner { side.1 + gap - length / 2.0 } else { c.position.dot(v) };
        let center = u * (face.1 + gap - width / 2.0) + v * along;
        let old = replaced(p, geom, &[stand(p, level, c)]);
        let level_z = p.level_elevation(level);
        let z = level_z + c.base_offset;
        let start = c.position;
        // Each inner column: its beam's start at the boundary, where it ends and its width.
        let straps: Vec<_> = inner
            .iter()
            .zip(&away)
            .zip(&widths)
            .map(|(((_, l, i, _), w), wide)| {
                let from = start + *w * (reach(ring.iter(), *w).1 - start.dot(*w));
                // At a corner, inside the boundary it runs along.
                let (out, limit) = if w.dot(u).abs() > 0.7 { (v, side.1 + gap) } else { (u, face.1 + gap) };
                let over = if corner { (start.dot(out) + *wide / 2.0 - limit).max(0.0) } else { 0.0 };
                let (from, to) = (from - out * over, i.position - out * over);
                // The beam comes to what is there, whatever it is.
                let there = carrier(p, geom, stand(p, *l, i)).filter(|id| !old.gone.contains(id));
                let wants = self.inner.unwrap_or(true) && there.is_none();
                (*l, i.base_offset, p.level_elevation(*l) + i.base_offset, from, to, i.position, there, wants)
            })
            .collect();
        let base = c.base_offset;
        let title = if corner { t!("tx-corner-footing") } else { t!("tx-strap-footing") };
        whole(s, title.clone(), |s| {
            // The beams: rectangular types of their sizes.
            let like = s.project().types_of(Category::Beam).find(|t| {
                matches!(&t.data, TypeData::Beam { shape: cc_core::SectionShape::Solid, .. })
                    && s.project().structural_material(&t.data) == Some(cc_core::StructuralMaterial::Concrete)
            });
            let Some(like) = like.map(|t| t.id) else {
                return Err(EngineError::rejected("the project has no concrete beam type"));
            };
            let mut types = Vec::new();
            for w in &widths {
                types.push(super::slabs::beam_of(s, like, *w, beam_height, "type-strap-beam")?);
            }
            let (pad, beams, inners) = edit(s, title, |e| {
                old.clear(e);
                let ty = pad_type(e, (width, length, thickness), None, None);
                let turn = u.to_angle().to_degrees();
                let pad = |at: DVec2, top: f64| {
                    let shape = FoundationShape::Pad { position: at, rotation_deg: turn };
                    ElementKind::Foundation(Foundation::new(shape, top))
                };
                let outer = add_element(e, level, ty, pad(center, base));
                old.join(e, outer, None, &[]);
                let (mut beams, mut inners) = (Vec::new(), Vec::new());
                for ((l, offset, end_z, from, to, under, there, wants), beam_type) in straps.into_iter().zip(types) {
                    let other = wants.then(|| {
                        // A square one as large, turned with it.
                        let side = up((width * length).sqrt());
                        let ty = pad_type(e, (side, side, thickness), None, None);
                        add_element(e, l, ty, pad(under, offset))
                    });
                    // From the boundary, so the beam holds the whole pad.
                    let mut b = Beam::new(from, to, z - level_z);
                    (b.join_start, b.join_end) = (false, false);
                    if (end_z - z).abs() > 1e-6 {
                        b.end_offset = Some(end_z - level_z);
                    }
                    if (beam_end - beam_height).abs() > 1e-6 {
                        b.depths = Some(BeamDepths { start: beam_height, end: beam_end, ..Default::default() });
                    }
                    let beam = add_element(e, level, beam_type, ElementKind::Beam(b));
                    // What two beams share under a shallower pad is of the first.
                    for id in std::iter::once(outer).chain(other).chain(there).chain(beams.first().copied()) {
                        e.set_joined(id, beam, true);
                    }
                    beams.push(beam);
                    inners.push(other);
                }
                Ok((outer, beams, inners))
            })?;
            let first = |v: &[Option<ElementId>]| v.first().copied().flatten().map(|i| i.0);
            let some: Vec<ElementId> = inners.iter().flatten().copied().collect();
            Ok(json!({"pad": pad.0, "beam": beams[0].0, "inner": first(&inners), "beams": ids_json(&beams),
                "inners": ids_json(&some), "removed": ids_json(&old.gone)}))
        })
    }
}

/// The foundations of the project, or of a level (`foundations`: `id`,
/// `mark`, `type`, `kind`, `width`, `length`, `depth`, the elevations of their `top` and
/// `bottom`, `volume`, and of a pile its `size` and `bell`), their whole
/// `volume`, and the `tables` their plan prints.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct FoundationList {
    /// Level id or name (default: the whole project).
    #[serde(default)]
    pub level: Option<Ref>,
}

impl Command for FoundationList {
    const NAME: &'static str = "foundation_list";
    const KIND: CommandKind = CommandKind::Query;
    fn run(self, s: &mut Session) -> Result<Value> {
        let level = self.level.as_ref().map(|l| refs::level(s.project(), l)).transpose()?;
        let (p, geom) = s.project_and_geometry();
        let all = cc_views::formwork::foundations(p, level);
        let mut total = 0.0;
        let rows: Vec<Value> = all
            .iter()
            .filter_map(|e| {
                let ty = p.element_type(e.type_id)?;
                let volume = geom.volume(e.id);
                total += volume;
                let mut out = json!({"id": e.id.0, "mark": e.mark, "type": e.type_id.0, "volume": volume});
                match &ty.data {
                    TypeData::Foundation { kind, width, length, .. } => {
                        let g = geom.foundations.get(&e.id)?;
                        let length = g.strip.as_ref().map_or(*length, |b| b.cut_length());
                        let code = match kind {
                            FoundationKind::Pad => "pad",
                            FoundationKind::Strip => "strip",
                            FoundationKind::Slab => "slab",
                            FoundationKind::PileCap => "pile_cap",
                        };
                        (out["kind"], out["width"], out["length"]) = (json!(code), json!(width), json!(length));
                        out["depth"] = json!(ty.data.foundation_depth());
                        (out["bottom"], out["top"]) = (json!(g.z_range.0), json!(g.z_range.1));
                    }
                    TypeData::Pile { section, bell, .. } => {
                        let g = geom.piles.get(&e.id)?;
                        out["kind"] = json!("pile");
                        (out["size"], out["depth"]) = (json!(section.size()), json!(g.length()));
                        (out["bottom"], out["top"]) = (json!(g.z_range.0), json!(g.z_range.1));
                        out["bell"] = json!(bell.map(|b| b.diameter));
                    }
                    _ => return None,
                }
                Some(out)
            })
            .collect();
        let tables = cc_views::formwork::foundation_tables(p, geom, &all, &|k| crate::i18n::tr(k));
        Ok(json!({"foundations": rows, "volume": total, "tables": super::slabs::tables_json(&tables)}))
    }
}
