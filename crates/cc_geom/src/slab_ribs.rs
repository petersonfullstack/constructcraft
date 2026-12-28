//! What is inside a slab that is not solid (see `cc_core::slab`): its joists
//! or panels, its cross ribs and the rooms between them, laid out from the
//! floor and clear of the beams, walls and columns that hold it.
//!
//! The layout is one panel's: it is centered in the widest room across the
//! span and goes on with the same step past what divides the floor.

use crate::polygon;
use crate::{Face, ModelGeometry, Solid};
use cc_core::{ElementId, ElementKind, Floor, Project, SlabKind, SlabSystem};
use glam::{DVec2, DVec3};

/// More rooms than this are counted, and not drawn one by one.
pub const MAX_DRAWN: usize = 6000;
/// The shortest room worth leaving out of the concrete.
const LEAST: f64 = 0.05;
/// Sides of a round core.
const CORE_SIDES: usize = 12;

/// A room in the concrete: from `a` to `b` on its axis, `z` over the slab's
/// underside, `half` its half width at the bottom and at the top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Void {
    pub a: DVec2,
    pub b: DVec2,
    pub half: (f64, f64),
    pub z: (f64, f64),
    /// Its ends lean in as its sides do.
    pub hipped: bool,
    pub round: bool,
    /// Blocks in it (0: a filler cut to length, or none).
    pub blocks: u32,
    /// How far the joist's foot comes into it at each side, wider than its
    /// rib, and how high that is: concrete, not room.
    pub feet: ([f64; 2], f64),
}

impl Void {
    fn lean(&self) -> f64 {
        if self.hipped { self.half.0 - self.half.1 } else { 0.0 }
    }

    pub fn length(&self) -> f64 {
        self.a.distance(self.b)
    }

    /// Its corners in plan, at the slab's underside.
    pub fn outline(&self) -> [DVec2; 4] {
        self.rings()[0]
    }

    pub fn volume(&self) -> f64 {
        let (l, h) = (self.length(), self.z.1 - self.z.0);
        if self.round {
            return std::f64::consts::PI * self.half.0 * self.half.0 * l;
        }
        let feet = (self.feet.0[0] + self.feet.0[1]) * self.feet.1 * l;
        // A prismatoid: its bottom, its top and what is halfway.
        let (w0, w1) = (2.0 * self.half.0, 2.0 * self.half.1);
        let l1 = l - 2.0 * self.lean();
        h * (w0 * l + (w0 + w1) * (l + l1) + w1 * l1) / 6.0 - feet
    }

    /// What the feet take of it, in plan, counter-clockwise.
    fn foot_rings(&self) -> Vec<[DVec2; 4]> {
        let v = (self.b - self.a).normalize_or_zero().perp();
        let (a, b, w) = (self.a, self.b, self.half.0);
        let [right, left] = self.feet.0;
        let mut out = Vec::new();
        if right > 0.0 {
            out.push([a - v * w, b - v * w, b - v * (w - right), a - v * (w - right)]);
        }
        if left > 0.0 {
            out.push([a + v * (w - left), b + v * (w - left), b + v * w, a + v * w]);
        }
        out
    }

    /// Its corners in plan at the bottom and at the top, counter-clockwise.
    fn rings(&self) -> [[DVec2; 4]; 2] {
        let u = (self.b - self.a).normalize_or_zero();
        let v = u.perp();
        let ring = |half: f64, lean: f64| {
            let (a, b) = (self.a + u * lean, self.b - u * lean);
            [a - v * half, b - v * half, b + v * half, a + v * half]
        };
        [ring(self.half.0, 0.0), ring(self.half.1, self.lean())]
    }
}

