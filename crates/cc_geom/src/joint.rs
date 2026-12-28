//! The parts of each kind of steel connection (see [`crate::connection`]):
//! plates, angles, bolts, welds and what its members lose at their ends.
//!
//! A beam end is seen from what it meets: `u` runs from the support's
//! material into the beam, `v` to the beam's left and `z` up. A splice and
//! a base are seen along their member the same way.

use crate::BeamGeom;
use crate::connection::{
    BOLT_EXTRA, Block, Bolt, ConnectionGeom, ConnectionWarning, FIN_HEIGHT, HANGER_SIDE, Hole, Part, Plate, Prism, Rod,
    WASHER_RATIO, Weld, WeldAt, WeldKind,
};
use cc_core::connection::{ConnectionKind, ConnectionParams, MemberEnd};
use cc_core::structural_profile::SectionOutline;
use cc_core::{Element, ElementId, ElementKind, Project};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

/// Kept between a cope and the flange it goes round, meters.
pub const COPE_GAP: f64 = 0.01;
/// Material thicker than this behind a joint is no steel plate: the bolts are anchored in it.
const SOLID: f64 = 0.1;
/// A beam end more out of square with its support than this gets no joint, meters across its width.
const SKEW: f64 = 0.002;
/// How much longer a column is made for a joint at its top, at most.
const RAISE: f64 = 0.05;
/// Steepest beam (rise per meter) a joint with bolts in level rows takes.
const LEVEL: f64 = 0.02;

/// What a member loses at one end: how much longer it gets (shorter when
/// negative), and the notches cut in its corners.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    pub member: ElementId,
    pub end: MemberEnd,
    pub longer: f64,
}

/// A notch cut in the top or bottom corner of a beam's end: `length` along
/// it from its end, `depth` from its top or bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cope {
    pub member: ElementId,
    pub end: MemberEnd,
    pub top: bool,
    pub length: f64,
    pub depth: f64,
}

/// Everything a connection builds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Parts {
    pub plates: Vec<Plate>,
    pub bolts: Vec<Bolt>,
    pub welds: Vec<Weld>,
    pub trims: Vec<Trim>,
    pub copes: Vec<Cope>,
    pub raise: Option<(ElementId, f64)>,
    pub recessed: bool,
    /// Without what it has over the beam, for the column ends there.
    pub short: bool,
    pub supports: Vec<ElementId>,
    /// The other member it joins and the end of it that it takes.
    pub partner: Option<(ElementId, MemberEnd)>,
    /// Where it is, into the member, and to its left.
    pub seat: Option<(DVec3, DVec3, DVec3)>,
}

pub(crate) type Built = Result<Parts, ConnectionWarning>;

fn flat(v: DVec2) -> DVec3 {
    DVec3::new(v.x, v.y, 0.0)
}

/// `n` positions spread evenly over `[-half, half]` (the middle for one).
fn spread(n: u32, half: f64) -> Vec<f64> {
    match n {
        0 => Vec::new(),
        1 => vec![0.0],
        _ => (0..n).map(|i| -half + 2.0 * half * f64::from(i) / f64::from(n - 1)).collect(),
    }
}

/// `n` positions `spacing` apart, centered on 0.
fn centered(n: u32, spacing: f64) -> Vec<f64> {
    (0..n).map(|i| (f64::from(i) - f64::from(n.saturating_sub(1)) / 2.0) * spacing).collect()
}

/// Lines of bolts about a middle line: two `gauge` apart (or one on it and
/// two `gauge` to its sides), the others `outer` further out.
fn lines(n: u32, gauge: f64, outer: f64) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    let odd = n % 2 == 1;
    if odd {
        out.push(0.0);
    }
    for k in 0..n / 2 {
        let at = if odd { gauge } else { gauge / 2.0 } + f64::from(k) * outer;
        out.push(at);
        out.push(-at);
    }
    out.sort_by(f64::total_cmp);
    out
}

fn or(v: f64, other: f64) -> f64 {
    if v > 0.0 { v } else { other }
}

/// Where the line through `q` along `d` crosses the outline: distances from `q`, in order.
fn crossings<'a>(rings: impl Iterator<Item = &'a Vec<DVec2>>, q: DVec2, d: DVec2) -> Vec<f64> {
    let mut out = Vec::new();
    for ring in rings {
        for (i, a) in ring.iter().enumerate() {
            let Some(b) = ring.get((i + 1) % ring.len()) else { continue };
            let (sa, sb) = (d.perp_dot(*a - q), d.perp_dot(*b - q));
            if (sa <= 0.0) != (sb <= 0.0) {
                let t = sa / (sa - sb);
                out.push((a.lerp(*b, t) - q).dot(d));
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

fn rings(o: &SectionOutline) -> impl Iterator<Item = &Vec<DVec2>> {
    std::iter::once(&o.outer).chain(&o.holes)
}

/// The material width of `section` along the horizontal line at height `y`.
pub(crate) fn width_at(section: &SectionOutline, y: f64) -> f64 {
    let xs = crossings(rings(section), DVec2::new(0.0, y), DVec2::X);
    xs.as_chunks::<2>().0.iter().map(|[a, b]| b - a).sum()
}

/// The plates an I, a channel or the like is made of, its web along `y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Web {
    pub d: f64,
    pub b: f64,
    pub tw: f64,
    pub tf: f64,
    /// From the section's middle to the web's, along `x` (0 but in a channel).
    pub off: f64,
}

impl Web {
    /// Whether its flanges go to both sides of its web alike.
    pub fn centered(&self) -> bool {
        self.off.abs() < 1e-3
    }
}

/// `section` as an I or a channel standing on its flange (`None` for any other).
pub fn web_of(section: &SectionOutline) -> Option<Web> {
    let (lo, hi) = section.bbox();
    let size = hi - lo;
    if !size.is_finite() || size.min_element() <= 0.0 || !section.holes.is_empty() {
        return None;
    }
    let tw = width_at(section, (lo.y + hi.y) / 2.0 + 1e-7);
    if tw <= 0.0 || tw > 0.5 * size.x {
        return None;
    }
    let mut ys: Vec<f64> = section.outer.iter().map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let thin = |a: f64, b: f64| width_at(section, (a + b) / 2.0) < 0.5 * size.x;
    // From the bottom and from the top, where the section first gets thin.
    let bottom = ys.windows(2).find(|w| thin(w[0], w[1]))?[0] - lo.y;
    let top = hi.y - ys.windows(2).rev().find(|w| thin(w[0], w[1]))?[1];
    let tf = bottom.min(top);
    let middle = crossings(rings(section), DVec2::new(0.0, (lo.y + hi.y) / 2.0 + 1e-7), DVec2::X);
    let off = match middle[..] {
        [a, b] => (a + b) / 2.0 - (lo.x + hi.x) / 2.0,
        _ => return None,
    };
    (tf > 1e-4 && tf < size.y / 3.0).then_some(Web { d: size.y, b: size.x, tw, tf, off })
}

/// A section turned a quarter, so that its `x` is read as its `y`.
fn turned(s: &SectionOutline) -> SectionOutline {
    let turn = |r: &Vec<DVec2>| r.iter().map(|p| DVec2::new(-p.y, p.x)).collect::<Vec<_>>();
    SectionOutline { outer: turn(&s.outer), holes: s.holes.iter().map(turn).collect() }
}

/// A column's section in the world: its axes, its size along them, its
/// middle and its elevations.
#[derive(Debug, Clone)]
pub(crate) struct ColumnFrame {
    pub id: ElementId,
    /// The middle of the section's box.
    pub at: DVec2,
    pub x: DVec2,
    pub y: DVec2,
    pub size: DVec2,
    pub z: (f64, f64),
    /// The section in plan.
    pub outline: SectionOutline,
    /// Its plates with the web along `y`, or along `x`.
    pub web: Option<(Web, bool)>,
    /// Whether it is known to be of concrete or timber.
    pub other: bool,
    pub timber: bool,
    /// The column that stands on it, with the same section the same way round
    /// (`z` goes up to its top then), or without.
    pub above: Option<(ElementId, bool)>,
}

/// Whether a column or beam type is known not to be of steel: its material
/// is in the project and is no metal.
fn not_steel(project: &Project, id: ElementId) -> bool {
    let Some(ty) = project.element(id).and_then(|e| project.element_type(e.type_id)) else { return false };
    let known = project.type_profile_def(&ty.data).is_some() || project.material(ty.main_material()).is_some();
    known && project.structural_material(&ty.data).is_some_and(|m| m != cc_core::StructuralMaterial::Steel)
}

pub(crate) fn column_frame(project: &Project, member: &Element) -> Option<ColumnFrame> {
    let ElementKind::Column(col) = &member.kind else { return None };
    let ty = project.element_type(member.type_id)?;
    let section = project.type_section(&ty.data)?.outline;
    let (lo, hi) = section.bbox();
    let turn = if col.rotation_deg.is_finite() { col.rotation_deg.to_radians() } else { 0.0 };
    let rot = DVec2::from_angle(turn);
    let place = |r: &Vec<DVec2>| r.iter().map(|p| col.position + rot.rotate(*p)).collect::<Vec<_>>();
    let f = ColumnFrame {
        id: member.id,
        at: col.position + rot.rotate((lo + hi) * 0.5),
        x: rot,
        y: rot.perp(),
        size: hi - lo,
        z: project.column_span(member, col),
        outline: SectionOutline { outer: place(&section.outer), holes: section.holes.iter().map(place).collect() },
        web: web_of(&section).map(|w| (w, true)).or_else(|| web_of(&turned(&section)).map(|w| (w, false))),
        other: not_steel(project, member.id),
        timber: project.structural_material(&ty.data) == Some(cc_core::StructuralMaterial::Timber),
        above: None,
    };
    (f.at.is_finite() && f.size.is_finite() && f.z.0.is_finite() && f.z.1.is_finite()).then_some(f)
}

impl ColumnFrame {
    /// With the column that stands on it, as one when their sections go on.
    fn carried_on(mut self, project: &Project) -> ColumnFrame {
        let near = |c: &cc_core::Column| c.position.distance(self.at) < self.size.max_element();
        let on = project
            .elements
            .values()
            .filter(|e| e.id != self.id && matches!(&e.kind, ElementKind::Column(c) if near(c)))
            .filter_map(|e| column_frame(project, e))
            .find(|c| c.at.distance(self.at) < 0.02 && (c.z.0 - self.z.1).abs() < RAISE && c.z.1 > self.z.1 + RAISE);
        if let Some(c) = on {
            let alike = c.size.abs_diff_eq(self.size, 1e-3)
                && c.x.perp_dot(self.x).abs() < 1e-3
                && c.other == self.other
                && c.web.zip(self.web).is_none_or(|(a, b)| a.1 == b.1);
            self.above = Some((c.id, alike));
            if alike {
                self.z.1 = c.z.1;
            }
        }
        self
    }

    /// The direction its flanges face.
    fn depth_axis(&self) -> DVec2 {
        if matches!(self.web, Some((_, false))) { self.x } else { self.y }
    }
}

/// What a beam end meets.
#[derive(Debug, Clone)]
pub(crate) enum Support<'a> {
    Column(ColumnFrame),
    Beam(&'a BeamGeom),
    /// Something else a beam stops at (a pile cap).
    Other,
}

/// A beam's end: where it is and what is there.
pub(crate) struct EndFrame<'a> {
    member: ElementId,
    end: MemberEnd,
    /// On the axis, at the face the join gives the beam.
    face: DVec2,
    /// Out of the beam through its end, and to the beam's left.
    out: DVec2,
    side: DVec2,
    /// Of the section at the face.
    bottom: f64,
    top: f64,
    /// Rise per meter going into the beam.
    rise: f64,
    half: f64,
    /// Thickness across the beam at mid-height (a web's, else the width),
    /// and how far to its left the middle of that is.
    web: f64,
    off: f64,
    plates: Option<Web>,
    skew: f64,
    support: Support<'a>,
    /// From the face to the support's material, along `out`.
    reach: f64,
    /// How high its column is made to go for it.
    raised: f64,
}

fn support_of<'a>(
    project: &Project,
    beams: &'a BTreeMap<ElementId, BeamGeom>,
    g: &BeamGeom,
    at: DVec2,
    out: DVec2,
    z: (f64, f64),
    joined: crate::BeamEnd,
) -> Option<Support<'a>> {
    match joined {
        crate::BeamEnd::Free => None,
        crate::BeamEnd::Column(id) => {
            let e = project.element(id)?;
            Some(column_frame(project, e).map_or(Support::Other, |c| Support::Column(c.carried_on(project))))
        }
        crate::BeamEnd::Beam => beams
            .values()
            .filter(|c| c.element != g.element && c.arc.is_none())
            .filter(|c| c.dir.perp_dot(out).abs() > 0.1)
            .filter(|c| {
                let (u, v) = (c.locate(at), (at - c.origin).dot(c.normal));
                let b = c.z_at(u);
                v.abs() <= c.half + 0.02 && u > 0.0 && u < c.length && b.0 < z.1 && z.0 < b.1
            })
            .min_by(|a, b| {
                let off = |c: &BeamGeom| (at - c.origin).dot(c.normal).abs();
                off(a).total_cmp(&off(b))
            })
            .map(Support::Beam),
    }
}

