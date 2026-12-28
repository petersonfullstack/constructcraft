//! Steel and timber connections (see [`cc_core::connection`]): the plates
//! and bolts of each, derived from its member's geometry on every build, so
//! they follow the member. Plates are oriented boxes ([`Block`]), bolts and
//! washers cylinders ([`Rod`]). A connection whose member is missing, or
//! whose member end is not framed as its kind needs, builds nothing and
//! carries a [`ConnectionWarning`].

use crate::{BeamGeom, Solid};
use cc_core::connection::{Connection, ConnectionKind, MemberEnd};
use cc_core::{Category, ElementId, ElementKind, Project};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

pub use crate::joint::{COPE_GAP, Cope, Trim, Web, web_of};

/// End and fin plate bolts are the plate's thickness plus this (nut and head), meters.
pub const BOLT_EXTRA: f64 = 0.02;
/// Washer diameter per bolt diameter.
pub const WASHER_RATIO: f64 = 3.0;
/// A fin plate's height per section height.
pub const FIN_HEIGHT: f64 = 0.8;
/// A hanger's sides per beam height.
pub const HANGER_SIDE: f64 = 0.6;
/// Connections drawn without a metal material in the project.
pub const STEEL_COLOR: [u8; 3] = [150, 156, 162];

/// A box: its center, two square unit axes `x` and `y` (the third is
/// `x × y`) and its size along the three.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub center: DVec3,
    pub x: DVec3,
    pub y: DVec3,
    pub size: DVec3,
}

impl Block {
    pub fn z(&self) -> DVec3 {
        self.x.cross(self.y)
    }

    pub fn volume(&self) -> f64 {
        self.size.x * self.size.y * self.size.z
    }

    /// The six faces, wound outward.
    pub fn faces(&self) -> Vec<Vec<DVec3>> {
        let (x, y, z) = (self.x * (self.size.x / 2.0), self.y * (self.size.y / 2.0), self.z() * (self.size.z / 2.0));
        let p = |i: f64, j: f64, k: f64| self.center + x * i + y * j + z * k;
        vec![
            vec![p(-1.0, -1.0, 1.0), p(1.0, -1.0, 1.0), p(1.0, 1.0, 1.0), p(-1.0, 1.0, 1.0)],
            vec![p(-1.0, -1.0, -1.0), p(-1.0, 1.0, -1.0), p(1.0, 1.0, -1.0), p(1.0, -1.0, -1.0)],
            vec![p(1.0, -1.0, -1.0), p(1.0, 1.0, -1.0), p(1.0, 1.0, 1.0), p(1.0, -1.0, 1.0)],
            vec![p(-1.0, -1.0, -1.0), p(-1.0, -1.0, 1.0), p(-1.0, 1.0, 1.0), p(-1.0, 1.0, -1.0)],
            vec![p(-1.0, 1.0, -1.0), p(-1.0, 1.0, 1.0), p(1.0, 1.0, 1.0), p(1.0, 1.0, -1.0)],
            vec![p(-1.0, -1.0, -1.0), p(1.0, -1.0, -1.0), p(1.0, -1.0, 1.0), p(-1.0, -1.0, 1.0)],
        ]
    }
}

/// A plate of any outline: its corners are `x` and `y` from `origin`, its
/// thickness half to each side of their plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Prism {
    pub origin: DVec3,
    pub x: DVec3,
    pub y: DVec3,
    pub outline: Vec<DVec2>,
    pub thickness: f64,
}

impl Prism {
    pub fn z(&self) -> DVec3 {
        self.x.cross(self.y)
    }

    pub fn area(&self) -> f64 {
        crate::polygon::area(&self.outline).abs()
    }

    pub fn volume(&self) -> f64 {
        self.area() * self.thickness
    }

    /// A corner, on the face toward `z` (`side` 1), the other (-1) or between them (0).
    pub fn corner(&self, q: DVec2, side: f64) -> DVec3 {
        self.origin + self.x * q.x + self.y * q.y + self.z() * (side * self.thickness / 2.0)
    }

    /// Its sides, the longer first.
    pub fn size(&self) -> (f64, f64) {
        let lo = self.outline.iter().fold(DVec2::INFINITY, |m, q| m.min(*q));
        let hi = self.outline.iter().fold(DVec2::NEG_INFINITY, |m, q| m.max(*q));
        let d = hi - lo;
        (d.max_element(), d.min_element())
    }

