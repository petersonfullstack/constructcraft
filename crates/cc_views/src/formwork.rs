//! What slabs that are not solid and foundations are made of, and their
//! drawings: the plan of a level's joists and panels with a section of each
//! type, and the plan of its foundations, each with its lists.

use crate::schedule::{Row, Split, Table, drawing_split};
use crate::steel::{Label, STEP, cells as text, chain, grid_chains, mm, table};
use crate::{Anchor, Drawing2D, LineStyle, format};
use cc_core::pile::PileSection;
use cc_core::{Element, ElementId, ElementKind, FoundationKind, LevelId, Project, SlabKind, TypeData, View};
use cc_geom::ModelGeometry;
use cc_geom::slab_ribs::SlabRibs;
use glam::DVec2;
use std::collections::BTreeMap;

const NOTE: f64 = 2.2;
const NAME: f64 = 2.8;
/// The scale of a slab type's section, whatever its plan's.
const SECTION: f64 = 20.0;

fn n(v: f64, decimals: usize) -> String {
    format::number(v, decimals)
}

/// Whether an element stands in the finished building.
fn stands(e: &Element) -> bool {
    e.phase_demolished.is_none()
}

/// Its mark, or its type's name when it has none.
fn called(project: &Project, e: &Element) -> String {
    if e.mark.trim().is_empty() { project.type_name(e.type_id).to_string() } else { e.mark.trim().to_string() }
}

/// The slabs that are not solid, of a level or of all.
pub fn slabs<'a>(
    project: &'a Project,
    geom: &'a ModelGeometry,
    level: Option<LevelId>,
) -> Vec<(&'a Element, &'a SlabRibs)> {
    let all = geom.slab_ribs.iter().filter_map(|(id, r)| project.element(*id).map(|e| (e, r)));
    all.filter(|(e, _)| stands(e) && level.is_none_or(|l| e.level == l)).collect()
}

/// Lengths alike to the centimeter, up: how many of each, the longest first.
pub fn by_length(lengths: impl Iterator<Item = f64>) -> Vec<(f64, usize)> {
    let mut out: BTreeMap<i64, usize> = BTreeMap::new();
    for l in lengths {
        *out.entry(-(l * 100.0 - 1e-6).ceil() as i64).or_default() += 1;
    }
    out.into_iter().map(|(cm, n)| (-cm as f64 / 100.0, n)).collect()
}

