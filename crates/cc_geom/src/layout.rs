//! How far the holes of a connection are from one another and from the edges
//! of what they go through, measured on what it built: the numbers a steel
//! code gives limits for.

use crate::ModelGeometry;
use crate::connection::{ConnectionGeom, Part};
use crate::polygon::{closest_on_segment, contains};
use cc_core::connection::{ConnectionKind, MemberEnd};
use cc_core::{ElementId, ElementKind, Project};
use glam::{DVec2, DVec3};

/// What holes are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum In {
    Plate(Part),
    /// The member's own web or flange.
    Member,
    /// The flange of what it comes to.
    Support,
}

impl In {
    pub fn code(self) -> &'static str {
        match self {
            In::Plate(p) => p.code(),
            In::Member => "member",
            In::Support => "support",
        }
    }
}

/// The holes of one part, meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub of: In,
    pub thickness: f64,
    /// The least from a hole's center to an edge.
    pub edge: f64,
    /// The most from an edge to the hole nearest to it (edges welded to
    /// something left out).
    pub edge_far: Option<f64>,
    /// The least from a hole to another.
    pub apart: Option<f64>,
    /// The most from a hole to the one nearest to it.
    pub apart_far: Option<f64>,
}

fn nearest(holes: &[DVec2]) -> Vec<f64> {
    if holes.len() < 2 {
        return Vec::new();
    }
    let others = |i: usize| holes.iter().enumerate().filter(move |(k, _)| *k != i).map(|(_, q)| *q);
    holes.iter().enumerate().map(|(i, h)| others(i).map(|q| q.distance(*h)).fold(f64::INFINITY, f64::min)).collect()
}

fn least(all: &[f64]) -> Option<f64> {
    all.iter().copied().reduce(f64::min)
}

fn most(all: &[f64]) -> Option<f64> {
    all.iter().copied().reduce(f64::max)
}

/// The holes of a connection's parts, of its members' ends and of the column flange it is on.
pub fn rooms(project: &Project, geom: &ModelGeometry, g: &ConnectionGeom) -> Vec<Room> {
    let Some((seat, along, _)) = g.seat else { return Vec::new() };
    let mut out = Vec::new();
    for p in &g.plates {
        let mut face = |origin: DVec3, x: DVec3, y: DVec3, ring: Vec<DVec2>, thickness: f64| {
            let normal = x.cross(y);
            let flat = |p: DVec3| DVec2::new((p - origin).dot(x), (p - origin).dot(y));
            let through = p.holes.iter().filter(|h| h.axis.dot(normal).abs() > 0.999).map(|h| flat(h.at));
            let holes: Vec<DVec2> = through.filter(|q| contains(&ring, *q)).collect();
            if holes.is_empty() {
                return;
            }
            let sides: Vec<(DVec2, DVec2)> = (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])).collect();
            let to = |(a, b): (DVec2, DVec2), h: DVec2| closest_on_segment(a, b, h).0.distance(h);
            let edge = sides.iter().flat_map(|s| holes.iter().map(|h| to(*s, *h))).fold(f64::INFINITY, f64::min);
            // The side against the support is welded to it.
            let reach = |q: DVec2| (origin + x * q.x + y * q.y - seat).dot(along);
            let back = ring.iter().map(|q| reach(*q)).fold(f64::INFINITY, f64::min);
            let on_support = matches!(p.part, Part::Fin | Part::FlangeTop | Part::FlangeBottom)
                && g.kind != ConnectionKind::BeamSplice;
            let welded = |s: &(DVec2, DVec2)| on_support && reach(s.0).max(reach(s.1)) < back + 1e-3;
            let far: Vec<f64> = sides
                .iter()
                .filter(|s| !welded(s))
                .map(|s| holes.iter().map(|h| to(*s, *h)).fold(f64::INFINITY, f64::min))
                .collect();
            let apart = nearest(&holes);
            out.push(Room {
                of: In::Plate(p.part),
                thickness,
                edge,
                // A gusset is loose from its bolts to its corner.
                edge_far: most(&far).filter(|_| p.part != Part::Gusset),
                apart: least(&apart),
                apart_far: most(&apart),
            });
        };
        for b in &p.blocks {
            let (w, l) = (b.size.x / 2.0, b.size.y / 2.0);
            let ring = [(-w, -l), (w, -l), (w, l), (-w, l)].map(|(a, b)| DVec2::new(a, b)).to_vec();
            face(b.center, b.x, b.y, ring, b.size.z);
        }
        for q in &p.prisms {
            face(q.origin, q.x, q.y, q.outline.clone(), q.thickness);
        }
    }
    // A brace's own holes are its connection's `edge` from its end.
    if !matches!(g.kind, ConnectionKind::BasePlate | ConnectionKind::ColumnSplice | ConnectionKind::Gusset) {
        out.extend(member_room(geom, g, g.member, g.end));
        out.extend(g.partner.and_then(|(id, end)| member_room(geom, g, id, end)));
        out.extend(support_room(project, geom, g));
    }
    out
}

