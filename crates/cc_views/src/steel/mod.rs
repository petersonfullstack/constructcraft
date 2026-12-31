//! The drawings of the steel structure ([`cc_core::StructureDrawing`]):
//! a connection in detail, the plan of the base plates and the lists of what
//! the structure is made of. They are made from the model each time.
//!
//! A detail shows the joint cut out of its members, seen from the side, from
//! the front and from above as its parts need, with its bolts and holes by
//! their centers, its welds in AWS A2.4 symbols and its parts listed.

mod colored;
mod takeoff;

pub use takeoff::{BoltRow, Member, Piece, PlateRow, Takeoff, bolt_length, bolt_rows, marks, plate_rows, takeoff};

use crate::projected::Frame;
use crate::schedule::{Cell, Row, Split, Table, drawing_split};
use crate::{Anchor, Drawing2D, LineStyle, format};
use cc_core::StructureDrawing;
use cc_core::connection::{Connection, ConnectionKind as K, JointForces};
use cc_core::{ColumnAlign, ElementId, ElementKind, LevelId, Project, View};
use cc_geom::ModelGeometry;
use cc_geom::connection::{Block, ConnectionGeom, Part, Plate, WeldKind};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

pub type Label<'a> = &'a dyn Fn(&str) -> String;

const TEXT: f64 = 2.0;
const NOTE: f64 = 2.2;
const TITLE: f64 = 3.5;
/// Between dimension lines, and from the drawing to the first, paper mm.
pub(crate) const STEP: f64 = 6.0;
/// How much of its members a detail shows round the joint, meters.
const AROUND: f64 = 0.12;
/// The same in three dimensions, where the members say what they are.
const ROUND_ABOUT: f64 = 0.28;
/// How wide a row of a detail's views goes, paper mm: with its lists beside them, an A3 sheet.
const ROW: f64 = 245.0;
const RED: [u8; 3] = [190, 30, 30];

pub(crate) fn drawing(
    project: &Project,
    geom: &ModelGeometry,
    view: &View,
    what: &StructureDrawing,
    label: Label,
) -> Drawing2D {
    match what {
        StructureDrawing::Joint { connection, mark } => {
            let id = stands_for(project, geom, *connection, mark, label);
            joint(project, geom, id, view.scale, label)
        }
        StructureDrawing::Bases { level } => bases(project, geom, *level, view, label),
        StructureDrawing::Materials {} => materials(project, geom, view.scale, label),
        StructureDrawing::Slabs { level } => crate::formwork::slab_plan(project, geom, *level, view, label),
        StructureDrawing::Foundations { level } => crate::formwork::foundation_plan(project, geom, *level, view, label),
    }
}

/// Millimeters, to a tenth when there is one.
pub(crate) fn mm(v: f64) -> String {
    let v = v * 1000.0;
    format::number(v, usize::from((v - v.round()).abs() > 0.049))
}

fn kg(v: f64) -> String {
    format::number(v, 1)
}

/// The connection a detail shows: its own while it has the detail's mark,
/// else the first that has it.
pub fn stands_for(project: &Project, geom: &ModelGeometry, id: ElementId, mark: &str, label: Label) -> ElementId {
    let marks = marks(project, geom, label);
    if mark.is_empty() || marks.get(&id).is_some_and(|m| m == mark) {
        return id;
    }
    marks.iter().find(|(_, m)| *m == mark).map_or(id, |(id, _)| *id)
}

/// The profile of a member, as it is named.
fn profile_of(project: &Project, id: ElementId) -> String {
    let now = project.element(id).and_then(|e| project.element_type(e.type_id));
    now.and_then(|t| crate::annotate::section_label(project, &t.data)).unwrap_or_default()
}

/// The profiles a connection has to do with: of its member, of those it comes to and of the other it joins.
pub fn joined_profiles(project: &Project, geom: &ModelGeometry, id: ElementId, c: &Connection) -> String {
    let mut all = vec![profile_of(project, c.member)];
    if let Some(g) = geom.connections.get(&id) {
        all.extend(g.supports.iter().chain(g.partner.iter().map(|(p, _)| p)).map(|p| profile_of(project, *p)));
    }
    all.join("|")
}

/// Whether the strength of a connection was checked, as it is now.
fn checked(project: &Project, geom: &ModelGeometry, id: ElementId) -> bool {
    spec(project, id).is_some_and(|c| c.is_checked(&joined_profiles(project, geom, id, c)))
}

/// In red, that nothing of it is checked.
fn unchecked(d: &mut Drawing2D, at: DVec2, label: Label) {
    let look = (Some(RED), &Default::default());
    d.styled_text(at, label("steel-not-checked"), NOTE + 0.6, (Anchor::LeftBottom, 0.0), None, look);
}

fn spec(project: &Project, id: ElementId) -> Option<&Connection> {
    match project.element(id).map(|e| &e.kind) {
        Some(ElementKind::Connection(c)) => Some(c),
        _ => None,
    }
}

/// What a plate is, by the kind of its connection: `6,3 x 200 x 355`, or `L 76 x 76 x 6,4 x 230`.
pub fn plate_text(part: Part, (t, w, l): (f64, f64, f64)) -> String {
    if part == Part::Angle {
        return format!("L {0} x {0} x {1} x {2}", mm(w), mm(t), mm(l));
    }
    format!("{} x {} x {}", mm(t), mm(w), mm(l))
}

pub fn part_key(part: Part) -> &'static str {
    match part {
        Part::Base => "steel-part-base",
        Part::End => "steel-part-end",
        Part::Fin => "steel-part-fin",
        Part::Angle => "steel-part-angle",
        Part::FlangeTop | Part::FlangeBottom => "steel-part-flange",
        Part::Web => "steel-part-web",
        Part::Cap => "steel-part-cap",
        Part::Gusset => "steel-part-gusset",
        Part::HaunchWeb => "steel-part-haunch-web",
        Part::HaunchFlange => "steel-part-haunch-flange",
        Part::Stiffener => "steel-part-stiffener",
        Part::Hanger => "steel-part-hanger",
    }
}

// ---- Dimensions and symbols -----------------------------------------------

/// Dimensions between the points `at` (along `u`, in order) of a line
/// through `from`, offset `off` along `v` from it; `k` meters a paper mm.
pub(crate) fn chain(d: &mut Drawing2D, from: DVec2, u: DVec2, v: DVec2, at: &[f64], off: f64, k: f64) {
    chain_as(d, (from, u, v), at, off, k, 1.0);
}

