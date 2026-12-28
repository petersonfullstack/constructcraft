//! What the steel structure is made of, counted from the model: its members
//! by profile, the plates and angles of its connections, their bolts and
//! anchors, and the stairs, railings and other pieces of metal beside them.

use cc_core::connection::ConnectionKind;
use cc_core::{Category, Element, ElementId, ElementKind, MaterialClass, Project, StructuralMaterial};
use cc_geom::ModelGeometry;
use cc_geom::connection::{ConnectionGeom, ConnectionWarning, Part, Plate, Web, web_of};
use cc_geom::rebar::STEEL_DENSITY;
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

/// A column or a beam of steel.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub element: ElementId,
    pub category: Category,
    /// Its mark, "" without one.
    pub mark: String,
    pub profile: String,
    pub material: String,
    /// As it is cut, meters.
    pub length: f64,
    pub mass_per_meter: f64,
    /// Depth and width of its section.
    pub size: DVec2,
    /// Its web and flanges, when it has them.
    pub web: Option<Web>,
}

impl Member {
    pub fn mass(&self) -> f64 {
        self.length * self.mass_per_meter
    }
}

/// Another piece of metal (a stair, a railing, a ladder, a deck).
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub element: ElementId,
    pub category: Category,
    pub name: String,
    pub material: String,
    pub mass: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Takeoff {
    pub members: Vec<Member>,
    /// The connections that built something, in the order of their marks.
    pub joints: Vec<ElementId>,
    pub pieces: Vec<Piece>,
    /// Plan area of the floors, m² (0 without any).
    pub floors: f64,
    /// Area the steel buildings cover, m².
    pub covered: f64,
    /// Kilograms of steel that stood there already, and is in none of the lists.
    pub existing: f64,
    /// The connections that build nothing, and why.
    pub idle: Vec<(ElementId, ConnectionWarning)>,
}

/// Whether an element was there before the work (its phase is the first of several).
fn stood(project: &Project, e: &Element) -> bool {
    project.phases.len() > 1 && project.created_index(e) == 0
}

/// Whether an element stands in the finished building.
fn stands(e: &Element) -> bool {
    e.phase_demolished.is_none()
}

fn metal(project: &Project, material: &str) -> bool {
    project.materials.iter().any(|m| m.name == material && m.identity.class == MaterialClass::Metal)
}

/// The kilograms of a metal by its own density, else steel's.
fn density(project: &Project, material: &str) -> f64 {
    let own = project.materials.iter().find(|m| m.name == material).and_then(|m| m.physical.density);
    own.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(STEEL_DENSITY)
}

fn member(project: &Project, geom: &ModelGeometry, e: &Element) -> Option<Member> {
    let ty = project.element_type(e.type_id)?;
    if project.structural_material(&ty.data) != Some(StructuralMaterial::Steel) {
        return None;
    }
    let length = match &e.kind {
        // The longest side: what the saw is set to.
        ElementKind::Beam(_) => {
            let g = geom.beams.get(&e.id)?;
            (g.end_ext.0 - g.start_ext.0).max(g.end_ext.1 - g.start_ext.1) * g.stretch()
        }
        ElementKind::Column(c) => {
            geom.solids_of(e.id).next()?;
            let (base, top) = project.column_span(e, c);
            let (base, top) = geom.column_z(e.id, (base, top));
            top - base
        }
        _ => return None,
    };
    let area = project.exact_section_area(&ty.data)?;
    let outline = project.type_section(&ty.data)?.outline;
    let (lo, hi) = outline.bbox();
    let profile = crate::annotate::section_label(project, &ty.data).unwrap_or_else(|| ty.name.clone());
    Some(Member {
        element: e.id,
        category: e.category(),
        mark: e.mark.clone(),
        profile,
        material: project.element_material(e).to_string(),
        length: length.max(0.0),
        mass_per_meter: area * STEEL_DENSITY,
        size: hi - lo,
        web: web_of(&outline),
    })
}