/// A slab's joists, panels, ribs and rooms.
#[derive(Debug, Clone, PartialEq)]
pub struct SlabRibs {
    pub element: ElementId,
    pub system: SlabSystem,
    /// Which way they run.
    pub span: DVec2,
    /// The joists, from end to end.
    pub joists: Vec<(DVec2, DVec2)>,
    /// The panels: their axis, and how wide each is.
    pub panels: Vec<(DVec2, DVec2, f64)>,
    /// The ribs the other way.
    pub cross: Vec<(DVec2, DVec2)>,
    pub voids: Vec<Void>,
    /// Of the slab's structure layer, less what the beams and columns joined to it take, square meters.
    pub area: f64,
    /// Of the concrete in it, the precast part too, cubic meters.
    pub concrete: f64,
    /// Whether its rooms are in its body (those of a very large one are only
    /// counted), and whether they are open at its underside.
    pub drawn: bool,
    pub open: bool,
    /// How much longer a line along the span is than its plan, on a slab that slopes.
    pub run: f64,
    /// The same of its area and of a plumb depth.
    pub stretch: f64,
    /// Plan area of the panels, less the openings in them.
    pub panel_area: f64,
    /// Of the panels' area, or of the joists' length in plan, what is on
    /// supports, and what of that is out of the slab's outline.
    pub bearing: (f64, f64),
    /// Whether what carries it cut its body: nothing on supports is in it.
    pub joined: bool,
}

impl SlabRibs {
    pub fn void_volume(&self) -> f64 {
        self.voids.iter().map(Void::volume).sum::<f64>() * self.stretch
    }

    /// The length of what goes along the span from `a` to `b` in plan.
    pub fn long(&self, a: DVec2, b: DVec2) -> f64 {
        a.distance(b) * self.run
    }

    pub fn blocks(&self) -> u32 {
        self.voids.iter().map(|v| v.blocks).sum()
    }

    /// The concrete that comes made: the joists' feet and webs, or the panels.
    pub fn precast(&self) -> f64 {
        self.made(0.0)
    }

    /// The concrete cast at the site: the slab's, less what comes made in it.
    pub fn cast(&self) -> f64 {
        (self.concrete - self.made(if self.joined { self.bearing.0 } else { self.bearing.1 })).max(0.0)
    }

    /// The precast concrete, less that of `out` of its area or length.
    fn made(&self, out: f64) -> f64 {
        let s = &self.system;
        let panels = (self.panel_area - out) * self.stretch;
        match s.kind {
            SlabKind::Joists => {
                let made = (s.foot_width * s.foot_height + s.web_width * s.web_height) * f64::from(s.joists_in_rib());
                let long: f64 = self.joists.iter().map(|(a, b)| a.distance(*b)).sum();
                (long - out) * self.run * made
            }
            SlabKind::Panels => panels * s.base,
            SlabKind::HollowCore => (panels * (s.base + s.fill) - self.void_volume()).max(0.0),
            _ => 0.0,
        }
    }

    /// Kilonewtons per square meter of concrete (25 kN/m³), filler and deck.
    pub fn weight(&self) -> f64 {
        let filler = self.system.filler.as_ref().map_or(0.0, |f| f.weight * self.void_volume());
        let deck = self.system.deck_mass() * 0.01;
        if self.area > 0.0 { (self.concrete * 25.0 + filler) / self.area + deck } else { 0.0 }
    }
}

/// What keeps joists and rooms out: its plan, and how far it keeps rooms.
struct Obstacle {
    ring: Vec<DVec2>,
    margin: f64,
}

/// A floor in its own frame: `x` along the span, `y` across it.
struct Plan {
    rings: Vec<Vec<DVec2>>,
    obstacles: Vec<Obstacle>,
    /// Kept solid along the floor's own edges.
    edge: f64,
}

/// The part of a polygon between two lines `y = lo` and `y = hi`, by its extent along `x`.
fn extent_between(ring: &[DVec2], lo: f64, hi: f64) -> Option<(f64, f64)> {
    let mut out: Option<(f64, f64)> = None;
    let mut add = |x: f64| out = Some(out.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if let Some((p, q)) = clip(*a, b, lo, hi) {
            add(p);
            add(q);
        }
    }
    // One that goes round the whole band without a side in it.
    if out.is_none() && !ring.is_empty() {
        let xs = polygon::clip_line(ring, DVec2::new(0.0, (lo + hi) / 2.0), DVec2::X);
        for (a, b) in xs {
            out = Some(out.map_or((a, b), |(p, q)| (p.min(a), q.max(b))));
        }
    }
    out
}