/// The lists of slabs: joists, panels, what fills them, and each slab's
/// concrete and own weight. Each with the key of its title.
pub fn slab_tables(project: &Project, slabs: &[(&Element, &SlabRibs)], label: Label) -> Vec<(&'static str, Table)> {
    let mut out = Vec::new();
    let mut by_type: BTreeMap<cc_core::ElementTypeId, Vec<(&Element, &SlabRibs)>> = BTreeMap::new();
    for (e, r) in slabs {
        by_type.entry(e.type_id).or_default().push((e, r));
    }
    let (mut joists, mut panels, mut fill, mut deck) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (ty, group) in &by_type {
        let (first, ribs) = group[0];
        let name = project.type_name(*ty).to_string();
        let made = group.iter().filter(|(_, r)| r.system.has_joists());
        for (l, count) in by_length(made.flat_map(|(_, r)| r.joists.iter().map(|(a, b)| r.long(*a, *b)))) {
            let count = count * ribs.system.joists_in_rib() as usize;
            let cells =
                vec![name.clone(), ribs.system.lattice.clone(), n(l, 2), count.to_string(), n(l * count as f64, 2)];
            joists.push(Row::new(first.id, text(cells)));
        }
        // Panels by their width too.
        let mut widths: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
        for (_, r) in group {
            for (a, b, w) in &r.panels {
                widths.entry(-(w * 1000.0).round() as i64).or_default().push(r.long(*a, *b));
            }
        }
        for (w, lengths) in widths {
            for (l, count) in by_length(lengths.into_iter()) {
                let width = -w as f64 / 1000.0;
                let area = width * l * count as f64;
                let lattice = ribs.system.lattice.clone();
                let cells = vec![name.clone(), lattice, n(width, 3), n(l, 2), count.to_string(), n(area, 2)];
                panels.push(Row::new(first.id, text(cells)));
            }
        }
        if let Some(f) = ribs.system.filler.as_ref().filter(|_| ribs.system.kind.takes_filler()) {
            let s = &ribs.system;
            let volume: f64 = group.iter().map(|(_, r)| r.void_volume()).sum();
            let blocks: u32 = group.iter().map(|(_, r)| r.blocks()).sum();
            let mut size = format!("{} x {}", mm(s.fill), mm(s.spacing - s.rib));
            if f.length > 0.0 {
                size.push_str(&format!(" x {}", mm(f.length)));
            }
            let count = if blocks > 0 { blocks.to_string() } else { "–".into() };
            fill.push(Row::new(first.id, text(vec![name.clone(), f.material.clone(), size, count, n(volume, 2)])));
        }
        if ribs.system.kind == SlabKind::SteelDeck {
            let area: f64 = group.iter().map(|(_, r)| r.area).sum();
            let mass = area * ribs.system.deck_mass();
            deck.push(Row::new(first.id, text(vec![name.clone(), mm(ribs.system.sheet), n(area, 2), n(mass, 1)])));
        }
        if ribs.system.kind == SlabKind::Waffle {
            // Forms are counted by the room each one makes.
            let count: usize = group.iter().map(|(_, r)| r.voids.len()).sum();
            let s = &ribs.system;
            let along = if s.both { mm(s.cross_spacing - s.cross_rib) } else { "–".into() };
            let size = format!("{} x {} x {along}", mm(s.fill), mm(s.spacing - s.rib));
            let volume: f64 = group.iter().map(|(_, r)| r.void_volume()).sum();
            let cells = vec![name.clone(), label("slab-forms"), size, count.to_string(), n(volume, 2)];
            fill.push(Row::new(first.id, text(cells)));
        }
    }
    if !joists.is_empty() {
        let head = vec!["slab-col-type", "slab-col-lattice", "slab-col-length", "slab-col-count", "slab-col-run"];
        out.push(("slab-list-joists", table(head, joists, Vec::new())));
    }
    if !panels.is_empty() {
        let head = vec![
            "slab-col-type",
            "slab-col-lattice",
            "slab-col-width",
            "slab-col-length",
            "slab-col-count",
            "slab-col-area",
        ];
        out.push(("slab-list-panels", table(head, panels, Vec::new())));
    }
    if !fill.is_empty() {
        let head = vec!["slab-col-type", "slab-col-piece", "slab-col-size", "slab-col-count", "slab-col-volume"];
        out.push(("slab-list-fill", table(head, fill, Vec::new())));
    }
    if !deck.is_empty() {
        let head = vec!["slab-col-type", "slab-col-sheet", "slab-col-area", "slab-col-mass"];
        out.push(("slab-list-deck", table(head, deck, Vec::new())));
    }
    let mut sum = [0.0; 3];
    let rows: Vec<Row> = slabs
        .iter()
        .map(|(e, r)| {
            let cast = r.cast();
            for (s, v) in sum.iter_mut().zip([r.area, cast, r.precast()]) {
                *s += v;
            }
            let depth = n(r.system.depth() * 100.0, 1);
            let cells = vec![
                called(project, e),
                depth,
                n(r.area, 2),
                n(cast, 2),
                n(r.precast(), 2),
                n(r.concrete / r.area.max(1e-9) * 100.0, 2),
                n(r.weight(), 2),
            ];
            Row::new(e.id, text(cells))
        })
        .collect();
    let totals = vec![
        label("slab-total"),
        String::new(),
        n(sum[0], 2),
        n(sum[1], 2),
        n(sum[2], 2),
        String::new(),
        String::new(),
    ];
    let head = vec![
        "slab-col-slab",
        "slab-col-depth",
        "slab-col-area",
        "slab-col-cast",
        "slab-col-precast",
        "slab-col-mean",
        "slab-col-weight",
    ];
    out.push(("slab-list-slabs", table(head, rows, totals)));
    out
}

/// The foundations of a level, or of all.
pub fn foundations(project: &Project, level: Option<LevelId>) -> Vec<&Element> {
    let is = |e: &&Element| matches!(e.kind, ElementKind::Foundation(_) | ElementKind::Pile(_));
    let mut out: Vec<&Element> =
        project.elements.values().filter(is).filter(|e| stands(e) && level.is_none_or(|l| e.level == l)).collect();
    out.sort_by(|a, b| cc_core::natural_cmp(&called(project, a), &called(project, b)).then(a.id.cmp(&b.id)));
    out
}