    /// Its faces, wound outward.
    pub fn faces(&self) -> Vec<Vec<DVec3>> {
        let ring = crate::polygon::ccw(&self.outline);
        if ring.len() < 3 {
            return Vec::new();
        }
        let mut faces: Vec<Vec<DVec3>> = Vec::new();
        for t in crate::polygon::triangulate_with_holes(&ring, &[]) {
            faces.push(t.iter().map(|q| self.corner(*q, 1.0)).collect());
            faces.push(t.iter().rev().map(|q| self.corner(*q, -1.0)).collect());
        }
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            faces.push(vec![self.corner(*a, -1.0), self.corner(b, -1.0), self.corner(b, 1.0), self.corner(*a, 1.0)]);
        }
        faces
    }
}

/// A cylinder from `a` to `b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rod {
    pub a: DVec3,
    pub b: DVec3,
    pub diameter: f64,
}

impl Rod {
    pub fn length(&self) -> f64 {
        self.a.distance(self.b)
    }

    /// The faces of a hexagonal bar as wide across its flats (a head or a nut).
    fn hexagon(&self) -> Vec<Vec<DVec3>> {
        let Some(axis) = (self.b - self.a).try_normalize() else { return Vec::new() };
        let (x, y) = axis.any_orthonormal_pair();
        let r = self.diameter / 3f64.sqrt();
        let ring = |c: DVec3| -> Vec<DVec3> {
            (0..6)
                .map(|i| DVec2::from_angle(f64::from(i) * std::f64::consts::FRAC_PI_3) * r)
                .map(|q| c + x * q.x + y * q.y)
                .collect()
        };
        let (low, high) = (ring(self.a), ring(self.b));
        let mut faces: Vec<Vec<DVec3>> = vec![low.iter().rev().copied().collect(), high.clone()];
        for i in 0..6 {
            let j = (i + 1) % 6;
            faces.push(vec![low[i], low[j], high[j], high[i]]);
        }
        faces
    }
}

/// A bolt (or anchor bolt), its washers, its head and nuts.
#[derive(Debug, Clone, PartialEq)]
pub struct Bolt {
    pub shank: Rod,
    pub washers: Vec<Rod>,
    pub nuts: Vec<Rod>,
    /// Thickness of what it holds together.
    pub grip: f64,
    /// Put in the field, not in the shop.
    pub field: bool,
    /// Of `grip`, what is not the connection's own: the web or the flange it is bolted to.
    pub support: f64,
    /// Another connection's bolt goes through the same hole and counts for both.
    pub shared: bool,
}

impl Bolt {
    /// A bare one.
    pub(crate) fn plain(shank: Rod, grip: f64) -> Bolt {
        Bolt { shank, washers: Vec::new(), nuts: Vec::new(), grip, field: true, support: 0.0, shared: false }
    }
}

/// A hole through a plate: a point on its axis and the axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hole {
    pub at: DVec3,
    pub axis: DVec3,
    pub diameter: f64,
}

/// What a plate is in its connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    Base,
    End,
    Fin,
    Angle,
    FlangeTop,
    FlangeBottom,
    /// On a splice's web.
    Web,
    /// Between two columns.
    Cap,
    Gusset,
    HaunchWeb,
    HaunchFlange,
    Stiffener,
    Hanger,
}

impl Part {
    pub fn code(self) -> &'static str {
        match self {
            Part::Base => "base",
            Part::End => "end",
            Part::Fin => "fin",
            Part::Angle => "angle",
            Part::FlangeTop => "flange_top",
            Part::FlangeBottom => "flange_bottom",
            Part::Web => "web",
            Part::Cap => "cap",
            Part::Gusset => "gusset",
            Part::HaunchWeb => "haunch_web",
            Part::HaunchFlange => "haunch_flange",
            Part::Stiffener => "stiffener",
            Part::Hanger => "hanger",
        }
    }
}

/// A plate: one box, or several for a bent plate or an angle (a hanger's
/// base and sides, an angle's legs), or a cut outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Plate {
    pub part: Part,
    pub blocks: Vec<Block>,
    pub prisms: Vec<Prism>,
    pub holes: Vec<Hole>,
    /// Another connection has the same plate, and it counts there.
    pub shared: bool,
}

impl Plate {
    pub(crate) fn flat(part: Part, block: Block, holes: Vec<Hole>) -> Plate {
        Plate { part, blocks: vec![block], prisms: Vec::new(), holes, shared: false }
    }

    pub(crate) fn shaped(part: Part, prism: Prism, holes: Vec<Hole>) -> Plate {
        Plate { part, blocks: Vec::new(), prisms: vec![prism], holes, shared: false }
    }

