//! The steel structure as a whole: its lists and its drawings (see
//! `cc_views::steel`), and the platforms, pipe racks and ladders that go
//! with it, made of ordinary columns, beams, floors and railings.

use super::devices::ensure_material;
use super::structure_material::type_or_row;
use super::{add_element, edit, ids_json};
use crate::error::{EngineError, Result};
use crate::refs::{self, Point, Ref, finite, point};
use crate::registry::{Command, CommandKind};
use crate::session::Session;
use crate::t;
use cc_core::StructureDrawing;
use cc_core::connection::{ConnectionKind, JointForces};
use cc_core::{
    Beam, Category, Column, ElementId, ElementKind, ElementType, ElementTypeId, Floor, Layer, LayerFunction, LevelId,
    MaterialClass, Project, Railing, RailingTubes, StairBuild, StairConstruction, StairRules, Stringers, TreadRule,
    TypeData, View, ViewId, ViewKind, Viewport, WallTop,
};
use cc_geom::ModelGeometry;
use cc_views::steel;
use glam::DVec2;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn label(key: &str) -> String {
    crate::i18n::tr(key)
}

fn detail_name(mark: &str) -> String {
    t!("default-joint-name", "mark" => mark).trim().to_string()
}

/// The detail of a connection: its name and what it draws.
pub(crate) fn joint_detail(p: &Project, geom: &ModelGeometry, id: ElementId) -> (String, StructureDrawing) {
    let mark = steel::marks(p, geom, &label).get(&id).cloned().unwrap_or_default();
    (detail_name(&mark), StructureDrawing::Joint { connection: id, mark })
}

/// What the steel structure is made of: `members` (each steel column and
/// beam: `profile`, `material`, `length` as cut, `mass_per_meter`, `mass`, and
/// its `section`: depth `d`, width `b`, web `tw` and flanges `tf`, 0 without),
/// `joints` (each connection that built something: its `mark`, shared by
/// those alike, its `kind` and `member`), `plates` and `bolts` (those alike
/// together), other `pieces` of metal (stairs, railings, ladders, decks),
/// and the `mass` of each and of all, kilograms, with the plan area of the
/// `floors` and what the steel buildings cover (`covered`). What is
/// demolished is left out, and so is what stood there already (`existing`,
/// kilograms). `idle` are the connections that build nothing: their `id`,
/// `member`, `end`, `kind` and `why`. `tables` has the same as the
/// lists print it: a `title`, `headers`, `rows` and `totals` each.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SteelList {}

impl Command for SteelList {
    const NAME: &'static str = "steel_list";
    const KIND: CommandKind = CommandKind::Query;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (p, geom) = s.project_and_geometry();
        let t = steel::takeoff(p, geom, &label);
        let marks = steel::marks(p, geom, &label);
        let members: Vec<Value> = t
            .members
            .iter()
            .map(|m| {
                json!({
                    "id": m.element.0, "category": crate::category_name(m.category), "mark": m.mark,
                    "profile": m.profile, "material": m.material, "length": m.length,
                    "mass_per_meter": m.mass_per_meter, "mass": m.mass(),
                    "section": {
                        "d": m.size.y, "b": m.size.x,
                        "tw": m.web.map_or(0.0, |w| w.tw), "tf": m.web.map_or(0.0, |w| w.tf),
                    },
                })
            })
            .collect();
        let joints: Vec<Value> = t
            .joints
            .iter()
            .filter_map(|id| geom.connections.get(id))
            .map(|g| {
                json!({
                    "id": g.element.0, "mark": marks.get(&g.element),
                    "kind": g.kind.code(), "member": g.member.0, "end": g.end.code(), "mass": g.plate_mass(),
                    "bolts": g.bolt_count(),
                })
            })
            .collect();
        let idle: Vec<Value> = t
            .idle
            .iter()
            .filter_map(|(id, why)| geom.connections.get(id).map(|g| (g, why)))
            .map(|(g, why)| {
                json!({
                    "id": g.element.0, "member": g.member.0, "end": g.end.code(), "kind": g.kind.code(),
                    "why": why.code(),
                })
            })
            .collect();
        let plates = steel::plate_rows(p, geom, &t.joints);
        let bolts = steel::bolt_rows(p, geom, &t.joints);
        let weight: f64 = plates.iter().map(|r| r.mass * r.count as f64).sum();
        let whole: f64 = t.members.iter().map(steel::Member::mass).sum();
        let rest: f64 = t.pieces.iter().map(|q| q.mass).sum();
        let tables: Vec<Value> = steel::material_tables(p, geom, &label)
            .iter()
            .map(|(title, t)| {
                let rows: Vec<Vec<String>> =
                    t.rows.iter().map(|r| r.cells.iter().map(|c| c.raw().to_string()).collect()).collect();
                json!({
                    "title": label(title), "headers": t.header_texts(&label), "rows": rows, "totals": t.totals,
                    "elements": t.rows.iter().map(|r| r.element.0).collect::<Vec<_>>(),
                })
            })
            .collect();
        Ok(json!({
            "members": members,
            "joints": joints,
            "plates": plates.iter().map(|r| json!({
                "part": r.part.code(), "thickness": r.sizes.0, "width": r.sizes.1, "length": r.sizes.2,
                "shaped": r.shaped, "steel": r.steel, "count": r.count, "mass": r.mass,
            })).collect::<Vec<_>>(),
            "bolts": bolts.iter().map(|r| json!({
                "anchor": r.anchor, "diameter": r.diameter, "grade": r.grade, "grip": r.grip, "length": r.length,
                "count": r.count, "nuts": r.nuts, "washers": r.washers,
            })).collect::<Vec<_>>(),
            "pieces": t.pieces.iter().map(|q| json!({
                "id": q.element.0, "category": crate::category_name(q.category), "name": q.name,
                "material": q.material, "mass": q.mass,
            })).collect::<Vec<_>>(),
            "mass": {"members": whole, "plates": weight, "pieces": rest, "total": whole + weight + rest},
            "floors": t.floors,
            "covered": t.covered,
            "existing": t.existing,
            "idle": idle,
            "tables": tables,
        }))
    }
}