/// The same of what is drawn `enlarged` times its size, which its texts give.
pub(crate) fn chain_as(
    d: &mut Drawing2D,
    (from, u, v): (DVec2, DVec2, DVec2),
    at: &[f64],
    off: f64,
    k: f64,
    enlarged: f64,
) {
    let mut at: Vec<f64> = at.to_vec();
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 5e-4);
    if at.len() < 2 {
        return;
    }
    let point = |a: f64, o: f64| from + u * a + v * o;
    let style = LineStyle::Annotation;
    let first = at[0];
    let last = at[at.len() - 1];
    d.line(point(first, off), point(last, off), style, None);
    let tick = (u + v).normalize_or_zero() * (1.2 * k);
    for a in &at {
        let end = off + off.signum() * k;
        d.line(point(*a, off - off.signum() * (STEP - 2.0) * k), point(*a, end), style, None);
        let c = point(*a, off);
        d.line(c - tick, c + tick, style, None);
    }
    // Texts over the line, read from below or from the right.
    let dir = if u.y.abs() < 1e-3 {
        DVec2::X
    } else if u.x.abs() < 1e-3 {
        DVec2::Y
    } else {
        u * u.x.signum()
    };
    let up = dir.perp();
    let mut raised = false;
    for w in at.windows(2) {
        let text = mm((w[1] - w[0]) / enlarged);
        let room = (w[1] - w[0]) / k;
        let need = text.chars().count() as f64 * TEXT * 0.62 + 1.0;
        // Beside another as narrow, on the other side of the line.
        raised = room < need && !raised;
        let shift = if raised { -(TEXT + 0.8) } else { 0.8 };
        let c = point((w[0] + w[1]) / 2.0, off) + up * (shift * k);
        d.text_at(c, text, TEXT, Anchor::CenterBottom, dir.to_angle());
    }
}

/// An AWS A2.4 symbol: an arrow on the weld at `at`, and at `knee` its line
/// with the symbol, the leg to its left and the field flag.
fn weld_symbol(d: &mut Drawing2D, w: &cc_geom::connection::Weld, at: DVec2, knee: DVec2, k: f64, label: Label) {
    let style = LineStyle::Annotation;
    let left = knee.x < at.x;
    let s = if left { -1.0 } else { 1.0 };
    let q = |x: f64, y: f64| knee + DVec2::new(s * x, y) * k;
    d.line(at, knee, style, None);
    // The arrow's head.
    let back = (knee - at).normalize_or_zero();
    let side = back.perp();
    d.fill(vec![at, at + (back * 2.4 + side * 0.6) * k, at + (back * 2.4 - side * 0.6) * k], [30, 90, 170, 255], None);
    d.line(knee, q(16.0, 0.0), style, None);
    // The upright leg of a fillet is always on the left.
    let x0 = if left { 9.5 } else { 7.5 };
    let tri = |x: f64, y: f64| knee + DVec2::new(s * x0 + x, y) * k;
    match w.kind {
        WeldKind::Fillet | WeldKind::Unsized => {
            for y in if w.both { vec![-2.4, 2.4] } else { vec![-2.4] } {
                d.polyline(&[tri(0.0, 0.0), tri(0.0, y), tri(2.4, 0.0)], false, style, None);
            }
            let size = if w.kind == WeldKind::Fillet { mm(w.leg) } else { "?".to_string() };
            d.text_at(tri(-0.6, -2.4), size, TEXT, Anchor::RightBottom, 0.0);
        }
        WeldKind::Penetration => {
            d.line(tri(0.0, 0.0), tri(0.0, -2.4), style, None);
            d.line(tri(0.0, -2.4), tri(2.0, 0.0), style, None);
            // The tail says it goes through.
            d.line(q(16.0, 0.0), q(18.0, 1.8), style, None);
            d.line(q(16.0, 0.0), q(18.0, -1.8), style, None);
            let anchor = if left { Anchor::RightBottom } else { Anchor::LeftBottom };
            d.text_at(q(18.6, -TEXT / 2.0), label("steel-weld-full"), TEXT, anchor, 0.0);
        }
    }
    if w.field {
        d.line(knee, knee + DVec2::Y * (4.4 * k), style, None);
        let flag = [DVec2::new(0.0, 4.4), DVec2::new(2.4, 3.6), DVec2::new(0.0, 2.8)];
        d.fill(flag.iter().map(|p| knee + *p * k).collect(), [30, 90, 170, 255], None);
    }
}

// ---- A connection -----------------------------------------------------------