impl<'a> EndFrame<'a> {
    pub fn of(
        project: &Project,
        beams: &'a BTreeMap<ElementId, BeamGeom>,
        g: &BeamGeom,
        end: MemberEnd,
    ) -> Option<EndFrame<'a>> {
        // Along an arc beam the frame is the tangent's at the end.
        let (u, sign, ext, at) = match end {
            MemberEnd::Start => ((g.start_ext.0 + g.start_ext.1) * 0.5, -1.0, g.start_ext, 0.0),
            MemberEnd::End => ((g.end_ext.0 + g.end_ext.1) * 0.5, 1.0, g.end_ext, g.length),
            MemberEnd::Base => return None,
        };
        let joined = if end == MemberEnd::Start { g.start } else { g.end };
        let dir = g.dir_at(u);
        let out = dir * sign;
        let (bottom, top) = g.z_at(u);
        let support = support_of(project, beams, g, g.world(at, 0.0), out, (bottom, top), joined)?;
        let (lo, hi) = g.section.bbox();
        let web = width_at(&g.section, (lo.y + hi.y) * 0.5 + 1e-7);
        let mut f = EndFrame {
            member: g.element,
            end,
            face: g.world(u, 0.0),
            out,
            side: dir.perp(),
            bottom,
            top,
            rise: -g.slope * sign,
            half: g.half,
            web: if web.is_finite() && web > 0.0 { web } else { 2.0 * g.half },
            off: web_of(&g.section).map_or(0.0, |w| w.off),
            plates: web_of(&g.section),
            skew: (ext.0 - ext.1).abs(),
            support,
            reach: 0.0,
            raised: f64::NEG_INFINITY,
        };
        // At the beam's own height, or at the column's top when it ends under it.
        let z = match &f.support {
            Support::Column(c) => f.middle().clamp(c.z.0, c.z.1),
            _ => f.middle(),
        };
        f.reach = f.probe(0.0, z).map_or(0.0, |(reach, _)| reach);
        Some(f)
    }

    fn middle(&self) -> f64 {
        (self.bottom + self.top) / 2.0
    }

    /// Along `out` from the face at `v` to the left of the axis and
    /// elevation `z`: where the support's material starts, and how thick it is.
    fn probe(&self, v: f64, z: f64) -> Option<(f64, f64)> {
        // From well before the face: a round column bulges out past it.
        const BACK: f64 = 0.25;
        let q = self.face + self.side * v - self.out * BACK;
        if let Support::Column(c) = &self.support
            && !(c.z.0 - 1e-6..=c.z.1 + 1e-6).contains(&z)
        {
            return None;
        }
        let hits = match &self.support {
            Support::Column(c) => crossings(rings(&c.outline), q, self.out),
            Support::Beam(b) => {
                let u = b.locate(q);
                let across = self.out.dot(b.normal);
                if across.abs() < 0.1 {
                    return None;
                }
                let y = (z - b.z_at(u).0) / b.stretch();
                let from = DVec2::new((q - b.origin).dot(b.normal), y);
                crossings(rings(&b.section), from, DVec2::new(across.signum(), 0.0))
                    .into_iter()
                    .map(|t| t / across.abs())
                    .collect()
            }
            Support::Other => return Some((0.0, f64::INFINITY)),
        };
        let ahead: Vec<f64> = hits.into_iter().filter(|t| *t > -1e-6).collect();
        let [a, b, ..] = ahead[..] else { return None };
        let (reach, thick) = (a - BACK, b - a);
        Some((if reach.abs() < 1e-6 { 0.0 } else { reach }, thick))
    }

    /// Thickness of the steel a bolt at `(v, z)` goes through past the joint,
    /// `None` when what stands there is no plate.
    fn behind(&self, v: f64, z: f64) -> Option<f64> {
        self.probe(v, z).map(|(_, t)| t).filter(|t| *t < SOLID)
    }

    /// Whether what it comes to is no steel shape with plates to bolt to.
    fn solid(&self) -> bool {
        match &self.support {
            Support::Column(c) => c.web.is_none() && c.outline.holes.is_empty(),
            Support::Beam(b) => web_of(&b.section).is_none() && b.section.holes.is_empty(),
            Support::Other => true,
        }
    }

    /// The free width to each side of the axis just before the material of a column's web.
    fn room(&self) -> f64 {
        let Support::Column(c) = &self.support else { return f64::INFINITY };
        if self.reach < 1e-3 {
            return f64::INFINITY;
        }
        let q = self.face + self.out * (self.reach - 1e-3);
        let hits = crossings(rings(&c.outline), q, self.side);
        hits.into_iter().map(f64::abs).fold(f64::INFINITY, f64::min)
    }

    /// Whether what it comes to is steel and as flat as a plate `half` wide
    /// to each side of the axis.
    fn seated(&self, half: f64) -> Result<(), ConnectionWarning> {
        let z = match &self.support {
            Support::Column(c) => self.middle().clamp(c.z.0, c.z.1),
            _ => return Ok(()),
        };
        for v in [half - 1e-3, 1e-3 - half] {
            match self.probe(v, z) {
                Some((reach, _)) if (reach - self.reach).abs() < 1.5e-3 => {}
                Some(_) => return Err(ConnectionWarning::NotFlat),
                None => return Err(ConnectionWarning::DoesNotFit),
            }
        }
        Ok(())
    }

    /// The top of the column it comes to.
    fn ceiling(&self) -> f64 {
        match &self.support {
            Support::Column(c) => c.z.1,
            _ => f64::INFINITY,
        }
    }

    /// The straight part of the beam's web and of the web it comes to, less
    /// the notches: where a plate or an angle has to be.
    fn clear(&self, stop: f64, copes: &[Cope]) -> (f64, f64) {
        let (bottom, top) = self.z_at(stop);
        let tf = self.plates.map_or(0.0, |w| w.tf);
        let cut = |over: bool| copes.iter().filter(|c| c.top == over).map(|c| c.depth).fold(tf, f64::max);
        let (mut lo, mut hi) = (bottom + cut(false), top - cut(true));
        if let Support::Beam(b) = &self.support
            && let Some(w) = web_of(&b.section)
        {
            let (low, high) = b.z_at(b.locate(self.face));
            (lo, hi) = (lo.max(low + w.tf), hi.min(high - w.tf));
        }
        (lo, hi.min(self.ceiling()))
    }

    /// Rows of bolts with `end` past the first and the last, moved down as
    /// little as it takes for the plate to be on the straight of the webs.
    fn rows_in(
        &self,
        p: &ConnectionParams,
        stop: f64,
        end: f64,
        copes: &[Cope],
    ) -> Result<Vec<f64>, ConnectionWarning> {
        let zs = self.rows(p, stop);
        let (lo, hi) = self.clear(stop, copes);
        let (Some(a), Some(b)) = (zs.first(), zs.last()) else { return Err(ConnectionWarning::Unsuitable) };
        let (high, low) = (a.max(*b) + end, a.min(*b) - end);
        let down = (high - hi).max(0.0);
        if low - down < lo - 1e-6 {
            return Err(ConnectionWarning::DoesNotFit);
        }
        Ok(zs.into_iter().map(|z| z - down).collect())
    }

    /// `u` from the support's material into the beam, `v` to its left, at `z`.
    fn at(&self, u: f64, v: f64, z: f64) -> DVec3 {
        (self.face + self.out * (self.reach - u) + self.side * v).extend(z)
    }

    /// Bottom and top of the beam at `u`.
    fn z_at(&self, u: f64) -> (f64, f64) {
        let lift = self.rise * (u - self.reach);
        (self.bottom + lift, self.top + lift)
    }

    fn inward(&self) -> DVec3 {
        -flat(self.out)
    }

    fn left(&self) -> DVec3 {
        flat(self.side)
    }

    /// The beam stopped at `u`.
    fn stop(&self, u: f64) -> Trim {
        Trim { member: self.member, end: self.end, longer: self.reach - u }
    }

    fn seat(&self) -> Option<(DVec3, DVec3, DVec3)> {
        Some((self.at(0.0, 0.0, self.middle()), self.inward(), self.left()))
    }

    /// The elevations of `rows` rows of bolts: from the beam's top, or about its middle.
    fn rows(&self, p: &ConnectionParams, u: f64) -> Vec<f64> {
        let (bottom, top) = self.z_at(u);
        if p.first > 0.0 {
            (0..p.rows).map(|i| top - p.first - f64::from(i) * p.spacing).collect()
        } else {
            centered(p.rows, p.spacing).into_iter().map(|z| (bottom + top) / 2.0 + z).collect()
        }
    }

    /// Notches where the beam goes under the flanges of the beam it meets,
    /// when it stops at `u`.
    fn copes(&self, u: f64) -> Result<Vec<Cope>, ConnectionWarning> {
        let Support::Beam(b) = &self.support else { return Ok(Vec::new()) };
        let Some(w) = web_of(&b.section) else { return Ok(Vec::new()) };
        let (lo, hi) = b.z_at(b.locate(self.face));
        let (bottom, top) = self.z_at(u);
        let length = self.reach - u + COPE_GAP;
        if length <= COPE_GAP {
            return Ok(Vec::new());
        }
        let tf = w.tf * b.stretch();
        let mut out = Vec::new();
        let limit = (top - bottom) / 2.0;
        for (over, depth) in [(true, top - (hi - tf) + COPE_GAP), (false, (lo + tf) - bottom + COPE_GAP)] {
            // A beam clear of the flange keeps its corner.
            if depth <= 1e-6 {
                continue;
            }
            if depth >= limit {
                return Err(ConnectionWarning::DoesNotFit);
            }
            out.push(Cope { member: self.member, end: self.end, top: over, length, depth });
        }
        Ok(out)
    }
}