/// The lists of foundations: pads, strips, caps and slabs, and piles.
pub fn foundation_tables(
    project: &Project,
    geom: &ModelGeometry,
    all: &[&Element],
    label: Label,
) -> Vec<(&'static str, Table)> {
    let mut out = Vec::new();
    let (mut rows, mut total) = (Vec::new(), 0.0);
    // Piles alike: the same type and length.
    let mut piles: BTreeMap<(cc_core::ElementTypeId, i64), (ElementId, usize, f64)> = BTreeMap::new();
    for e in all {
        let Some(ty) = project.element_type(e.type_id) else { continue };
        let volume = geom.volume(e.id);
        match (&e.kind, &ty.data) {
            (ElementKind::Pile(p), TypeData::Pile { .. }) => {
                let row = piles.entry((e.type_id, (p.length() * 100.0).round() as i64)).or_insert((e.id, 0, 0.0));
                row.1 += 1;
                row.2 += volume;
            }
            (ElementKind::Foundation(_), TypeData::Foundation { kind, width, length, .. }) => {
                let depth = ty.data.foundation_depth();
                let along = match (kind, geom.foundations.get(&e.id)) {
                    (FoundationKind::Strip, Some(g)) => g.strip.as_ref().map_or(*length, |s| s.cut_length()),
                    _ => *length,
                };
                let size = match kind {
                    FoundationKind::Slab => "–".to_string(),
                    _ => format!("{} x {}", n(*width * 100.0, 0), n(along * 100.0, 0)),
                };
                let z = geom.foundations.get(&e.id).map_or(0.0, |g| g.z_range.0);
                total += volume;
                let name = project.type_name(e.type_id).to_string();
                let mark = if e.mark.trim().is_empty() { "–".into() } else { e.mark.trim().to_string() };
                let cells = vec![mark, name, size, n(depth * 100.0, 0), n(z, 2), n(volume, 3)];
                rows.push(Row::new(e.id, text(cells)));
            }
            _ => {}
        }
    }
    if !rows.is_empty() {
        let head = vec![
            "slab-col-mark",
            "slab-col-type",
            "found-col-size",
            "slab-col-depth",
            "found-col-bottom",
            "slab-col-volume",
        ];
        let mut totals = vec![String::new(); 6];
        (totals[0], totals[5]) = (label("slab-total"), n(total, 3));
        out.push(("found-list", table(head, rows, totals)));
    }
    if !piles.is_empty() {
        let (mut rows, mut total) = (Vec::new(), 0.0);
        for ((ty, cm), (id, count, volume)) in piles {
            let Some(TypeData::Pile { section, bell, .. }) = project.element_type(ty).map(|t| &t.data) else {
                continue;
            };
            let size = match section {
                PileSection::Round { diameter } => format!("Ø{}", n(diameter * 100.0, 0)),
                PileSection::Square { side } => format!("{0} x {0}", n(side * 100.0, 0)),
            };
            let bell =
                bell.map_or("–".into(), |b| format!("Ø{}, h {}", n(b.diameter * 100.0, 0), n(b.height * 100.0, 0)));
            total += volume;
            let cells = vec![
                project.type_name(ty).to_string(),
                size,
                bell,
                n(cm as f64 / 100.0, 2),
                count.to_string(),
                n(volume, 3),
            ];
            rows.push(Row::new(id, text(cells)));
        }
        let head = vec![
            "slab-col-type",
            "found-col-shaft",
            "found-col-bell",
            "slab-col-length",
            "slab-col-count",
            "slab-col-volume",
        ];
        let mut totals = vec![String::new(); 6];
        (totals[0], totals[5]) = (label("slab-total"), n(total, 3));
        out.push(("found-list-piles", table(head, rows, totals)));
    }
    out
}

// ---- The plans ------------------------------------------------------------------