/// The joint and what is `around` it, meters, cut out of the model.
fn piece(geom: &ModelGeometry, g: &ConnectionGeom, axes: (DVec3, DVec3, DVec3, DVec3), around: f64) -> ModelGeometry {
    let (at, x, y, z) = axes;
    let local = |p: DVec3| DVec3::new((p - at).dot(x), (p - at).dot(y), (p - at).dot(z));
    let (mut lo, mut hi) = (DVec3::ZERO, DVec3::ZERO);
    let ends = g.bolts.iter().flat_map(|b| [b.shank.a, b.shank.b]);
    for p in g.plates.iter().flat_map(Plate::faces).flatten().chain(ends).map(local) {
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    lo -= DVec3::splat(around);
    hi += DVec3::splat(around);
    let mid = (lo + hi) / 2.0;
    let bounds = Block { center: at + x * mid.x + y * mid.y + z * mid.z, x, y, size: hi - lo };
    let window = bounds.faces();
    let mut out = ModelGeometry::default();
    // Its member and what it comes to, not what else is there.
    for s in geom.solids.iter().filter(|s| !s.secondary) {
        if s.element != g.member && !g.supports.contains(&s.element) {
            continue;
        }
        let body: Vec<Vec<DVec3>> = s.faces.iter().map(|f| f.verts.clone()).collect();
        if !cc_geom::csg::bounds_overlap(&body, &window) {
            continue;
        }
        if let Some(part) = cc_geom::csg::intersect(&body, &window).filter(|p| !p.is_empty()) {
            let mut solid = s.clone();
            solid.faces.clear();
            solid.painted.clear();
            solid.add_polygons(part);
            // The facets of a rolled section's fillets read as one.
            solid.faces.iter_mut().for_each(|f| f.smooth = true);
            out.solids.push(solid);
        }
    }
    for p in &g.plates {
        let mut solid = cc_geom::Solid::new(g.element, cc_core::Category::Connection, cc_geom::connection::STEEL_COLOR);
        solid.add_polygons(p.faces());
        out.solids.push(solid);
    }
    out
}

/// One of a detail's views: its heading, how it looks at the joint, and
/// whether it cuts it before the joint's plates.
struct Aspect {
    key: &'static str,
    right: DVec3,
    up: DVec3,
    /// Cut this far before the seat, toward the eye.
    cut: Option<f64>,
    welds: bool,
}

fn aspects(project: &Project, g: &ConnectionGeom) -> Vec<Aspect> {
    let Some((at, along, left)) = g.seat else { return Vec::new() };
    // How far the parts reach from the seat along a direction.
    let reach = |dir: DVec3| {
        let all = g.plates.iter().flat_map(Plate::faces).flatten();
        all.map(|p| (p - at).dot(dir)).fold(0.0, f64::max)
    };
    let side = |key, right, up| Aspect { key, right, up, cut: None, welds: false };
    let upright = matches!(project.element(g.member).map(|e| &e.kind), Some(ElementKind::Column(_)));
    if upright {
        // Along a column: `along` is up, `left` one of the section's axes.
        let depth = if g.kind == K::BasePlate { left } else { left.cross(DVec3::Z) };
        let across = DVec3::Z.cross(depth);
        let mut out = vec![Aspect { welds: true, ..side("steel-view-side", depth, DVec3::Z) }];
        out.push(side("steel-view-front", across, DVec3::Z));
        let over = reach(DVec3::Z) + 0.02;
        out.push(Aspect { cut: Some(over), ..side("steel-view-plan", depth, across) });
        return out;
    }
    let flat = DVec3::new(along.x, along.y, 0.0).normalize_or_zero();
    // Between the flanges of its column the joint is seen past the nearer one.
    let cut = g.recessed.then(|| reach(-DVec3::Z.cross(flat)) + 0.005);
    let mut out = vec![Aspect { welds: true, cut, ..side("steel-view-side", flat, DVec3::Z) }];
    match g.kind {
        K::Gusset => {}
        K::BeamSplice => {
            out.push(side("steel-view-top", flat, DVec3::Z.cross(flat)));
            out.push(Aspect { cut: Some(0.0), ..side("steel-view-cut", DVec3::Z.cross(flat), DVec3::Z) });
        }
        _ => {
            // From the beam to what it meets, just past the plates.
            let right = (-flat).cross(DVec3::Z);
            out.push(Aspect { cut: Some(reach(flat) + 0.02), ..side("steel-view-front", right, DVec3::Z) });
            if g.plates.iter().any(|p| p.part == Part::FlangeTop) {
                out.push(side("steel-view-top", flat, DVec3::Z.cross(flat)));
            }
        }
    }
    out
}

/// A plate lying flat in a view: its corners' box, the holes through it
/// there and, of one cut to an outline, its corners.
struct Facing {
    lo: DVec2,
    hi: DVec2,
    holes: Vec<DVec2>,
    outline: Option<Vec<DVec2>>,
}

fn facing(g: &ConnectionGeom, f: &Frame) -> Vec<Facing> {
    let mut out: Vec<Facing> = Vec::new();
    let mut add = |points: Vec<DVec3>, holes: &[cc_geom::connection::Hole], normal: DVec3, cut: bool| {
        if normal.dot(f.forward).abs() < 0.999 {
            return;
        }
        let pts: Vec<DVec2> = points.iter().map(|p| f.project(*p)).collect();
        let lo = pts.iter().fold(DVec2::INFINITY, |m, p| m.min(*p));
        let hi = pts.iter().fold(DVec2::NEG_INFINITY, |m, p| m.max(*p));
        let holes: Vec<DVec2> = holes
            .iter()
            .filter(|h| h.axis.dot(f.forward).abs() > 0.999)
            .map(|h| f.project(h.at))
            .filter(|q| q.cmpge(lo).all() && q.cmple(hi).all())
            .collect();
        // The same plate on the other side of a web is not dimensioned twice.
        let new = !out.iter().any(|o| o.lo.distance(lo) < 1e-3 && o.hi.distance(hi) < 1e-3);
        if (cut || !holes.is_empty()) && new {
            out.push(Facing { lo, hi, holes, outline: cut.then_some(pts) });
        }
    };
    for p in &g.plates {
        for b in &p.blocks {
            add(b.faces().into_iter().flatten().collect(), &p.holes, b.z(), false);
        }
        for b in &p.prisms {
            let cut = matches!(p.part, Part::Gusset | Part::HaunchWeb);
            add(b.outline.iter().map(|q| b.corner(*q, 0.0)).collect(), &p.holes, b.z(), cut);
        }
    }
    // Largest first: its dimensions go outermost.
    out.sort_by(|a, b| (b.hi - b.lo).element_product().total_cmp(&(a.hi - a.lo).element_product()));
    out.truncate(3);
    out
}

/// Along a brace: its bolts, one from the next, and from the last to the
/// end of the plate.
fn along_brace(d: &mut Drawing2D, g: &ConnectionGeom, f: &Frame, outline: &[DVec2], k: f64) {
    let Some((_, along, _)) = g.seat else { return };
    let origin = f.project(f.origin);
    let u = (f.project(f.origin + along) - origin).normalize_or_zero();
    let mut at: Vec<f64> = g.bolts.iter().map(|b| (f.project(b.shank.a) - origin).dot(u)).collect();
    let Some(first) = g.bolts.first().map(|b| f.project(b.shank.a)) else { return };
    let v = u.perp();
    let line = first.dot(v) - origin.dot(v);
    // Where the plate ends on the brace's line.
    let ends = (0..outline.len()).filter_map(|i| {
        let (p, q) = (outline[i] - origin, outline[(i + 1) % outline.len()] - origin);
        let (a, b) = (p.dot(v) - line, q.dot(v) - line);
        ((a <= 0.0) != (b <= 0.0)).then(|| p.lerp(q, a / (a - b)).dot(u))
    });
    at.extend(ends.reduce(f64::max));
    // On the side of the brace where there is less plate.
    let reach = |s: f64| outline.iter().map(|q| s * ((*q - origin).dot(v) - line)).fold(0.0, f64::max);
    let side = if reach(1.0) <= reach(-1.0) { 1.0 } else { -1.0 };
    chain(d, origin + v * line, u, v, &at, side * (reach(side) + STEP * k), k);
}

fn aspect(
    project: &Project,
    geom: &ModelGeometry,
    g: &ConnectionGeom,
    (model, bolts): (&ModelGeometry, &[cc_geom::Solid]),
    a: &Aspect,
    rows: &[PlateRow],
    k: f64,
    label: Label,
) -> Drawing2D {
    let Some((at, ..)) = g.seat else { return Drawing2D::default() };
    // `right = forward x up`.
    let forward = a.up.cross(a.right).normalize_or_zero();
    let mut frame = Frame::looking(at, forward);
    (frame.right, frame.up) = (a.right, a.up);
    if let Some(cut) = a.cut {
        frame.origin = at - forward * cut;
        frame.near = Some(0.0);
    }
    let mut d = colored::view(project, g, model, bolts, &frame, (true, k));
    let Some((lo, hi)) = d.bounds() else { return d };
    let project2 = |p: DVec3| frame.project(p);
    let id = Some(g.element);
    let anchors = g.kind == K::BasePlate;
    for b in &g.bolts {
        let axis = (b.shank.b - b.shank.a).normalize_or_zero();
        let along = axis.dot(forward).abs();
        let r = b.shank.diameter / 2.0;
        if along > 0.999 {
            let c = project2(b.shank.a);
            let arm = r + 1.5 * k;
            d.line(c - DVec2::X * arm, c + DVec2::X * arm, LineStyle::Center, id);
            d.line(c - DVec2::Y * arm, c + DVec2::Y * arm, LineStyle::Center, id);
        } else if along < 1e-3 {
            // From the side: its axis, and an anchor's whole rod.
            let (p, q) = (project2(b.shank.a), project2(b.shank.b));
            let u = (q - p).normalize_or_zero();
            d.line(p - u * (2.0 * k), q + u * (2.0 * k), LineStyle::Center, id);
            if anchors {
                let h = u.perp() * r;
                d.polyline(&[p + h, q + h, q - h, p - h], true, LineStyle::Projection, id);
            }
        }
    }
    // Dimensions: of each plate that faces the eye, below and to the right.
    let (mut low, mut wide) = (lo.y - 2.0 * k, hi.x + 2.0 * k);
    if anchors {
        let ends = g.bolts.iter().flat_map(|b| [b.shank.a, b.shank.b]).map(project2);
        low = low.min(ends.fold(f64::INFINITY, |m, q| m.min(q.y)) - 2.0 * k);
    }
    let plates = facing(g, &frame);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let mut across: Vec<(f64, f64, Vec<f64>)> = Vec::new();
    let mut down: Vec<(f64, f64, Vec<f64>)> = Vec::new();
    for f in &plates {
        // Of a plate cut to an outline, where its corners are; of another, its holes.
        let inner = f.outline.as_ref().unwrap_or(&f.holes);
        let xs = inner.iter().map(|h| h.x).chain([f.lo.x, f.hi.x]);
        let ys = inner.iter().map(|h| h.y).chain([f.lo.y, f.hi.y]);
        // Plates side by side share a line of dimensions.
        match across.iter_mut().find(|a| near(a.0, f.lo.y) && near(a.1, f.hi.y)) {
            Some(a) => a.2.extend(xs),
            None => across.push((f.lo.y, f.hi.y, xs.collect())),
        }
        match down.iter_mut().find(|a| near(a.0, f.lo.x) && near(a.1, f.hi.x)) {
            Some(a) => a.2.extend(ys),
            None => down.push((f.lo.x, f.hi.x, ys.collect())),
        }
    }
    if let Some(ring) = plates.iter().find_map(|f| f.outline.as_ref()).filter(|_| g.kind == K::Gusset) {
        along_brace(&mut d, g, &frame, ring, k);
    }
    let tidy = |all: Vec<(f64, f64, Vec<f64>)>| {
        let mut out: Vec<Vec<f64>> = Vec::new();
        for (_, _, mut at) in all {
            at.sort_by(f64::total_cmp);
            at.dedup_by(|a, b| near(*a, *b));
            if !out.iter().any(|o| o.len() == at.len() && o.iter().zip(&at).all(|(a, b)| near(*a, *b))) {
                out.push(at);
            }
        }
        out
    };
    for xs in tidy(across) {
        low -= STEP * k;
        chain(&mut d, DVec2::new(0.0, low + STEP * k), DVec2::X, DVec2::Y, &xs, -STEP * k, k);
    }
    for ys in tidy(down) {
        wide += STEP * k;
        chain(&mut d, DVec2::new(wide - STEP * k, 0.0), DVec2::Y, DVec2::X, &ys, STEP * k, k);
    }
    // From the beam's top to its first row, and its gap, seen from the side.
    if a.welds
        && !anchors
        && matches!(g.kind, K::FinPlate | K::ClipAngle | K::FlangeWelds | K::FlangePlates | K::EndPlate)
    {
        let top = geom.beams.get(&g.member).map(|b| {
            let u = if g.end == cc_core::connection::MemberEnd::Start { b.start_ext.0 } else { b.end_ext.0 };
            project2(b.world(u, 0.0).extend(b.z_at(u).1))
        });
        let first = g.bolts.iter().map(|b| project2(b.shank.a).y).reduce(f64::max);
        if let (Some(top), Some(first)) = (top, first)
            && (top.y - first).abs() > 1e-3
        {
            let x = lo.x - 2.0 * k;
            chain(&mut d, DVec2::new(x, 0.0), DVec2::Y, DVec2::X, &[top.y, first], -STEP * k, k);
        }
        if let Some(top) = top.filter(|t| t.x > 5e-4) {
            chain(&mut d, DVec2::new(0.0, hi.y + 2.0 * k), DVec2::X, DVec2::Y, &[0.0, top.x], STEP * k, k);
        }
    }
    if anchors && a.up == DVec3::Z {
        // Down an anchor: what stands over the plate, the plate, the mortar, what is in the concrete.
        let mut zs = vec![0.0];
        let t = g.plates.first().map_or(0.0, |p| p.sizes().0);
        zs.push(-t);
        if let Some(c) = spec(project, g.element) {
            zs.push(-t - c.params.grout);
            let ground = frame.project(at - DVec3::Z * (t + c.params.grout)).y;
            d.line(DVec2::new(lo.x, ground), DVec2::new(hi.x, ground), LineStyle::Hidden, id);
        }
        zs.extend(g.bolts.first().into_iter().flat_map(|b| [b.shank.a.z - at.z, b.shank.b.z - at.z]));
        wide += STEP * k;
        chain(&mut d, DVec2::new(wide - STEP * k, 0.0), DVec2::Y, DVec2::X, &zs, STEP * k, k);
    }
    if a.welds {
        colored::numbers(&mut d, g, rows, &frame, (lo, hi), k);
        let mut seen = Vec::new();
        let mut n = 0.0;
        for w in &g.welds {
            // One arrow for each thing welded; a gusset's two sides are two.
            let place = if g.kind == K::Gusset { (w.at.x * 1e3 + w.at.z * 7e3).round() as i64 } else { 0 };
            let key = (w.what, w.kind, (w.leg * 1e4).round() as i64, w.both, w.field, place);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let q = project2(w.at);
            // Up and out, on the side the weld is nearer to.
            let left = q.x < (lo.x + hi.x) / 2.0;
            let x = if left { lo.x - (12.0 + 4.0 * n) * k } else { hi.x + (12.0 + 4.0 * n) * k };
            weld_symbol(&mut d, w, q, DVec2::new(x, hi.y + (10.0 + 9.0 * n) * k), k, label);
            n += 1.0;
        }
    }
    let (lo, hi) = d.bounds().unwrap_or((lo, hi));
    let mid = DVec2::new((lo.x + hi.x) / 2.0, lo.y - 6.0 * k);
    d.text_at(mid, label(a.key), NOTE, Anchor::CenterBottom, 0.0);
    d
}

fn joint(project: &Project, geom: &ModelGeometry, id: ElementId, scale: u32, label: Label) -> Drawing2D {
    let k = f64::from(scale.max(1)) / 1000.0;
    let mut d = Drawing2D::default();
    let found = geom.connections.get(&id).filter(|g| g.warning.is_none()).zip(spec(project, id));
    let Some((g, c)) = found else {
        d.text_at(DVec2::ZERO, label("steel-joint-gone"), TITLE, Anchor::LeftBottom, 0.0);
        return d;
    };
    let Some((at, along, _)) = g.seat else { return d };
    let flat = DVec3::new(along.x, along.y, 0.0).try_normalize();
    let x = flat.or_else(|| g.seat.map(|s| s.2)).unwrap_or(DVec3::X);
    let axes = (at, x, DVec3::Z.cross(x), DVec3::Z);
    let (rows, bolts) = (plate_rows(project, geom, &[id]), colored::bolts(g));
    // The joint in three dimensions, then its views in a row.
    let frame = colored::from_corner(g, at, x);
    let mut whole = colored::view(project, g, &piece(geom, g, axes, ROUND_ABOUT), &bolts, &frame, (false, k));
    if let Some((lo, hi)) = whole.bounds() {
        whole.text_at(
            DVec2::new((lo.x + hi.x) / 2.0, lo.y - 6.0 * k),
            label("steel-view-3d"),
            NOTE,
            Anchor::CenterBottom,
            0.0,
        );
    }
    let gap = 10.0 * k;
    let (mut right, mut top, mut low, mut widest) = (0.0, 0.0, 0.0_f64, 0.0_f64);
    let model = piece(geom, g, axes, AROUND);
    let views = aspects(project, g);
    let views = views.iter().map(|a| aspect(project, geom, g, (&model, &bolts), a, &rows, k, label));
    for part in std::iter::once(whole).chain(views) {
        let wide = part.bounds().map_or(0.0, |(lo, hi)| hi.x - lo.x);
        // On to the next row when it does not fit in this one.
        if right > 0.0 && right + wide > ROW * k {
            (right, top) = (0.0, low - gap);
        }
        if let Some((lo, hi)) = colored::put(&mut d, DVec2::new(right, top), part) {
            (right, low, widest) = (hi.x + gap, low.min(lo.y), widest.max(hi.x));
        }
    }
    let mut params = c.params;
    params.reset_out_of_range(c.kind);
    let hole = params.hole_diameter();
    // Each plate on its own, twice as large while they go under the views.
    let plates = |by: f64| colored::apart(g, &rows, hole, by, k, label);
    let wide = |d: &Drawing2D| d.bounds().map_or(0.0, |(lo, hi)| hi.x - lo.x);
    let large = plates(2.0);
    let (plates, by) = if wide(&large) <= ROW * k { (large, 2) } else { (plates(1.0), 1) };
    let mut top = low - gap;
    if !rows.is_empty() {
        let title = format!(
            "{} 1:{}",
            label("steel-plates-apart"),
            format::number(f64::from(scale.max(1)) / f64::from(by), usize::from(scale % by != 0))
        );
        d.text_at(DVec2::new(0.0, top - NOTE * k), title, NOTE + 0.4, Anchor::LeftBottom, 0.0);
        top -= 7.0 * k;
        if let Some((_, hi)) = colored::put(&mut d, DVec2::new(0.0, top), plates) {
            widest = widest.max(hi.x);
        }
    }
    // What it is, how many there are and what it takes.
    let marks = marks(project, geom, label);
    let name = marks.get(&id).cloned().unwrap_or_default();
    let alike = marks.values().filter(|m| **m == name).count();
    // Beside the views: its lists, then what is written.
    let side = widest + gap;
    let mut lists = Vec::new();
    if !rows.is_empty() {
        lists.push(("steel-plates", plates_table(&rows, true, label)));
    }
    let bolts = bolt_rows(project, geom, &[id]);
    if !bolts.is_empty() {
        lists.push(("steel-bolts", bolts_table(&bolts, label)));
    }
    if !g.welds.is_empty() {
        lists.push(("steel-welds", welds_table(g, &c.spec.electrode, label)));
    }
    let mut y = 0.0;
    for (title, t) in lists {
        let part = drawing_split(&t, &label(title), scale, label, &|_| String::new(), Split::default());
        if let Some((lo, _)) = colored::put(&mut d, DVec2::new(side, y), part) {
            y = lo.y - 6.0 * k;
        }
    }
    y -= TITLE * k;
    let mut write = |d: &mut Drawing2D, text: String, size: f64, color: Option<[u8; 3]>| {
        d.styled_text(DVec2::new(side, y), text, size, (Anchor::LeftBottom, 0.0), None, (color, &Default::default()));
        y -= size * 1.8 * k;
    };
    write(&mut d, format!("{name} – {} ({alike}x)", label(c.kind.key())), TITLE, None);
    let now = profile_of(project, c.member);
    if !c.spec.profile.is_empty() && c.spec.profile != now {
        write(&mut d, format!("{}: {}", label("steel-other-profile"), c.spec.profile), NOTE, Some(RED));
    } else if !c.spec.standard.is_empty() {
        write(&mut d, format!("{}: {}", label("steel-standard"), c.spec.standard), NOTE, None);
    }
    if g.welds.iter().any(|w| w.kind == WeldKind::Unsized) {
        write(&mut d, label("steel-weld-unsized"), NOTE, None);
    }
    if !g.copes.is_empty() {
        let text: Vec<String> = g.copes.iter().map(|c| format!("{} x {}", mm(c.length), mm(c.depth))).collect();
        write(&mut d, format!("{} {}", label("steel-cope"), text.join(", ")), NOTE, None);
    }
    // Of those alike, the most of each force.
    let those: Vec<ElementId> = marks.iter().filter(|(_, m)| **m == name).map(|(id, _)| *id).collect();
    let forces = those.iter().filter_map(|id| spec(project, *id)?.spec.forces).reduce(|a, b| {
        let more = |a: f64, b: f64| if b.abs() > a.abs() { b } else { a };
        JointForces { n: more(a.n, b.n), v: more(a.v, b.v), m: more(a.m, b.m) }
    });
    if let Some(f) = forces {
        let n = |v: f64| format::number(v, 1);
        write(&mut d, format!("Nd = {} kN   Vd = {} kN   Md = {} kN·m", n(f.n), n(f.v), n(f.m)), NOTE, None);
    }
    write(&mut d, label("steel-in-mm"), NOTE, None);
    if !those.is_empty() && those.iter().all(|id| checked(project, geom, *id)) {
        write(&mut d, label("steel-checked"), NOTE, None);
    } else {
        write(&mut d, label("steel-not-checked"), NOTE + 0.6, Some(RED));
    }
    let legend = colored::legend(g, k, label);
    colored::put(&mut d, DVec2::new(side, y), legend);
    d
}

pub(crate) fn cells(all: Vec<String>) -> Vec<Cell> {
    all.into_iter().map(Cell::Text).collect()
}

/// The plates, with the numbers a detail gives them when `numbered`.
fn plates_table(plates: &[PlateRow], numbered: bool, label: Label) -> Table {
    let weight: f64 = plates.iter().map(|r| r.mass * r.count as f64).sum();
    let count: usize = plates.iter().map(|r| r.count).sum();
    let rows = plates
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut what = label(part_key(r.part));
            if r.shaped {
                what = format!("{what} ({})", label("steel-shaped"));
            }
            if numbered {
                what = format!("{} {} – {what}", label("steel-number"), i + 1);
            }
            Row::new(
                ElementId(0),
                cells(vec![
                    what,
                    plate_text(r.part, r.sizes),
                    r.steel.clone(),
                    r.count.to_string(),
                    kg(r.mass),
                    kg(r.mass * r.count as f64),
                ]),
            )
        })
        .collect();
    let blank = String::new;
    table(
        vec![
            "steel-col-part",
            "steel-col-size",
            "steel-col-steel",
            "steel-col-count",
            "steel-col-mass-each",
            "steel-col-mass",
        ],
        rows,
        vec![label("steel-total"), blank(), blank(), count.to_string(), blank(), kg(weight)],
    )
}

