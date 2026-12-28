//! A joint in color, so its parts are told apart at a glance: the joint in
//! three dimensions, the paint of its views, the numbers of its
//! plates, and each plate drawn on its own with its holes.

use super::takeoff::{PlateRow, alike};
use super::{Label, NOTE, STEP, TEXT, chain_as, mm, part_key, plate_text};
use crate::formwork::bounds;
use crate::projected::{Frame, Look, render};
use crate::{Anchor, Drawing2D, LineStyle, Prim};
use cc_core::{Category, DetailLevel, Project, VisualStyle};
use cc_geom::connection::{Block, ConnectionGeom, Part, Plate};
use cc_geom::{ModelGeometry, Solid};
use glam::{DVec2, DVec3};

/// The column (or what the joint is on), the member that comes to it, the
/// plates and the bolts.
pub(super) const SUPPORT: [u8; 3] = [192, 57, 43];
pub(super) const MEMBER: [u8; 3] = [217, 105, 95];
pub(super) const PLATE: [u8; 3] = [83, 94, 106];
pub(super) const BOLT: [u8; 3] = [242, 178, 50];
/// A plate on its own, light under its dimensions.
const PAPER: [u8; 4] = [221, 225, 230, 255];

/// The faces of `solid` in `color`, lit from over the viewer's left
/// shoulder; `flat`, for a view that is measured, nearly even.
fn paint(solid: &mut Solid, color: [u8; 3], frame: &Frame, flat: bool) {
    let light = (frame.up * 0.55 - frame.right * 0.35 - frame.forward * 0.76).normalize();
    for (i, f) in solid.faces.iter().enumerate() {
        let k = if flat {
            0.82 + 0.18 * f.normal.dot(frame.forward).abs()
        } else {
            0.62 + 0.42 * f.normal.dot(light).max(0.0)
        };
        let color = color.map(|c| (f64::from(c) * k).round().clamp(0.0, 255.0) as u8);
        let look =
            cc_geom::Look { material: None, color, appearance: color, surface: Default::default(), transparency: 0.0 };
        solid.painted.insert(i, look);
    }
}

/// The bolts as bodies: smooth shanks and washers, heads and nuts with their edges.
pub(super) fn bolts(g: &ConnectionGeom) -> Vec<Solid> {
    let body = |faces: Vec<Vec<DVec3>>, smooth: bool| {
        let mut s = Solid::new(g.element, Category::Connection, BOLT);
        s.add_polygons(faces);
        s.faces.iter_mut().for_each(|f| f.smooth = smooth);
        s
    };
    let mut out = Vec::new();
    for b in &g.bolts {
        for r in std::iter::once(&b.shank).chain(&b.washers) {
            out.push(body(cc_geom::mep::cylinder(r.a, r.b, r.diameter / 2.0), true));
        }
        out.extend(b.nuts.iter().map(|n| body(n.hexagon(), false)));
    }
    out
}

/// `model`, the joint cut out of its members with its plates and `bolts`, in
/// color as `frame` sees it; `k` meters a paper mm.
pub(super) fn view(
    project: &Project,
    g: &ConnectionGeom,
    model: &ModelGeometry,
    bolts: &[Solid],
    frame: &Frame,
    (flat, k): (bool, f64),
) -> Drawing2D {
    let mut colored = ModelGeometry::default();
    for s in &model.solids {
        let mut s = s.clone();
        let color = match s.element {
            e if e == g.element => PLATE,
            e if e == g.member && !g.kind.at_column() => MEMBER,
            _ => SUPPORT,
        };
        s.color = color;
        paint(&mut s, color, frame, flat);
        colored.solids.push(s);
    }
    for b in bolts {
        let mut b = b.clone();
        paint(&mut b, BOLT, frame, flat);
        colored.solids.push(b);
    }
    let look = Look { style: VisualStyle::ConsistentColors, detail: DetailLevel::Fine, ..Look::plain() };
    let mut d = render(&colored, frame, None, look, &project.fill_patterns);
    // What a cut goes through is of its color too, under the cut's lines.
    if frame.near.is_some() {
        let caps = caps(&colored, frame, flat);
        let cut = |p: &Prim| matches!(p, Prim::Line { style: LineStyle::Cut, .. });
        let first = d.prims.iter().position(cut).unwrap_or(d.prims.len());
        d.prims.splice(first..first, caps);
    }
    d.prims.iter_mut().for_each(|p| seal(p, SEAL * k));
    d
}