/// The steel of the model as `geom` shows it, what is demolished left out.
pub fn takeoff(project: &Project, geom: &ModelGeometry, label: &dyn Fn(&str) -> String) -> Takeoff {
    let mut out = Takeoff::default();
    for e in project.elements.values().filter(|e| stands(e)) {
        if let Some(m) = member(project, geom, e) {
            if stood(project, e) {
                out.existing += m.mass();
            } else {
                out.members.push(m);
            }
            continue;
        }
        if let ElementKind::SteelBuilding(b) = &e.kind {
            out.covered += b.span * b.length();
        }
        let kind = matches!(
            e.category(),
            Category::Stair | Category::Railing | Category::Ramp | Category::Component | Category::Floor
        );
        if e.category() == Category::Floor
            && let Some(solid) = geom.solids_of(e.id).next()
        {
            out.floors += solid.faces.iter().map(|f| f.normal.z.max(0.0) * face_area(&f.verts)).sum::<f64>();
        }
        let material = project.element_material(e);
        if !kind || !metal(project, material) {
            continue;
        }
        let volume = geom.volume(e.id);
        let mass = volume * density(project, material);
        if mass > 0.0 && stood(project, e) {
            out.existing += mass;
        } else if mass > 0.0 {
            out.pieces.push(Piece {
                element: e.id,
                category: e.category(),
                name: project.type_name(e.type_id).to_string(),
                material: material.to_string(),
                mass,
            });
        }
    }
    let marks = marks(project, geom, label);
    let bought = |id: &ElementId| project.element(*id).is_some_and(|e| !stood(project, e));
    out.joints = marks.keys().copied().filter(bought).collect();
    let base = |id: &ElementId| geom.connections[id].kind != ConnectionKind::BasePlate;
    out.joints.sort_by(|a, b| base(a).cmp(&base(b)).then(cc_core::natural_cmp(&marks[a], &marks[b])).then(a.cmp(b)));
    let idle = geom.connections.values().filter_map(|g| Some((g.element, g.warning?)));
    out.idle = idle.filter(|(id, _)| project.element(*id).is_some_and(stands)).collect();
    out
}

fn face_area(ring: &[DVec3]) -> f64 {
    let Some(a) = ring.first() else { return 0.0 };
    ring.windows(2).skip(1).map(|w| (w[0] - *a).cross(w[1] - *a)).sum::<DVec3>().length() / 2.0
}

/// What two connections have in common to be one drawing: the same parts,
/// at the same places, between the same sections.
fn likeness(project: &Project, g: &ConnectionGeom) -> String {
    // Halves of a millimeter fall on one side, whatever their last digits.
    let mm = |v: f64| (v * 1000.0 + 1e-3).round() as i64;
    let section = |id: ElementId| {
        let ty = project.element(id).and_then(|e| project.element_type(e.type_id));
        ty.and_then(|t| crate::annotate::section_label(project, &t.data)).unwrap_or_default()
    };
    let spec = match project.element(g.element).map(|e| &e.kind) {
        Some(ElementKind::Connection(c)) => {
            format!("{}|{}|{}|{}", c.spec.steel, c.spec.bolts, c.spec.electrode, c.spec.standard)
        }
        _ => String::new(),
    };
    let mut plates: Vec<String> = g
        .own_plates()
        .map(|p| {
            let (t, w, l) = p.sizes();
            format!("{:?} {} {} {} {}", p.part, mm(t * 10.0), mm(w), mm(l), (p.volume() * 1e7).round())
        })
        .collect();
    plates.sort();
    // Bolts by where they are from the joint's seat, whichever side is left.
    let mut bolts: Vec<(i64, i64, i64, i64)> = Vec::new();
    if let Some((at, along, left)) = g.seat {
        // Up is up at both ends of a beam, on whichever side their left is.
        let up = along.cross(left);
        let up = if up.z < -1e-6 { -up } else { up };
        bolts.extend(g.bolts.iter().map(|b| {
            let q = (b.shank.a + b.shank.b) / 2.0 - at;
            (mm(q.dot(along)), mm(q.dot(left).abs()), mm(q.dot(up)), mm(b.grip * 10.0))
        }));
        bolts.sort_unstable();
    }
    let welds: Vec<_> =
        g.welds.iter().map(|w| (w.what, w.kind.code(), mm(w.leg * 10.0), mm(w.length / 5.0), w.field)).collect();
    let copes: Vec<_> = g.copes.iter().map(|c| (c.top, mm(c.length), mm(c.depth))).collect();
    let other = g.partner.map(|p| section(p.0)).unwrap_or_default();
    format!(
        "{}|{}|{other}|{spec}|{}|{plates:?}|{bolts:?}|{welds:?}|{copes:?}",
        g.kind.code(),
        section(g.member),
        mm(g.bolt_diameter * 10.0)
    )
}