fn bolts_table(bolts: &[BoltRow], label: Label) -> Table {
    let rows = bolts
        .iter()
        .map(|r| {
            Row::new(
                ElementId(0),
                cells(vec![
                    label(if r.anchor { "steel-anchor" } else { "steel-bolt" }),
                    format!("Ø{}", mm(r.diameter)),
                    r.grade.clone(),
                    if r.anchor { "–".into() } else { mm(r.grip) },
                    mm(r.length),
                    r.count.to_string(),
                    r.nuts.to_string(),
                    r.washers.to_string(),
                ]),
            )
        })
        .collect();
    table(
        vec![
            "steel-col-kind",
            "steel-col-diameter",
            "steel-col-grade",
            "steel-col-grip",
            "steel-col-least-length",
            "steel-col-count",
            "steel-col-nuts",
            "steel-col-washers",
        ],
        rows,
        Vec::new(),
    )
}

/// The welds of a joint, those alike together, both sides counted.
fn welds_table(g: &ConnectionGeom, electrode: &str, label: Label) -> Table {
    let mut all: Vec<(String, bool, f64)> = Vec::new();
    for w in g.welds.iter().filter(|w| !w.shared) {
        let kind = match w.kind {
            WeldKind::Fillet => format!("{} {}", label("steel-weld-fillet"), mm(w.leg)),
            WeldKind::Unsized => format!("{} ?", label("steel-weld-fillet")),
            WeldKind::Penetration => label("steel-weld-through"),
        };
        let long = w.length * if w.both { 2.0 } else { 1.0 };
        match all.iter_mut().find(|a| a.0 == kind && a.1 == w.field) {
            Some(a) => a.2 += long,
            None => all.push((kind, w.field, long)),
        }
    }
    let rows = all
        .into_iter()
        .map(|(kind, field, long)| {
            let place = label(if field { "steel-in-field" } else { "steel-in-shop" });
            Row::new(ElementId(0), cells(vec![kind, place, mm(long), electrode.to_string()]))
        })
        .collect();
    table(vec!["steel-col-kind", "steel-col-place", "steel-col-weld-length", "steel-electrode"], rows, Vec::new())
}