/// What was found of the strength of a connection.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointFound {
    pub id: u64,
    /// The design forces it was checked with, kN and kN·m.
    pub n: f64,
    pub v: f64,
    pub m: f64,
    /// Whether it takes them.
    pub passes: bool,
}

/// Say of connections, by the program that worked out their strength, the
/// forces they were checked with and whether they take them: their drawings
/// show the forces and no longer say that they are not checked, until their
/// sizes, their steel or the profiles they join change. Returns how many `changed`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionsChecked {
    pub joints: Vec<JointFound>,
}

impl Command for ConnectionsChecked {
    const NAME: &'static str = "connections_checked";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let (p, geom) = s.project_and_geometry();
        let mut new = Vec::new();
        for j in &self.joints {
            let id = ElementId(j.id);
            let Some(ElementKind::Connection(c)) = p.element(id).map(|e| &e.kind) else {
                return Err(EngineError::invalid(format!("{} is not a connection", j.id)));
            };
            let mut c = c.clone();
            let tenth = |v: f64| (v * 10.0).round() / 10.0;
            c.spec.forces = Some(JointForces { n: tenth(j.n), v: tenth(j.v), m: tenth(j.m) });
            c.spec.checked = if j.passes { c.print(&steel::joined_profiles(p, geom, id, &c)) } else { String::new() };
            c.spec.check().map_err(EngineError::invalid)?;
            if p.element(id).is_some_and(|e| !matches!(&e.kind, ElementKind::Connection(o) if o.spec == c.spec)) {
                new.push((id, c));
            }
        }
        let changed = new.len();
        if changed > 0 {
            edit(s, t!("tx-steel-drawings"), |e| {
                for (id, c) in new {
                    if let Some(e) = e.element_mut(id) {
                        e.kind = ElementKind::Connection(c);
                    }
                }
                Ok(())
            })?;
        }
        Ok(json!({"changed": changed}))
    }
}

/// Make the drawings of the steel structure that are missing: a detail
/// (1:10) of each connection unlike the others, the plan of the base plates
/// of each level that has them, and the lists of materials; and place them
/// on new sheets, as many as they need, each at a scale that lets it on one.
/// The drawings follow the model. The connections keep the marks they get
/// here (`mark`) until their sizes change, and the detail of a mark that is
/// no more is given to another. One undo step; returns the new `views` and `sheets`.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SteelDrawingsCreate {
    /// Which: `joints`, `bases`, `list` (default: all).
    #[serde(default)]
    pub what: Vec<String>,
    /// Place them on new sheets (default true).
    #[serde(default)]
    pub sheets: Option<bool>,
    /// The paper of the sheets (default: that of the last sheet created).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<super::sheets::SizeArg>,
}

/// The paper between a sheet's drawings and round them, and what its title block takes, mm.
const GAP: f64 = 12.0;
const EDGE: f64 = 16.0;
const BLOCK: DVec2 = DVec2::new(182.0, 56.0);
/// The scales of a detail and of the plan of the bases, the largest first.
const DETAIL_SCALES: [u32; 5] = [10, 15, 20, 25, 50];
const PLAN_SCALES: [u32; 7] = [50, 75, 100, 125, 150, 200, 250];

impl Command for SteelDrawingsCreate {
    const NAME: &'static str = "steel_drawings_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        for w in &self.what {
            if !["joints", "bases", "list"].contains(&w.as_str()) {
                return Err(EngineError::invalid(format!("unknown drawing '{w}' (joints, bases, list)")));
            }
        }
        let wants = |k: &str| self.what.is_empty() || self.what.iter().any(|w| w == k);
        let depth = s.doc.undo_depth();
        let (p, geom) = s.project_and_geometry();
        let marks = steel::marks(p, geom, &label);
        let drawn: Vec<(ViewId, StructureDrawing)> = p
            .views
            .values()
            .filter_map(|v| match &v.kind {
                ViewKind::Drafting { structure: Some(steel) } => Some((v.id, steel.clone())),
                _ => None,
            })
            .collect();
        let has = |what: &StructureDrawing| drawn.iter().any(|(_, d)| d == what);
        let mut new: Vec<(String, u32, StructureDrawing)> = Vec::new();
        // Details whose mark no connection has any more, given to others.
        let mut again: Vec<(ViewId, String, StructureDrawing)> = Vec::new();
        if wants("bases") {
            let mut levels: Vec<LevelId> = geom
                .connections
                .values()
                .filter(|g| g.kind == ConnectionKind::BasePlate && marks.contains_key(&g.element))
                .filter_map(|g| p.element(g.member).map(|m| m.level))
                .collect();
            levels.sort_unstable();
            levels.dedup();
            for level in levels {
                let what = StructureDrawing::Bases { level };
                if !has(&what) {
                    new.push((t!("default-bases-name", "level" => p.level_name(level)), PLAN_SCALES[0], what));
                }
            }
        }
        let mut named: Vec<(ElementId, String)> = Vec::new();
        if wants("joints") {
            let own = |id: &ElementId| p.element(*id).map(|e| e.mark.as_str()).unwrap_or_default();
            named = marks.iter().filter(|(id, m)| own(id) != m.as_str()).map(|(id, m)| (*id, m.clone())).collect();
            let mut done: Vec<String> = Vec::new();
            let mut free: Vec<ViewId> = Vec::new();
            for (view, d) in &drawn {
                let StructureDrawing::Joint { connection, mark } = d else { continue };
                let mark =
                    if mark.is_empty() { marks.get(connection).cloned().unwrap_or_default() } else { mark.clone() };
                if marks.values().any(|m| *m == mark) {
                    done.push(mark);
                } else {
                    free.push(*view);
                }
            }
            free.reverse();
            let mut each: Vec<(&String, ElementId)> = marks.iter().map(|(id, m)| (m, *id)).collect();
            each.sort_by(|a, b| cc_core::natural_cmp(a.0, b.0).then(a.1.cmp(&b.1)));
            for (mark, id) in each {
                if done.contains(mark) {
                    continue;
                }
                done.push(mark.clone());
                let what = StructureDrawing::Joint { connection: id, mark: mark.clone() };
                match free.pop() {
                    Some(view) => again.push((view, detail_name(mark), what)),
                    None => new.push((detail_name(mark), DETAIL_SCALES[0], what)),
                }
            }
        }
        let some = !steel::takeoff(p, geom, &label).members.is_empty();
        if wants("list") && some && !has(&StructureDrawing::Materials {}) {
            new.push((t!("default-steel-list-name"), 1, StructureDrawing::Materials {}));
        }
        if new.is_empty() && again.is_empty() && named.is_empty() {
            return Ok(json!({"views": [], "sheets": []}));
        }
        let views: Vec<ViewId> = edit(s, t!("tx-steel-drawings"), |e| {
            for (id, mark) in named {
                if let Some(e) = e.element_mut(id) {
                    e.mark = mark;
                }
            }
            for (id, name, what) in again {
                if let Some(v) = e.view_mut(id) {
                    (v.name, v.kind) = (name, ViewKind::Drafting { structure: Some(what) });
                }
            }
            Ok(new
                .into_iter()
                .map(|(name, scale, steel)| {
                    let id = ViewId(e.alloc_id());
                    e.add_view(View::new(id, name, scale, ViewKind::Drafting { structure: Some(steel) }))
                })
                .collect())
        })?;
        let wanted = self.sheets.unwrap_or(true) && !views.is_empty();
        let result = if wanted { place(s, &views, self.size.as_ref()) } else { Ok(Vec::new()) };
        match result {
            Ok(sheets) => {
                s.doc.squash_since(depth, t!("tx-steel-drawings"));
                let ids = |v: &[ViewId]| v.iter().map(|v| v.0).collect::<Vec<_>>();
                Ok(json!({"views": ids(&views), "sheets": ids(&sheets)}))
            }
            Err(e) => {
                s.undo_to(depth);
                Err(e)
            }
        }
    }
}