/// A bolt through `grip` of plates from `head` along `dir`, with its head,
/// a washer and a nut.
fn through(head: DVec3, dir: DVec3, grip: f64, p: &ConnectionParams, field: bool) -> Bolt {
    let d = p.bolt_diameter;
    let washer = 0.15 * d;
    let end = head + dir * (grip + washer + d);
    let rod = |a: DVec3, b: DVec3, diameter: f64| Rod { a, b, diameter };
    let nut = head + dir * (grip + washer);
    Bolt {
        shank: rod(head, end + dir * (0.15 * d), d),
        washers: vec![rod(head + dir * grip, nut, 2.0 * d)],
        nuts: vec![rod(head - dir * (0.62 * d), head, 1.6 * d), rod(nut, end, 1.6 * d)],
        grip,
        field,
        support: 0.0,
        shared: false,
    }
}

/// [`through`] the joint's own `t` and the `more` of what it is bolted to.
fn onto(head: DVec3, dir: DVec3, t: f64, more: f64, p: &ConnectionParams) -> Bolt {
    Bolt { support: more, ..through(head, dir, t + more, p, true) }
}

/// A bolt set in what is no plate: as long as the plates and its end.
fn anchored(at: DVec3, dir: DVec3, t: f64, p: &ConnectionParams) -> Bolt {
    let half = (t + BOLT_EXTRA) / 2.0;
    Bolt::plain(Rod { a: at - dir * half, b: at + dir * half, diameter: p.bolt_diameter }, t)
}

fn holes_of<'b>(bolts: impl IntoIterator<Item = &'b Bolt>, p: &ConnectionParams) -> Vec<Hole> {
    bolts
        .into_iter()
        .filter_map(|b| {
            let axis = (b.shank.b - b.shank.a).try_normalize()?;
            Some(Hole { at: b.shank.a, axis, diameter: p.hole_diameter() })
        })
        .collect()
}

/// A weld on the web or a plate: a fillet of `leg`, or one still to be sized.
fn fillet(what: WeldAt, at: DVec3, leg: f64, length: f64, both: bool, field: bool) -> Weld {
    let kind = if leg > 0.0 { WeldKind::Fillet } else { WeldKind::Unsized };
    Weld { what, kind, leg, length, both, field, at, shared: false }
}

/// One through the whole thickness.
fn full(what: WeldAt, at: DVec3, length: f64, field: bool) -> Weld {
    Weld { what, kind: WeldKind::Penetration, leg: 0.0, length, both: false, field, at, shared: false }
}

/// The weld of a web: a fillet on both sides, or through its thickness.
fn web_weld(at: DVec3, p: &ConnectionParams, length: f64) -> Weld {
    if p.weld <= 0.0 && p.web_penetration {
        return full(WeldAt::Web, at, length, false);
    }
    fillet(WeldAt::Web, at, p.weld, length, true, false)
}

/// The weld of a flange: through its thickness, or a fillet.
fn flange_weld(at: DVec3, p: &ConnectionParams, length: f64, field: bool) -> Weld {
    if p.weld_flange <= 0.0 && p.penetration {
        return full(WeldAt::Flange, at, length, field);
    }
    fillet(WeldAt::Flange, at, p.weld_flange, length, true, field)
}

pub(crate) fn base_plate(f: &ColumnFrame, p: &ConnectionParams) -> Parts {
    let (x, y, up) = (flat(f.x), flat(f.y), DVec3::Z);
    let base = f.at.extend(f.z.0);
    let w = or(p.width, f.size.x + 2.0 * p.edge);
    let l = or(p.length, f.size.y + 2.0 * p.edge);
    let t = p.thickness;
    let block = Block { center: base - up * (t / 2.0), x, y, size: DVec3::new(w, l, t) };
    let (xs, ys) = if p.gauge > 0.0 {
        (lines(p.columns, p.gauge, or(p.gauge_outer, p.gauge)), centered(p.rows, p.spacing))
    } else {
        (spread(p.columns, (w / 2.0 - p.edge).max(0.0)), spread(p.rows, (l / 2.0 - p.edge).max(0.0)))
    };
    // From under the mortar when the anchor's projection is given.
    let ground = t + p.grout;
    let over = if p.projection > 0.0 { (p.projection - ground).max(0.0) } else { 0.0 };
    let mut bolts = Vec::new();
    for v in &ys {
        for u in &xs {
            let at = base + x * *u + y * *v;
            let shank = Rod { a: at + up * over, b: at - up * (ground + p.anchor_length), diameter: p.bolt_diameter };
            let mut bolt = Bolt::plain(shank, t);
            if over > 0.0 {
                let d = p.bolt_diameter;
                let washer = 0.25 * d;
                let foot = shank.b + up * (1.5 * d);
                let rod = |a: DVec3, b: DVec3, k: f64| Rod { a, b, diameter: k * d };
                bolt.washers = vec![rod(at, at + up * washer, 2.5)];
                bolt.nuts = vec![rod(at + up * washer, at + up * (washer + d), 1.6), rod(foot, foot + up * d, 1.6)];
            }
            bolts.push(bolt);
        }
    }
    let holes = holes_of(&bolts, p);
    let mut parts = Parts { plates: vec![Plate::flat(Part::Base, block, holes)], ..Default::default() };
    let depth = flat(f.depth_axis());
    parts.seat = Some((base, up, depth));
    match f.web {
        Some((web, _)) => {
            for s in [1.0, -1.0] {
                parts.welds.push(flange_weld(base + depth * (s * web.d / 2.0), p, web.b, false));
            }
            parts.welds.push(web_weld(base, p, web.d - 2.0 * web.tf));
            // Ribs in the web's plane, out from each flange to the plate's edge.
            let across = if matches!(f.web, Some((_, false))) { w } else { l };
            let free = (across - web.d) / 2.0;
            if p.stiffener > 0.0 && free > 0.02 {
                let tall = or(p.haunch_depth, 1.5 * free);
                for s in [1.0, -1.0] {
                    let outline = vec![
                        DVec2::ZERO,
                        DVec2::new(free, 0.0),
                        DVec2::new(free, 0.02),
                        DVec2::new(0.02_f64.min(free), tall),
                        DVec2::new(0.0, tall),
                    ];
                    let origin = base + depth * (s * web.d / 2.0);
                    let rib = Prism { origin, x: depth * s, y: up, outline, thickness: p.stiffener };
                    parts.plates.push(Plate::shaped(Part::Stiffener, rib, Vec::new()));
                    parts.welds.push(fillet(WeldAt::Stiffener, origin, p.weld, free + tall, true, false));
                }
            }
        }
        None => parts.welds.push(fillet(WeldAt::Web, base, p.weld, 2.0 * (f.size.x + f.size.y), false, false)),
    }
    parts.bolts = bolts;
    parts
}

/// Stiffeners inside a column at the elevations `zs`, when the beam comes on its flange.
fn stiffeners(f: &EndFrame, p: &ConnectionParams, zs: &[f64]) -> (Vec<Plate>, Vec<Weld>) {
    let (mut plates, mut welds) = (Vec::new(), Vec::new());
    let Support::Column(c) = &f.support else { return (plates, welds) };
    let Some((w, _)) = c.web.filter(|_| p.stiffener > 0.0 && c.depth_axis().dot(f.out).abs() > 0.99) else {
        return (plates, welds);
    };
    let (y, x) = (flat(c.depth_axis()), flat(c.depth_axis().perp()));
    let (wide, long) = ((w.b - w.tw) / 2.0, w.d - 2.0 * w.tf);
    for z in zs {
        // At the column's very top it closes it.
        let top = f.raised.max(c.z.1);
        let z = &z.min(top - p.stiffener / 2.0);
        for s in [1.0, -1.0] {
            let center = c.at.extend(*z) + x * (s * (w.tw + wide) / 2.0);
            let block = Block { center, x, y, size: DVec3::new(wide, long, p.stiffener) };
            plates.push(Plate::flat(Part::Stiffener, block, Vec::new()));
            welds.push(fillet(WeldAt::Stiffener, center, p.weld, long + 2.0 * wide, true, false));
        }
    }
    (plates, welds)
}