// ---- The bases ----------------------------------------------------------------

pub(crate) fn table(headers: Vec<&'static str>, rows: Vec<Row>, totals: Vec<String>) -> Table {
    let align = headers.iter().enumerate().map(|(i, _)| if i == 0 { ColumnAlign::Auto } else { ColumnAlign::Center });
    Table { align: align.collect(), headers, rows, totals, ..Default::default() }
}

fn bases(project: &Project, geom: &ModelGeometry, level: LevelId, view: &View, label: Label) -> Drawing2D {
    let k = f64::from(view.scale.max(1)) / 1000.0;
    let mut d = Drawing2D::default();
    for e in project.elements.values() {
        if let ElementKind::Grid(grid) = &e.kind {
            let placement = view.tags.get(&e.id).copied().unwrap_or_default();
            let look = (view.scale, placement, Default::default());
            crate::annotate::grid_line(&mut d, project, e, grid, (grid.start, grid.end), look);
        }
    }
    grid_chains(&mut d, project, k);
    let marks = marks(project, geom, label);
    let mut kinds: BTreeMap<String, (ElementId, usize)> = BTreeMap::new();
    for (id, g) in &geom.connections {
        let on = g.kind == K::BasePlate && project.element(g.member).is_some_and(|m| m.level == level);
        let (true, Some(mark), Some((at, up, depth))) = (on, marks.get(id), g.seat) else { continue };
        let own = Some(*id);
        let flat = |p: DVec3| DVec2::new(p.x, p.y);
        if let Some(section) = project.element(g.member).and_then(|e| match &e.kind {
            ElementKind::Column(c) => {
                let data = &project.element_type(e.type_id)?.data;
                Some(cc_geom::column_outline(project, data, c.position, c.rotation_deg))
            }
            _ => None,
        }) {
            d.cut_fill(section.clone(), [60, 64, 70, 255], Some(g.member));
            d.polyline(&section, true, LineStyle::Cut, Some(g.member));
        }
        let Some(b) = g.plates.first().and_then(|p| p.blocks.first()) else { continue };
        let (x, y) = (b.x * (b.size.x / 2.0), b.y * (b.size.y / 2.0));
        let ring: Vec<DVec2> = [-x - y, x - y, x + y, y - x].map(|q| flat(b.center + q)).to_vec();
        d.polyline(&ring, true, LineStyle::Projection, own);
        for bolt in &g.bolts {
            let c = flat(bolt.shank.a);
            let r = bolt.shank.diameter / 2.0;
            d.arc(c, r, 0.0, std::f64::consts::TAU, LineStyle::Projection, own);
            let arm = r + 0.8 * k;
            d.line(c - DVec2::X * arm, c + DVec2::X * arm, LineStyle::Center, own);
            d.line(c - DVec2::Y * arm, c + DVec2::Y * arm, LineStyle::Center, own);
        }
        let hi = ring.iter().fold(DVec2::NEG_INFINITY, |m, p| m.max(*p));
        d.text_at(hi + DVec2::splat(k), mark.clone(), 2.5, Anchor::LeftBottom, 0.0);
        let first = !kinds.contains_key(mark);
        kinds.entry(mark.clone()).or_insert((*id, 0)).1 += 1;
        if first {
            // The anchors of each kind, dimensioned once.
            let (u, v) = (flat(depth), flat(up.cross(depth)));
            let across =
                |dir: DVec2| -> Vec<f64> { g.bolts.iter().map(|b| (flat(b.shank.a) - flat(at)).dot(dir)).collect() };
            for (dir, side) in [(u, v), (v, u)] {
                let edge = ring.iter().map(|p| (*p - flat(at)).dot(side)).fold(f64::INFINITY, f64::min);
                let mut at_ = across(dir);
                let ends = ring.iter().map(|p| (*p - flat(at)).dot(dir));
                at_.extend(ends);
                chain(&mut d, flat(at) + side * edge, dir, side, &at_, -STEP * k, k);
            }
        }
    }
    let lo = d.bounds().map_or(DVec2::ZERO, |(lo, _)| lo);
    let mut rows = Vec::new();
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by(|a, b| cc_core::natural_cmp(&a.0, &b.0));
    for (mark, (id, count)) in &kinds {
        let (Some(g), Some(c)) = (geom.connections.get(id), spec(project, *id)) else { continue };
        let p = &c.params;
        let sizes = g.plates.first().map_or((0.0, 0.0, 0.0), Plate::sizes);
        let top = g.seat.map_or(0.0, |s| s.0.z);
        let cells = [
            mark.clone(),
            count.to_string(),
            plate_text(Part::Base, sizes),
            c.spec.steel.clone(),
            format!("{} Ø{}", g.bolts.len(), mm(p.bolt_diameter)),
            c.spec.bolts.clone(),
            mm(p.hole_diameter()),
            mm(p.anchor_length),
            if p.projection > 0.0 { mm(p.projection) } else { "–".into() },
            if p.grout > 0.0 { mm(p.grout) } else { "–".into() },
            format::number(top, 3),
        ];
        rows.push(Row::new(*id, cells.into_iter().map(Cell::Text).collect()));
    }
    let headers = [
        "steel-col-mark",
        "steel-col-count",
        "steel-col-plate",
        "steel-col-steel",
        "steel-col-anchors",
        "steel-col-grade",
        "steel-col-hole",
        "steel-col-embed",
        "steel-col-projection",
        "steel-col-grout",
        "steel-col-top",
    ];
    let t = table(headers.to_vec(), rows, Vec::new());
    let list = drawing_split(&t, &label("steel-bases"), view.scale, label, &|_| String::new(), Split::default());
    let drop = list.bounds().map_or(0.0, |(_, hi)| hi.y);
    let shift = DVec2::new(lo.x, lo.y - drop - 10.0 * k);
    let below = list.bounds().map_or(0.0, |(lo, _)| lo.y) + shift.y;
    d.prims.extend(list.prims.iter().map(|p| p.mapped(|q| q + shift)));
    let here = |id: &ElementId| {
        let g = &geom.connections[id];
        g.kind == K::BasePlate && project.element(g.member).is_some_and(|m| m.level == level)
    };
    if marks.keys().any(|id| here(id) && !checked(project, geom, *id)) {
        unchecked(&mut d, DVec2::new(lo.x, below - 5.0 * k), label);
    }
    d
}