/// Whether a drawing as large as `b` goes on `paper` with its top left at `x` and `top`,
/// clear of the title block in the bottom right corner.
fn fits(b: DVec2, (x, top): (f64, f64), paper: DVec2) -> bool {
    let (right, bottom) = (x + b.x, top - b.y - GAP);
    let clear = right <= paper.x - BLOCK.x || bottom >= BLOCK.y;
    right <= paper.x - EDGE && bottom >= EDGE && clear
}

/// How large a view is on paper, mm.
fn on_paper(s: &mut Session, id: ViewId) -> DVec2 {
    let k = 1000.0 / f64::from(s.project().view(id).map_or(1, |v| v.scale.max(1)));
    let bounds = s.drawing(id).and_then(|d| d.bounds());
    bounds.map_or(DVec2::splat(20.0), |(lo, hi)| (hi - lo) * k)
}

/// `view` at the first of its scales that lets it on a sheet by itself (the
/// smallest when none does), and its size there.
fn scaled(s: &mut Session, view: ViewId, paper: DVec2) -> Result<DVec2> {
    let scales: &[u32] = match s.project().view(view).map(|v| &v.kind) {
        Some(ViewKind::Drafting { structure: Some(StructureDrawing::Joint { .. }) }) => &DETAIL_SCALES,
        Some(ViewKind::Drafting { structure: Some(StructureDrawing::Bases { .. }) }) => &PLAN_SCALES,
        _ => &[1],
    };
    let mut size = on_paper(s, view);
    for scale in &scales[1..] {
        if fits(size, (EDGE, paper.y - EDGE), paper) {
            break;
        }
        edit(s, t!("tx-place-view"), |e| {
            if let Some(v) = e.view_mut(view) {
                v.scale = *scale;
            }
            Ok(())
        })?;
        size = on_paper(s, view);
    }
    Ok(size)
}

/// `views` on new sheets, in rows from the top, clear of the title block.
fn place(s: &mut Session, views: &[ViewId], size: Option<&super::sheets::SizeArg>) -> Result<Vec<ViewId>> {
    let add = |s: &mut Session| -> Result<(ViewId, DVec2)> {
        let mut args = json!({"kind": "sheet", "name": t!("default-steel-sheet-name")});
        if let Some(size) = size {
            args["size"] = serde_json::to_value(size).map_err(|e| EngineError::invalid(e.to_string()))?;
        }
        let made = s.execute("view_create", args)?;
        let sheet = ViewId(made["id"].as_u64().unwrap_or_default());
        let paper = s.project().view(sheet).and_then(|v| v.paper_mm()).unwrap_or(DVec2::new(420.0, 297.0));
        Ok((sheet, paper))
    };
    let (mut sheet, paper) = add(s)?;
    let mut sheets = vec![sheet];
    // Where the next goes: the left of the free part of a row, its top, and how tall the row is.
    let (mut x, mut top, mut tall) = (EDGE, paper.y - EDGE, 0.0);
    for id in views {
        let b = scaled(s, *id, paper)?;
        if !fits(b, (x, top), paper) {
            (x, top, tall) = (EDGE, top - tall - GAP, 0.0);
        }
        let empty = top >= paper.y - EDGE - 1e-9;
        if !empty && !fits(b, (x, top), paper) {
            sheet = add(s)?.0;
            sheets.push(sheet);
            (x, top, tall) = (EDGE, paper.y - EDGE, 0.0);
        }
        let center = DVec2::new(x + b.x / 2.0, top - b.y / 2.0);
        edit(s, t!("tx-place-view"), |e| {
            if let Some(ViewKind::Sheet { viewports, .. }) = e.view_mut(sheet).map(|v| &mut v.kind) {
                viewports.push(Viewport { show_title: false, ..Viewport::new(*id, center) });
            }
            Ok(())
        })?;
        x += b.x + GAP;
        tall = f64::max(tall, b.y + GAP);
    }
    Ok(sheets)
}

/// The type of a steel stair, made when the project has none like it: two
/// stringers of plate and open treads of checkered plate or grating, by
/// NR-12, Annex III, 11 (60 cm wide or more, treads of 15 cm or more, risers
/// of 25 cm at most, 60 to 66 cm in `g + 2h`). Returns its `type`.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SteelStairTypeCreate {
    /// Treads of a grating that weighs this, kg/m² (default: checkered plate).
    #[serde(default)]
    pub grating: Option<f64>,
    /// Width, meters, 0.6 to 5 (default 0.8).
    #[serde(default)]
    pub width: Option<f64>,
    /// Highest riser, 0.1 to 0.25 (default 0.2).
    #[serde(default)]
    pub max_riser: Option<f64>,
    /// Tread, 0.15 to 0.5 (default 0.25).
    #[serde(default)]
    pub tread: Option<f64>,
}