fn end_plate(f: &mut EndFrame, p: &ConnectionParams) -> Built {
    let (out, side) = (-f.inward(), f.left());
    let t = p.thickness;
    // Sizes from the edges alone: rows and lines spread over the plate.
    let plain = p.first <= 0.0 && p.pitch <= 0.0 && p.gauge <= 0.0;
    if !plain && f.plates.is_some_and(|w| !w.centered()) {
        return Err(ConnectionWarning::OneSided);
    }
    // The plate lies on the support's material, inside a column's flanges too.
    let w = or(p.width, 2.0 * f.half + 2.0 * p.edge);
    if w / 2.0 > f.room() + 1e-6 {
        return Err(ConnectionWarning::DoesNotFit);
    }
    let vs = if p.gauge > 0.0 {
        lines(p.columns, p.gauge, or(p.gauge_outer, p.spacing))
    } else {
        spread(p.columns, (w / 2.0 - p.edge).max(0.0))
    };
    f.seated(vs.iter().fold(p.bolt_diameter, |m, v| m.max(v.abs() + p.bolt_diameter / 2.0)))?;
    let stop = p.clearance + t;
    let (bottom, top) = f.z_at(stop);
    let haunch = p.haunch_length > 0.0 && p.haunch_depth > 0.0;
    let tf = f.plates.map_or(0.0, |w| w.tf);
    // The haunch's flange is under the line of its web.
    let ht = if haunch { or(p.flange_thickness, or(tf, t)) } else { 0.0 };
    let foot = if haunch { bottom - p.haunch_depth } else { bottom };
    // Where the column ends at the beam's top the plate ends there too, and
    // the column goes the little it lacks to cover it.
    let short = !plain && top + p.extend_top > f.ceiling() + 1e-3;
    let mut raise = None;
    if short {
        if top - f.ceiling() > RAISE {
            return Err(ConnectionWarning::TooShort);
        }
        f.raised = f.ceiling().max(top);
        if let Support::Column(c) = &f.support
            && f.raised > c.z.1 + 1e-6
        {
            // Into another column it does not go.
            if c.above.is_some() {
                return Err(ConnectionWarning::TooShort);
            }
            raise = Some((c.id, f.raised));
        }
    }
    let (z0, z1) = if plain && !haunch && p.extend_top <= 0.0 && p.extend_bottom <= 0.0 {
        let l = or(p.length, top - bottom + 2.0 * p.edge);
        ((bottom + top - l) / 2.0, (bottom + top + l) / 2.0)
    } else {
        (foot - ht - p.extend_bottom, if short { f.raised } else { top + p.extend_top })
    };
    let l = z1 - z0;
    let zs: Vec<f64> = if p.pitch > 0.0 {
        let mut zs = Vec::new();
        let over = p.extend_top > p.pitch;
        if over && !short {
            zs.push(top + p.pitch);
        }
        // The row that has no plate over the flange goes under it.
        let under = p.rows.saturating_sub(1).max(1) + u32::from(over && short);
        zs.extend((0..under).map(|i| top - tf - p.pitch - f64::from(i) * p.spacing));
        zs.push(foot + if haunch { 0.0 } else { tf } + p.pitch);
        if p.extend_bottom > p.pitch {
            zs.push(foot - ht - p.pitch);
        }
        zs
    } else if p.first > 0.0 {
        f.rows(p, stop)
    } else {
        spread(p.rows, (l / 2.0 - p.edge).max(0.0)).into_iter().map(|z| (z0 + z1) / 2.0 + z).collect()
    };
    let mut order = zs.clone();
    order.sort_by(f64::total_cmp);
    let apart = order.windows(2).all(|w| w[1] - w[0] > 1.5 * p.bolt_diameter);
    let on_plate = zs.iter().all(|z| *z > z0 && *z < z1) && vs.iter().all(|v| v.abs() < w / 2.0);
    if !on_plate || !apart {
        return Err(ConnectionWarning::DoesNotFit);
    }
    let mid = p.clearance + t / 2.0;
    let center = f.at(mid, 0.0, (z0 + z1) / 2.0);
    let block = Block { center, x: side, y: DVec3::Z, size: DVec3::new(w, l, t) };
    let steel = matches!(f.support, Support::Column(_)) && !f.solid();
    let mut bolts = Vec::new();
    for z in &zs {
        for v in &vs {
            bolts.push(match f.behind(*v, *z) {
                Some(more) => onto(f.at(stop, *v, *z), out, t + p.clearance, more, p),
                // Nothing to be bolted to there.
                None if steel => return Err(ConnectionWarning::DoesNotFit),
                None => anchored(f.at(mid, *v, *z), out, t, p),
            });
        }
    }
    let holes = holes_of(&bolts, p);
    let mut parts = Parts {
        plates: vec![Plate::flat(Part::End, block, holes)],
        bolts,
        trims: vec![f.stop(stop)],
        seat: f.seat(),
        raise,
        short: short && p.extend_top > p.pitch,
        ..Default::default()
    };
    if let Some(w) = f.plates {
        for z in [top - tf / 2.0, bottom + tf / 2.0] {
            parts.welds.push(flange_weld(f.at(stop, 0.0, z), p, w.b, false));
        }
        parts.welds.push(web_weld(f.at(stop, f.off, f.middle()), p, top - bottom - 2.0 * tf));
    } else {
        let round = 2.0 * (top - bottom) + 4.0 * f.half;
        parts.welds.push(fillet(WeldAt::Web, f.at(stop, 0.0, f.middle()), p.weld, round, false, false));
    }
    if haunch {
        let long = p.haunch_length;
        let under = f.z_at(stop + long).0;
        // In the beam's own plane: along it from the plate, and up.
        let origin = f.at(stop, 0.0, 0.0);
        let shape =
            |outline: Vec<DVec2>, thickness: f64| Prism { origin, x: f.inward(), y: DVec3::Z, outline, thickness };
        let at = |u: f64, z: f64| DVec2::new(u, z);
        let web = shape(vec![at(0.0, foot), at(long, under), at(0.0, bottom)], f.web.min(0.05));
        parts.plates.push(Plate::shaped(Part::HaunchWeb, web, Vec::new()));
        // Its flange under that line, cut plumb at both ends.
        let run = long.hypot(under - foot);
        let down = ht * run / long;
        let band = vec![at(0.0, foot - down), at(long, under - down), at(long, under), at(0.0, foot)];
        parts.plates.push(Plate::shaped(Part::HaunchFlange, shape(band, 2.0 * f.half), Vec::new()));
        let mut own = flange_weld(f.at(stop, 0.0, foot - down / 2.0), p, 2.0 * f.half, false);
        own.what = WeldAt::Haunch;
        parts.welds.push(own);
        let mut seam = web_weld(f.at(stop + long / 2.0, 0.0, (foot + under) / 2.0), p, 2.0 * run + p.haunch_depth);
        seam.what = WeldAt::Haunch;
        parts.welds.push(seam);
    }
    let low = if haunch { foot - ht / 2.0 } else { bottom + tf / 2.0 };
    let (plates, welds) = stiffeners(f, p, &[top - tf / 2.0, low]);
    parts.plates.extend(plates);
    parts.welds.extend(welds);
    Ok(parts)
}

/// The plate on the web, its bolts and its weld, with the beam stopped at `stop`.
fn web_plate(f: &EndFrame, p: &ConnectionParams, stop: f64, copes: &[Cope]) -> Built {
    let (inward, side) = (f.inward(), f.left());
    let t = p.thickness;
    // Past a column's flanges the plate comes out of them to meet the beam.
    let out_of = (stop - p.clearance).max(0.0);
    let first = out_of + or(p.standoff, p.clearance + p.edge);
    let len = or(p.length, first - out_of + f64::from(p.columns.saturating_sub(1)) * p.spacing + p.edge) + out_of;
    let end = or(p.edge_end, p.edge);
    let h = (p.width > 0.0 || p.first <= 0.0).then(|| or(p.width, FIN_HEIGHT * (f.top - f.bottom)));
    let past = h.map_or(end, |h| (h - f64::from(p.rows.saturating_sub(1)) * p.spacing) / 2.0);
    let zs = f.rows_in(p, stop, past, copes)?;
    let (Some(a), Some(b)) = (zs.first(), zs.last()) else { return Err(ConnectionWarning::Unsuitable) };
    let (z0, z1) = (a.min(*b) - past, a.max(*b) + past);
    // Beside the web, on the beam's left, or on a channel's back.
    let hand = if f.off < -1e-3 { -1.0 } else { 1.0 };
    let v = f.off + hand * (f.web + t) / 2.0;
    let plate = |holes: Vec<Hole>| {
        if f.rise.abs() <= LEVEL {
            let center = f.at(len / 2.0, v, (z0 + z1) / 2.0);
            let block = Block { center, x: inward, y: DVec3::Z, size: DVec3::new(len, z1 - z0, t) };
            return Plate::flat(Part::Fin, block, holes);
        }
        // Along a sloped beam its edges go with the bolts.
        let lift = |u: f64| f.rise * (u - stop);
        let at = |u: f64, z: f64| DVec2::new(u, z + lift(u));
        let outline = vec![at(0.0, z0), at(len, z0), at(len, z1), at(0.0, z1)];
        let prism = Prism { origin: f.at(0.0, v, 0.0), x: inward, y: DVec3::Z, outline, thickness: t };
        Plate::shaped(Part::Fin, prism, holes)
    };
    let mut bolts = Vec::new();
    for i in 0..p.columns {
        let u = first + f64::from(i) * p.spacing;
        let lift = f.rise * (u - stop);
        for z in &zs {
            bolts.push(if f.web < SOLID {
                through(f.at(u, v + hand * t / 2.0, z + lift), side * -hand, t + f.web, p, true)
            } else {
                anchored(f.at(u, v, z + lift), side, t, p)
            });
        }
    }
    let holes = holes_of(&bolts, p);
    let weld = fillet(WeldAt::Support, f.at(0.0, v, (z0 + z1) / 2.0), p.weld, z1 - z0, true, false);
    Ok(Parts {
        plates: vec![plate(holes)],
        bolts,
        welds: vec![weld],
        trims: vec![f.stop(stop)],
        seat: f.seat(),
        ..Default::default()
    })
}