/// The axes, columns and beams of a level, as what is on it is drawn over.
fn under(
    d: &mut Drawing2D,
    project: &Project,
    geom: &ModelGeometry,
    level: LevelId,
    view: &View,
    beam: &dyn Fn((f64, f64)) -> bool,
) {
    let k = f64::from(view.scale.max(1)) / 1000.0;
    let mut grids = false;
    for e in project.elements.values() {
        if let ElementKind::Grid(grid) = &e.kind {
            grids = true;
            let placement = view.tags.get(&e.id).copied().unwrap_or_default();
            let look = (view.scale, placement, Default::default());
            crate::annotate::grid_line(d, project, e, grid, (grid.start, grid.end), look);
        }
    }
    grid_chains(d, project, k);
    let mut centers: Vec<DVec2> = Vec::new();
    for e in project.elements.values().filter(|e| e.level == level && stands(e)) {
        match &e.kind {
            ElementKind::Column(c) => {
                let Some(ty) = project.element_type(e.type_id) else { continue };
                let ring = cc_geom::column_outline(project, &ty.data, c.position, c.rotation_deg);
                d.cut_fill(ring.clone(), [60, 64, 70, 255], Some(e.id));
                d.polyline(&ring, true, LineStyle::Cut, Some(e.id));
                centers.push(c.position);
            }
            ElementKind::Beam(_) => {
                if let Some(b) = geom.beams.get(&e.id).filter(|b| beam(b.z_bounds())) {
                    d.polyline(&b.outline(), true, LineStyle::Projection, Some(e.id));
                }
            }
            _ => {}
        }
    }
    // Without axes, the columns' centers one from the next.
    if !grids && centers.len() > 1 {
        let (lo, _) = d.bounds().unwrap_or_default();
        let xs: Vec<f64> = centers.iter().map(|c| c.x).collect();
        let ys: Vec<f64> = centers.iter().map(|c| c.y).collect();
        chain(d, DVec2::new(0.0, lo.y - 2.0 * k), DVec2::X, DVec2::Y, &xs, -STEP * k, k);
        chain(d, DVec2::new(lo.x - 2.0 * k, 0.0), DVec2::Y, DVec2::X, &ys, -STEP * k, k);
    }
}

/// Lists one under the other, under what is drawn.
fn lists(d: &mut Drawing2D, tables: Vec<(&'static str, Table)>, scale: u32, label: Label, k: f64) {
    for (title, t) in tables {
        let list = drawing_split(&t, &label(title), scale, label, &|_| String::new(), Split::default());
        let (Some((lo, _)), Some((_, top))) = (d.bounds(), list.bounds()) else { continue };
        let shift = DVec2::new(lo.x, lo.y - top.y - 8.0 * k);
        d.prims.extend(list.prims.iter().map(|p| p.mapped(|q| q + shift)));
    }
}

/// Which way a slab's joists run: a line with an arrow at each end.
fn arrow(d: &mut Drawing2D, at: DVec2, u: DVec2, half: f64, k: f64, id: ElementId) {
    let style = LineStyle::Annotation;
    d.line(at - u * half, at + u * half, style, Some(id));
    for s in [-1.0, 1.0] {
        let tip = at + u * (s * half);
        for side in [-1.0, 1.0] {
            d.line(tip, tip - u * (s * 2.4 * k) + u.perp() * (side * 0.9 * k), style, Some(id));
        }
    }
}

pub(crate) fn slab_plan(
    project: &Project,
    geom: &ModelGeometry,
    level: LevelId,
    view: &View,
    label: Label,
) -> Drawing2D {
    let k = f64::from(view.scale.max(1)) / 1000.0;
    let mut d = Drawing2D::default();
    let all = slabs(project, geom, Some(level));
    // The beams these slabs rest on or run into, not those of another height.
    let heights = geom.solids.iter().filter(|s| geom.slab_ribs.contains_key(&s.element)).filter_map(|s| s.bounds());
    let (low, high) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (lo, hi)| (a.min(lo.z), b.max(hi.z)));
    under(&mut d, project, geom, level, view, &|z| all.is_empty() || (z.1 > low - 0.1 && z.0 < high + 0.1));
    let mut types: Vec<cc_core::ElementTypeId> = Vec::new();
    for (e, r) in &all {
        let ElementKind::Floor(f) = &e.kind else { continue };
        let own = Some(e.id);
        d.polyline(&f.boundary, true, LineStyle::Projection, own);
        f.all_openings().for_each(|o| d.polyline(o, true, LineStyle::Projection, own));
        for (a, b) in &r.joists {
            d.line(*a, *b, LineStyle::Thin, own);
        }
        for (a, b, w) in &r.panels {
            let v = (*b - *a).normalize_or_zero().perp() * (w / 2.0);
            d.polyline(&[*a - v, *b - v, *b + v, *a + v], true, LineStyle::Thin, own);
        }
        if r.system.kind == SlabKind::Waffle {
            for v in &r.voids {
                d.polyline(&v.outline(), true, LineStyle::Hidden, own);
            }
        } else {
            for (a, b) in &r.cross {
                let v = (*b - *a).normalize_or_zero().perp() * (r.system.cross_rib / 2.0);
                d.line(*a - v, *b - v, LineStyle::Hidden, own);
                d.line(*a + v, *b + v, LineStyle::Hidden, own);
            }
        }
        // Its name and its depth in the middle, over which way it runs.
        let (lo, hi) = bounds(&f.boundary);
        let at = (lo + hi) / 2.0;
        let half = f.boundary.iter().map(|p| (*p - at).dot(r.span).abs()).fold(0.0, f64::max) * 0.35;
        arrow(&mut d, at, r.span, half, k, e.id);
        if r.system.both {
            arrow(&mut d, at, r.span.perp(), half, k, e.id);
        }
        let mut turn = r.span.to_angle();
        if r.span.x < -1e-6 {
            turn += std::f64::consts::PI;
        }
        let up = DVec2::from_angle(turn).perp();
        let deep = r.system.depth() * 100.0;
        let depth = format!("h = {} cm", n(deep, usize::from((deep - deep.round()).abs() > 0.05)));
        d.text_at(at + up * k, called(project, e), NAME, Anchor::CenterBottom, turn);
        d.text_at(at - up * (NOTE + 1.0) * k, depth, NOTE, Anchor::CenterBottom, turn);
        if !types.contains(&e.type_id) {
            types.push(e.type_id);
        }
    }
    if all.is_empty() {
        d.text_at(DVec2::ZERO, label("slab-none"), NAME, Anchor::LeftBottom, 0.0);
        return d;
    }
    // A section of each type, larger than the plan.
    let (lo, _) = d.bounds().unwrap_or_default();
    let mut at = DVec2::new(lo.x, lo.y - 14.0 * k);
    for ty in types {
        let Some((_, r)) = all.iter().find(|(e, _)| e.type_id == ty) else { continue };
        let part = section(project, r, project.type_name(ty), k, label);
        let Some((a, b)) = part.bounds() else { continue };
        d.prims.extend(part.prims.iter().map(|p| p.mapped(|q| q + at - DVec2::new(a.x, b.y))));
        at.y -= b.y - a.y + 8.0 * k;
    }
    lists(&mut d, slab_tables(project, &all, label), view.scale, label, k);
    d
}