impl Command for SteelStairTypeCreate {
    const NAME: &'static str = "steel_stair_type_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let grating = self.grating.map(|w| ranged("grating", w, 1.0, 1000.0)).transpose()?;
        let width = ranged("width", self.width.unwrap_or(0.8), 0.6, 5.0)?;
        let max_riser = ranged("max_riser", self.max_riser.unwrap_or(0.2), 0.1, 0.25)?;
        let tread = ranged("tread", self.tread.unwrap_or(0.25), 0.15, 0.5)?;
        let id = edit(s, t!("tx-steel-stair-type"), |e| {
            let material = ensure_material(e, "tpl-mat-steel", MaterialClass::Metal, [160, 165, 170]);
            let build = StairBuild {
                construction: StairConstruction::Assembled,
                stringers: Stringers::Sides,
                stringer_width: 0.0095,
                stringer_depth: 0.25,
                tread_thickness: if grating.is_some() { 0.03 } else { 0.00635 },
                closed_risers: false,
                tread_weight: grating.unwrap_or(0.0),
                ..Default::default()
            };
            let rules = StairRules {
                tread_rule: TreadRule::Fixed,
                min_riser: 0.10,
                min_tread: 0.15,
                blondel_min: 0.60,
                blondel_max: 0.66,
            };
            let data = TypeData::Stair { width, max_riser, tread, material, build, rules };
            if let Some(t) = e.project().types.values().find(|t| t.data == data) {
                return Ok(t.id);
            }
            let step = match grating {
                Some(w) => format!("{} {} kg/m²", t!("type-steel-stair-grating"), cc_views::format::number(w, 1)),
                None => t!("type-steel-stair-plate"),
            };
            let name = free_name(e.project(), &format!("{}, {step}", t!("type-steel-stair")));
            let id = ElementTypeId(e.alloc_id());
            Ok(e.add_type(ElementType { id, name, data, info: Default::default(), uid: Default::default() }))
        })?;
        Ok(json!({"type": id.0}))
    }
}

// ---- Platforms, racks and ladders ---------------------------------------------

const COLUMN: (&str, &str) = ("W", "W150x22,5 (H)");
const BEAM: (&str, &str) = ("W", "W200x15");
const JOIST: (&str, &str) = ("W", "W150x13");
const RACK_COLUMN: (&str, &str) = ("W", "W200x35,9 (H)");
const RACK_BEAM: (&str, &str) = ("W", "W200x22,5");

pub(crate) fn ranged(name: &str, v: f64, low: f64, high: f64) -> Result<f64> {
    if v.is_finite() && (low..=high).contains(&v) {
        return Ok(v);
    }
    Err(EngineError::invalid(format!("{name} must be between {low} and {high}")))
}

/// The depth and the width of a type's section.
fn section(p: &Project, t: ElementTypeId) -> DVec2 {
    p.element_type(t).and_then(|t| p.type_section(&t.data)).map_or(DVec2::ZERO, |s| {
        let (lo, hi) = s.outline.bbox();
        hi - lo
    })
}

/// Runs `make` as one undo step, or not at all.
pub(crate) fn whole(s: &mut Session, name: String, make: impl FnOnce(&mut Session) -> Result<Value>) -> Result<Value> {
    let depth = s.doc.undo_depth();
    match make(s) {
        Ok(v) => {
            s.doc.squash_since(depth, name);
            Ok(v)
        }
        Err(e) => {
            s.undo_to(depth);
            Err(e)
        }
    }
}

fn column(at: DVec2, rotation_deg: f64, height: f64) -> ElementKind {
    ElementKind::Column(Column {
        position: at,
        rotation_deg,
        base_offset: 0.0,
        height,
        top: WallTop::Unconnected,
        structural: true,
        base_support: Default::default(),
    })
}

/// A guardrail of steel tubes, meters: NR-12, Annex III, item 7.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct GuardrailSizes {
    /// Top of the rail over the floor (default 1.10).
    pub height: f64,
    /// Middle rail (default 0.70; 0: none).
    pub mid_rail: f64,
    /// Height of the toe board (default 0.20; 0: none).
    pub toe_board: f64,
    /// Diameter of the tubes (default 0.0424; their wall: 0.003).
    pub tube: f64,
    /// Thickness of their wall.
    pub wall: f64,
    /// Greatest distance between posts (default 1.5).
    pub spacing: f64,
}

impl Default for GuardrailSizes {
    fn default() -> Self {
        Self { height: 1.10, mid_rail: 0.70, toe_board: 0.20, tube: 0.0424, wall: 0.003, spacing: 1.5 }
    }
}

impl GuardrailSizes {
    fn check(&self) -> Result<()> {
        ranged("guardrail height", self.height, 0.3, 3.0)?;
        ranged("mid_rail", self.mid_rail, 0.0, self.height)?;
        ranged("toe_board", self.toe_board, 0.0, 0.5)?;
        ranged("tube", self.tube, 0.01, 0.2)?;
        ranged("wall", self.wall, 0.0005, self.tube / 2.0)?;
        ranged("spacing", self.spacing, 0.2, 5.0)?;
        Ok(())
    }
}

/// The railing type of these sizes, made when the project has none.
fn guardrail_type(e: &mut cc_core::EditCtx, g: &GuardrailSizes) -> ElementTypeId {
    let material = ensure_material(e, "tpl-mat-steel", MaterialClass::Metal, [160, 165, 170]);
    let data = TypeData::Railing {
        height: g.height,
        post_spacing: g.spacing,
        material,
        tubes: RailingTubes { tube: g.tube, wall: g.wall, mid_rail: g.mid_rail, toe_board: g.toe_board },
    };
    if let Some(t) = e.project().types.values().find(|t| t.data == data) {
        return t.id;
    }
    let id = ElementTypeId(e.alloc_id());
    let name = free_name(e.project(), &t!("type-guardrail"));
    e.add_type(ElementType { id, name, data, info: Default::default(), uid: Default::default() })
}