/// How far the fills of a view go under their neighbors, paper mm: facets
/// side by side would show the paper between them as hairlines.
const SEAL: f64 = 0.06;

/// Let a fill go `by` past each of its sides.
fn seal(p: &mut Prim, by: f64) {
    let Prim::Fill { pts, .. } = p else { return };
    let n = pts.len();
    let area: f64 = (0..n).map(|i| pts[i].perp_dot(pts[(i + 1) % n])).sum();
    let out = |a: DVec2, b: DVec2| -(b - a).perp().normalize_or_zero() * area.signum();
    let moved: Vec<DVec2> = (0..n)
        .map(|i| {
            let (a, b) = (out(pts[(i + n - 1) % n], pts[i]), out(pts[i], pts[(i + 1) % n]));
            // Where both sides moved meet; not far off at a sharp corner.
            let both = (a + b) / (1.0 + a.dot(b)).max(0.2);
            pts[i] + both * by
        })
        .collect();
    *pts = moved;
}

/// The faces a view's cut makes in the bodies it goes through.
fn caps(model: &ModelGeometry, frame: &Frame, flat: bool) -> Vec<Prim> {
    const DEEP: f64 = 4.0;
    let center = frame.origin + frame.forward * (DEEP / 2.0);
    let beyond = Block { center, x: frame.right, y: frame.up, size: DVec3::splat(DEEP) }.faces();
    let mut out = Vec::new();
    for s in &model.solids {
        let body: Vec<Vec<DVec3>> = s.faces.iter().map(|f| f.verts.clone()).collect();
        let sides = s.faces.iter().flat_map(|f| &f.verts).map(|p| (*p - frame.origin).dot(frame.forward));
        let (near, far) = sides.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        if near > -1e-6 || far < 1e-6 {
            continue;
        }
        let mut part = Solid::new(s.element, s.category, s.color);
        part.add_polygons(cc_geom::csg::intersect(&body, &beyond).unwrap_or_default());
        paint(&mut part, s.color, frame, flat);
        for (i, f) in part.faces.iter().enumerate() {
            let on = f.verts.iter().all(|p| (*p - frame.origin).dot(frame.forward).abs() < 1e-6);
            if let Some(look) = part.paint_of(i).filter(|_| on) {
                let [r, g, b] = look.color;
                let pts = f.verts.iter().map(|p| frame.project(*p)).collect();
                out.push(Prim::Fill { pts, color: [r, g, b, 255], element: Some(s.element), cut: true });
            }
        }
    }
    out
}

/// How the joint is seen in three dimensions: from its member's side, over
/// it, and from where its web plate is.
pub(super) fn from_corner(g: &ConnectionGeom, at: DVec3, along: DVec3) -> Frame {
    let side = DVec3::Z.cross(along).normalize_or(DVec3::Y);
    let of_web = |p: &&Plate| matches!(p.part, Part::Fin | Part::Angle | Part::Gusset | Part::Web);
    let lean: f64 = g.plates.iter().filter(of_web).flat_map(Plate::faces).flatten().map(|p| (p - at).dot(side)).sum();
    let side = if lean < -1e-9 { -side } else { side };
    let level = -(along * 0.64 + side * 0.77).normalize();
    let (sin, cos) = 24f64.to_radians().sin_cos();
    Frame::looking(at, level * cos - DVec3::Z * sin)
}

/// The number `n` in a circle at `at`, with a line to `to`.
fn balloon(d: &mut Drawing2D, at: DVec2, to: DVec2, n: usize, k: f64) {
    let r = 2.4 * k;
    let away = (to - at).normalize_or_zero();
    d.line(at + away * r, to, LineStyle::Annotation, None);
    d.fill(dot(to, 0.5 * k), [PLATE[0], PLATE[1], PLATE[2], 255], None);
    d.fill(dot(at, r), [255, 255, 255, 255], None);
    d.arc(at, r, 0.0, std::f64::consts::TAU, LineStyle::Annotation, None);
    d.text_at(at - DVec2::Y * (TEXT * k / 2.0), n.to_string(), TEXT, Anchor::CenterBottom, 0.0);
}