/// Where the segment `a`-`b` is between two lines along `x`: its extent there.
fn clip(a: DVec2, b: DVec2, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let d = b - a;
    if d.y.abs() < 1e-12 {
        if a.y <= lo || a.y >= hi {
            return None;
        }
    } else {
        let (p, q) = ((lo - a.y) / d.y, (hi - a.y) / d.y);
        (t0, t1) = (t0.max(p.min(q)), t1.min(p.max(q)));
        if t1 <= t0 {
            return None;
        }
    }
    let (x0, x1) = (a.x + d.x * t0, a.x + d.x * t1);
    Some((x0.min(x1), x0.max(x1)))
}

impl Plan {
    /// The same floor seen the other way: `x` across the span.
    fn turned(&self) -> Plan {
        let turn = |r: &Vec<DVec2>| r.iter().map(|p| DVec2::new(p.y, p.x)).collect::<Vec<_>>();
        Plan {
            rings: self.rings.iter().map(turn).collect(),
            obstacles: self.obstacles.iter().map(|o| Obstacle { ring: turn(&o.ring), margin: o.margin }).collect(),
            edge: self.edge,
        }
    }

    fn extent(&self) -> (DVec2, DVec2) {
        let all = self.rings.iter().take(1).flatten();
        all.fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)))
    }

    /// The stretches along `x` where the whole band `lo..hi` is inside the
    /// floor and clear; with `margins`, as far as rooms are kept.
    fn free(&self, lo: f64, hi: f64, margins: bool) -> Vec<(f64, f64)> {
        let hair = 1e-6f64.min((hi - lo) / 4.0);
        let (lo, hi) = (lo + hair, hi - hair);
        let mut stops: Vec<(f64, f64)> = Vec::new();
        let edge = if margins { self.edge } else { 0.0 };
        for ring in &self.rings {
            for (i, a) in ring.iter().enumerate() {
                if let Some((p, q)) = clip(*a, ring[(i + 1) % ring.len()], lo - edge, hi + edge) {
                    stops.push((p - edge, q + edge));
                }
            }
        }
        for o in &self.obstacles {
            let m = if margins { o.margin } else { 0.0 };
            if let Some((p, q)) = extent_between(&o.ring, lo - m, hi + m) {
                stops.push((p - m, q + m));
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mid = (lo + hi) / 2.0;
        let inside = |x: f64| {
            let p = DVec2::new(x, mid);
            let mut rings = self.rings.iter();
            rings.next().is_some_and(|outer| polygon::contains(outer, p)) && !rings.any(|r| polygon::contains(r, p))
        };
        let mut out = Vec::new();
        let mut from: Option<f64> = None;
        for (p, q) in stops {
            if let Some(f) = from.filter(|f| p - f > 1e-6 && inside((f + p) / 2.0)) {
                out.push((f, p));
            }
            from = Some(from.map_or(q, |f| f.max(q)));
        }
        out
    }

    /// The free stretches of a band as a panel goes over them: what only
    /// notches it, as a column does, does not part it.
    fn parted(&self, lo: f64, hi: f64) -> Vec<(f64, f64)> {
        let lines: Vec<Vec<(f64, f64)>> = middles(lo, hi).map(|y| self.free(y - 1e-3, y + 1e-3, false)).collect();
        let passes = |from: f64, to: f64| lines.iter().flatten().any(|(a, b)| *a < from + 1e-6 && *b > to - 1e-6);
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (a, b) in self.free(lo, hi, false) {
            match out.last_mut() {
                Some(last) if passes(last.1, a) => last.1 = b,
                _ => out.push((a, b)),
            }
        }
        out
    }

    /// Plan area free in a band between `a` and `b`.
    fn area_free(&self, (lo, hi): (f64, f64), (a, b): (f64, f64)) -> f64 {
        let along = |y: f64| -> f64 {
            let all = self.free(y - 1e-3, y + 1e-3, false).into_iter();
            all.map(|(p, q)| (q.min(b) - p.max(a)).max(0.0)).sum()
        };
        middles(lo, hi).map(along).sum::<f64>() / LINES as f64 * (hi - lo)
    }

    /// Whether something is there to carry what ends at `x`, on the line `y`.
    fn rests(&self, x: f64, y: f64) -> bool {
        let p = DVec2::new(x, y);
        self.obstacles.iter().any(|o| polygon::contains(&o.ring, p))
    }

    /// A stretch with its bearing on what carries each end, how much that is
    /// and how much of it is past the floor's outline.
    fn borne(&self, (a, b): (f64, f64), y: f64, bearing: f64) -> ((f64, f64), (f64, f64)) {
        let on = |x: f64| if self.rests(x, y) { bearing } else { 0.0 };
        let (p, q) = (on(a - 5e-3), on(b + 5e-3));
        let past = |x: f64, on: f64| {
            let inside = self.rings.first().is_some_and(|r| polygon::contains(r, DVec2::new(x, y)));
            if inside { 0.0 } else { on }
        };
        ((a - p, b + q), (p + q, past(a - p / 2.0, p) + past(b + q / 2.0, q)))
    }

    /// The longest free stretch along `x`, looked for on three lines.
    fn widest(&self) -> Option<(f64, f64)> {
        let (lo, hi) = self.extent();
        let lines = [0.5, 0.31, 0.73].map(|t| lo.y + (hi.y - lo.y) * t);
        let all = lines.iter().flat_map(|y| self.free(y - 1e-3, y + 1e-3, true));
        all.reduce(|a, b| if b.1 - b.0 > a.1 - a.0 + 1e-6 { b } else { a })
    }
}

/// Lines a band is looked at along.
const LINES: usize = 16;

fn middles(lo: f64, hi: f64) -> impl Iterator<Item = f64> {
    (0..LINES).map(move |i| lo + (hi - lo) * (i as f64 + 0.5) / LINES as f64)
}

/// Where the rooms go across a stretch: the start of the first one and how
/// many go in, centered.
fn pattern((from, to): (f64, f64), spacing: f64, rib: f64) -> Option<(f64, i64)> {
    let n = ((to - from + rib) / spacing + 1e-6).floor() as i64;
    (n > 0).then(|| (from + ((to - from) - (n as f64 * spacing - rib)) / 2.0, n))
}

/// The bands of a pattern over `lo..hi`.
fn bands(first: f64, spacing: f64, width: f64, (lo, hi): (f64, f64)) -> impl Iterator<Item = (f64, f64)> {
    let from = ((lo - first) / spacing).floor() as i64;
    let to = ((hi - first) / spacing).ceil() as i64;
    (from..=to).map(move |k| (first + k as f64 * spacing, first + k as f64 * spacing + width))
}

/// The slab's layout; `None` for a solid one.
fn lay_out(element: ElementId, f: &Floor, s: &SlabSystem, obstacles: Vec<(Vec<DVec2>, bool)>) -> SlabRibs {
    let u = f.span();
    let v = u.perp();
    let local = |p: &DVec2| DVec2::new(p.dot(u), p.dot(v));
    let world = |x: f64, y: f64| u * x + v * y;
    let rings: Vec<Vec<DVec2>> =
        std::iter::once(&f.boundary).chain(f.all_openings()).map(|r| r.iter().map(local).collect()).collect();
    let column = s.solid_column.max(s.solid_edge);
    let obstacles = obstacles
        .into_iter()
        .map(|(ring, is_column)| Obstacle {
            ring: ring.iter().map(local).collect(),
            margin: if is_column { column } else { s.solid_edge },
        })
        .collect();
    let plan = Plan { rings, obstacles, edge: s.solid_edge };
    let across = plan.turned();
    let (lo, hi) = plan.extent();
    let mut out = SlabRibs {
        element,
        system: s.clone(),
        span: u,
        joists: Vec::new(),
        panels: Vec::new(),
        cross: Vec::new(),
        voids: Vec::new(),
        area: f.area() * f.stretch(),
        concrete: 0.0,
        drawn: false,
        open: false,
        run: (1.0 + f.slope.map_or(0.0, |g| g.dot(u)).powi(2)).sqrt(),
        stretch: f.stretch(),
        panel_area: 0.0,
        bearing: (0.0, 0.0),
        joined: false,
    };
    let Some(room) = across.widest() else { return finish(out, f) };
    // The panels, from one side of the room to the other, the last one cut.
    if matches!(s.kind, SlabKind::Panels | SlabKind::HollowCore) && s.module > 0.0 {
        let n = ((room.1 - room.0) / s.module - 1e-6).ceil().max(1.0) as usize;
        for i in 0..n.min(10_000) {
            let y0 = room.0 + i as f64 * s.module;
            let y1 = (y0 + s.module).min(room.1);
            for part in plan.parted(y0, y1).into_iter().filter(|(a, b)| b - a > LEAST) {
                let y = (y0 + y1) / 2.0;
                let ((a, b), (on, past)) = plan.borne(part, y, s.bearing);
                out.panels.push((world(a, y), world(b, y), y1 - y0));
                out.panel_area += plan.area_free((y0, y1), part) + on * (y1 - y0);
                out.bearing.0 += on * (y1 - y0);
                out.bearing.1 += past * (y1 - y0);
            }
        }
    }
    if s.fill <= 0.0 {
        return finish(out, f);
    }
    let z = (s.base, s.base + s.fill);
    let (width, top) = (s.spacing - s.rib, s.spacing - s.rib_at_top());
    let half = (width / 2.0, top / 2.0);
    // The rooms' places across: a pattern, or as many as go in each panel.
    let rows: Vec<(f64, f64)> = if s.kind == SlabKind::HollowCore && !out.panels.is_empty() {
        let mut rows = Vec::new();
        let mut done: Vec<f64> = Vec::new();
        for (a, b, w) in &out.panels {
            let y = ((*a + *b) / 2.0).dot(v);
            // The rooms of a row go through all the spans of its panels.
            if done.iter().any(|d| (d - y).abs() < 1e-6) {
                continue;
            }
            done.push(y);
            // As between them, a rib at each side.
            if let Some((first, n)) = pattern((y - w / 2.0 + s.rib, y + w / 2.0 - s.rib), s.spacing, s.rib) {
                rows.extend((0..n).map(|k| (first + k as f64 * s.spacing, first + k as f64 * s.spacing + width)));
            }
        }
        rows
    } else {
        let Some((first, _)) = pattern(room, s.spacing, s.rib) else { return finish(out, f) };
        bands(first, s.spacing, width, (lo.y, hi.y)).collect()
    };
    // The ribs the other way, where they are in the longest room along the span.
    let mut stops: Vec<(f64, f64)> = Vec::new();
    if s.cross_spacing > 0.0
        && let Some((a, b)) = plan.widest()
    {
        if s.both {
            if let Some((first, _)) = pattern((a, b), s.cross_spacing, s.cross_rib) {
                let room = s.cross_spacing - s.cross_rib;
                stops = bands(first, s.cross_spacing, room, (lo.x, hi.x)).map(|(_, e)| (e, e + s.cross_rib)).collect();
            }
        } else {
            // As few as keep them no farther apart than asked.
            let n = ((b - a + s.cross_rib) / s.cross_spacing - 1e-6).ceil().max(1.0) as usize - 1;
            let step = (b - a - n as f64 * s.cross_rib) / (n + 1) as f64;
            stops = (1..=n)
                .map(|k| a + k as f64 * (step + s.cross_rib) - s.cross_rib)
                .map(|x| (x, x + s.cross_rib))
                .collect();
        }
    }
    let hipped = s.kind == SlabKind::Waffle && s.both;
    let block = s.filler.as_ref().filter(|_| s.kind.takes_filler()).map_or(0.0, |f| f.length);
    let mut used: Vec<(f64, f64)> = Vec::new();
    for (y0, y1) in rows {
        let before = out.voids.len();
        for (a, b) in plan.free(y0, y1, true) {
            // What the cross ribs leave of it.
            let mut from = a;
            let mut parts = Vec::new();
            for (p, q) in stops.iter().filter(|(p, q)| *q > a && *p < b) {
                parts.push((from, *p));
                from = *q;
            }
            parts.push((from, b));
            for (x0, x1) in parts {
                // A form is whole or it is not there.
                if s.both && x1 - x0 < s.cross_spacing - s.cross_rib - 1e-6 {
                    continue;
                }
                let mut length = x1 - x0;
                let mut blocks = 0;
                if block > 0.0 {
                    blocks = (length * out.run / block + 1e-6).floor().max(0.0) as u32;
                    length = f64::from(blocks) * block / out.run;
                }
                if length < LEAST {
                    continue;
                }
                let (mid, y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                out.voids.push(Void {
                    a: world(mid - length / 2.0, y),
                    b: world(mid + length / 2.0, y),
                    half: if s.kind == SlabKind::HollowCore { (s.fill / 2.0, s.fill / 2.0) } else { half },
                    z,
                    hipped,
                    round: s.kind == SlabKind::HollowCore,
                    blocks,
                    feet: ([0.0; 2], 0.0),
                });
            }
        }
        if out.voids.len() > before {
            used.push((y0, y1));
        }
    }
    // A joist at each rib between two rows of blocks.
    if s.kind == SlabKind::Joists {
        for w in used.windows(2).filter(|w| w[1].0 - w[0].1 < s.rib + 1e-3) {
            let y = (w[0].1 + w[1].0) / 2.0;
            for part in plan.free(y - 1e-3, y + 1e-3, false).into_iter().filter(|(a, b)| b - a > LEAST) {
                let ((a, b), (on, past)) = plan.borne(part, y, s.bearing);
                out.joists.push((world(a, y), world(b, y)));
                out.bearing.0 += on;
                out.bearing.1 += past;
            }
        }
        // The blocks stand on the feet, where these are wider than the ribs.
        let over = (s.foot_width * f64::from(s.joists_in_rib()) - s.rib).max(0.0) / 2.0;
        if over > 0.0 && s.base <= 0.0 {
            let rows: Vec<f64> = out.joists.iter().map(|(a, _)| a.dot(v)).collect();
            for o in &mut out.voids {
                let y = o.a.dot(v);
                let side = |d: f64| if rows.iter().any(|r| (r - y - d).abs() < 1e-3) { over } else { 0.0 };
                o.feet = ([side(-s.spacing / 2.0), side(s.spacing / 2.0)], s.foot_height);
            }
        }
    }
    for (p, q) in stops {
        let x = (p + q) / 2.0;
        for (y0, y1) in across.free(x - 1e-3, x + 1e-3, false) {
            out.cross.push((world(x, y0), world(x, y1)));
        }
    }
    finish(out, f)
}

fn finish(mut out: SlabRibs, f: &Floor) -> SlabRibs {
    out.concrete = (f.area() * f.stretch() * out.system.depth() - out.void_volume()).max(0.0);
    out
}

impl ModelGeometry {
    /// Lay out the slabs that are not solid, after everything they rest on is
    /// built and what joins them has cut them, and take their rooms out of
    /// their bodies.
    pub(crate) fn build_slab_ribs(&mut self, project: &Project) {
        for e in project.elements.values() {
            let ElementKind::Floor(f) = &e.kind else { continue };
            let Some(ty) = project.element_type(e.type_id) else { continue };
            let Some((system, over)) = cc_core::slab::system_of(&ty.data) else { continue };
            // The underside of its structure layer, plumb under a point.
            let level = project.level_elevation(e.level) + f.height_offset;
            let (k, depth) = (f.stretch(), system.depth());
            let under = |p: DVec2| level + f.rise(p) - (over + depth) * k;
            let mut ribs = lay_out(e.id, f, system, self.supports_of(project, f, &under, depth * k, system.kind));
            let last = (over + depth - ty.thickness()).abs() < 1e-6;
            // Open at the slab's underside, unless a finish or a panel closes them.
            ribs.open = last && system.base <= 1e-9;
            ribs.drawn = !ribs.voids.is_empty() && ribs.voids.len() <= MAX_DRAWN;
            // What the joins left of it, over its whole thickness.
            let left = self.volume(e.id) / ty.thickness().max(1e-9);
            if left.is_finite() && left > 0.0 {
                ribs.joined = left < ribs.area - 1e-6;
                ribs.area = left;
                ribs.concrete = (left * depth - ribs.void_volume()).max(0.0);
            }
            self.take_out(project, &ribs, &under, k);
            self.slab_ribs.insert(e.id, ribs);
        }
    }

    /// The beams, walls and columns a slab comes onto or round, in plan, and which are columns.
    fn supports_of(
        &self,
        project: &Project,
        f: &Floor,
        under: &dyn Fn(DVec2) -> f64,
        depth: f64,
        kind: SlabKind,
    ) -> Vec<(Vec<DVec2>, bool)> {
        // A deck runs over what is under it; the others stop there.
        let reach = if kind == SlabKind::SteelDeck { -0.01 } else { 0.01 };
        let (lo, hi) =
            f.boundary.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)));
        let mut out = Vec::new();
        let mut add = |ring: Vec<DVec2>, z: (f64, f64), column: bool| {
            let (a, b) = ring.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)));
            if ring.len() < 3 || a.cmpgt(hi).any() || b.cmplt(lo).any() {
                return;
            }
            let z0 = under(ring.iter().sum::<DVec2>() / ring.len() as f64);
            if z.1 > z0 - reach && z.0 < z0 + depth - 0.01 {
                out.push((ring, column));
            }
        };
        for b in self.beams.values() {
            add(b.outline(), b.z_bounds(), false);
        }
        for w in self.walls.values().filter(|w| w.curtain.is_none()) {
            add(w.footprint(), (w.base_z, w.top_z), false);
        }
        for e in project.elements.values().filter(|e| matches!(e.kind, ElementKind::Column(_))) {
            if let Some(c) = crate::build::support_input(project, e) {
                add(c.outline, c.z_range, true);
            }
        }
        out
    }

    /// The rooms of `ribs` out of its slab's body, and what fills them beside it.
    fn take_out(&mut self, project: &Project, ribs: &SlabRibs, under: &dyn Fn(DVec2) -> f64, k: f64) {
        let Some(at) = self.solids.iter().position(|s| s.element == ribs.element && !s.secondary) else { return };
        // As the joins left it, less the rooms.
        let volume = self.volume(ribs.element);
        self.curved_volumes.insert(ribs.element, (volume - ribs.void_volume()).max(0.0));
        if !ribs.drawn {
            return;
        }
        let filler = ribs.system.filler.as_ref().filter(|_| ribs.system.kind.takes_filler());
        let mut blocks = filler.map(|x| {
            let mut s = Solid::of_material(ribs.element, cc_core::Category::Floor, project, &x.material);
            s.secondary = true;
            s
        });
        let body = &mut self.solids[at];
        if ribs.open {
            let rings: Vec<[DVec2; 4]> = ribs.voids.iter().map(|v| v.rings()[0]).collect();
            punch(body, &rings, under);
        }
        for v in &ribs.voids {
            let faces = v.faces(under, k);
            // Inward: the last face is the one at the bottom.
            let n = faces.len() - usize::from(ribs.open && !v.round);
            for ring in &faces[..n] {
                let turned: Vec<DVec3> = ring.iter().rev().copied().collect();
                body.faces.extend(Face::of_polygon(turned));
            }
            for ring in v.foot_rings() {
                let lift = |z: f64| ring.map(|p| p.extend(under(p) + z * k));
                let (low, high) = (lift(0.0), lift(v.feet.1));
                body.faces.extend(Face::of_polygon(high.to_vec()));
                body.faces.extend(Face::of_polygon(low.iter().rev().copied().collect()));
                for i in 0..4 {
                    let j = (i + 1) % 4;
                    body.faces.extend(Face::of_polygon(vec![low[i], low[j], high[j], high[i]]));
                }
            }
            if let Some(b) = &mut blocks {
                b.faces.extend(faces.into_iter().filter_map(Face::of_polygon));
            }
        }
        self.solids.extend(blocks);
    }
}