    /// The faces its holes go through, as outlines in the plate's plane with
    /// the holes in them, and its thickness.
    pub fn drilled(&self) -> Vec<(Vec<DVec2>, Vec<DVec2>, f64)> {
        let mut out = Vec::new();
        let mut face = |origin: DVec3, x: DVec3, y: DVec3, ring: Vec<DVec2>, t: f64| {
            let normal = x.cross(y);
            let flat = |p: DVec3| DVec2::new((p - origin).dot(x), (p - origin).dot(y));
            let holes: Vec<DVec2> = self
                .holes
                .iter()
                .filter(|h| h.axis.dot(normal).abs() > 0.999)
                .map(|h| flat(h.at))
                .filter(|q| crate::polygon::contains(&ring, *q))
                .collect();
            if !holes.is_empty() {
                out.push((ring, holes, t));
            }
        };
        for b in &self.blocks {
            let (w, l) = (b.size.x / 2.0, b.size.y / 2.0);
            let ring = [(-w, -l), (w, -l), (w, l), (-w, l)].map(|(a, b)| DVec2::new(a, b)).to_vec();
            face(b.center, b.x, b.y, ring, b.size.z);
        }
        for p in &self.prisms {
            face(p.origin, p.x, p.y, p.outline.clone(), p.thickness);
        }
        out
    }

    pub fn volume(&self) -> f64 {
        self.blocks.iter().map(Block::volume).sum::<f64>() + self.prisms.iter().map(Prism::volume).sum::<f64>()
    }

    /// Whether it is cut to an outline that is no rectangle.
    pub fn is_shaped(&self) -> bool {
        !self.prisms.is_empty() && self.part != Part::HaunchFlange
    }

    /// Thickness, width and length as it is ordered: of a flat plate its
    /// sides, of a cut one those of the rectangle round it, of an angle or a
    /// bent plate its legs' (the width) and its own.
    pub fn sizes(&self) -> (f64, f64, f64) {
        if let (Part::HaunchFlange, Some(p)) = (self.part, self.prisms.first())
            && let [a, b, _, _] = p.outline[..]
        {
            // Seen from its side: as long as it is along its slope.
            let u = (b - a).normalize_or_zero();
            let along: Vec<f64> = p.outline.iter().map(|q| q.dot(u)).collect();
            let (lo, hi) = along.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
            return (p.area() / a.distance(b).max(1e-9), p.thickness, hi - lo);
        }
        if let Some(p) = self.prisms.first() {
            let (long, short) = p.size();
            return (p.thickness, short, long);
        }
        let Some(b) = self.blocks.first() else { return (0.0, 0.0, 0.0) };
        let t = b.size.z;
        if self.part == Part::Angle {
            // The first leg runs `x` across the angle, `y` along it.
            return (t, b.size.x, b.size.y);
        }
        (t, b.size.x.min(b.size.y), b.size.x.max(b.size.y))
    }

    pub fn faces(&self) -> Vec<Vec<DVec3>> {
        self.blocks.iter().flat_map(Block::faces).chain(self.prisms.iter().flat_map(Prism::faces)).collect()
    }
}

/// How a weld is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WeldKind {
    Fillet,
    /// Through the whole thickness.
    Penetration,
    /// A fillet no one has sized.
    Unsized,
}

impl WeldKind {
    pub fn code(self) -> &'static str {
        match self {
            WeldKind::Fillet => "fillet",
            WeldKind::Penetration => "penetration",
            WeldKind::Unsized => "unsized",
        }
    }
}

/// What a weld joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WeldAt {
    Web,
    Flange,
    /// A plate to the support.
    Support,
    Stiffener,
    Haunch,
}

/// A weld: its leg, its length (along one side of the plate), whether it is
/// on both sides and made in the field, and a point on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weld {
    pub what: WeldAt,
    pub kind: WeldKind,
    pub leg: f64,
    pub length: f64,
    pub both: bool,
    pub field: bool,
    pub at: DVec3,
    /// Of a plate another connection has too, and counted there.
    pub shared: bool,
}

/// Why a connection built nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionWarning {
    /// Its member is gone.
    MissingMember,
    /// Its member end does not take this kind (or the member's section fails).
    Unsuitable,
    /// Its plates or bolts have no room on the members.
    DoesNotFit,
    /// The member comes out of square on what it meets.
    Skewed,
    /// The member is not level.
    Sloped,
    /// There is no other member to join.
    NoPartner,
    /// The two members it joins are not alike.
    DoesNotMatch,
    /// What its member comes to is not of steel.
    NotSteel,
    /// The face it would lie on is not flat.
    NotFlat,
    /// The section has its web on one side (a channel), and this kind asks for flanges on both.
    OneSided,
    /// The column ends under it.
    TooShort,
}