/// `name`, or the first of `name 2`, `name 3`… no type has.
pub(crate) fn free_name(p: &Project, name: &str) -> String {
    let taken = |n: &str| p.types.values().any(|t| t.name == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap_or_else(|| name.to_string())
}

/// Put a guardrail of steel tubes (NR-12, Annex III: rail at 1.10 m, middle
/// rail at 0.70 m, toe board of 0.20 m, all of which `sizes` changes) along
/// a path, or make a stair's railings such ones (`railings`). One undo
/// step; returns its `id` (or the `railings`) and its `type`.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GuardrailCreate {
    /// Points of the path (at least 2).
    #[serde(default)]
    pub path: Vec<Point>,
    /// Railings already there, to be made of these tubes, instead of a path.
    #[serde(default)]
    pub railings: Vec<u64>,
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Base above the level, meters.
    #[serde(default)]
    pub base_offset: Option<f64>,
    /// The sizes of its rails, posts and toe board.
    #[serde(default)]
    pub sizes: GuardrailSizes,
}

impl Command for GuardrailCreate {
    const NAME: &'static str = "guardrail_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        self.sizes.check()?;
        let p = s.project();
        let level = refs::level_or_first(p, self.level.as_ref())?;
        let base_offset = finite(self.base_offset.unwrap_or(0.0), "base_offset")?;
        let mut railings = Vec::new();
        for raw in &self.railings {
            let id = refs::element(p, *raw)?;
            if p.element(id).map(|e| e.category()) != Some(Category::Railing) {
                return Err(EngineError::invalid(format!("element {raw} is not a railing")));
            }
            railings.push(id);
        }
        let mut path = refs::points(&self.path)?;
        path.dedup_by(|a, b| a.distance(*b) < 1e-6);
        if railings.is_empty() && path.len() < 2 {
            return Err(EngineError::invalid("the path needs at least 2 distinct points"));
        }
        let sizes = self.sizes;
        let (id, type_id) = edit(s, t!("tx-create-railing"), |e| {
            let type_id = guardrail_type(e, &sizes);
            for r in &railings {
                if let Some(e) = e.element_mut(*r) {
                    e.type_id = type_id;
                }
            }
            let new = railings.is_empty().then(|| {
                add_element(e, level, type_id, ElementKind::Railing(Railing { path, base_offset, stair: None }))
            });
            Ok((new, type_id))
        })?;
        Ok(json!({"id": id.map(|i| i.0), "railings": ids_json(&railings), "type": type_id.0}))
    }
}

/// Create a steel platform: columns, beams between them, joists every
/// `joist_spacing` across the width, a deck over them and a guardrail on
/// the sides asked for, with the deck's top `height` over the level.
/// Default types come from the profile catalog (columns `W150x22,5 (H)`,
/// beams `W200x15`, joists `W150x13`), made when missing. The deck is a
/// floor of its own type, which weighs `deck_weight`. Every piece is an
/// ordinary element. One undo step; returns the ids by kind.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SteelPlatformCreate {
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// One corner in plan.
    pub origin: Point,
    /// Turn of its length, degrees counter-clockwise (default 0).
    #[serde(default)]
    pub rotation: Option<f64>,
    /// Between the axes of its outer columns, meters, 0.6 to 60 (default 6).
    #[serde(default)]
    pub length: Option<f64>,
    /// The same across it, 0.5 to 30 (default 3).
    #[serde(default)]
    pub width: Option<f64>,
    /// Top of the deck above the level, 0.3 to 30 (default 3).
    #[serde(default)]
    pub height: Option<f64>,
    /// Bays along it, 1 to 20 (default: as many as keep them within 4 m).
    #[serde(default)]
    pub bays: Option<u32>,
    /// Whether it stands on columns of its own (default) or its beams rest on what is there.
    #[serde(default)]
    pub legs: Option<bool>,
    /// Column type id or name.
    #[serde(default)]
    pub column_type: Option<Ref>,
    /// Beam type id or name.
    #[serde(default)]
    pub beam_type: Option<Ref>,
    /// Joist (beam) type id or name.
    #[serde(default)]
    pub joist_type: Option<Ref>,
    /// Joist to joist at most, meters, 0.2 to 3 (default 1).
    #[serde(default)]
    pub joist_spacing: Option<f64>,
    /// Thickness of the deck, meters (default 0.00635, a checkered plate; a grating: 0.03).
    #[serde(default)]
    pub deck_thickness: Option<f64>,
    /// What the deck weighs, kg/m² (default: solid steel as thick).
    #[serde(default)]
    pub deck_weight: Option<f64>,
    /// Sides with a guardrail: `front` (along the length, by the origin), `right`, `back`, `left` (default: all).
    #[serde(default)]
    pub guardrails: Option<Vec<String>>,
    /// The sizes of its guardrails.
    #[serde(default)]
    pub guardrail: GuardrailSizes,
}

const SIDES: [&str; 4] = ["front", "right", "back", "left"];

/// The runs of a rectangle's sides that are on, joined where they meet: `ring` its corners.
fn runs(ring: &[DVec2; 4], on: [bool; 4]) -> Vec<Vec<DVec2>> {
    if on.iter().all(|o| *o) {
        let mut all = ring.to_vec();
        all.push(ring[0]);
        return vec![all];
    }
    let Some(gap) = on.iter().position(|o| !o) else { return Vec::new() };
    let mut out: Vec<Vec<DVec2>> = Vec::new();
    let mut open = false;
    for i in (0..4).map(|k| (gap + k) % 4) {
        if !on[i] {
            open = false;
            continue;
        }
        if !open {
            out.push(vec![ring[i]]);
        }
        if let Some(run) = out.last_mut() {
            run.push(ring[(i + 1) % 4]);
        }
        open = true;
    }
    out
}