fn fin_plate(f: &EndFrame, p: &ConnectionParams) -> Built {
    // Into the beam it meets, whose flanges it is notched for; before a column's.
    let stop = if matches!(f.support, Support::Beam(_)) { p.clearance } else { f.reach + p.clearance };
    let copes = f.copes(stop)?;
    let parts = web_plate(f, p, stop, &copes)?;
    Ok(Parts { copes, ..parts })
}

fn clip_angle(f: &EndFrame, p: &ConnectionParams) -> Built {
    if f.half > f.room() + 1e-6 {
        return Err(ConnectionWarning::DoesNotFit);
    }
    let (inward, side) = (f.inward(), f.left());
    let (t, leg) = (p.thickness, or(p.leg, 0.076));
    let gauge = or(p.gauge, 0.6 * leg);
    if f.web >= SOLID || gauge >= leg {
        return Err(ConnectionWarning::DoesNotFit);
    }
    // One on each side of the web, or on a channel's back alone.
    let sides: &[f64] = match f.off {
        o if o < -1e-3 => &[-1.0],
        o if o > 1e-3 => &[1.0],
        _ if p.columns >= 2 => &[1.0, -1.0],
        _ => &[1.0],
    };
    let half = f.off.abs() + f.web / 2.0 + gauge + p.bolt_diameter / 2.0;
    f.seated(half)?;
    let end = or(p.edge_end, p.edge);
    let copes = f.copes(p.clearance)?;
    let zs = f.rows_in(p, p.clearance, end, &copes)?;
    let (Some(high), Some(low)) = (zs.first(), zs.last()) else { return Err(ConnectionWarning::Unsuitable) };
    let (z0, z1) = (low - end, high + end);
    let (h, mid) = (z1 - z0, (z0 + z1) / 2.0);
    let steel = !f.solid();
    let mut parts = Parts { trims: vec![f.stop(p.clearance)], seat: f.seat(), copes, ..Default::default() };
    if !p.shop_welded {
        for z in &zs {
            let one = sides.len() as f64;
            let first = sides[0];
            let head = f.at(gauge, f.off + first * (f.web / 2.0 + t), *z);
            parts.bolts.push(through(head, side * -first, f.web + one * t, p, false));
        }
    }
    for s in sides {
        let on_web = Block {
            center: f.at(leg / 2.0, f.off + s * (f.web + t) / 2.0, mid),
            x: inward,
            y: DVec3::Z,
            size: DVec3::new(leg, h, t),
        };
        let on_support = Block {
            center: f.at(t / 2.0, f.off + s * (f.web / 2.0 + (t + leg) / 2.0), mid),
            x: side,
            y: DVec3::Z,
            size: DVec3::new(leg - t, h, t),
        };
        let mut own = Vec::new();
        for z in &zs {
            let v = f.off + s * (f.web / 2.0 + gauge);
            own.push(match f.behind(v, *z) {
                Some(more) => onto(f.at(t, v, *z), -inward, t, more, p),
                None if steel => return Err(ConnectionWarning::DoesNotFit),
                None => anchored(f.at(t / 2.0, v, *z), -inward, t, p),
            });
        }
        let holes = holes_of(parts.bolts.iter().filter(|b| !b.field).chain(&own), p);
        let blocks = vec![on_web, on_support];
        parts.plates.push(Plate { part: Part::Angle, blocks, prisms: Vec::new(), holes, shared: false });
        parts.bolts.extend(own);
        if p.shop_welded {
            let at = f.at(leg, f.off + s * f.web / 2.0, mid);
            parts.welds.push(fillet(WeldAt::Web, at, p.weld, h + 2.0 * (leg - p.clearance), false, false));
        }
    }
    Ok(parts)
}

/// What the two rigid joints with the flanges on the column ask of it: its
/// plates, and `over` of plate past the beam's top.
fn flanged(
    f: &mut EndFrame,
    p: &ConnectionParams,
    over: f64,
) -> Result<(Web, Option<(ElementId, f64)>), ConnectionWarning> {
    let (Support::Column(c), Some(w)) = (&f.support, f.plates) else { return Err(ConnectionWarning::Unsuitable) };
    if !w.centered() {
        return Err(ConnectionWarning::OneSided);
    }
    if f.half > f.room() + 1e-6 {
        return Err(ConnectionWarning::DoesNotFit);
    }
    f.seated(f.half.min(w.tw / 2.0 + 0.02))?;
    let top = f.z_at(p.clearance).1 + over;
    if top - c.z.1 > if c.above.is_some() { 1e-6 } else { RAISE } {
        return Err(ConnectionWarning::TooShort);
    }
    let raise = (top > c.z.1 + 1e-6).then_some((c.id, top));
    f.raised = raise.map_or(f64::NEG_INFINITY, |r| r.1);
    Ok((w, raise))
}

fn flange_welds(f: &mut EndFrame, p: &ConnectionParams) -> Built {
    let (w, raise) = flanged(f, p, 0.0)?;
    let mut parts = web_plate(f, p, p.clearance, &[])?;
    parts.raise = raise;
    let (bottom, top) = f.z_at(p.clearance);
    for z in [top - w.tf / 2.0, bottom + w.tf / 2.0] {
        parts.welds.push(flange_weld(f.at(0.0, 0.0, z), p, w.b, true));
    }
    let (plates, welds) = stiffeners(f, p, &[top - w.tf / 2.0, bottom + w.tf / 2.0]);
    parts.plates.extend(plates);
    parts.welds.extend(welds);
    Ok(parts)
}

fn flange_plates(f: &mut EndFrame, p: &ConnectionParams) -> Built {
    let (w, raise) = flanged(f, p, or(p.flange_thickness, p.thickness))?;
    let wide = or(p.flange_width, w.b);
    let gauge = or(p.gauge, wide - 2.0 * p.edge);
    if f.half.max(wide / 2.0) > f.room() + 1e-6 || gauge <= w.tw || gauge + p.bolt_diameter >= wide.min(w.b) {
        return Err(ConnectionWarning::DoesNotFit);
    }
    let mut parts = web_plate(f, p, p.clearance, &[])?;
    parts.raise = raise;
    let ft = or(p.flange_thickness, p.thickness);
    let rows = p.flange_rows.max(1);
    let first = or(p.flange_first, p.clearance + p.edge);
    let len = first + f64::from(rows - 1) * p.spacing + p.edge;
    let (bottom, top) = f.z_at(p.clearance);
    for (part, face, dir) in [(Part::FlangeTop, top, 1.0), (Part::FlangeBottom, bottom, -1.0)] {
        let mid = face + dir * ft / 2.0;
        let mut bolts = Vec::new();
        for i in 0..rows {
            for v in [gauge / 2.0, -gauge / 2.0] {
                let head = f.at(first + f64::from(i) * p.spacing, v, face + dir * ft);
                bolts.push(through(head, DVec3::Z * -dir, ft + w.tf, p, true));
            }
        }
        let block =
            Block { center: f.at(len / 2.0, 0.0, mid), x: f.inward(), y: f.left(), size: DVec3::new(len, wide, ft) };
        parts.plates.push(Plate::flat(part, block, holes_of(&bolts, p)));
        parts.welds.push(flange_weld(f.at(0.0, 0.0, mid), p, wide, false));
        parts.bolts.extend(bolts);
    }
    let (plates, welds) = stiffeners(f, p, &[top + ft / 2.0, bottom - ft / 2.0]);
    parts.plates.extend(plates);
    parts.welds.extend(welds);
    Ok(parts)
}

/// Two members end to end: their joint, into the first one, along the
/// section's depth and across it, and the section.
struct SpliceFrame {
    at: DVec3,
    along: DVec3,
    depth: DVec3,
    across: DVec3,
    w: Web,
}

/// Plates on both flanges and both sides of the web, bolted to both members.
fn cover_plates(f: &SpliceFrame, p: &ConnectionParams) -> Built {
    let w = f.w;
    if !w.centered() {
        return Err(ConnectionWarning::OneSided);
    }
    let mut parts = Parts { seat: Some((f.at, f.along, f.across)), ..Default::default() };
    let half = p.clearance / 2.0;
    let place = |a: f64, d: f64, c: f64| f.at + f.along * a + f.depth * d + f.across * c;
    // On the flanges.
    let ft = or(p.flange_thickness, p.thickness);
    let wide = or(p.flange_width, w.b);
    let gauge = or(p.gauge, wide - 2.0 * p.edge);
    let grid = |n: u32| -> Vec<f64> {
        (0..n)
            .flat_map(|i| {
                let a = half + p.edge + f64::from(i) * p.spacing;
                [a, -a]
            })
            .collect()
    };
    if p.flange_rows > 0 {
        if gauge <= w.tw || gauge + p.bolt_diameter >= wide.min(w.b) {
            return Err(ConnectionWarning::DoesNotFit);
        }
        let len = 2.0 * (half + 2.0 * p.edge + f64::from(p.flange_rows - 1) * p.spacing);
        for (part, s) in [(Part::FlangeTop, 1.0), (Part::FlangeBottom, -1.0)] {
            let mut bolts = Vec::new();
            for a in grid(p.flange_rows) {
                for c in [gauge / 2.0, -gauge / 2.0] {
                    let head = place(a, s * (w.d / 2.0 + ft), c);
                    bolts.push(through(head, f.depth * -s, ft + w.tf, p, true));
                }
            }
            let center = place(0.0, s * (w.d + ft) / 2.0, 0.0);
            let block = Block { center, x: f.along, y: f.across, size: DVec3::new(len, wide, ft) };
            parts.plates.push(Plate::flat(part, block, holes_of(&bolts, p)));
            parts.bolts.extend(bolts);
        }
    }
    // On the web: `rows` down it, `columns` on each side of the joint.
    let t = p.thickness;
    let end = or(p.edge_end, p.edge);
    let high = or(p.width, f64::from(p.rows - 1) * p.spacing + 2.0 * end);
    if high > w.d - 2.0 * w.tf {
        return Err(ConnectionWarning::DoesNotFit);
    }
    let len = 2.0 * (half + 2.0 * p.edge + f64::from(p.columns - 1) * p.spacing);
    let mut bolts = Vec::new();
    for a in grid(p.columns) {
        for d in centered(p.rows, p.spacing) {
            bolts.push(through(place(a, d, w.tw / 2.0 + t), -f.across, w.tw + 2.0 * t, p, true));
        }
    }
    for s in [1.0, -1.0] {
        let center = place(0.0, 0.0, s * (w.tw + t) / 2.0);
        let block = Block { center, x: f.along, y: f.depth, size: DVec3::new(len, high, t) };
        parts.plates.push(Plate::flat(Part::Web, block, holes_of(&bolts, p)));
    }
    parts.bolts.extend(bolts);
    Ok(parts)
}