fn dot(at: DVec2, r: f64) -> Vec<DVec2> {
    (0..16).map(|i| at + DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 16.0) * r).collect()
}

/// The numbers of the plates of `rows` in a view, to the left of what goes
/// from `lo` to `hi`, one over the other as their plates are.
pub(super) fn numbers(
    d: &mut Drawing2D,
    g: &ConnectionGeom,
    rows: &[PlateRow],
    frame: &Frame,
    (lo, hi): (DVec2, DVec2),
    k: f64,
) {
    let mut at: Vec<(usize, DVec2)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let Some(p) = g.own_plates().find(|p| alike(r, p)) else { continue };
        let all: Vec<DVec3> = p.faces().into_iter().flatten().collect();
        let middle = all.iter().sum::<DVec3>() / all.len().max(1) as f64;
        let q = frame.project(middle);
        if q.cmpge(lo).all() && q.cmple(hi).all() {
            at.push((i + 1, q));
        }
    }
    at.sort_by(|a, b| b.1.y.total_cmp(&a.1.y));
    let mut y = f64::INFINITY;
    for (n, q) in at {
        y = q.y.min(y - 6.0 * k);
        balloon(d, DVec2::new(lo.x - 15.0 * k, y), q, n, k);
    }
}

/// Each plate of `rows` flat on the paper, `enlarged` times the drawing's
/// scale: its sides, its holes from one another and what it is.
pub(super) fn apart(
    g: &ConnectionGeom,
    rows: &[PlateRow],
    hole: f64,
    enlarged: f64,
    k: f64,
    label: Label,
) -> Drawing2D {
    let mut d = Drawing2D::default();
    let mut x = 0.0;
    let own = Some(g.element);
    for (i, r) in rows.iter().enumerate() {
        let Some(p) = g.own_plates().find(|p| alike(r, p)) else { continue };
        let mut pieces: Vec<(Vec<DVec2>, Vec<DVec2>)> = Vec::new();
        if r.part == Part::HaunchFlange {
            // Bent, it is a strip as long as it is unrolled.
            let (_, w, l) = r.sizes;
            pieces.push((vec![DVec2::ZERO, DVec2::new(l, 0.0), DVec2::new(l, w), DVec2::new(0.0, w)], Vec::new()));
        } else {
            for (ring, holes, _) in p.drilled() {
                let (lo, hi) = bounds(&ring);
                // The longer side across, as sheets are cut.
                let turn = hi.y - lo.y > (hi.x - lo.x) * 1.05;
                let to = |q: &DVec2| if turn { DVec2::new(q.y - lo.y, hi.x - q.x) } else { *q - lo };
                pieces.push((ring.iter().map(to).collect(), holes.iter().map(to).collect()));
            }
        }
        // The legs of an angle that are the same are drawn once.
        let mut drawn: Vec<(Vec<DVec2>, Vec<DVec2>)> = Vec::new();
        for piece in pieces {
            let same = |o: &(Vec<DVec2>, Vec<DVec2>)| near(&o.0, &piece.0) && near(&o.1, &piece.1);
            if !drawn.iter().any(same) {
                drawn.push(piece);
            }
        }
        let first = x;
        let mut low: f64 = 0.0;
        for (ring, holes) in &drawn {
            let (_, hi) = bounds(ring);
            let left = x + 2.0 * STEP * k + 2.0 * k;
            let at = |q: DVec2| DVec2::new(left, 0.0) + (q - DVec2::Y * hi.y) * enlarged;
            d.fill(ring.iter().map(|q| at(*q)).collect(), PAPER, own);
            d.polyline(&ring.iter().map(|q| at(*q)).collect::<Vec<_>>(), true, LineStyle::Projection, own);
            let radius = hole / 2.0 * enlarged;
            for h in holes {
                let c = at(*h);
                d.fill(dot(c, radius), [255, 255, 255, 255], own);
                d.arc(c, radius, 0.0, std::f64::consts::TAU, LineStyle::Projection, own);
                let arm = radius + k;
                d.line(c - DVec2::X * arm, c + DVec2::X * arm, LineStyle::Center, own);
                d.line(c - DVec2::Y * arm, c + DVec2::Y * arm, LineStyle::Center, own);
            }
            // Where its holes, or the corners of a cut one, are; then its sides.
            let inner: &[DVec2] = if holes.is_empty() && ring.len() > 4 { ring } else { holes };
            let sized = |d: &mut Drawing2D, across: bool, at: Vec<f64>, off: f64| {
                let at: Vec<f64> = at.iter().map(|v| v * enlarged).collect();
                let base = DVec2::new(left, -hi.y * enlarged);
                let (u, v) = if across { (DVec2::X, DVec2::Y) } else { (DVec2::Y, DVec2::X) };
                chain_as(d, (base, u, v), &at, -off * k, k, enlarged);
            };
            for across in [true, false] {
                let end = if across { hi.x } else { hi.y };
                let of = |q: &DVec2| if across { q.x } else { q.y };
                let mut all: Vec<f64> = inner.iter().map(of).chain([0.0, end]).collect();
                all.sort_by(f64::total_cmp);
                all.dedup_by(|a, b| (*a - *b).abs() < 5e-4);
                let many = all.len() > 2;
                if many {
                    sized(&mut d, across, all, STEP);
                }
                sized(&mut d, across, vec![0.0, end], if many { 2.0 * STEP } else { STEP });
            }
            low = low.min(-hi.y * enlarged - 2.0 * STEP * k);
            x = left + hi.x * enlarged + 6.0 * k;
        }
        let steel = if r.steel.is_empty() { String::new() } else { format!(" – {}", r.steel) };
        let holes = p.holes.len();
        let mut lines = vec![
            format!("{} – {} ({}x)", i + 1, label(part_key(r.part)), r.count),
            format!("{}{steel}", plate_text(r.part, r.sizes)),
        ];
        if holes > 0 {
            lines.push(format!("{holes} {} Ø{}", label("steel-holes").to_lowercase(), mm(hole)));
        }
        let left = first + 2.0 * STEP * k + 2.0 * k;
        let mut y = low - 4.0 * k;
        let mut wide: f64 = 0.0;
        for (n, line) in lines.into_iter().enumerate() {
            let size = if n == 0 { NOTE + 0.4 } else { TEXT };
            y -= size * 1.6 * k;
            wide = wide.max(line.chars().count() as f64 * size * 0.62 * k);
            d.text_at(DVec2::new(left, y), line, size, Anchor::LeftBottom, 0.0);
        }
        x = x.max(left + wide + 4.0 * k);
    }
    d
}