/// Across a slab's ribs: two rooms and what is round them, at 1:20.
fn section(project: &Project, r: &SlabRibs, name: &str, k: f64, label: Label) -> Drawing2D {
    let s = &r.system;
    // The plan's meters for a meter of the section.
    let g = k * 1000.0 / SECTION;
    let mut d = Drawing2D::default();
    let pitch = s.spacing;
    let bays = if s.kind == SlabKind::HollowCore { 5 } else { 3 };
    let width = if s.fill > 0.0 { pitch * f64::from(bays) } else { s.module.max(1.0) };
    let depth = s.depth();
    let p = |x: f64, y: f64| DVec2::new(x, y) * g;
    let ring = [p(0.0, 0.0), p(width, 0.0), p(width, depth), p(0.0, depth)];
    let mut rooms: Vec<Vec<DVec2>> = Vec::new();
    if s.fill > 0.0 {
        for i in 0..bays {
            let mid = pitch * (f64::from(i) + 0.5);
            let (a, b) = ((pitch - s.rib) / 2.0, (pitch - s.rib_at_top()) / 2.0);
            let (z0, z1) = (s.base, s.base + s.fill);
            rooms.push(if s.kind == SlabKind::HollowCore {
                let circle = |i: u32| DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 24.0) * (s.fill / 2.0);
                (0..24).map(|i| p(mid, (z0 + z1) / 2.0) + circle(i) * g).collect()
            } else {
                vec![p(mid - a, z0), p(mid + a, z0), p(mid + b, z1), p(mid - b, z1)]
            });
        }
    }
    let concrete = project.element(r.element).and_then(|e| project.element_type(e.type_id));
    let concrete = concrete.map(|t| t.main_material().to_string()).unwrap_or_default();
    crate::cut::cut_fill_with_holes(&mut d, project, &concrete, &ring, &rooms, k * 1000.0, None);
    let filler = s.filler.as_ref().filter(|_| s.kind.takes_filler());
    for room in &rooms {
        if let Some(f) = filler {
            crate::cut::cut_fill(&mut d, project, &f.material, room.clone(), k * 1000.0, None);
        }
        d.polyline(room, true, LineStyle::Projection, None);
    }
    d.polyline(&ring, true, LineStyle::Cut, None);
    // What comes made: the joists' feet, or the panel under the rest.
    if s.kind == SlabKind::Joists && s.foot_height > 0.0 {
        // A foot's middle from its rib's: two side by side stand off it.
        let off: &[f64] = if s.twin { &[-0.5, 0.5] } else { &[0.0] };
        for (i, o) in (1..bays).flat_map(|i| off.iter().map(move |o| (i, o))) {
            let (x, w, h) = (pitch * f64::from(i) + o * s.foot_width, s.foot_width / 2.0, s.foot_height);
            let (b, t) = (s.web_width / 2.0, h + s.web_height);
            let ring = if s.web_height > 0.0 {
                vec![
                    p(x - w, 0.0),
                    p(x + w, 0.0),
                    p(x + w, h),
                    p(x + b, h),
                    p(x + b, t),
                    p(x - b, t),
                    p(x - b, h),
                    p(x - w, h),
                ]
            } else {
                vec![p(x - w, 0.0), p(x + w, 0.0), p(x + w, h), p(x - w, h)]
            };
            // Over the blocks that stand on it.
            crate::cut::cut_fill(&mut d, project, &concrete, ring.clone(), k * 1000.0, None);
            d.polyline(&ring, true, LineStyle::Projection, None);
        }
    }
    if s.base > 0.0 {
        d.line(p(0.0, s.base), p(width, s.base), LineStyle::Projection, None);
    }
    if s.topping > 0.0 && s.kind == SlabKind::HollowCore {
        d.line(p(0.0, depth - s.topping), p(width, depth - s.topping), LineStyle::Projection, None);
    }
    // Its sizes, as they are and not as drawn.
    let sized = |d: &mut Drawing2D, at: &[f64], across: bool| {
        let mut part = Drawing2D::default();
        let scaled: Vec<f64> = at.iter().map(|v| v * g).collect();
        let (from, u, v, off) = if across {
            (DVec2::ZERO, DVec2::X, DVec2::Y, -STEP * k)
        } else {
            (DVec2::new(width * g, 0.0), DVec2::Y, DVec2::X, STEP * k)
        };
        crate::steel::chain_as(&mut part, (from, u, v), &scaled, off, k, g);
        d.prims.extend(part.prims);
    };
    if s.fill > 0.0 {
        // Of round cores, the least there is between two.
        let half = if s.kind == SlabKind::HollowCore { (pitch - s.fill) / 2.0 } else { s.rib / 2.0 };
        sized(&mut d, &[half, pitch - half, pitch + half, 2.0 * pitch - half], true);
    }
    sized(&mut d, &[0.0, s.base, s.base + s.fill, depth], false);
    let what = format!("{name} – {} 1:{}", label("slab-section"), SECTION);
    d.text_at(DVec2::new(0.0, depth * g + 2.0 * k), what, NAME, Anchor::LeftBottom, 0.0);
    d
}