/// Dimensions between the parallel grids, inside the end they start at.
pub(crate) fn grid_chains(d: &mut Drawing2D, project: &Project, k: f64) {
    let grids: Vec<(DVec2, DVec2)> = project
        .elements
        .values()
        .filter_map(|e| match &e.kind {
            ElementKind::Grid(g) if g.start.distance(g.end) > 1e-6 => Some((g.start, g.end)),
            _ => None,
        })
        .collect();
    let mut done: Vec<DVec2> = Vec::new();
    for (a, b) in &grids {
        let dir = (*b - *a).normalize_or_zero();
        if done.iter().any(|o| o.perp_dot(dir).abs() < 1e-3) {
            continue;
        }
        done.push(dir);
        let same = |q: &&(DVec2, DVec2)| (q.1 - q.0).normalize_or_zero().perp_dot(dir).abs() < 1e-3;
        let start = grids.iter().filter(same).map(|g| g.0.dot(dir).min(g.1.dot(dir))).fold(f64::NEG_INFINITY, f64::max);
        let normal = dir.perp();
        let at: Vec<f64> = grids.iter().filter(same).map(|g| g.0.dot(normal)).collect();
        chain(d, dir * start, normal, dir, &at, 1.2 * STEP * k, k);
    }
}

// ---- The lists -----------------------------------------------------------------