/// The four colors and what each is.
pub(super) fn legend(g: &ConnectionGeom, k: f64, label: Label) -> Drawing2D {
    let mut d = Drawing2D::default();
    let mut all = vec![(SUPPORT, if g.kind.at_column() { "steel-is-column" } else { "steel-is-support" })];
    if !g.kind.at_column() {
        all.push((MEMBER, "steel-is-member"));
    }
    all.push((PLATE, "steel-is-plate"));
    if !g.bolts.is_empty() {
        all.push((BOLT, "steel-is-bolt"));
    }
    let mut x = 0.0;
    for (c, key) in all {
        let (w, h) = (5.0 * k, 3.0 * k);
        let ring = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(a, b)| DVec2::new(x + a, b));
        d.fill(ring.to_vec(), [c[0], c[1], c[2], 255], None);
        d.polyline(&ring, true, LineStyle::Projection, None);
        let text = label(key);
        let wide = text.chars().count() as f64 * TEXT * 0.62 * k;
        d.text_at(DVec2::new(x + w + 1.2 * k, 0.4 * k), text, TEXT, Anchor::LeftBottom, 0.0);
        x += w + wide + 6.0 * k;
    }
    d
}

/// Whether two outlines, or the holes of two pieces, are the same, in whatever order.
fn near(a: &[DVec2], b: &[DVec2]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p.distance(*q) < 5e-4))
}

/// `part` put into `d` with its upper left corner at `from`: where it went.
pub(super) fn put(d: &mut Drawing2D, from: DVec2, part: Drawing2D) -> Option<(DVec2, DVec2)> {
    let (lo, hi) = part.bounds()?;
    let shift = from - DVec2::new(lo.x, hi.y);
    d.prims.extend(part.prims.iter().map(|p| p.mapped(|q| q + shift)));
    Some((lo + shift, hi + shift))
}