fn beam_splice(beams: &BTreeMap<ElementId, BeamGeom>, g: &BeamGeom, end: MemberEnd, p: &ConnectionParams) -> Built {
    let at_start = end == MemberEnd::Start;
    let u = if at_start { 0.0 } else { g.length };
    let at = g.world(u, 0.0);
    let inward = if at_start { g.dir } else { -g.dir };
    let (bottom, top) = g.z_at(u);
    let w = web_of(&g.section).ok_or(ConnectionWarning::Unsuitable)?;
    if g.arc.is_some()
        || g.slope.abs() > LEVEL
        || matches!(if at_start { g.start } else { g.end }, crate::BeamEnd::Column(_))
    {
        return Err(ConnectionWarning::Unsuitable);
    }
    // The beam that goes on in line, as deep, from the same point.
    let (other, start) = beams
        .values()
        .filter(|o| o.element != g.element && o.arc.is_none() && o.slope.abs() <= LEVEL)
        .flat_map(|o| [(o, true), (o, false)])
        .find(|(o, start)| {
            let v = if *start { 0.0 } else { o.length };
            let away = if *start { o.dir } else { -o.dir };
            o.world(v, 0.0).distance(at) < 0.05 && away.dot(inward) < -0.999 && (o.z_at(v).1 - top).abs() < 1e-3
        })
        .ok_or(ConnectionWarning::NoPartner)?;
    let same = web_of(&other.section).is_some_and(|o| {
        [(o.d, w.d), (o.b, w.b), (o.tw, w.tw), (o.tf, w.tf)].iter().all(|(a, b)| (a - b).abs() < 1e-3)
    });
    if !same {
        return Err(ConnectionWarning::DoesNotMatch);
    }
    let f = SpliceFrame {
        at: at.extend((bottom + top) / 2.0),
        along: flat(inward),
        depth: DVec3::Z,
        across: flat(inward.perp()),
        w,
    };
    let mut parts = cover_plates(&f, p)?;
    // Both ends stop half the gap from the joint, whatever joined them before.
    let half = p.clearance / 2.0;
    let mean = |e: (f64, f64)| (e.0 + e.1) / 2.0;
    let there = if start { MemberEnd::Start } else { MemberEnd::End };
    let ext = |b: &BeamGeom, s: bool| if s { -mean(b.start_ext) } else { mean(b.end_ext) - b.length };
    parts.trims = vec![
        Trim { member: g.element, end, longer: -half - ext(g, at_start) },
        Trim { member: other.element, end: there, longer: -half - ext(other, start) },
    ];
    parts.supports = vec![other.element];
    parts.partner = Some((other.element, there));
    Ok(parts)
}

fn column_splice(project: &Project, f: &ColumnFrame, p: &ConnectionParams) -> Built {
    let under = project
        .elements
        .values()
        .filter(|e| e.id != f.id)
        .filter_map(|e| column_frame(project, e))
        .find(|c| c.at.distance(f.at) < 0.05 && (c.z.1 - f.z.0).abs() < 0.02)
        .ok_or(ConnectionWarning::NoPartner)?;
    let (Some((over, _)), Some((below, _))) = (f.web, under.web) else { return Err(ConnectionWarning::Unsuitable) };
    let depth = f.depth_axis();
    if under.depth_axis().dot(depth).abs() < 0.999 {
        return Err(ConnectionWarning::DoesNotMatch);
    }
    let up = DVec3::Z;
    let base = f.at.extend(f.z.0);
    let (depth, across) = (flat(depth), flat(depth).cross(up));
    if p.flange_rows > 0 {
        let same = [(over.d, below.d), (over.b, below.b), (over.tw, below.tw), (over.tf, below.tf)];
        if same.iter().any(|(a, b)| (a - b).abs() > 1e-3) {
            return Err(ConnectionWarning::DoesNotMatch);
        }
        let mut parts = cover_plates(&SpliceFrame { at: base, along: up, depth, across, w: over }, p)?;
        let half = p.clearance / 2.0;
        parts.trims = vec![Trim { member: f.id, end: MemberEnd::Base, longer: -half }];
        parts.supports = vec![under.id];
        return Ok(parts);
    }
    // Butted: the plate stands on the lower column when it goes past it,
    // else it closes the column between its flanges. The lower one is no
    // lighter in its flanges, and their heights are of one size or the next
    // (Gerdau's manual, 9.1.2: 50 mm by name).
    let heavier = over.b > below.b + 2e-3 || over.tf > below.tf + 1e-3;
    if heavier || (over.d - below.d).abs() > 0.075 || !over.centered() || !below.centered() {
        return Err(ConnectionWarning::DoesNotMatch);
    }
    if over.d > below.d + 2.0 * p.extend_top + 1e-3 || over.b > below.b + 2.0 * p.extend_bottom + 1e-3 {
        return Err(ConnectionWarning::DoesNotMatch);
    }
    let on_top = p.extend_top > 0.0 || p.extend_bottom > 0.0;
    let inner = |w: &Web| w.d - 2.0 * w.tf;
    if !on_top && (inner(&over) - inner(&below)).abs() > 0.004 {
        return Err(ConnectionWarning::DoesNotMatch);
    }
    let t = p.thickness;
    let (long, wide, lift) = if on_top {
        (below.d + 2.0 * p.extend_top, below.b + 2.0 * p.extend_bottom, t)
    } else {
        (inner(&below), below.b, 0.0)
    };
    let top = base + up * lift;
    let block = Block { center: top - up * (t / 2.0), x: across, y: depth, size: DVec3::new(wide, long, t) };
    let mut parts = Parts { seat: Some((top, up, across)), ..Default::default() };
    parts.trims.push(Trim { member: f.id, end: MemberEnd::Base, longer: -lift });
    // An angle on one side of the web, to set the upper column by.
    let (leg, lt) = (p.leg, or(p.leg_thickness, p.leg / 10.0));
    if leg > 0.0 {
        let gauge = or(p.gauge, 0.6 * leg);
        let long = 2.0 * p.edge + f64::from(p.columns - 1) * p.spacing;
        let mut on_web = Vec::new();
        for d in centered(p.columns, p.spacing) {
            let head = top + depth * d + up * gauge + across * (over.tw / 2.0 + lt);
            on_web.push(through(head, -across, over.tw + lt, p, true));
        }
        let mut on_plate = Vec::new();
        for d in centered(p.columns, p.spacing) {
            let head = top + depth * d + across * (over.tw / 2.0 + gauge) + up * lt;
            on_plate.push(through(head, -up, lt + t, p, true));
        }
        let web = over.tw / 2.0;
        let blocks = vec![
            Block {
                center: top + across * (web + lt / 2.0) + up * (leg / 2.0),
                x: up,
                y: depth,
                size: DVec3::new(leg, long, lt),
            },
            Block {
                center: top + across * (web + (lt + leg) / 2.0) + up * (lt / 2.0),
                x: across,
                y: depth,
                size: DVec3::new(leg - lt, long, lt),
            },
        ];
        let holes = holes_of(on_web.iter().chain(&on_plate), p);
        parts.plates.push(Plate { part: Part::Angle, blocks, prisms: Vec::new(), holes, shared: false });
        parts.plates.insert(0, Plate::flat(Part::Cap, block, holes_of(&on_plate, p)));
        parts.bolts = on_web;
        parts.bolts.extend(on_plate);
    } else {
        parts.plates.push(Plate::flat(Part::Cap, block, Vec::new()));
    }
    for s in [1.0, -1.0] {
        parts.welds.push(flange_weld(top + depth * (s * over.d / 2.0), p, over.b, true));
        parts.welds.push(if on_top {
            flange_weld(top - up * t + depth * (s * below.d / 2.0), p, below.b, false)
        } else {
            fillet(WeldAt::Support, top - up * t + depth * (s * long / 2.0), p.weld, below.b, false, false)
        });
    }
    parts.supports = vec![under.id];
    parts.partner = Some((under.id, MemberEnd::Base));
    Ok(parts)
}