impl ConnectionWarning {
    pub fn code(self) -> &'static str {
        match self {
            ConnectionWarning::MissingMember => "missing_member",
            ConnectionWarning::Unsuitable => "unsuitable",
            ConnectionWarning::DoesNotFit => "does_not_fit",
            ConnectionWarning::Skewed => "skewed",
            ConnectionWarning::Sloped => "sloped",
            ConnectionWarning::NoPartner => "no_partner",
            ConnectionWarning::DoesNotMatch => "does_not_match",
            ConnectionWarning::NotSteel => "not_steel",
            ConnectionWarning::NotFlat => "not_flat",
            ConnectionWarning::OneSided => "one_sided",
            ConnectionWarning::TooShort => "too_short",
        }
    }
}

/// The parts of one connection.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionGeom {
    pub element: ElementId,
    pub member: ElementId,
    pub end: MemberEnd,
    pub kind: ConnectionKind,
    pub plates: Vec<Plate>,
    pub bolts: Vec<Bolt>,
    pub welds: Vec<Weld>,
    pub bolt_diameter: f64,
    /// What its members lose at the ends it joins.
    pub trims: Vec<Trim>,
    pub copes: Vec<Cope>,
    /// A column made longer at its top to reach over the joint: up to this elevation.
    pub raise: Option<(ElementId, f64)>,
    /// Whether its member comes between the flanges of its column, to the web.
    pub recessed: bool,
    /// Whether it lacks what goes over the beam, for its column ends there.
    pub short: bool,
    /// The columns and beams its member comes to there.
    pub supports: Vec<ElementId>,
    /// The other member it joins, by which end of it.
    pub partner: Option<(ElementId, MemberEnd)>,
    /// Where it is, the direction into its member and one across it.
    pub seat: Option<(DVec3, DVec3, DVec3)>,
    pub warning: Option<ConnectionWarning>,
}

impl ConnectionGeom {
    /// Its plates but for those counted in another connection.
    pub fn own_plates(&self) -> impl Iterator<Item = &Plate> {
        self.plates.iter().filter(|p| !p.shared)
    }

    /// Its bolts but for those counted in another connection.
    pub fn own_bolts(&self) -> impl Iterator<Item = &Bolt> {
        self.bolts.iter().filter(|b| !b.shared)
    }

    pub fn plate_volume(&self) -> f64 {
        self.own_plates().map(Plate::volume).sum()
    }

    /// Kilograms of steel in the plates.
    pub fn plate_mass(&self) -> f64 {
        self.plate_volume() * crate::rebar::STEEL_DENSITY
    }

    pub fn bolt_count(&self) -> usize {
        self.own_bolts().count()
    }

    /// The length of its longest bolt; 0 with none.
    pub fn bolt_length(&self) -> f64 {
        self.bolts.iter().map(|b| b.shank.length()).fold(0.0, f64::max)
    }

    /// The faces of every part that no other connection has.
    pub fn faces(&self) -> Vec<Vec<DVec3>> {
        let plates = self.own_plates().flat_map(Plate::faces);
        let rods = self
            .own_bolts()
            .flat_map(|b| std::iter::once(&b.shank).chain(&b.washers))
            .flat_map(|r| crate::mep::cylinder(r.a, r.b, r.diameter / 2.0));
        let nuts = self.own_bolts().flat_map(|b| &b.nuts).flat_map(Rod::hexagon);
        plates.chain(rods).chain(nuts).collect()
    }
}

/// The material connections are drawn in: the project's first metal.
pub fn steel_material(project: &Project) -> Option<&str> {
    project.materials.iter().find(|m| m.identity.class == cc_core::MaterialClass::Metal).map(|m| m.name.as_str())
}

/// An empty solid of connection `element`, in steel.
pub fn solid(project: &Project, element: ElementId) -> Solid {
    match steel_material(project) {
        Some(m) => Solid::of_material(element, Category::Connection, project, m),
        None => Solid::new(element, Category::Connection, STEEL_COLOR),
    }
}