/// The holes in a beam's web and flanges, from its end, the edge of a notch and the tips of its flanges.
fn member_room(geom: &ModelGeometry, g: &ConnectionGeom, id: ElementId, end: MemberEnd) -> Option<Room> {
    let b = geom.beams.get(&id)?;
    let web = crate::connection::web_of(&b.section)?;
    let mut edge = f64::INFINITY;
    for bolt in &g.bolts {
        let (p, q) = (bolt.shank.a, bolt.shank.b);
        let axis = (q - p).normalize_or_zero();
        // An end plate's bolts do not go through the beam, nor those of an angle's leg on the support.
        if axis.dot(b.dir.extend(0.0)).abs() > 0.5 {
            continue;
        }
        let mid = (p + q) / 2.0;
        let u = b.locate(mid.truncate());
        let from = if end == MemberEnd::Start {
            u - b.start_ext.0.max(b.start_ext.1)
        } else {
            b.end_ext.0.min(b.end_ext.1) - u
        };
        // Of a splice, the bolts in the other beam.
        if from < 0.0 {
            continue;
        }
        edge = edge.min(from * b.stretch());
        if axis.z.abs() > 0.5 {
            let v = (mid.truncate() - b.world(u, 0.0)).dot(b.normal);
            edge = edge.min(b.half - v.abs());
            continue;
        }
        let (bottom, top) = b.z_at(u);
        for c in g.copes.iter().filter(|c| c.member == id && from < c.length + bolt.shank.diameter) {
            let room = if c.top { top - c.depth - mid.z } else { mid.z - bottom - c.depth };
            edge = edge.min(room);
        }
    }
    let room = Room { of: In::Member, thickness: web.tw, edge, edge_far: None, apart: None, apart_far: None };
    edge.is_finite().then_some(room)
}

/// The holes in a column's flange, from its tips and from the column's top.
fn support_room(project: &Project, geom: &ModelGeometry, g: &ConnectionGeom) -> Option<Room> {
    if g.recessed {
        return None;
    }
    let (_, along, _) = g.seat?;
    let n = along.truncate().try_normalize()?;
    let e = project.element(*g.supports.first()?)?;
    let ElementKind::Column(c) = &e.kind else { return None };
    let ty = project.element_type(e.type_id)?;
    let outline = crate::column_outline(project, &ty.data, c.position, c.rotation_deg);
    let across = n.perp();
    let tips = outline.iter().map(|q| q.dot(across));
    let (lo, hi) = tips.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
    // The column's top, or that of the one that goes on from it.
    let tops = g.supports.iter().filter_map(|id| project.element(*id)).filter_map(|e| match &e.kind {
        ElementKind::Column(c) => Some(geom.column_z(e.id, project.column_span(e, c)).1),
        _ => None,
    });
    let top = tops.fold(f64::NEG_INFINITY, f64::max);
    let on = g.bolts.iter().filter(|b| (b.shank.b - b.shank.a).normalize_or_zero().dot(n.extend(0.0)).abs() > 0.5);
    let rooms = on.map(|b| {
        let t = b.shank.a.truncate().dot(across);
        (t - lo).min(hi - t).min(top - b.shank.a.z)
    });
    let edge = rooms.reduce(f64::min)?;
    Some(Room { of: In::Support, thickness: 0.0, edge, edge_far: None, apart: None, apart_far: None })
}