impl Command for SteelPlatformCreate {
    const NAME: &'static str = "steel_platform_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        let level = refs::level_or_first(p, self.level.as_ref())?;
        let origin = point(self.origin)?;
        let turn = finite(self.rotation.unwrap_or(0.0), "rotation")?;
        let length = ranged("length", self.length.unwrap_or(6.0), 0.6, 60.0)?;
        let width = ranged("width", self.width.unwrap_or(3.0), 0.5, 30.0)?;
        let height = ranged("height", self.height.unwrap_or(3.0), 0.3, 30.0)?;
        let bays = self.bays.unwrap_or((length / 4.0).ceil().max(1.0) as u32);
        if !(1..=20).contains(&bays) {
            return Err(EngineError::invalid("bays must be between 1 and 20"));
        }
        let step = ranged("joist_spacing", self.joist_spacing.unwrap_or(1.0), 0.2, 3.0)?;
        let deck = ranged("deck_thickness", self.deck_thickness.unwrap_or(0.00635), 0.002, 0.3)?;
        let weight = self.deck_weight.map(|w| ranged("deck_weight", w, 1.0, 1000.0)).transpose()?;
        let mut on = [self.guardrails.is_none(); 4];
        for side in self.guardrails.iter().flatten() {
            let Some(i) = SIDES.iter().position(|s| s == side) else {
                return Err(EngineError::invalid(format!("unknown side '{side}' ({})", SIDES.join(", "))));
            };
            on[i] = true;
        }
        self.guardrail.check()?;
        let given = |r: Option<&Ref>, c: Category| r.map(|r| refs::type_of(p, c, Some(r))).transpose();
        let column_given = given(self.column_type.as_ref(), Category::Column)?;
        let beam_given = given(self.beam_type.as_ref(), Category::Beam)?;
        let joist_given = given(self.joist_type.as_ref(), Category::Beam)?;
        let (legs, sizes) = (self.legs.unwrap_or(true), self.guardrail);
        whole(s, t!("tx-create-platform"), |s| {
            let column_type = type_or_row(s, column_given, Category::Column, COLUMN)?;
            let beam_type = type_or_row(s, beam_given, Category::Beam, BEAM)?;
            let joist_type = type_or_row(s, joist_given, Category::Beam, JOIST)?;
            let half =
                if legs { section(s.project(), column_type) / 2.0 } else { section(s.project(), beam_type) / 2.0 };
            let (u, v) = (DVec2::from_angle(turn.to_radians()), DVec2::from_angle(turn.to_radians()).perp());
            let at = |a: f64, b: f64| origin + u * a + v * b;
            let top = height - deck;
            let bay = length / f64::from(bays);
            edit(s, t!("tx-create-platform"), |e| {
                let (mut columns, mut beams, mut joists, mut rails) = (vec![], vec![], vec![], vec![]);
                let axes: Vec<f64> = (0..=bays).map(|i| f64::from(i) * bay).collect();
                if legs {
                    for a in &axes {
                        for b in [0.0, width] {
                            columns.push(add_element(e, level, column_type, column(at(*a, b), turn + 90.0, top)));
                        }
                    }
                }
                let beam = |a: DVec2, b: DVec2| ElementKind::Beam(Beam::new(a, b, top));
                for b in [0.0, width] {
                    if legs {
                        for w in axes.windows(2) {
                            beams.push(add_element(e, level, beam_type, beam(at(w[0], b), at(w[1], b))));
                        }
                    } else {
                        beams.push(add_element(e, level, beam_type, beam(at(0.0, b), at(length, b))));
                    }
                }
                for a in &axes {
                    beams.push(add_element(e, level, beam_type, beam(at(*a, 0.0), at(*a, width))));
                }
                // Joists across, between the beams of each bay.
                let count = (bay / step - 1e-9).ceil().max(1.0) as u32;
                for a in &axes[..axes.len() - 1] {
                    for i in 1..count {
                        let x = a + bay * f64::from(i) / f64::from(count);
                        joists.push(add_element(e, level, joist_type, beam(at(x, 0.0), at(x, width))));
                    }
                }
                // Over the beams' or the columns' faces, on every side.
                let past = half.max_element();
                let ring = |n: f64| [at(-n, -n), at(length + n, -n), at(length + n, width + n), at(-n, width + n)];
                let floor_type = deck_type(e, deck, weight);
                let mut floor = Floor::new(ring(past).to_vec(), height);
                floor.structural = false;
                let floor = add_element(e, level, floor_type, ElementKind::Floor(floor));
                if on.iter().any(|o| *o) {
                    // Its posts stand on the deck, just inside its edge.
                    let ring = ring(past - sizes.tube / 2.0 - 0.01);
                    let type_id = guardrail_type(e, &sizes);
                    for path in runs(&ring, on) {
                        let kind = ElementKind::Railing(Railing { path, base_offset: height, stair: None });
                        rails.push(add_element(e, level, type_id, kind));
                    }
                }
                Ok(json!({
                    "columns": ids_json(&columns), "beams": ids_json(&beams), "joists": ids_json(&joists),
                    "floor": floor.0, "railings": ids_json(&rails),
                }))
            })
        })
    }
}

/// The floor type of a deck `t` thick weighing `weight`, made when missing.
fn deck_type(e: &mut cc_core::EditCtx, t: f64, weight: Option<f64>) -> ElementTypeId {
    let steel = ensure_material(e, "tpl-mat-steel", MaterialClass::Metal, [160, 165, 170]);
    let solid = t * cc_geom::rebar::STEEL_DENSITY;
    let material = match weight.filter(|w| (w - solid).abs() > 0.05 * solid) {
        None => steel,
        // A deck with holes: a metal as dense as it weighs.
        Some(w) => {
            let name = format!("{} {} kg/m²", t!("type-steel-deck"), cc_views::format::number(w, 1));
            if e.project().material(&name).is_none() {
                let mut m = cc_core::Material::new(name.as_str(), [150, 154, 160]);
                cc_core::material::template_properties(&mut m, MaterialClass::Metal);
                m.physical.density = Some(w / t);
                e.materials_mut().push(m);
            }
            name
        }
    };
    let layer = Layer { material, thickness: t, function: LayerFunction::Structure, base_offset: 0.0, height: None };
    let data = TypeData::Floor { layers: vec![layer], system: None };
    if let Some(t) = e.project().types.values().find(|t| t.data == data) {
        return t.id;
    }
    let id = ElementTypeId(e.alloc_id());
    let name = format!("{} {} mm", t!("type-steel-deck"), cc_views::format::number(t * 1000.0, 1));
    let name = free_name(e.project(), &name);
    e.add_type(ElementType { id, name, data, info: Default::default(), uid: Default::default() })
}