/// The mark of each connection that built something: those alike share one.
/// A connection keeps the mark it was given, while it is as the first one
/// that has it; the others are numbered on, bases and joints apart, in the
/// order they were placed.
pub fn marks(project: &Project, geom: &ModelGeometry, label: &dyn Fn(&str) -> String) -> BTreeMap<ElementId, String> {
    let there = |g: &&ConnectionGeom| {
        g.warning.is_none()
            && project.element(g.element).is_some_and(stands)
            && project.element(g.member).is_some_and(stands)
    };
    let all: Vec<(ElementId, bool, String)> = geom
        .connections
        .values()
        .filter(there)
        .map(|g| (g.element, g.kind == ConnectionKind::BasePlate, likeness(project, g)))
        .collect();
    let own = |id: ElementId| project.element(id).map(|e| e.mark.trim().to_string()).unwrap_or_default();
    let mut by_mark: BTreeMap<String, String> = BTreeMap::new();
    let mut by_likeness: BTreeMap<String, String> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (id, _, like) in &all {
        let mark = own(*id);
        if !mark.is_empty() && by_mark.entry(mark.clone()).or_insert_with(|| like.clone()) == like {
            by_likeness.entry(like.clone()).or_insert_with(|| mark.clone());
            out.insert(*id, mark);
        }
    }
    let mut next = [0u32; 2];
    for (id, base, like) in &all {
        if out.contains_key(id) {
            continue;
        }
        let mark = by_likeness.entry(like.clone()).or_insert_with(|| {
            let prefix = label(if *base { "steel-mark-base" } else { "steel-mark-joint" });
            loop {
                next[usize::from(!base)] += 1;
                let mark = format!("{prefix}{}", next[usize::from(!base)]);
                if !by_mark.contains_key(&mark) {
                    by_mark.insert(mark.clone(), like.clone());
                    return mark;
                }
            }
        });
        out.insert(*id, mark.clone());
    }
    out
}

/// Plates alike: what they are, thickness, width and length, and how many.
#[derive(Debug, Clone, PartialEq)]
pub struct PlateRow {
    pub part: Part,
    pub sizes: (f64, f64, f64),
    /// Cut to an outline that is no rectangle.
    pub shaped: bool,
    /// Its holes and corners from one another ([`pattern`]).
    pub pattern: Vec<i64>,
    pub steel: String,
    pub count: usize,
    /// Of one, kilograms.
    pub mass: f64,
}

/// Bolts alike.
#[derive(Debug, Clone, PartialEq)]
pub struct BoltRow {
    pub anchor: bool,
    pub diameter: f64,
    pub grade: String,
    /// What it holds together (an anchor: 0).
    pub grip: f64,
    /// The shortest it may be; an anchor's own length.
    pub length: f64,
    pub count: usize,
    pub nuts: usize,
    pub washers: usize,
}

/// The shortest bolt for a grip: the grip, a washer 4 mm thick, and the
/// bolt's diameter and a quarter inch for the nut and its thread, up to the
/// next 5 mm. For 3/4" it is the inch of the RCSC's table (C. J. Carter,
/// "Specifying Bolt Length for High-Strength Bolts", 1996).
pub fn bolt_length(diameter: f64, grip: f64) -> f64 {
    let least = (grip + diameter + 0.004 + 0.00635) * 1000.0;
    (least / 5.0 - 1e-6).ceil() * 5.0 / 1000.0
}