/// A gusset in the corner a brace runs into, in the brace's own upright plane.
fn gusset(
    project: &Project,
    beams: &BTreeMap<ElementId, BeamGeom>,
    g: &BeamGeom,
    end: MemberEnd,
    p: &ConnectionParams,
) -> Built {
    let at_start = end == MemberEnd::Start;
    let (u, sign, ext, joined) = if at_start {
        (0.0, 1.0, (g.start_ext.0 + g.start_ext.1) / 2.0, g.start)
    } else {
        (g.length, -1.0, (g.end_ext.0 + g.end_ext.1) / 2.0, g.end)
    };
    if g.arc.is_some() || !(0.2..=5.0).contains(&g.slope.abs()) {
        return Err(ConnectionWarning::Unsuitable);
    }
    let h = g.dir * sign;
    let work = g.world(u, 0.0);
    let (lo, hi) = g.z_at(u);
    let w = DVec2::new(0.0, (lo + hi) / 2.0);
    let b = DVec2::new(1.0, g.slope * sign).normalize();
    let up = b.y > 0.0;
    let (slo, shi) = g.section.bbox();
    let tall = shi.y - slo.y;
    // Which face of the brace the plate lies on: a leg's or a flat's back, or the middle of a tube.
    let xs = crossings(rings(&g.section), DVec2::new(0.0, (slo.y + shi.y) / 2.0 + 1e-7), DVec2::X);
    let t = p.thickness;
    let (offset, slotted, wall) = match xs[..] {
        [a, c] if tall > 0.0 && (c - a) > 0.8 * (shi.x - slo.x) && (c - a) > 0.6 * tall => (0.0, true, c - a),
        [a, c] if a <= -g.half + 1e-4 => (a - t / 2.0, false, c - a),
        [a, c] if c >= g.half - 1e-4 => (c + t / 2.0, false, c - a),
        // A tube has a hole down its middle; an open section with lips has none.
        [a, c, d, e] if !g.section.holes.is_empty() && (a + e).abs() < 1e-3 && (c + d).abs() < 1e-3 => {
            (0.0, true, c - a)
        }
        _ => return Err(ConnectionWarning::Unsuitable),
    };
    let hb = tall / 2.0;
    // The upright face of its column, and the level face of the beam (or the
    // column's base) at the node.
    let column = match joined {
        crate::BeamEnd::Column(id) => project.element(id).and_then(|e| column_frame(project, e)),
        _ => None,
    };
    let x0 = column.as_ref().map(|c| {
        let q = work + h * (ext * sign - if at_start { 0.0 } else { u * sign });
        let hits = crossings(rings(&c.outline), q + h * 1e-3, -h);
        let reach = hits.into_iter().find(|t| *t > -1e-6).unwrap_or(0.0);
        (q - work).dot(h) + 1e-3 - reach
    });
    let mut supports: Vec<ElementId> = column.iter().map(|c| c.id).collect();
    let mut faces: Vec<f64> = beams
        .values()
        .filter(|o| o.element != g.element && o.arc.is_none() && o.slope.abs() < 0.2)
        .filter(|o| o.dir.perp_dot(h).abs() < 0.05)
        .filter(|o| {
            let (at, off) = (o.locate(work), (work - o.origin).dot(o.normal).abs());
            // It has to go on over the gusset, not only touch the node.
            let on = at + (h.dot(o.dir)).signum() * 0.2;
            off < o.half + 0.05 && on > 0.0 && on < o.length
        })
        .filter_map(|o| {
            let (bottom, top) = o.z_at(o.locate(work).clamp(0.0, o.length));
            let near = w.y > bottom - 0.4 && w.y < top + 0.4;
            near.then(|| supports.push(o.element));
            near.then_some(if up { top } else { bottom })
        })
        .collect();
    // The base plate of the column, when it has one, as far as it goes.
    let mut base = None;
    if let Some(c) = &column
        && up
        && (w.y - c.z.0).abs() < 0.5
    {
        base = project.connections_of(c.id).find(|(_, j)| j.kind == ConnectionKind::BasePlate).map(|(_, j)| {
            let mut own = j.params;
            own.reset_out_of_range(j.kind);
            let size = base_plate(c, &own).plates[0].blocks[0].size;
            (h.dot(c.x).abs() * size.x + h.dot(c.y).abs() * size.y) / 2.0 + (c.at - work).dot(h)
        });
        if base.is_some() {
            faces.push(c.z.0);
        }
    }
    let y0 = if up { faces.into_iter().reduce(f64::max) } else { faces.into_iter().reduce(f64::min) };
    if x0.is_none() && y0.is_none() {
        return Err(ConnectionWarning::Unsuitable);
    }
    let sy = b.y.signum();
    let n = DVec2::new(-b.y, b.x) * sy; // Toward the column.
    // How far along the brace its corners clear both faces.
    let gap = p.clearance;
    let mut start: f64 = 0.0;
    if let Some(x0) = x0 {
        start = start.max((x0 + gap - w.x + n.x.abs() * hb) / b.x);
    }
    if let Some(y0) = y0 {
        start = start.max((gap + n.y.abs() * hb - sy * (w.y - y0)) / b.y.abs());
    }
    let count = p.columns;
    let lap = if slotted { or(p.length, 0.2) } else { 2.0 * p.edge + f64::from(count - 1) * p.spacing };
    let far = w + b * (start + lap);
    let wide = if slotted { hb + 0.025 } else { hb.max(or(p.edge_end, p.edge)) };
    let (near_column, near_beam) = (far + n * wide, far - n * wide);
    // The corner, then round the plate.
    let x_face = x0.unwrap_or((near_column.x).min(w.x - wide));
    let mut outline = Vec::new();
    match y0 {
        Some(y0) => {
            let beam_y = if sy > 0.0 { near_beam.y.max(y0) } else { near_beam.y.min(y0) };
            outline.push(DVec2::new(x_face, y0));
            if near_beam.x > x_face {
                outline.push(DVec2::new(near_beam.x, y0));
            }
            if (beam_y - y0).abs() > 1e-6 {
                outline.push(DVec2::new(near_beam.x, beam_y));
            }
        }
        None => {
            let foot = (w + b * ((x_face - w.x) / b.x)).y - sy * wide;
            let foot = if sy > 0.0 { foot.min(near_beam.y) } else { foot.max(near_beam.y) };
            // Not under the column's foot, nor over its top.
            let foot = column.as_ref().map_or(foot, |c| foot.clamp(c.z.0, c.z.1));
            outline.push(DVec2::new(x_face, foot));
            outline.push(near_beam);
        }
    }
    outline.push(near_column);
    if x0.is_some() && (near_column.x - x_face).abs() > 1e-6 {
        outline.push(DVec2::new(x_face, near_column.y));
    }
    let left = flat(g.normal);
    let origin = flat(work) + left * offset;
    let place = |q: DVec2, v: f64| (work + h * q.x).extend(q.y) + left * v;
    let mut bolts = Vec::new();
    if !slotted {
        let s = if offset < 0.0 { -1.0 } else { 1.0 };
        for i in 0..count {
            let q = w + b * (start + p.edge + f64::from(i) * p.spacing);
            bolts.push(through(place(q, offset + s * t / 2.0), left * -s, t + wall, p, true));
        }
    }
    let prism = Prism { origin, x: flat(h), y: DVec3::Z, outline: outline.clone(), thickness: t };
    let along = flat(h) * b.x + DVec3::Z * b.y;
    let mut parts = Parts {
        plates: vec![Plate::shaped(Part::Gusset, prism, holes_of(&bolts, p))],
        bolts,
        trims: vec![Trim {
            member: g.element,
            end,
            longer: -(b.x * start - ext * sign + if at_start { 0.0 } else { u * sign }),
        }],
        seat: Some((place(w, 0.0), along, left)),
        supports,
        ..Default::default()
    };
    if let Some(x0) = x0 {
        let ys: Vec<f64> = outline.iter().filter(|q| (q.x - x0).abs() < 1e-6).map(|q| q.y).collect();
        let (a, c) =
            (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        parts.welds.push(fillet(
            WeldAt::Support,
            place(DVec2::new(x0, (a + c) / 2.0), offset),
            p.weld,
            c - a,
            true,
            false,
        ));
    }
    if let Some(y0) = y0
        && near_beam.x > x_face
    {
        let end = base.map_or(near_beam.x, |b: f64| b.min(near_beam.x));
        let mid = DVec2::new((x_face + end) / 2.0, y0);
        parts.welds.push(fillet(WeldAt::Support, place(mid, offset), p.weld, (end - x_face).max(0.0), true, false));
    }
    if slotted {
        parts.welds.push(fillet(WeldAt::Web, place(w + b * (start + lap / 2.0), 0.0), p.weld, 4.0 * lap, false, true));
    }
    Ok(parts)
}

fn timber_bolts(f: &EndFrame, p: &ConnectionParams) -> Parts {
    let side = f.left();
    let tw = p.thickness;
    let washer = WASHER_RATIO * p.bolt_diameter;
    let mut bolts = Vec::new();
    for i in 0..p.columns {
        let u = f.reach + p.edge + f64::from(i) * p.spacing;
        for z in centered(p.rows, p.spacing) {
            let at = f.at(u, 0.0, f.middle() + z);
            let reach = f.half + tw;
            let shank = Rod { a: at - side * reach, b: at + side * reach, diameter: p.bolt_diameter };
            let washers = [1.0, -1.0]
                .map(|s| Rod { a: at + side * (s * f.half), b: at + side * (s * reach), diameter: washer })
                .to_vec();
            bolts.push(Bolt { washers, ..Bolt::plain(shank, 2.0 * reach) });
        }
    }
    Parts { bolts, seat: f.seat(), ..Default::default() }
}

fn hanger(f: &EndFrame, p: &ConnectionParams) -> Parts {
    let (inward, side) = (f.inward(), f.left());
    let t = p.thickness;
    let len = or(p.length, p.edge);
    let inner = or(p.width, 2.0 * f.half);
    let side_h = HANGER_SIDE * (f.top - f.bottom);
    let mid = flat(f.face) + inward * (len / 2.0);
    // The base under the beam across the inside width; the sides from the
    // base's bottom up, beside it (no overlap).
    let mut blocks = vec![Block {
        center: mid + DVec3::Z * (f.bottom - t / 2.0),
        x: inward,
        y: side,
        size: DVec3::new(len, inner, t),
    }];
    for s in [-1.0, 1.0] {
        blocks.push(Block {
            center: mid + side * (s * (inner + t) / 2.0) + DVec3::Z * (f.bottom - t + (side_h + t) / 2.0),
            x: inward,
            y: DVec3::Z,
            size: DVec3::new(len, side_h + t, t),
        });
    }
    let reach = inner / 2.0 + t + BOLT_EXTRA / 2.0;
    let mut bolts = Vec::new();
    for z in spread(p.rows, side_h * 0.25) {
        for u in spread(p.columns, len * 0.25) {
            let at = mid + inward * u + DVec3::Z * (f.bottom + side_h / 2.0 + z);
            let shank = Rod { a: at - side * reach, b: at + side * reach, diameter: p.bolt_diameter };
            bolts.push(Bolt::plain(shank, inner + 2.0 * t));
        }
    }
    let plate = Plate { part: Part::Hanger, blocks, prisms: Vec::new(), holes: holes_of(&bolts, p), shared: false };
    Parts { plates: vec![plate], bolts, seat: f.seat(), ..Default::default() }
}

/// What a connection of `kind` at `member`'s `end` builds.
pub(crate) fn build(
    project: &Project,
    beams: &BTreeMap<ElementId, BeamGeom>,
    member: &Element,
    end: MemberEnd,
    kind: ConnectionKind,
    p: &ConnectionParams,
) -> Built {
    use ConnectionKind as K;
    if kind.at_column() {
        if end != MemberEnd::Base {
            return Err(ConnectionWarning::Unsuitable);
        }
        let f = column_frame(project, member).ok_or(ConnectionWarning::Unsuitable)?;
        // A plate goes under a timber column too.
        if f.other && !(f.timber && kind == K::BasePlate) {
            return Err(ConnectionWarning::NotSteel);
        }
        return if kind == K::BasePlate { Ok(base_plate(&f, p)) } else { column_splice(project, &f, p) };
    }
    let g = beams.get(&member.id).ok_or(ConnectionWarning::Unsuitable)?;
    match kind {
        K::BeamSplice => return beam_splice(beams, g, end, p),
        K::Gusset => return gusset(project, beams, g, end, p),
        _ => {}
    }
    let mut f = EndFrame::of(project, beams, g, end).ok_or(ConnectionWarning::Unsuitable)?;
    let column = matches!(f.support, Support::Column(_) | Support::Other);
    let steel = !matches!(kind, K::TimberBolts | K::Hanger);
    let other = match &f.support {
        Support::Column(c) => c.other,
        Support::Beam(b) => not_steel(project, b.element),
        Support::Other => true,
    };
    if steel && (other || not_steel(project, member.id)) {
        return Err(ConnectionWarning::NotSteel);
    }
    if steel && f.skew > SKEW {
        return Err(ConnectionWarning::Skewed);
    }
    let bolted_rows = matches!(kind, K::ClipAngle | K::FlangePlates | K::FlangeWelds);
    if bolted_rows && f.rise.abs() > LEVEL {
        return Err(ConnectionWarning::Sloped);
    }
    let unsuitable = Err(ConnectionWarning::Unsuitable);
    let supports = match &f.support {
        Support::Column(c) => std::iter::once(c.id).chain(c.above.filter(|a| a.1).map(|a| a.0)).collect(),
        Support::Beam(b) => vec![b.element],
        Support::Other => Vec::new(),
    };
    let built = match kind {
        K::EndPlate | K::Knee if column => end_plate(&mut f, p),
        K::FinPlate => fin_plate(&f, p),
        K::ClipAngle => clip_angle(&f, p),
        K::FlangePlates => flange_plates(&mut f, p),
        K::FlangeWelds => flange_welds(&mut f, p),
        K::TimberBolts if column => Ok(timber_bolts(&f, p)),
        K::Hanger if !column => Ok(hanger(&f, p)),
        _ => unsuitable,
    };
    let recessed = matches!(f.support, Support::Column(_)) && f.reach > 1e-3;
    built.map(|parts| Parts { supports, recessed, ..parts })
}

/// What connections at one node have in common, built once: the bolts of two
/// beams on the two sides of one web or flange, the stiffeners of a column
/// between them, and the gussets of braces that come together. The first one
/// has them; in the others they are `shared`, drawn there and not counted.
pub(crate) fn share(all: &mut BTreeMap<ElementId, ConnectionGeom>) {
    let ids: Vec<ElementId> = all.iter().filter(|(_, g)| g.warning.is_none()).map(|(id, _)| *id).collect();
    // The connections by what they come to.
    let mut at: BTreeMap<ElementId, Vec<ElementId>> = BTreeMap::new();
    for id in &ids {
        for s in &all[id].supports {
            at.entry(*s).or_default().push(*id);
        }
    }
    let mut done = std::collections::BTreeSet::new();
    for near in at.values() {
        for (k, one) in near.iter().enumerate() {
            for other in &near[k + 1..] {
                // Two on the same two columns meet once.
                if !done.insert((*one, *other)) {
                    continue;
                }
                let (Some(mut a), Some(mut b)) = (all.remove(one), all.remove(other)) else { continue };
                share_bolts(&mut a, &mut b);
                share_stiffeners(&mut a, &mut b);
                share_gussets(&mut a, &mut b);
                all.insert(*one, a);
                all.insert(*other, b);
            }
        }
    }
}

fn share_bolts(a: &mut ConnectionGeom, b: &mut ConnectionGeom) {
    for mine in a.bolts.iter_mut().filter(|x| x.support > 0.0 && !x.shared) {
        let Some(axis) = (mine.shank.b - mine.shank.a).try_normalize() else { continue };
        for its in b.bolts.iter_mut().filter(|x| x.support > 0.0 && !x.shared) {
            let gap = its.shank.a - mine.shank.a;
            let there = (its.shank.b - its.shank.a).normalize_or_zero();
            // Head to head, through the same plate from its two sides.
            let same = there.dot(axis) < -0.999
                && gap.cross(axis).length() < 2e-3
                && (gap.dot(axis) - (mine.grip + its.grip - mine.support)).abs() < 3e-3
                && (mine.shank.diameter - its.shank.diameter).abs() < 1e-4;
            if !same {
                continue;
            }
            let more = its.grip - mine.support;
            let slide = |r: &Rod| Rod { a: r.a + axis * more, b: r.b + axis * more, diameter: r.diameter };
            mine.shank.b += axis * more;
            mine.washers.iter_mut().for_each(|r| *r = slide(r));
            if let Some(nut) = mine.nuts.last_mut() {
                *nut = slide(nut);
            }
            mine.grip += more;
            *its = Bolt { shared: true, ..mine.clone() };
        }
    }
}

fn share_stiffeners(a: &mut ConnectionGeom, b: &mut ConnectionGeom) {
    for mine in a.plates.iter_mut().filter(|p| p.part == Part::Stiffener && !p.shared) {
        for its in b.plates.iter_mut().filter(|p| p.part == Part::Stiffener && !p.shared) {
            let (Some(m), Some(n)) = (mine.blocks.first().copied(), its.blocks.first().copied()) else { continue };
            let off = n.center - m.center;
            let flat = DVec2::new(off.x, off.y).length();
            if flat > 2e-3 || off.z.abs() > (m.size.z + n.size.z) / 2.0 + 0.02 {
                continue;
            }
            // The thicker one does for both.
            if n.size.z > m.size.z {
                mine.blocks[0].size.z = n.size.z;
            }
            its.shared = true;
        }
    }
    for w in b.welds.iter_mut().filter(|w| w.what == WeldAt::Stiffener) {
        w.shared = !b.plates.iter().any(|p| p.part == Part::Stiffener && !p.shared);
    }
}

fn share_gussets(a: &mut ConnectionGeom, b: &mut ConnectionGeom) {
    if a.kind != ConnectionKind::Gusset || b.kind != ConnectionKind::Gusset {
        return;
    }
    let (Some(m), Some(n)) = (a.plates[0].prisms.first().cloned(), b.plates[0].prisms.first().cloned()) else { return };
    let normal = m.z();
    let apart = (n.origin - m.origin).dot(normal).abs() > 2e-3 || normal.dot(n.z()).abs() < 0.999;
    if apart || (m.thickness - n.thickness).abs() > 1e-4 {
        return;
    }
    // The other's outline, in the first one's axes.
    let local = |q: &DVec2| {
        let p = n.corner(*q, 0.0) - m.origin;
        DVec2::new(p.dot(m.x), p.dot(m.y))
    };
    let theirs: Vec<DVec2> = n.outline.iter().map(local).collect();
    let bounds = |r: &[DVec2]| {
        let lo = r.iter().fold(DVec2::INFINITY, |m, q| m.min(*q));
        (lo, r.iter().fold(DVec2::NEG_INFINITY, |m, q| m.max(*q)))
    };
    let ((lo, hi), (lo2, hi2)) = (bounds(&m.outline), bounds(&theirs));
    const TOUCH: f64 = 0.02;
    let meet = lo.x < hi2.x + TOUCH && lo2.x < hi.x + TOUCH && lo.y < hi2.y + TOUCH && lo2.y < hi.y + TOUCH;
    // On the same side of the face they share.
    let side = |r: (f64, f64), s: (f64, f64)| (r.0 - s.0).abs() < 2e-3 || (r.1 - s.1).abs() < 2e-3;
    let face = side((lo.x, hi.x), (lo2.x, hi2.x)) || side((lo.y, hi.y), (lo2.y, hi2.y));
    if !meet || !face {
        return;
    }
    let all: Vec<DVec2> = m.outline.iter().copied().chain(theirs).collect();
    let hull = crate::polygon::convex_hull(&all);
    let seam = |w: &Weld| w.what == WeldAt::Support;
    // One plate, welded along all of the face.
    for w in a.welds.iter_mut().filter(|w| seam(w)) {
        for its in b.welds.iter_mut().filter(|w| seam(w) && !w.shared) {
            let d = its.at - w.at;
            let level = d.z.abs() < 2e-3;
            let upright = DVec2::new(d.x, d.y).length() < 2e-3;
            if !level && !upright {
                continue;
            }
            let (mine, other) =
                ((-w.length / 2.0, w.length / 2.0), (d.length() - its.length / 2.0, d.length() + its.length / 2.0));
            let (from, to) = (mine.0.min(other.0), mine.1.max(other.1));
            w.at += d.normalize_or_zero() * ((from + to) / 2.0);
            w.length = to - from;
            its.shared = true;
        }
    }
    let holes: Vec<Hole> = a.plates[0].holes.iter().chain(&b.plates[0].holes).copied().collect();
    let whole = Plate { holes, prisms: vec![Prism { outline: hull, ..m }], ..a.plates[0].clone() };
    b.plates[0] = Plate { shared: true, ..whole.clone() };
    a.plates[0] = whole;
}