/// The tables of the steel structure: its profiles, its plates, its bolts,
/// and what it all weighs. Each with the key of its title.
pub fn material_tables(project: &Project, geom: &ModelGeometry, label: Label) -> Vec<(&'static str, Table)> {
    let t = takeoff(project, geom, label);
    let text = |cells: Vec<String>| cells.into_iter().map(Cell::Text).collect::<Vec<_>>();
    let mut out = Vec::new();

    // Members alike: the same profile, material and length to the millimeter.
    let mut same: BTreeMap<(String, String, i64), (&Member, usize)> = BTreeMap::new();
    for m in &t.members {
        let key = (m.profile.clone(), m.material.clone(), -(m.length * 1000.0).round() as i64);
        same.entry(key).or_insert((m, 0)).1 += 1;
    }
    let mut groups: Vec<_> = same.into_values().collect();
    groups.sort_by(|a, b| cc_core::natural_cmp(&a.0.profile, &b.0.profile).then(b.0.length.total_cmp(&a.0.length)));
    let members: f64 = t.members.iter().map(Member::mass).sum();
    let rows = groups
        .iter()
        .map(|(m, n)| {
            let long = m.length * *n as f64;
            Row::new(
                m.element,
                text(vec![
                    m.profile.clone(),
                    m.material.clone(),
                    n.to_string(),
                    format::number(m.length, 3),
                    format::number(long, 2),
                    kg(m.mass_per_meter),
                    kg(long * m.mass_per_meter),
                ]),
            )
        })
        .collect();
    let long: f64 = t.members.iter().map(|m| m.length).sum();
    let blank = String::new;
    out.push((
        "steel-members",
        table(
            vec![
                "steel-col-profile",
                "steel-col-steel",
                "steel-col-count",
                "steel-col-length",
                "steel-col-total-length",
                "steel-col-mass-m",
                "steel-col-mass",
            ],
            rows,
            vec![
                label("steel-total"),
                blank(),
                t.members.len().to_string(),
                blank(),
                format::number(long, 2),
                blank(),
                kg(members),
            ],
        ),
    ));

    let plates = plate_rows(project, geom, &t.joints);
    let weight: f64 = plates.iter().map(|r| r.mass * r.count as f64).sum();
    let nobody = ElementId(0);
    if !plates.is_empty() {
        out.push(("steel-plates", plates_table(&plates, false, label)));
    }
    let bolts = bolt_rows(project, geom, &t.joints);
    if !bolts.is_empty() {
        out.push(("steel-bolts", bolts_table(&bolts, label)));
    }
    let pieces: f64 = t.pieces.iter().map(|p| p.mass).sum();
    if !t.pieces.is_empty() {
        let mut alike: BTreeMap<(String, String, i64), (&Piece, usize)> = BTreeMap::new();
        for p in &t.pieces {
            alike.entry((p.name.clone(), p.material.clone(), (p.mass * 10.0).round() as i64)).or_insert((p, 0)).1 += 1;
        }
        let rows = alike
            .into_values()
            .map(|(p, n)| {
                let kind = label(p.category.key());
                let cells =
                    vec![kind, p.name.clone(), p.material.clone(), n.to_string(), kg(p.mass), kg(p.mass * n as f64)];
                Row::new(p.element, text(cells))
            })
            .collect();
        out.push((
            "steel-pieces",
            table(
                vec![
                    "steel-col-kind",
                    "steel-col-type",
                    "steel-col-steel",
                    "steel-col-count",
                    "steel-col-mass-each",
                    "steel-col-mass",
                ],
                rows,
                vec![label("steel-total"), blank(), blank(), t.pieces.len().to_string(), blank(), kg(pieces)],
            ),
        ));
    }
    let total = members + weight + pieces;
    let mut rows = vec![
        (label("steel-members"), kg(members)),
        (label("steel-plates"), kg(weight)),
        (label("steel-pieces"), kg(pieces)),
        (label("steel-total-kg"), kg(total)),
    ];
    // By the floors there are, else by what a steel building covers.
    let (key, area) = if t.floors > 0.5 { ("steel-per-area", t.floors) } else { ("steel-per-cover", t.covered) };
    if area > 0.5 {
        rows.push((format!("{} ({} m²)", label(key), format::number(area, 1)), kg(total / area)));
    } else {
        rows.push((label("steel-no-area"), "–".into()));
    }
    if t.existing > 0.0 {
        rows.push((label("steel-existing"), kg(t.existing)));
    }
    let rows = rows.into_iter().map(|(a, b)| Row::new(nobody, text(vec![a, b]))).collect();
    out.push(("steel-summary", table(vec!["steel-col-kind", "steel-col-mass"], rows, Vec::new())));
    out
}