/// Connection `id` as `c` and its member make it.
pub fn connection_geom(
    project: &Project,
    beams: &BTreeMap<ElementId, BeamGeom>,
    id: ElementId,
    c: &Connection,
) -> ConnectionGeom {
    // Hostile values (a file not yet repaired) build with the kind's defaults.
    let mut params = c.params;
    params.reset_out_of_range(c.kind);
    let mut g = ConnectionGeom {
        element: id,
        member: c.member,
        end: c.end,
        kind: c.kind,
        plates: Vec::new(),
        bolts: Vec::new(),
        welds: Vec::new(),
        bolt_diameter: params.bolt_diameter,
        trims: Vec::new(),
        copes: Vec::new(),
        raise: None,
        recessed: false,
        short: false,
        supports: Vec::new(),
        partner: None,
        seat: None,
        warning: None,
    };
    let Some(member) = project.element(c.member) else {
        g.warning = Some(ConnectionWarning::MissingMember);
        return g;
    };
    let suits = match &member.kind {
        ElementKind::Column(_) => c.kind.at_column(),
        ElementKind::Beam(_) => !c.kind.at_column(),
        _ => false,
    };
    let built = if suits {
        crate::joint::build(project, beams, member, c.end, c.kind, &params)
    } else {
        Err(ConnectionWarning::Unsuitable)
    };
    match built.and_then(|p| if finite(&p) { Ok(p) } else { Err(ConnectionWarning::Unsuitable) }) {
        Ok(p) => {
            (g.plates, g.bolts, g.welds) = (p.plates, p.bolts, p.welds);
            (g.trims, g.copes, g.partner, g.seat) = (p.trims, p.copes, p.partner, p.seat);
            (g.supports, g.raise, g.recessed, g.short) = (p.supports, p.raise, p.recessed, p.short);
        }
        Err(why) => g.warning = Some(why),
    }
    g
}

/// Whether every point and size of the parts is a finite number.
fn finite(p: &crate::joint::Parts) -> bool {
    let block = |b: &Block| b.center.is_finite() && b.x.is_finite() && b.y.is_finite() && b.size.is_finite();
    let prism = |b: &Prism| b.origin.is_finite() && b.x.is_finite() && b.outline.iter().all(|q| q.is_finite());
    let rod = |r: &Rod| r.a.is_finite() && r.b.is_finite() && r.diameter.is_finite();
    p.plates.iter().all(|p| p.blocks.iter().all(block) && p.prisms.iter().all(prism))
        && p.bolts.iter().all(|b| rod(&b.shank) && b.washers.iter().chain(&b.nuts).all(rod))
        && p.trims.iter().all(|t| t.longer.is_finite())
}