fn spec_of(project: &Project, id: ElementId) -> cc_core::connection::JointSpec {
    match project.element(id).map(|e| &e.kind) {
        Some(ElementKind::Connection(c)) => c.spec.clone(),
        _ => Default::default(),
    }
}

fn mm10(v: f64) -> i64 {
    (v * 1e4).round() as i64
}

/// The plates of `joints`, those alike together, heaviest kinds first.
pub fn plate_rows(project: &Project, geom: &ModelGeometry, joints: &[ElementId]) -> Vec<PlateRow> {
    let mut rows: BTreeMap<(Part, i64, i64, i64, i64, Vec<i64>, String), PlateRow> = BTreeMap::new();
    for g in joints.iter().filter_map(|id| geom.connections.get(id)) {
        let steel = spec_of(project, g.element).steel;
        for p in g.own_plates() {
            let sizes = p.sizes();
            let mass = mass_of(p);
            let part = if p.part == Part::FlangeBottom { Part::FlangeTop } else { p.part };
            let key = (
                part,
                mm10(sizes.0),
                (sizes.1 * 1e3).round() as i64,
                (sizes.2 * 1e3).round() as i64,
                (mass * 1e3).round() as i64,
                pattern(p),
                steel.clone(),
            );
            let row = rows.entry(key).or_insert_with(|| PlateRow {
                part,
                sizes,
                shaped: p.is_shaped(),
                pattern: pattern(p),
                steel: steel.clone(),
                count: 0,
                mass,
            });
            row.count += 1;
        }
    }
    rows.into_values().collect()
}

/// Whether `p` is one of the plates of the row `r`.
pub(super) fn alike(r: &PlateRow, p: &Plate) -> bool {
    let part = if p.part == Part::FlangeBottom { Part::FlangeTop } else { p.part };
    let (a, b) = (r.sizes, p.sizes());
    let near = |a: f64, b: f64, by: f64| (a - b).abs() < by;
    r.part == part
        && near(a.0, b.0, 1e-4)
        && near(a.1, b.1, 1e-3)
        && near(a.2, b.2, 1e-3)
        && near(r.mass, mass_of(p), 2e-3)
        && r.pattern == pattern(p)
}

/// What tells two plates of the same sides apart, whichever way they are
/// turned: how far each hole is from the corners and the other holes, to
/// the millimeter.
fn pattern(p: &Plate) -> Vec<i64> {
    let mut out = Vec::new();
    for (ring, holes, _) in p.drilled() {
        for (i, h) in holes.iter().enumerate() {
            let all = ring.iter().chain(&holes[i + 1..]);
            // The noise of where the joint is goes first.
            out.extend(all.map(|q| ((h.distance(*q) * 1e5).round() / 1e2).round() as i64));
        }
    }
    out.sort_unstable();
    out
}

fn mass_of(p: &Plate) -> f64 {
    p.volume() * STEEL_DENSITY
}

/// The bolts and anchors of `joints`, those alike together.
pub fn bolt_rows(project: &Project, geom: &ModelGeometry, joints: &[ElementId]) -> Vec<BoltRow> {
    let mut rows: BTreeMap<(bool, i64, i64, String), BoltRow> = BTreeMap::new();
    for g in joints.iter().filter_map(|id| geom.connections.get(id)) {
        let grade = spec_of(project, g.element).bolts;
        let anchor = g.kind == ConnectionKind::BasePlate;
        for b in g.own_bolts() {
            let d = b.shank.diameter;
            let length = if anchor { b.shank.length() } else { bolt_length(d, b.grip) };
            let row = rows.entry((anchor, mm10(d), mm10(length), grade.clone())).or_insert_with(|| BoltRow {
                anchor,
                diameter: d,
                grade: grade.clone(),
                grip: if anchor { 0.0 } else { b.grip },
                length,
                count: 0,
                nuts: 0,
                washers: 0,
            });
            row.count += 1;
            row.grip = row.grip.max(if anchor { 0.0 } else { b.grip });
            // A through bolt's first nut is its own head.
            row.nuts += if anchor { b.nuts.len().max(1) } else { 1 };
            row.washers += b.washers.len().max(1);
        }
    }
    rows.into_values().collect()
}