/// The most a column of lists is high on paper, mm: what an A3 sheet takes.
const TALL: f64 = 190.0;

fn materials(project: &Project, geom: &ModelGeometry, scale: u32, label: Label) -> Drawing2D {
    let k = f64::from(scale.max(1)) / 1000.0;
    let mut d = Drawing2D::default();
    let (mut x, mut y, mut wide): (f64, f64, f64) = (0.0, 0.0, 0.0);
    let split = Split { max_height: Some(TALL), ..Split::default() };
    for (title, t) in material_tables(project, geom, label) {
        let part = drawing_split(&t, &label(title), scale, label, &|_| String::new(), split);
        let Some((lo, hi)) = part.bounds() else { continue };
        // On in the next column when it does not fit under the last one.
        if y < 0.0 && y - (hi.y - lo.y) < -TALL * k {
            (x, y, wide) = (x + wide + 8.0 * k, 0.0, 0.0);
        }
        d.prims.extend(part.prims.iter().map(|p| p.mapped(|q| q + DVec2::new(x - lo.x, y - hi.y))));
        y -= hi.y - lo.y + 6.0 * k;
        wide = wide.max(hi.x - lo.x);
    }
    let low = d.bounds().map_or(0.0, |(lo, _)| lo.y);
    d.text_at(DVec2::new(0.0, low - 5.0 * k), label("steel-bolts-note"), NOTE, Anchor::LeftBottom, 0.0);
    if geom.connections.values().any(|g| g.warning.is_none() && !checked(project, geom, g.element)) {
        unchecked(&mut d, DVec2::new(0.0, low - 10.0 * k), label);
    }
    d
}