pub(crate) fn bounds(ring: &[DVec2]) -> (DVec2, DVec2) {
    ring.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), p| (a.min(*p), b.max(*p)))
}

pub(crate) fn foundation_plan(
    project: &Project,
    geom: &ModelGeometry,
    level: LevelId,
    view: &View,
    label: Label,
) -> Drawing2D {
    let k = f64::from(view.scale.max(1)) / 1000.0;
    let mut d = Drawing2D::default();
    let all = foundations(project, Some(level));
    // Of each type of pad and cap, the first is dimensioned.
    let mut sized: Vec<(cc_core::ElementTypeId, Vec<(i64, i64)>)> = Vec::new();
    for e in &all {
        let own = Some(e.id);
        if let Some(p) = geom.piles.get(&e.id) {
            let style = if p.cap.is_some() { LineStyle::Hidden } else { LineStyle::Projection };
            let r = p.section.size() / 2.0;
            match p.section {
                PileSection::Round { .. } => d.arc(p.position, r, 0.0, std::f64::consts::TAU, style, own),
                PileSection::Square { side } => {
                    let ring = cc_geom::rect_outline(side, side, p.position, p.rotation_deg);
                    d.polyline(&ring, true, style, own);
                }
            }
            if let Some(b) = p.bell {
                d.arc(p.position, b.diameter / 2.0, 0.0, std::f64::consts::TAU, LineStyle::Hidden, own);
            }
            let arm = r + 0.8 * k;
            for u in [DVec2::X, DVec2::Y] {
                d.line(p.position - u * arm, p.position + u * arm, LineStyle::Center, own);
            }
            if p.cap.is_none() {
                let at = p.position + DVec2::splat(r + k);
                d.text_at(at, called(project, e), NAME, Anchor::LeftBottom, 0.0);
            }
            continue;
        }
        let Some(g) = geom.foundations.get(&e.id) else { continue };
        d.polyline(&g.footprint, true, LineStyle::Projection, own);
        g.holes.iter().for_each(|h| d.polyline(h, true, LineStyle::Projection, own));
        if let Some(t) = &g.taper {
            d.polyline(&t.outline, true, LineStyle::Projection, own);
            for (a, b) in g.footprint.iter().zip(&t.outline) {
                d.line(*a, *b, LineStyle::Thin, own);
            }
        }
        let (lo, hi) = bounds(&g.footprint);
        d.text_at(DVec2::new(lo.x, hi.y + k), called(project, e), NAME, Anchor::LeftBottom, 0.0);
        // A pad, or a trapezoid under several columns.
        let pad = match &e.kind {
            ElementKind::Foundation(f) => match &f.shape {
                cc_core::FoundationShape::Pad { .. } => true,
                cc_core::FoundationShape::Slab { boundary } => boundary.len() == 4,
                cc_core::FoundationShape::Strip { .. } => false,
            },
            _ => false,
        };
        if pad {
            let turn = match &e.kind {
                ElementKind::Foundation(cc_core::Foundation {
                    shape: cc_core::FoundationShape::Pad { rotation_deg, .. },
                    ..
                }) => DVec2::from_angle(rotation_deg.to_radians()),
                // Between the middles of its two parallel sides.
                _ => match &g.footprint[..] {
                    [a, b, c, d] => (*b + *c - *a - *d).try_normalize().unwrap_or(DVec2::X),
                    _ => DVec2::X,
                },
            };
            // The columns it is under, when it is not centered on one.
            let middle = g.footprint.iter().sum::<DVec2>() / g.footprint.len().max(1) as f64;
            let columns: Vec<DVec2> = project
                .elements
                .values()
                .filter(|c| c.level == e.level)
                .filter_map(|c| match &c.kind {
                    ElementKind::Column(c) => Some(c.position),
                    _ => None,
                })
                .filter(|q| cc_geom::polygon::contains(&g.footprint, *q))
                .collect();
            let columns = if columns.iter().all(|q| q.distance(middle) < 0.005) { Vec::new() } else { columns };
            // One of each type, and of each place of its columns on it.
            let place = |q: &DVec2| {
                let d = *q - middle;
                ((d.dot(turn) * 100.0).round() as i64, (d.dot(turn.perp()) * 100.0).round() as i64)
            };
            let key = (e.type_id, columns.iter().map(place).collect());
            if sized.contains(&key) {
                continue;
            }
            sized.push(key);
            let points = |piles: bool| -> Vec<DVec2> {
                let under = geom.piles.values().filter(|p| p.cap.is_some_and(|c| c == e.id)).map(|p| p.position);
                let corners = g.footprint.iter().copied();
                if piles { corners.chain(under).chain(columns.iter().copied()).collect() } else { corners.collect() }
            };
            for (u, v) in [(turn, turn.perp()), (turn.perp(), turn)] {
                // Below it and to its left, whichever way it is turned.
                let v = if v.x + v.y < 0.0 { -v } else { v };
                let u = if u.x + u.y < 0.0 { -u } else { u };
                let edge = g.footprint.iter().map(|p| p.dot(v)).fold(f64::INFINITY, f64::min);
                let at: Vec<f64> = points(true).iter().map(|p| p.dot(u)).collect();
                chain(&mut d, v * edge, u, v, &at, -STEP * k, k);
            }
        }
    }
    // The beams down there: tie beams, strap beams, those walls stand on.
    let ground = project.level_elevation(level);
    under(&mut d, project, geom, level, view, &|z| z.1 < ground + 0.6);
    if all.is_empty() {
        d.text_at(DVec2::ZERO, label("found-none"), NAME, Anchor::LeftBottom, 0.0);
        return d;
    }
    lists(&mut d, foundation_tables(project, geom, &all, label), view.scale, label, k);
    d
}