/// Create a pipe rack: portals of two columns every `spacing` along a line,
/// a beam across each at every one of the `tiers`, and beams along both
/// sides between the portals at the same heights. Default types come from
/// the profile catalog (columns `W200x35,9 (H)`, beams `W200x22,5`), made
/// when missing. One undo step; returns the ids by kind.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipeRackCreate {
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// The middle of the first portal.
    pub start: Point,
    /// The middle of the last one, 0.5 to 500 m from it.
    pub end: Point,
    /// Column axis to column axis, meters, 0.5 to 20 (default 3).
    #[serde(default)]
    pub width: Option<f64>,
    /// Portal to portal at most, 1 to 15 (default 6).
    #[serde(default)]
    pub spacing: Option<f64>,
    /// Top of the beams of each tier above the level, meters, from the lowest (default 4.5 and 6).
    #[serde(default)]
    pub tiers: Vec<f64>,
    /// Column type id or name.
    #[serde(default)]
    pub column_type: Option<Ref>,
    /// Beam type id or name.
    #[serde(default)]
    pub beam_type: Option<Ref>,
}

impl Command for PipeRackCreate {
    const NAME: &'static str = "pipe_rack_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        let level = refs::level_or_first(p, self.level.as_ref())?;
        let (start, end) = (point(self.start)?, point(self.end)?);
        let length = ranged("the length", start.distance(end), 0.5, 500.0)?;
        let width = ranged("width", self.width.unwrap_or(3.0), 0.5, 20.0)?;
        let spacing = ranged("spacing", self.spacing.unwrap_or(6.0), 1.0, 15.0)?;
        let mut tiers = if self.tiers.is_empty() { vec![4.5, 6.0] } else { self.tiers.clone() };
        for t in &tiers {
            ranged("tiers", *t, 0.5, 30.0)?;
        }
        if tiers.len() > 10 {
            return Err(EngineError::invalid("at most 10 tiers"));
        }
        tiers.sort_by(f64::total_cmp);
        tiers.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        let given = |r: Option<&Ref>, c: Category| r.map(|r| refs::type_of(p, c, Some(r))).transpose();
        let column_given = given(self.column_type.as_ref(), Category::Column)?;
        let beam_given = given(self.beam_type.as_ref(), Category::Beam)?;
        whole(s, t!("tx-create-pipe-rack"), |s| {
            let column_type = type_or_row(s, column_given, Category::Column, RACK_COLUMN)?;
            let beam_type = type_or_row(s, beam_given, Category::Beam, RACK_BEAM)?;
            let u = (end - start) / length;
            let v = u.perp();
            let bays = (length / spacing - 1e-9).ceil().max(1.0) as u32;
            let top = tiers.last().copied().unwrap_or(6.0);
            let at =
                |i: u32, side: f64| start + u * (length * f64::from(i) / f64::from(bays)) + v * (side * width / 2.0);
            // The columns' flanges face across the rack, to its portals.
            let turn = v.to_angle().to_degrees() - 90.0;
            edit(s, t!("tx-create-pipe-rack"), |e| {
                let (mut columns, mut beams, mut sides) = (vec![], vec![], vec![]);
                for i in 0..=bays {
                    for side in [-1.0, 1.0] {
                        columns.push(add_element(e, level, column_type, column(at(i, side), turn, top)));
                    }
                }
                for z in &tiers {
                    for i in 0..=bays {
                        let kind = ElementKind::Beam(Beam::new(at(i, -1.0), at(i, 1.0), *z));
                        beams.push(add_element(e, level, beam_type, kind));
                    }
                    for i in 0..bays {
                        for side in [-1.0, 1.0] {
                            let kind = ElementKind::Beam(Beam::new(at(i, side), at(i + 1, side), *z));
                            sides.push(add_element(e, level, beam_type, kind));
                        }
                    }
                }
                Ok(json!({"columns": ids_json(&columns), "beams": ids_json(&beams), "sides": ids_json(&sides)}))
            })
        })
    }
}

/// Create a fixed vertical ladder with, over 3.5 m, a safety cage: rails,
/// rungs, brackets to the wall behind it and hoops with their bars. Its
/// sizes start at those of NR-12, Annex III, item 13, and are parameters of
/// the component it is (`component_params_set`). One undo step; returns the
/// `id` and its `type`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LadderCreate {
    /// The foot of the ladder in plan, at its rungs.
    pub position: Point,
    /// Turn in plan, degrees: at 0 one climbs it facing +Y, the wall behind it.
    #[serde(default)]
    pub rotation: Option<f64>,
    /// Level id or name (default: the lowest level).
    #[serde(default)]
    pub level: Option<Ref>,
    /// Its foot above the level, meters.
    #[serde(default)]
    pub base_offset: Option<f64>,
    /// From its foot to the floor it goes up to, meters, 0.5 to 30 (default 3).
    #[serde(default)]
    pub height: Option<f64>,
    /// Values of its parameters: `width`, `spacing` (rungs at most), `rung`, `over` (rails past the
    /// upper floor), `gap` (to the wall), `cage` (1 or 0), `cage_from`, `cage_diameter`, `hoops`, `bars`.
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, f64>,
}

const LADDER: &str = r#"
param.length { "height", label = "Height", default = 3.0 }
param.length { "width", label = "Width", default = 0.45 }
param.length { "spacing", label = "Rung spacing", default = 0.30 }
param.length { "rung", label = "Rung diameter", default = 0.025 }
param.length { "over", label = "Rails over the floor", default = 1.10 }
param.length { "gap", label = "To the wall", default = 0.20 }
param.boolean { "cage", label = "Cage", default = false }
param.length { "cage_from", label = "Cage from", default = 2.0 }
param.length { "cage_diameter", label = "Cage diameter", default = 0.70 }
param.length { "hoops", label = "Hoop spacing", default = 1.20 }
param.length { "bars", label = "Bar spacing", default = 0.30 }