/// Every connection of the project, from the resolved beams.
pub fn build_connections(
    project: &Project,
    beams: &BTreeMap<ElementId, BeamGeom>,
) -> BTreeMap<ElementId, ConnectionGeom> {
    let mut all: BTreeMap<ElementId, ConnectionGeom> = project
        .elements
        .values()
        .filter_map(|e| match &e.kind {
            ElementKind::Connection(c) => Some((e.id, connection_geom(project, beams, e.id, c))),
            _ => None,
        })
        .collect();
    crate::joint::share(&mut all);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModelGeometry;
    use crate::{BeamEnd, joint::width_at};
    use cc_core::connection::ConnectionParams;
    use cc_core::{
        Beam, ColumnSection, Document, EditCtx, Element, ElementType, ElementTypeId, LevelId, SectionShape, TypeData,
        WallTop,
    };

    fn add(e: &mut EditCtx, level: LevelId, type_id: ElementTypeId, kind: ElementKind) -> ElementId {
        let id = ElementId(e.alloc_id());
        e.add_element(Element {
            id,
            level,
            type_id,
            mark: String::new(),
            comments: String::new(),
            kind,
            uid: Default::default(),
            phase_created: Default::default(),
            phase_demolished: None,
            design_option: None,
            paints: Vec::new(),
            plugin_data: Default::default(),
            params: Default::default(),
        })
    }

    /// A template project with a 0.30 x 0.20 column type (3 m high), a
    /// 0.20 x 0.40 beam type (top at 3 m) and a connection type.
    struct Site {
        doc: Document,
        level: LevelId,
        column: ElementTypeId,
        beam: ElementTypeId,
        connection: ElementTypeId,
    }

    fn site() -> Site {
        let mut doc = Document::new(Project::from_template());
        let level = doc.project.levels[0].id;
        let (column, beam, connection) = doc.edit("types", |e| {
            let mut add_type = |data: TypeData| {
                let id = ElementTypeId(e.alloc_id());
                e.add_type(ElementType {
                    id,
                    name: format!("T{}", id.0),
                    data,
                    info: Default::default(),
                    uid: Default::default(),
                })
            };
            let column = add_type(TypeData::Column {
                section: ColumnSection::Rectangular { width: 0.3, depth: 0.2 },
                material: "Steel".into(),
                profile: None,
                profile_rotation_deg: 0.0,
                profile_mirror: false,
            });
            let beam = add_type(TypeData::Beam {
                width: 0.2,
                height: 0.4,
                material: "Steel".into(),
                shape: SectionShape::Solid,
                profile: None,
                profile_rotation_deg: 0.0,
                profile_mirror: false,
            });
            (column, beam, add_type(TypeData::Connection {}))
        });
        Site { doc, level, column, beam, connection }
    }

    impl Site {
        fn z0(&self) -> f64 {
            self.doc.project.level_elevation(self.level)
        }

        fn column(&mut self, at: DVec2) -> ElementId {
            let (level, ty) = (self.level, self.column);
            let col = cc_core::Column {
                position: at,
                rotation_deg: 0.0,
                base_offset: 0.0,
                height: 3.0,
                top: WallTop::Unconnected,
                structural: true,
                base_support: Default::default(),
            };
            self.doc.edit("column", |e| add(e, level, ty, ElementKind::Column(col)))
        }

        fn beam(&mut self, a: DVec2, b: DVec2) -> ElementId {
            let (level, ty) = (self.level, self.beam);
            self.doc.edit("beam", |e| add(e, level, ty, ElementKind::Beam(Beam::new(a, b, 3.0))))
        }

        fn connect(
            &mut self,
            member: ElementId,
            end: MemberEnd,
            kind: ConnectionKind,
            f: impl FnOnce(&mut ConnectionParams),
        ) -> ElementId {
            let (level, ty) = (self.level, self.connection);
            let mut c = Connection::new(member, end, kind);
            f(&mut c.params);
            self.doc.edit("connection", |e| add(e, level, ty, ElementKind::Connection(c)))
        }

        fn geom(&self, id: ElementId) -> (ConnectionGeom, ModelGeometry) {
            let g = ModelGeometry::build(&self.doc.project);
            (g.connections.get(&id).cloned().expect("built"), g)
        }
    }

    fn close(a: DVec3, b: DVec3) -> bool {
        a.distance(b) < 1e-9
    }

    #[test]
    fn a_block_is_closed_and_outward() {
        let b = Block {
            center: DVec3::new(1.0, 2.0, 3.0),
            x: DVec3::new(0.6, 0.8, 0.0),
            y: DVec3::Z,
            size: DVec3::new(0.3, 0.2, 0.01),
        };
        let mut s = Solid::new(ElementId(1), Category::Connection, [0; 3]);
        s.add_polygons(b.faces());
        assert_eq!(s.faces.len(), 6);
        assert!((s.volume() - 0.3 * 0.2 * 0.01).abs() < 1e-12, "{}", s.volume());
    }

    #[test]
    fn a_base_plate_sits_under_its_column() {
        let mut s = site();
        let col = s.column(DVec2::new(2.0, 3.0));
        let id = s.connect(col, MemberEnd::Base, ConnectionKind::BasePlate, |_| {});
        let (g, model) = s.geom(id);
        assert_eq!(g.warning, None);
        let plate = g.plates[0].blocks[0];
        // Section 0.30 x 0.20 plus 2 x 0.05 at the edges, 25 mm thick, its top at the column's base.
        assert!(close(plate.size, DVec3::new(0.4, 0.3, 0.025)), "{:?}", plate.size);
        assert!(close(plate.center, DVec3::new(2.0, 3.0, s.z0() - 0.0125)), "{:?}", plate.center);
        assert_eq!(g.bolt_count(), 4);
        for b in &g.bolts {
            let (x, y) = ((b.shank.a.x - 2.0).abs(), (b.shank.a.y - 3.0).abs());
            assert!((x - 0.15).abs() < 1e-9 && (y - 0.1).abs() < 1e-9, "anchors at the edge distance: {x} {y}");
            assert!((b.shank.a.z - s.z0()).abs() < 1e-9, "from the plate's top");
            assert!((b.shank.length() - (0.025 + 0.4)).abs() < 1e-9);
        }
        assert!((g.plate_mass() - 0.4 * 0.3 * 0.025 * 7850.0).abs() < 1e-9);
        let solids: Vec<&Solid> = model.solids_of(id).collect();
        assert_eq!(solids.len(), 1);
        assert_eq!(solids[0].category, Category::Connection);
        // A given size wins over the section's.
        let other = s.column(DVec2::new(8.0, 0.0));
        let id = s.connect(other, MemberEnd::Base, ConnectionKind::BasePlate, |p| p.width = 0.5);
        assert!((s.geom(id).0.plates[0].blocks[0].size.x - 0.5).abs() < 1e-12);
    }

    #[test]
    fn anchors_come_in_rows_and_columns() {
        let mut s = site();
        let col = s.column(DVec2::ZERO);
        let id = s.connect(col, MemberEnd::Base, ConnectionKind::BasePlate, |p| (p.rows, p.columns) = (3, 4));
        assert_eq!(s.geom(id).0.bolt_count(), 12);
    }

    /// An end plate stands against the beam's end face, its normal along the
    /// beam's axis also when the beam is turned, bolted through along it.
    #[test]
    fn an_end_plate_follows_a_turned_beam() {
        let mut s = site();
        for at in [DVec2::ZERO, DVec2::new(3.0, 4.0)] {
            let c = s.column(at);
            s.doc.edit("turn", |e| {
                if let ElementKind::Column(c) = &mut e.element_mut(c).unwrap().kind {
                    // Its wider side, 0.30, to the beam: the plate's bolts are on it.
                    c.rotation_deg = DVec2::new(3.0, 4.0).to_angle().to_degrees() + 90.0;
                }
            });
        }
        let beam = s.beam(DVec2::ZERO, DVec2::new(3.0, 4.0));
        let id = s.connect(beam, MemberEnd::End, ConnectionKind::EndPlate, |_| {});
        let (g, model) = s.geom(id);
        assert!(matches!(model.beams[&beam].end, BeamEnd::Column(_)));
        assert_eq!(g.warning, None);
        let axis = DVec3::new(0.6, 0.8, 0.0);
        let plate = g.plates[0].blocks[0];
        assert!(plate.z().cross(axis).length() < 1e-9, "normal {:?}", plate.z());
        assert!(plate.center.truncate().perp_dot(axis.truncate()).abs() < 1e-9, "on the axis");
        assert!((plate.center.z - (s.z0() + 2.8)).abs() < 1e-9, "mid-height of the beam");
        assert!(close(plate.size, DVec3::new(0.2 + 0.08, 0.4 + 0.08, 0.016)), "{:?}", plate.size);
        assert_eq!(g.bolt_count(), 4);
        for b in &g.bolts {
            assert!((b.shank.b - b.shank.a).cross(axis).length() < 1e-9);
            assert!((b.shank.length() - (0.016 + BOLT_EXTRA)).abs() < 1e-9);
        }
    }

    #[test]
    fn a_fin_plate_is_as_long_as_its_bolts_need() {
        let mut s = site();
        s.column(DVec2::ZERO);
        s.column(DVec2::new(5.0, 0.0));
        let beam = s.beam(DVec2::ZERO, DVec2::new(5.0, 0.0));
        let id = s.connect(beam, MemberEnd::Start, ConnectionKind::FinPlate, |p| p.columns = 3);
        let (g, _) = s.geom(id);
        let plate = g.plates[0].blocks[0];
        // 2 x 0.04 + 2 x 0.07 along the beam, 0.8 x 0.40 high, from the column face at x = 0.15.
        assert!((plate.size.x - 0.22).abs() < 1e-12 && (plate.size.y - 0.32).abs() < 1e-12, "{:?}", plate.size);
        let beside = 0.1 + plate.size.z / 2.0;
        assert!(close(plate.center, DVec3::new(0.15 + 0.11, beside, s.z0() + 2.8)), "{:?}", plate.center);
        assert_eq!(g.bolt_count(), 9, "three rows of three");
    }

    #[test]
    fn the_web_is_measured_at_mid_height() {
        use cc_core::SectionOutline;
        // An I: flanges 0.2 wide, a web 0.01 thick, 0.3 high.
        let p = |x: f64, y: f64| DVec2::new(x, y);
        let outer = vec![
            p(-0.1, 0.0),
            p(0.1, 0.0),
            p(0.1, 0.02),
            p(0.005, 0.02),
            p(0.005, 0.28),
            p(0.1, 0.28),
            p(0.1, 0.3),
            p(-0.1, 0.3),
            p(-0.1, 0.28),
            p(-0.005, 0.28),
            p(-0.005, 0.02),
            p(-0.1, 0.02),
        ];
        let i = SectionOutline { outer, holes: Vec::new() };
        assert!((width_at(&i, 0.15) - 0.01).abs() < 1e-12);
        assert!((width_at(&i, 0.01) - 0.2).abs() < 1e-12);
    }
    #[test]
    fn timber_bolts_cross_the_beam_with_washers() {
        let mut s = site();
        s.column(DVec2::ZERO);
        s.column(DVec2::new(5.0, 0.0));
        let beam = s.beam(DVec2::ZERO, DVec2::new(5.0, 0.0));
        let id = s.connect(beam, MemberEnd::End, ConnectionKind::TimberBolts, |_| {});
        let (g, _) = s.geom(id);
        assert!(g.plates.is_empty() && g.plate_volume() == 0.0);
        assert_eq!(g.bolt_count(), 4);
        for b in &g.bolts {
            assert!((b.shank.length() - (0.2 + 2.0 * 0.005)).abs() < 1e-9, "{}", b.shank.length());
            assert_eq!(b.washers.len(), 2);
            assert!(b.washers.iter().all(|w| (w.diameter - 3.0 * 0.012).abs() < 1e-12));
        }
        // The first column of bolts is the edge distance in from the face at x = 4.85.
        let nearest = g.bolts.iter().map(|b| b.shank.a.x).fold(f64::NEG_INFINITY, f64::max);
        assert!((nearest - (4.85 - 0.08)).abs() < 1e-9, "{nearest}");
    }

    #[test]
    fn a_hanger_is_a_bent_plate_under_the_beam_end() {
        let mut s = site();
        s.beam(DVec2::ZERO, DVec2::new(6.0, 0.0));
        let joist = s.beam(DVec2::new(3.0, 0.0), DVec2::new(3.0, 4.0));
        let id = s.connect(joist, MemberEnd::Start, ConnectionKind::Hanger, |_| {});
        let (g, model) = s.geom(id);
        assert_eq!(model.beams[&joist].start, BeamEnd::Beam);
        assert_eq!(g.warning, None);
        assert_eq!(g.plates.len(), 1);
        let blocks = &g.plates[0].blocks;
        assert_eq!(blocks.len(), 3, "base and two sides");
        let (t, len, inner, side) = (0.002, 0.1, 0.2, HANGER_SIDE * 0.4);
        let bottom = s.z0() + 2.6;
        let top = blocks.iter().map(|b| b.center.z + b.size.y / 2.0).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - (bottom + side)).abs() < 1e-9, "sides up to 0.6 h: {top}");
        assert!((blocks[0].center.z - (bottom - t / 2.0)).abs() < 1e-9, "base under the beam");
        let volume = len * inner * t + 2.0 * len * (side + t) * t;
        assert!((g.plate_volume() - volume).abs() < 1e-12, "{} vs {volume}", g.plate_volume());
    }

    #[test]
    fn a_connection_moves_with_its_column() {
        let mut s = site();
        let col = s.column(DVec2::new(2.0, 3.0));
        let id = s.connect(col, MemberEnd::Base, ConnectionKind::BasePlate, |_| {});
        s.doc.edit("move", |e| e.element_mut(col).unwrap().translate(DVec2::new(1.0, 0.0)));
        let (g, _) = s.geom(id);
        assert!(close(g.plates[0].blocks[0].center, DVec3::new(3.0, 3.0, s.z0() - 0.0125)));
    }

    #[test]
    fn a_missing_member_or_a_free_end_builds_nothing() {
        let mut s = site();
        let lost = s.connect(ElementId(999_999), MemberEnd::Base, ConnectionKind::BasePlate, |_| {});
        s.column(DVec2::ZERO);
        let beam = s.beam(DVec2::ZERO, DVec2::new(5.0, 0.0));
        let free = s.connect(beam, MemberEnd::End, ConnectionKind::EndPlate, |_| {});
        let (g, model) = s.geom(lost);
        assert_eq!(g.warning, Some(ConnectionWarning::MissingMember));
        assert!(g.plates.is_empty() && g.bolts.is_empty());
        assert_eq!(model.solids_of(lost).count(), 0);
        let (g, model) = s.geom(free);
        assert_eq!(g.warning, Some(ConnectionWarning::Unsuitable));
        assert_eq!(model.solids_of(free).count(), 0);
    }

    /// Values a crafted file could carry build with the kind's defaults
    /// instead of huge or non-finite parts.
    #[test]
    fn hostile_values_build_with_the_defaults() {
        let mut s = site();
        let col = s.column(DVec2::ZERO);
        let mut c = Connection::new(col, MemberEnd::Base, ConnectionKind::BasePlate);
        c.params.thickness = f64::NAN;
        c.params.width = f64::INFINITY;
        c.params.anchor_length = -1.0;
        (c.params.rows, c.params.columns) = (u32::MAX, 0);
        let g = connection_geom(&s.doc.project, &BTreeMap::new(), ElementId(1), &c);
        assert_eq!(g.warning, None);
        assert_eq!(g.bolt_count(), 2 * 2);
        assert!(g.faces().iter().flatten().all(|p| p.is_finite()));
        assert!((g.plates[0].blocks[0].size.z - 0.025).abs() < 1e-12);
    }
}