impl Void {
    /// Its faces wound outward, the bottom one last.
    fn faces(&self, under: &dyn Fn(DVec2) -> f64, k: f64) -> Vec<Vec<DVec3>> {
        let lift = |p: DVec2, z: f64| p.extend(under(p) + z * k);
        if self.round {
            let u = (self.b - self.a).normalize_or_zero();
            let v = u.perp();
            // As wide as holds what the circle does.
            let step = std::f64::consts::TAU / CORE_SIDES as f64;
            let r = self.half.0 * (step / step.sin()).sqrt();
            let mid = (self.z.0 + self.z.1) / 2.0;
            let ring = |at: DVec2| -> Vec<DVec3> {
                (0..CORE_SIDES)
                    .map(|i| DVec2::from_angle((i as f64 + 0.5) * step) * r)
                    .map(|q| lift(at + v * q.x, mid + q.y))
                    .collect()
            };
            let (a, b) = (ring(self.a), ring(self.b));
            let mut out: Vec<Vec<DVec3>> = (0..CORE_SIDES)
                .map(|i| {
                    let j = (i + 1) % CORE_SIDES;
                    vec![a[i], b[i], b[j], a[j]]
                })
                .collect();
            out.push(b.iter().rev().copied().collect());
            out.push(a);
            // Wound outward whichever way the frame turns.
            if signed_volume(&out) < 0.0 {
                out.iter_mut().for_each(|f| f.reverse());
            }
            return out;
        }
        let [low, high] = self.rings();
        let (a, b) = (low.map(|p| lift(p, self.z.0)), high.map(|p| lift(p, self.z.1)));
        let mut out = vec![b.to_vec()];
        for i in 0..4 {
            let j = (i + 1) % 4;
            out.push(vec![a[i], a[j], b[j], b[i]]);
        }
        out.push(a.iter().rev().copied().collect());
        out
    }
}