function geometry(p)
  local out = {}
  local function add(q) out[#out + 1] = q end
  local w, top = p.width / 2, p.height + p.over
  -- Rails: flat bars 65 x 9.5.
  for _, s in ipairs({ -1, 1 }) do
    add(box { s * w - (s < 0 and 0.0095 or 0), -0.0325, 0, 0.0095, 0.065, top, name = "Rail" })
    -- Brackets to the wall, at most 2 m apart.
    local n = math.max(1, math.ceil((p.height - 0.6) / 2))
    for i = 0, n do
      local z = 0.3 + (p.height - 0.6) * i / n
      add(box { s * w - (s < 0 and 0.0095 or 0), 0.0325, z - 0.025, 0.0095, p.gap - 0.0325, 0.05, name = "Bracket" })
    end
  end
  -- Rungs, the last level with the upper floor.
  local n = math.max(1, math.ceil(p.height / p.spacing - 1e-9))
  for i = 1, n do
    local z, ring = p.height * i / n, {}
    for k = 0, 11 do
      local a = k * math.pi / 6
      ring[#ring + 1] = { p.rung / 2 * math.cos(a), z + p.rung / 2 * math.sin(a) }
    end
    add(profile { plane = "side", points = ring, offset = -w, depth = 2 * w, name = "Rung" })
  end
  if p.cage then
    local r, t = p.cage_diameter / 2, 0.0064
    local c = -r
    local reach = math.min(w, r * 0.98)
    local a0 = math.asin(reach / r)
    -- Round the climber, from one rail to the other.
    local function round(R, d)
      local pts = { { w + d, 0 } }
      local sweep = 2 * math.pi - 2 * a0
      for k = 0, 24 do
        local a = a0 + sweep * k / 24
        pts[#pts + 1] = { R * math.sin(a), c + R * math.cos(a) }
      end
      pts[#pts + 1] = { -w - d, 0 }
      return pts
    end
    local band, inner = round(r + t, t), round(r, 0)
    for k = #inner, 1, -1 do band[#band + 1] = inner[k] end
    local high = top
    local m = math.max(1, math.ceil((high - p.cage_from) / p.hoops - 1e-9))
    for i = 0, m do
      local z = p.cage_from + (high - 0.05 - p.cage_from) * i / m
      add(extrusion { band, z, 0.05, name = "Hoop" })
    end
    local sweep = 2 * math.pi - 2 * a0
    local b = math.max(2, math.ceil(r * sweep / p.bars - 1e-9))
    for i = 1, b - 1 do
      local a = a0 + sweep * i / b
      local ux, uy = math.sin(a), math.cos(a)
      local vx, vy = uy, -ux
      local x, y = (r - t) * ux, c + (r - t) * uy
      local h = 0.019
      add(extrusion { {
        { x - vx * h, y - vy * h }, { x + ux * t - vx * h, y + uy * t - vy * h },
        { x + ux * t + vx * h, y + uy * t + vy * h }, { x + vx * h, y + vy * h },
      }, p.cage_from, high - p.cage_from, name = "Bar" })
    end
  end
  return out
end
"#;

impl Command for LadderCreate {
    const NAME: &'static str = "ladder_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let position = self.position;
        point(position)?;
        let level = refs::level_or_first(s.project(), self.level.as_ref())?;
        let height = ranged("height", self.height.unwrap_or(3.0), 0.5, 30.0)?;
        let mut values = self.params.clone();
        values.insert("height".into(), height);
        // NR-12, Annex III, 13 c: a cage over 3.5 m.
        values.entry("cage".into()).or_insert(f64::from(u8::from(height > 3.5)));
        const RANGES: [(&str, f64, f64); 11] = [
            ("height", 0.5, 30.0),
            ("width", 0.2, 1.5),
            ("spacing", 0.1, 0.6),
            ("rung", 0.01, 0.06),
            ("over", 0.0, 2.0),
            ("gap", 0.05, 1.5),
            ("cage", 0.0, 1.0),
            ("cage_from", 0.5, 10.0),
            ("cage_diameter", 0.4, 1.5),
            ("hoops", 0.2, 3.0),
            ("bars", 0.05, 1.0),
        ];
        for (name, v) in &values {
            let Some((n, low, high)) = RANGES.iter().find(|r| r.0 == name) else {
                let all: Vec<&str> = RANGES.iter().map(|r| r.0).collect();
                return Err(EngineError::invalid(format!("unknown parameter '{name}' ({})", all.join(", "))));
            };
            ranged(n, *v, *low, *high)?;
        }
        whole(s, t!("tx-create-ladder"), |s| {
            // One type for each set of sizes.
            let same = |t: &&ElementType| match &t.data {
                TypeData::Component { component, def } => {
                    component == "steel_ladder"
                        && values
                            .iter()
                            .all(|(k, v)| def.params.iter().any(|q| q.name == *k && (q.value - v).abs() < 1e-9))
                }
                _ => false,
            };
            let known = s.project().types.values().find(same).map(|t| t.id);
            let type_id = match known {
                Some(id) => id,
                None => {
                    let decl = cc_script::declare(LADDER).map_err(|e| EngineError::invalid(format!("script: {e}")))?;
                    edit(s, t!("tx-create-ladder"), |e| {
                        let material = ensure_material(e, "tpl-mat-steel", MaterialClass::Metal, [160, 165, 170]);
                        let mut def = cc_core::component::ComponentDef::default();
                        def.items.push(cc_core::component::ComponentItem {
                            name: "Ladder".into(),
                            shape: cc_core::component::ComponentShape::Script { source: LADDER.to_string() },
                            material,
                            in_plan: true,
                            void: false,
                            plan_only: false,
                            detail: Default::default(),
                            visible: String::new(),
                            array: None,
                        });
                        cc_script::object::sync(&mut def.params, &mut def.hotspots, &decl)
                            .map_err(EngineError::invalid)?;
                        for q in &mut def.params {
                            if let Some(v) = values.get(&q.name) {
                                q.value = *v;
                            }
                        }
                        let id = ElementTypeId(e.alloc_id());
                        let name = format!("{} {} m", t!("type-ladder"), cc_views::format::number(height, 2));
                        let name = free_name(e.project(), &name);
                        let data = TypeData::Component { component: "steel_ladder".into(), def };
                        Ok(e.add_type(ElementType {
                            id,
                            name,
                            data,
                            info: Default::default(),
                            uid: Default::default(),
                        }))
                    })?
                }
            };
            let made = s.execute(
                "component_place",
                json!({
                    "position": position, "type": type_id.0, "level": level.0,
                    "rotation": self.rotation.unwrap_or(0.0), "base_offset": self.base_offset.unwrap_or(0.0),
                }),
            )?;
            Ok(json!({"id": made["id"], "type": type_id.0}))
        })
    }
}