fn signed_volume(faces: &[Vec<DVec3>]) -> f64 {
    let fan = |f: &Vec<DVec3>| (1..f.len().saturating_sub(1)).map(|i| f[0].dot(f[i].cross(f[i + 1]))).sum::<f64>();
    faces.iter().map(fan).sum()
}

/// Cut the rectangles `rings` out of the faces of `body` that are its
/// underside.
fn punch(body: &mut Solid, rings: &[[DVec2; 4]], under: &dyn Fn(DVec2) -> f64) {
    let flat = |f: &Face| f.normal.z < -1e-3 && f.verts.iter().all(|p| (p.z - under(p.truncate())).abs() < 1e-5);
    let (bottom, rest): (Vec<Face>, Vec<Face>) = body.faces.drain(..).partition(|f| flat(f));
    body.faces = rest;
    let boxed = |p: &[DVec2]| p.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), q| (a.min(*q), b.max(*q)));
    let mut pieces: Vec<(Vec<DVec2>, (DVec2, DVec2))> = Vec::new();
    for f in &bottom {
        let ring = polygon::ccw(&f.verts.iter().map(|p| p.truncate()).collect::<Vec<_>>());
        if is_convex(&ring) {
            pieces.push((ring.clone(), boxed(&ring)));
        } else {
            for t in polygon::triangulate_with_holes(&ring, &[]) {
                let t = polygon::ccw(&t);
                pieces.push((t.clone(), boxed(&t)));
            }
        }
    }
    for hole in rings {
        let (lo, hi) = boxed(hole);
        let mut next = Vec::with_capacity(pieces.len() + 4);
        for (ring, (a, b)) in pieces {
            if a.cmpge(hi).any() || b.cmple(lo).any() {
                next.push((ring, (a, b)));
                continue;
            }
            // Side by side: what is outside of each side of the hole, and on with the rest.
            let mut left = ring;
            for i in 0..4 {
                let (p, q) = (hole[i], hole[(i + 1) % 4]);
                let (inside, outside) = split(&left, p, (q - p).perp());
                if polygon::area(&outside).abs() > 1e-10 {
                    let size = boxed(&outside);
                    next.push((outside, size));
                }
                left = inside;
                if left.len() < 3 {
                    break;
                }
            }
        }
        pieces = next;
    }
    for (ring, _) in pieces {
        let down: Vec<DVec3> = ring.iter().rev().map(|p| p.extend(under(*p))).collect();
        body.faces.extend(Face::of_polygon(down));
    }
}

fn is_convex(ring: &[DVec2]) -> bool {
    let n = ring.len();
    (0..n).all(|i| (ring[(i + 1) % n] - ring[i]).perp_dot(ring[(i + 2) % n] - ring[(i + 1) % n]) > -1e-12)
}

/// A convex polygon parted by the line through `p`: what is on the side `n` points to, and the rest.
fn split(ring: &[DVec2], p: DVec2, n: DVec2) -> (Vec<DVec2>, Vec<DVec2>) {
    let (mut on, mut off) = (Vec::new(), Vec::new());
    let n = n.normalize_or_zero();
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        let (da, db) = ((*a - p).dot(n), (b - p).dot(n));
        if da >= -1e-9 {
            on.push(*a);
        }
        if da <= 1e-9 {
            off.push(*a);
        }
        if (da > 1e-9 && db < -1e-9) || (da < -1e-9 && db > 1e-9) {
            let q = a.lerp(b, da / (da - db));
            on.push(q);
            off.push(q);
        }
    }
    (on, off)
}
