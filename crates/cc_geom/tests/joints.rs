//! Steel joints between rolled sections, measured against the Gerdau manual
//! "Ligações para Estruturas de Aço" (7th ed., 2018).

use cc_core::connection::{Connection, ConnectionKind as K, ConnectionParams, MemberEnd};
use cc_core::{
    Beam, ColumnSection, Document, EditCtx, Element, ElementId, ElementKind, ElementType, ElementTypeId, Project,
    SectionShape, TypeData, WallTop,
};
use cc_geom::connection::{ConnectionGeom, ConnectionWarning, Part, WeldKind};
use cc_geom::{ModelGeometry, Solid};
use glam::{DVec2, DVec3};

/// W 360 x 51: 355 x 171 x 7,2 x 11,6.
const W360: (f64, f64, f64, f64) = (0.355, 0.171, 0.0072, 0.0116);
/// W 530 x 92: 533 x 209 x 10,2 x 15,6.
const W530: (f64, f64, f64, f64) = (0.533, 0.209, 0.0102, 0.0156);
/// W 200 x 46,1 (H): 203 x 203 x 7,2 x 11.
const H200: (f64, f64, f64, f64) = (0.203, 0.203, 0.0072, 0.011);
/// HP 310 x 93 (H): 303 x 308 x 13,1 x 13,1.
const H310: (f64, f64, f64, f64) = (0.303, 0.308, 0.0131, 0.0131);

struct Site {
    doc: Document,
    host: ElementTypeId,
}

fn add_type(e: &mut EditCtx, data: TypeData) -> ElementTypeId {
    let id = ElementTypeId(e.alloc_id());
    e.add_type(ElementType { id, name: format!("T{}", id.0), data, info: Default::default(), uid: Default::default() })
}

impl Site {
    fn new() -> Site {
        let mut doc = Document::new(Project::from_template());
        let host = doc.edit("type", |e| add_type(e, TypeData::Connection {}));
        Site { doc, host }
    }

    fn add(&mut self, data: TypeData, kind: ElementKind) -> ElementId {
        let level = self.doc.project.levels[0].id;
        self.doc.edit("add", |e| {
            let type_id = add_type(e, data);
            put(e, level, type_id, kind)
        })
    }

    fn beam_of(&mut self, w: f64, h: f64, shape: SectionShape, b: Beam) -> ElementId {
        let data = TypeData::Beam {
            width: w,
            height: h,
            material: "Steel".into(),
            shape,
            profile: None,
            profile_rotation_deg: 0.0,
            profile_mirror: false,
        };
        self.add(data, ElementKind::Beam(b))
    }

    fn beam(&mut self, s: (f64, f64, f64, f64), a: (f64, f64), b: (f64, f64)) -> ElementId {
        let line = Beam::new(DVec2::from(a), DVec2::from(b), 3.0);
        self.beam_of(s.1, s.0, SectionShape::I { web: s.2, flange: s.3 }, line)
    }

    /// `along_x`: its web along X.
    fn column(&mut self, s: (f64, f64, f64, f64), at: (f64, f64), z: (f64, f64), along_x: bool) -> ElementId {
        let data = TypeData::Column {
            section: ColumnSection::Profile {
                width: s.1,
                depth: s.0,
                shape: SectionShape::I { web: s.2, flange: s.3 },
            },
            material: "Steel".into(),
            profile: None,
            profile_rotation_deg: 0.0,
            profile_mirror: false,
        };
        self.add(
            data,
            ElementKind::Column(cc_core::Column {
                position: DVec2::from(at),
                rotation_deg: if along_x { 90.0 } else { 0.0 },
                base_offset: z.0,
                height: z.1 - z.0,
                top: WallTop::Unconnected,
                structural: true,
                base_support: Default::default(),
            }),
        )
    }

    fn join(&mut self, m: ElementId, end: MemberEnd, kind: K, f: impl FnOnce(&mut ConnectionParams)) -> ElementId {
        let mut c = Connection::new(m, end, kind);
        f(&mut c.params);
        let (level, host) = (self.doc.project.levels[0].id, self.host);
        self.doc.edit("join", |e| put(e, level, host, ElementKind::Connection(c)))
    }

    fn build(&self, id: ElementId) -> (ConnectionGeom, ModelGeometry) {
        let g = ModelGeometry::build(&self.doc.project);
        (g.connections[&id].clone(), g)
    }

    fn z0(&self) -> f64 {
        self.doc.project.level_elevation(self.doc.project.levels[0].id)
    }
}

fn put(e: &mut EditCtx, level: cc_core::LevelId, type_id: ElementTypeId, kind: ElementKind) -> ElementId {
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

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 2e-4
}

fn sizes(g: &ConnectionGeom, part: Part) -> Vec<(i64, i64, i64)> {
    let mm = |v: f64| (v * 1e4).round() as i64;
    g.plates.iter().filter(|p| p.part == part).map(|p| p.sizes()).map(|(t, w, l)| (mm(t), mm(w), mm(l))).collect()
}

fn bounds(g: &ModelGeometry, id: ElementId) -> (DVec3, DVec3) {
    g.solids_of(id).find_map(Solid::bounds).unwrap()
}

/// Every solid closed: each edge used once each way.
fn closed(faces: &[Vec<DVec3>]) -> bool {
    let key = |p: DVec3| [p.x, p.y, p.z].map(|v| (v * 1e6).round() as i64);
    let mut edges = std::collections::HashMap::new();
    for f in faces {
        for i in 0..f.len() {
            let (a, b) = (key(f[i]), key(f[(i + 1) % f.len()]));
            *edges.entry((a, b)).or_insert(0) += 1;
            *edges.entry((b, a)).or_insert(0) -= 1;
        }
    }
    edges.values().all(|n| *n == 0)
}

/// LCPP: W 360 on the web of a W 530, example 3.3.1 of the manual.
#[test]
fn clip_angles_notch_the_beam_round_the_other_ones_flange() {
    let mut s = Site::new();
    s.beam(W530, (0.0, -3.0), (0.0, 3.0));
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::ClipAngle, |p| p.rows = 3);
    let (g, model) = s.build(id);
    assert_eq!(g.warning, None);
    // L 76 x 76 x 6,4 x 230, two of them, 3 bolts on the beam and 6 on its support.
    assert_eq!(sizes(&g, Part::Angle), vec![(64, 760, 2300); 2]);
    assert_eq!((g.bolts.iter().filter(|b| !b.field).count(), g.bolts.iter().filter(|b| b.field).count()), (3, 6));
    // The beam stops 10 mm from the web.
    let (lo, _) = bounds(&model, b);
    assert!(near(lo.x, 0.0102 / 2.0 + 0.010), "{lo}");
    // Lh = 209/2 + 10 - (10,2/2 + 10) = 99 mm and Lv = 15,6 + 10 = 26 mm; nothing below.
    assert_eq!(g.copes.len(), 1);
    assert!(g.copes[0].top && near(g.copes[0].length, 0.0994) && near(g.copes[0].depth, 0.0256), "{:?}", g.copes);
    // The first bolt 75 mm under the beam's top, 45 mm from the angle's heel.
    let first = g.bolts.iter().filter(|b| !b.field).map(|b| b.shank.a).max_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
    assert!(near(first.z, s.z0() + 3.0 - 0.075) && near(first.x, 0.0051 + 0.045), "{first}");
    // The notch is cut out of the beam's body.
    let whole = (0.355 - 2.0 * 0.0116) * 0.0072 + 2.0 * 0.171 * 0.0116;
    let left: f64 = model.solids_of(b).map(Solid::volume).sum();
    let cut = 0.0994 * (0.171 * 0.0116 + (0.0256 - 0.0116) * 0.0072);
    assert!((whole * (5.0 - lo.x) - cut - left).abs() < 2e-6, "{left}");
    // Bolted through both angles and the web, and through one angle and the other web.
    assert!(g.bolts.iter().all(|b| near(b.grip, if b.field { 0.0064 + 0.0102 } else { 0.0072 + 2.0 * 0.0064 })));
}

/// Beams of one height, example 3.3.2: notched above and below.
#[test]
fn beams_of_one_height_are_notched_twice() {
    let mut s = Site::new();
    // W 360 x 39: 353 x 128 x 6,5 x 10,7.
    let w = (0.353, 0.128, 0.0065, 0.0107);
    s.beam(w, (0.0, -3.0), (0.0, 3.0));
    let b = s.beam(w, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::ClipAngle, |p| (p.rows, p.shop_welded, p.weld) = (3, true, 0.004));
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(g.copes.len(), 2);
    assert!(g.copes.iter().all(|c| near(c.length, 0.0608) && near(c.depth, 0.0207)), "{:?}", g.copes);
    // LCSP: welded to the beam in the shop, 6 bolts in the field.
    assert_eq!((g.bolt_count(), g.welds.len()), (6, 2));
    assert!(g.welds.iter().all(|w| w.kind == WeldKind::Fillet && near(w.leg, 0.004) && !w.field));
}

/// LCHS 30-B: Ch 6,3, 3 bolts, 75 + 40 along the beam and 40 + 75 + 75 + 40 down it.
#[test]
fn a_shear_tab_stands_off_the_column() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let tab = |p: &mut ConnectionParams| {
        (p.thickness, p.standoff, p.clearance, p.first) = (0.0063, 0.075, 0.010, 0.075);
        (p.bolt_diameter, p.spacing, p.weld) = (0.019, 0.075, 0.005);
    };
    let id = s.join(b, MemberEnd::Start, K::FinPlate, tab);
    let (g, model) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(sizes(&g, Part::Fin), vec![(63, 1150, 2300)]);
    let (lo, _) = bounds(&model, b);
    assert!(near(lo.x, 0.303 / 2.0 + 0.010), "10 mm from the flange: {lo}");
    assert!(g.bolts.iter().all(|b| near(b.shank.a.x, 0.303 / 2.0 + 0.075)));
    // On the web of the column the plate comes out of its flanges and the beam stays clear of them.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), false);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::FinPlate, tab);
    let (g, model) = s.build(id);
    let out_of = (0.308 - 0.0131) / 2.0;
    let (t, w, l) = g.plates[0].sizes();
    assert!(near(t, 0.0063) && near(w, 0.23) && near(l, out_of + 0.115), "{w} {l}");
    assert!(near(bounds(&model, b).0.x, 0.308 / 2.0 + 0.010));
}

/// LCHE 30-B: Ch 6,3 x 200, bolts 120 apart, against the flange or inside it on the web.
#[test]
fn a_flexible_end_plate_goes_between_a_columns_flanges() {
    let plate = |p: &mut ConnectionParams| {
        (p.thickness, p.width, p.gauge, p.first, p.spacing) = (0.0063, 0.2, 0.12, 0.075, 0.075);
        (p.rows, p.columns, p.bolt_diameter) = (3, 2, 0.019);
    };
    for (along_x, face) in [(true, 0.303 / 2.0), (false, 0.0131 / 2.0)] {
        let mut s = Site::new();
        s.column(H310, (0.0, 0.0), (0.0, 4.0), along_x);
        let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
        let id = s.join(b, MemberEnd::Start, K::EndPlate, plate);
        let (g, model) = s.build(id);
        assert_eq!(g.warning, None, "{along_x}");
        assert_eq!(sizes(&g, Part::End), vec![(63, 2000, 3550)]);
        assert_eq!(g.bolt_count(), 6);
        assert!(near(bounds(&model, b).0.x, face + 0.0063), "{along_x}");
        assert!(g.bolts.iter().all(|b| near(b.grip, 0.0063 + 0.0131)));
    }
    // No room between the flanges of a small column.
    let mut s = Site::new();
    s.column(H200, (0.0, 0.0), (0.0, 4.0), false);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::EndPlate, plate);
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::DoesNotFit));
}

/// LMPA for a W 460 x 89: 6 bolts of 1", 220 x 563 x 31,5; symmetrical, 8 bolts and 623 (example 6.3.2).
#[test]
fn a_moment_end_plate_has_its_rows_at_the_flanges() {
    let w460 = (0.463, 0.192, 0.0105, 0.0177);
    for (bottom, bolts, high) in [(0.020, 6, 5630), (0.080, 8, 6230)] {
        let mut s = Site::new();
        s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
        let b = s.beam(w460, (0.0, 0.0), (5.0, 0.0));
        let id = s.join(b, MemberEnd::Start, K::EndPlate, |p| {
            (p.thickness, p.width, p.gauge, p.pitch) = (0.0315, 0.22, 0.11, 0.04);
            (p.extend_top, p.extend_bottom, p.bolt_diameter) = (0.08, bottom, 0.025);
            (p.penetration, p.stiffener) = (true, 0.0095);
        });
        let (g, _) = s.build(id);
        assert_eq!(g.warning, None);
        assert_eq!(sizes(&g, Part::End), vec![(315, 2200, high)]);
        assert_eq!(g.bolt_count(), bolts);
        let top = s.z0() + 3.0;
        let mut zs: Vec<f64> = g.bolts.iter().map(|b| b.shank.a.z - top).collect();
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|a, b| near(*a, *b));
        let last = zs.len() - 1;
        assert!(near(zs[last], 0.04) && near(zs[last - 1], -0.0177 - 0.04), "{zs:?}");
        assert_eq!(g.welds.iter().filter(|w| w.kind == WeldKind::Penetration).count(), 2);
        // Four stiffeners in the column, between its flanges and beside its web.
        assert_eq!(sizes(&g, Part::Stiffener), vec![(95, 1475, 2768); 4]);
    }
}

/// LMSS: the flanges welded in the field, the web on a shear tab.
#[test]
fn welded_and_plated_flanges_carry_moment() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::FlangeWelds, |_| {});
    let (g, _) = s.build(id);
    assert_eq!((g.warning, g.bolt_count()), (None, 3));
    assert_eq!(sizes(&g, Part::Fin), vec![(63, 1150, 2300)]);
    assert_eq!(g.welds.iter().filter(|w| w.field && w.kind == WeldKind::Penetration).count(), 2);

    let id = s.join(b, MemberEnd::End, K::FlangePlates, |_| {});
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::Unsuitable), "a free end");
    s.column(H310, (5.0, 0.0), (0.0, 4.0), true);
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    // 50 to the first of 3 rows 75 apart, 40 past the last: 240 long, as wide as the flange.
    assert_eq!(sizes(&g, Part::FlangeTop), vec![(190, 1710, 2400)]);
    assert_eq!(g.bolt_count(), 3 + 2 * 6);
}

#[test]
fn two_beams_in_line_are_spliced_once() {
    let mut s = Site::new();
    let a = s.beam(W360, (0.0, 0.0), (4.0, 0.0));
    let b = s.beam(W360, (9.0, 0.0), (4.0, 0.0));
    let id = s.join(a, MemberEnd::End, K::BeamSplice, |_| {});
    let (g, model) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(g.partner, Some((b, MemberEnd::End)));
    assert!(near(bounds(&model, a).1.x, 3.995) && near(bounds(&model, b).0.x, 4.005), "a gap of 10 mm");
    // On the flanges 2 x (5 + 40 + 2 x 75 + 40) = 470; on the web 2 x (5 + 40 + 75 + 40) = 320 by 230.
    assert_eq!(sizes(&g, Part::FlangeTop), vec![(125, 1710, 4700)]);
    assert_eq!(sizes(&g, Part::Web), vec![(95, 2300, 3200); 2]);
    assert_eq!(g.bolt_count(), 2 * 12 + 12);
    // With another section beside it there is none.
    let mut s = Site::new();
    let a = s.beam(W360, (0.0, 0.0), (4.0, 0.0));
    s.beam((0.355, 0.171, 0.0086, 0.0131), (4.0, 0.0), (9.0, 0.0));
    let id = s.join(a, MemberEnd::End, K::BeamSplice, |_| {});
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::DoesNotMatch));
}

/// EP 1 and EP 2: columns of one height between flanges, and of two.
#[test]
fn a_column_stands_on_another() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let up = s.column(H310, (0.0, 0.0), (4.0, 8.0), true);
    let id = s.join(up, MemberEnd::Base, K::ColumnSplice, |_| {});
    let (g, model) = s.build(id);
    assert_eq!(g.warning, None);
    // Ch 12,5 between the flanges, L 102 x 102 x 9,5 x 150 with bolts 35 + 80 + 35.
    assert_eq!(sizes(&g, Part::Cap), vec![(125, 2768, 3080)]);
    assert_eq!(sizes(&g, Part::Angle), vec![(95, 1020, 1500)]);
    assert_eq!(g.bolt_count(), 4);
    assert!(near(bounds(&model, up).0.z, s.z0() + 4.0));
    // HP 250 on HP 310: a plate 50 thick, 20 past the depth and 10 past the width.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let up = s.column((0.246, 0.256, 0.0105, 0.0107), (0.0, 0.0), (4.0, 8.0), true);
    let id = s.join(up, MemberEnd::Base, K::ColumnSplice, |p| {
        (p.thickness, p.extend_top, p.extend_bottom) = (0.05, 0.02, 0.01);
    });
    let (g, model) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(sizes(&g, Part::Cap), vec![(500, 3280, 3430)]);
    assert!(near(bounds(&model, up).0.z, s.z0() + 4.05), "the upper column starts over the plate");
    // Two plates on each flange and the web, bolted.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let up = s.column(H310, (0.0, 0.0), (4.0, 8.0), true);
    let id = s.join(up, MemberEnd::Base, K::ColumnSplice, |p| {
        (p.flange_rows, p.spacing, p.edge, p.rows, p.thickness) = (3, 0.075, 0.04, 2, 0.0095);
        (p.flange_thickness, p.gauge) = (0.0125, 0.15);
    });
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(g.bolt_count(), 2 * 12 + 2 * 4);
}

/// PBE of the W 200 x 46,1 (H): 450 x 350 x 37,5, 4 anchors of 1 1/2" 330 by 190; PBR: 2, 150 apart.
#[test]
fn anchors_go_where_the_manual_puts_them() {
    let mut s = Site::new();
    let c = s.column(H200, (0.0, 0.0), (0.0, 4.0), false);
    let id = s.join(c, MemberEnd::Base, K::BasePlate, |p| {
        (p.thickness, p.length, p.width, p.bolt_diameter) = (0.0375, 0.45, 0.35, 0.038);
        (p.spacing, p.gauge, p.grout, p.projection, p.anchor_length) = (0.33, 0.19, 0.05, 0.25, 0.75);
    });
    let (g, _) = s.build(id);
    assert_eq!(sizes(&g, Part::Base), vec![(375, 3500, 4500)]);
    assert_eq!(g.bolt_count(), 4);
    for b in &g.bolts {
        assert!(near(b.shank.a.x.abs(), 0.095) && near(b.shank.a.y.abs(), 0.165), "{}", b.shank.a);
        assert!(near(b.shank.length(), 0.25 + 0.75), "{}", b.shank.length());
        assert_eq!((b.nuts.len(), b.washers.len()), (2, 1));
    }
    // Flanges and web are welded to the plate.
    assert_eq!(g.welds.len(), 3);
}

/// A brace of L 76 x 76 x 6,4 from a column's foot to the beam at its top.
#[test]
fn a_gusset_fills_the_corner_its_brace_runs_into() {
    let mut s = Site::new();
    let c = s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    s.join(c, MemberEnd::Base, K::BasePlate, |p| (p.length, p.width) = (0.9, 0.5));
    s.column(H310, (5.0, 0.0), (0.0, 4.0), true);
    s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 0.1);
    line.end_offset = Some(2.8);
    let brace = s.beam_of(0.076, 0.076, SectionShape::Angle { thickness: 0.0064 }, line);
    let foot = s.join(brace, MemberEnd::Start, K::Gusset, |_| {});
    let head = s.join(brace, MemberEnd::End, K::Gusset, |_| {});
    let (g, model) = s.build(foot);
    assert_eq!(g.warning, None);
    assert_eq!((g.bolt_count(), g.plates.len()), (3, 1));
    let plate = &g.plates[0].prisms[0];
    let z0 = s.z0();
    // Welded to the column's face and to its base plate.
    let xs = plate.outline.iter().map(|q| q.x).fold(f64::INFINITY, f64::min);
    let zs = plate.outline.iter().map(|q| q.y).fold(f64::INFINITY, f64::min);
    assert!(near(xs, 0.303 / 2.0) && near(zs, z0), "{:?}", plate.outline);
    assert_eq!(g.welds.len(), 2);
    // The brace starts 25 mm clear of both and its bolts are on the plate.
    let b = &model.beams[&brace];
    assert!(b.start_ext.0 > 0.303 / 2.0 + 0.025, "{:?}", b.start_ext);
    let ring: Vec<DVec2> = plate.outline.clone();
    for bolt in &g.bolts {
        let p = bolt.shank.a;
        assert!(cc_geom::polygon::contains(&ring, DVec2::new(p.x, p.z)), "{p}");
        assert!(near(bolt.grip, 0.0095 + 0.0064));
    }
    assert!(closed(&g.plates[0].faces()));
    let (g, _) = s.build(head);
    assert_eq!(g.warning, None);
    let plate = &g.plates[0].prisms[0];
    let high = plate.outline.iter().map(|q| q.y).fold(f64::NEG_INFINITY, f64::max);
    assert!(near(high, z0 + 3.0 - 0.355), "under the beam: {:?}", plate.outline);
}

/// A tube is slotted on its gusset and welded.
#[test]
fn a_tube_is_slotted_on_its_gusset() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 0.1);
    line.end_offset = Some(2.8);
    let brace = s.beam_of(0.1, 0.1, SectionShape::Tube { wall: 0.0063 }, line);
    let id = s.join(brace, MemberEnd::Start, K::Gusset, |p| p.length = 0.2);
    let (g, _) = s.build(id);
    assert_eq!((g.warning, g.bolt_count()), (None, 0));
    assert!(g.plates[0].prisms[0].origin.y.abs() < 1e-9, "in the tube's middle");
    let lap = g.welds.iter().find(|w| w.field).unwrap();
    assert!(near(lap.length, 0.8), "four lines of 200: {}", lap.length);
}

/// A rafter on its column: haunch, stiffeners and rows at both flanges.
#[test]
fn a_portal_corner_has_a_haunch() {
    let mut s = Site::new();
    s.column(W530, (0.0, 0.0), (0.0, 3.2), true);
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(8.0, 0.0), 3.0);
    line.end_offset = Some(3.8);
    let rafter = s.beam_of(W360.1, W360.0, SectionShape::I { web: W360.2, flange: W360.3 }, line);
    let id = s.join(rafter, MemberEnd::Start, K::Knee, |_| {});
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    assert_eq!(sizes(&g, Part::HaunchWeb).len() + sizes(&g, Part::HaunchFlange).len(), 2);
    assert_eq!(sizes(&g, Part::Stiffener).len(), 4);
    assert_eq!(g.bolt_count(), 8);
    // The haunch's flange as it is ordered: 11,6 x 171, as long as its slope.
    let flange = g.plates.iter().find(|p| p.part == Part::HaunchFlange).unwrap();
    let (t, w, l) = flange.sizes();
    assert!(near(t, W360.3) && near(w, W360.1) && !flange.is_shaped(), "{t} x {w}");
    assert!((flange.volume() - t * w * l).abs() < 0.03 * flange.volume(), "{l}");
    // 80 over, 355 of beam along the slope, 250 of haunch, its flange and 80 under.
    let (_, _, high) = g.plates[0].sizes();
    assert!((high - (0.08 + 0.355 * 1.005 + 0.25 + 0.0116 + 0.08)).abs() < 1e-3, "{high}");
    assert!(g.plates.iter().all(|p| p.faces().len() >= 5 && closed(&p.faces())));
}

// ---- what a review found: each case that was drawn wrong ---------------------------

/// U 203 x 17,1, its web on the left of its section.
const U203: (f64, f64, f64, f64) = (0.203, 0.0574, 0.0056, 0.0099);

fn top_of(g: &ConnectionGeom) -> f64 {
    let bolts = g.bolts.iter().map(|b| b.shank.a.z);
    let plates = g.plates.iter().flat_map(|p| p.faces()).flatten().map(|p| p.z);
    bolts.chain(plates).fold(f64::NEG_INFINITY, f64::max)
}

/// A beam as high as its column: nothing over the column, and as many bolts.
#[test]
fn a_joint_at_the_columns_top_stays_on_it() {
    let rigid = |p: &mut ConnectionParams| {
        (p.thickness, p.width, p.gauge, p.pitch) = (0.0315, 0.2, 0.1, 0.04);
        (p.extend_top, p.extend_bottom, p.bolt_diameter, p.stiffener) = (0.08, 0.02, 0.025, 0.0125);
    };
    let mut s = Site::new();
    let c = s.column(H310, (0.0, 0.0), (0.0, 3.0), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::EndPlate, rigid);
    let (g, model) = s.build(id);
    assert_eq!((g.warning, g.bolt_count()), (None, 6));
    assert!(top_of(&g) <= bounds(&model, c).1.z + 1e-6, "{}", top_of(&g));
    assert!(g.short, "without its row over the flange");
    // A sloped rafter goes 8 mm past it: the column is made that much longer.
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(8.0, 0.0), 3.0);
    line.end_offset = Some(3.8);
    let mut s = Site::new();
    let c = s.column(W530, (0.0, 0.0), (0.0, 3.0), true);
    let rafter = s.beam_of(W360.1, W360.0, SectionShape::I { web: W360.2, flange: W360.3 }, line);
    let id = s.join(rafter, MemberEnd::Start, K::Knee, |_| {});
    let (g, model) = s.build(id);
    assert_eq!((g.warning, g.bolt_count()), (None, 8));
    let top = bounds(&model, c).1.z;
    assert!(top > s.z0() + 3.02 && top < s.z0() + 3.05 && top_of(&g) <= top + 1e-6, "{top}");
    // One that ends well under the beam's top holds nothing.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 2.8), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::EndPlate, rigid);
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::TooShort));
}

/// With another storey over it the column goes on: the plate is whole and
/// nothing is made longer into the column above.
#[test]
fn a_joint_goes_past_the_floor_when_the_column_does() {
    let rigid = |p: &mut ConnectionParams| {
        (p.thickness, p.width, p.gauge, p.pitch) = (0.0315, 0.2, 0.1, 0.04);
        (p.extend_top, p.extend_bottom, p.bolt_diameter) = (0.08, 0.02, 0.025);
    };
    for kind in [K::EndPlate, K::FlangePlates] {
        let mut s = Site::new();
        let c = s.column(H310, (0.0, 0.0), (0.0, 3.0), true);
        let up = s.column(H310, (0.0, 0.0), (3.0, 6.0), true);
        let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
        let id = s.join(b, MemberEnd::Start, kind, |p| {
            if kind == K::EndPlate {
                rigid(p)
            }
        });
        let (g, model) = s.build(id);
        assert_eq!((g.warning, g.short, g.raise), (None, false, None), "{kind:?}");
        assert_eq!(g.supports, vec![c, up]);
        assert!(near(bounds(&model, c).1.z, s.z0() + 3.0), "{kind:?}");
        if kind == K::EndPlate {
            assert!(near(g.plates[0].sizes().2, 0.08 + 0.355 + 0.02), "{:?}", g.plates[0].sizes());
        }
    }
    // Another section over it: what goes past the lower one has no place.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 3.0), true);
    s.column(W530, (0.0, 0.0), (3.0, 6.0), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::FlangePlates, |_| {});
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::TooShort));
}

/// Two beams on the two sides of one web, or of one column: the bolts and
/// the stiffeners between them are one set.
#[test]
fn what_two_joints_share_counts_once() {
    let mut s = Site::new();
    s.beam(W530, (0.0, -3.0), (0.0, 3.0));
    let a = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let b = s.beam(W360, (0.0, 0.0), (-5.0, 0.0));
    let one = s.join(a, MemberEnd::Start, K::ClipAngle, |p| p.rows = 3);
    let two = s.join(b, MemberEnd::Start, K::ClipAngle, |p| p.rows = 3);
    let (_, model) = s.build(one);
    let (g, h) = (&model.connections[&one], &model.connections[&two]);
    assert_eq!((g.bolt_count(), h.bolt_count()), (3 + 6, 3));
    // Through both angles and the web between them.
    let through = g.bolts.iter().filter(|b| b.support > 0.0);
    assert!(through.clone().count() == 6 && through.clone().all(|b| near(b.grip, 2.0 * 0.0064 + 0.0102)));
    assert_eq!(h.bolts.len(), 9, "drawn in both");

    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let a = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let b = s.beam((0.355, 0.171, 0.0086, 0.0131), (0.0, 0.0), (-5.0, 0.0));
    let rigid = |t: f64| {
        move |p: &mut ConnectionParams| {
            (p.width, p.gauge, p.pitch, p.extend_top, p.stiffener) = (0.2, 0.1, 0.04, 0.08, t);
        }
    };
    let one = s.join(a, MemberEnd::Start, K::EndPlate, rigid(0.0125));
    let two = s.join(b, MemberEnd::Start, K::EndPlate, rigid(0.016));
    let (_, model) = s.build(one);
    let own: Vec<_> = [one, two]
        .iter()
        .flat_map(|id| model.connections[id].own_plates())
        .filter(|p| p.part == Part::Stiffener)
        .map(|p| p.sizes().0)
        .collect();
    assert_eq!(own, vec![0.016; 4], "the thicker ones, once");
}

#[test]
fn a_channel_takes_its_plate_on_its_back() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 3.0);
    let b = s.beam_of(U203.1, U203.0, SectionShape::Channel { web: U203.2, flange: U203.3 }, line);
    for kind in [K::FinPlate, K::ClipAngle] {
        let id = s.join(b, MemberEnd::Start, kind, |p| {
            (p.rows, p.spacing, p.first, p.edge) = (2, 0.06, 0.07, 0.03);
        });
        let (g, model) = s.build(id);
        assert_eq!(g.warning, None, "{kind:?}");
        // The web is on the section's -x, the beam's right: 2,8 mm from its middle to each face.
        let web = -(U203.1 - U203.2) / 2.0;
        let on_web = g.bolts.iter().find(|b| (b.shank.b - b.shank.a).normalize().y.abs() > 0.99).unwrap();
        let ys = [on_web.shank.a.y, on_web.shank.b.y];
        assert!(ys.iter().any(|y| *y < web) && ys.iter().any(|y| *y > web), "{kind:?} {ys:?}");
        let plate = g.plates[0].blocks[0].center.y;
        assert!((plate - web).abs() < U203.2 / 2.0 + 0.0064 && plate < web, "{plate}");
        assert_eq!(g.plates.len(), 1);
        assert!(!model.connections.is_empty());
        s.doc.edit("off", |e| e.remove_element(id));
    }
    for kind in [K::EndPlate, K::FlangePlates, K::FlangeWelds] {
        let id = s.join(b, MemberEnd::Start, kind, |p| p.gauge = 0.03);
        assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::OneSided), "{kind:?}");
        s.doc.edit("off", |e| e.remove_element(id));
    }
}

#[test]
fn plates_stay_on_the_straight_of_the_webs() {
    // Six rows do not fit in a W 360.
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let tab = |rows: u32| {
        move |p: &mut ConnectionParams| {
            (p.rows, p.first, p.spacing, p.standoff, p.clearance) = (rows, 0.075, 0.075, 0.075, 0.01);
        }
    };
    let id = s.join(b, MemberEnd::Start, K::FinPlate, tab(6));
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::DoesNotFit));
    // A beam 50 mm higher than the one it rests on: its rows go down, clear
    // of its notch and of the other's flange.
    for kind in [K::FinPlate, K::ClipAngle] {
        let mut s = Site::new();
        s.beam(W530, (0.0, -3.0), (0.0, 3.0));
        let line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 3.05);
        let b = s.beam_of(W360.1, W360.0, SectionShape::I { web: W360.2, flange: W360.3 }, line);
        let id = s.join(b, MemberEnd::Start, kind, tab(3));
        let (g, _) = s.build(id);
        assert_eq!(g.warning, None);
        let under = s.z0() + 3.0 - W530.3;
        let high = g.plates.iter().flat_map(|p| p.faces()).flatten().map(|p| p.z).fold(0.0, f64::max);
        assert!(high <= under + 1e-6, "{kind:?}: {high} over {under}");
        assert!(g.bolts.iter().all(|b| b.shank.a.z < s.z0() + 3.05 - g.copes[0].depth), "{kind:?}");
    }
}

/// The two braces of a V, or of a K, on one plate.
#[test]
fn braces_that_meet_share_their_gusset() {
    let tube = SectionShape::Tube { wall: 0.0063 };
    let brace = |s: &mut Site, a: (f64, f64), b: (f64, f64), z: (f64, f64)| {
        let mut line = Beam::new(DVec2::from(a), DVec2::from(b), z.0);
        line.end_offset = Some(z.1);
        s.beam_of(0.1, 0.1, tube, line)
    };
    // A chevron under the middle of a beam.
    let mut s = Site::new();
    for x in [0.0, 6.0] {
        s.column(H310, (x, 0.0), (0.0, 4.0), true);
    }
    s.beam(W360, (0.0, 0.0), (6.0, 0.0));
    let a = brace(&mut s, (0.0, 0.0), (3.0, 0.0), (0.1, 2.8));
    let b = brace(&mut s, (6.0, 0.0), (3.0, 0.0), (0.1, 2.8));
    let one = s.join(a, MemberEnd::End, K::Gusset, |_| {});
    let two = s.join(b, MemberEnd::End, K::Gusset, |_| {});
    let (g, model) = s.build(one);
    let h = &model.connections[&two];
    assert_eq!((g.warning, h.warning), (None, None));
    assert_eq!((g.own_plates().count(), h.own_plates().count()), (1, 0));
    let outline = &g.plates[0].prisms[0].outline;
    let xs = |f: fn(f64, f64) -> f64, i: f64| outline.iter().map(|q| q.x).fold(i, f);
    let (lo, hi) = (xs(f64::min, f64::INFINITY), xs(f64::max, f64::NEG_INFINITY));
    assert!((lo + hi).abs() < 1e-6 && hi - lo > 0.6, "about the node: {lo} {hi}");
    // One weld to the beam, the plate's length there.
    let seam: Vec<f64> =
        [&g, h].iter().flat_map(|g| g.welds.iter().filter(|w| !w.shared && !w.field).map(|w| w.length)).collect();
    assert!(seam.len() == 1 && (seam[0] - (hi - lo)).abs() < 1e-3, "{seam:?} {lo} {hi}");
}

#[test]
fn what_is_not_of_steel_or_not_flat_is_refused() {
    // Round: a wide plate does not lie on it, a shear tab does.
    let mut s = Site::new();
    let data = TypeData::Column {
        section: ColumnSection::Pipe { diameter: 0.3238, wall: 0.0095 },
        material: "Steel".into(),
        profile: None,
        profile_rotation_deg: 0.0,
        profile_mirror: false,
    };
    let round = cc_core::Column {
        position: DVec2::ZERO,
        rotation_deg: 0.0,
        base_offset: 0.0,
        height: 4.0,
        top: WallTop::Unconnected,
        structural: true,
        base_support: Default::default(),
    };
    s.add(data, ElementKind::Column(round));
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    let id = s.join(b, MemberEnd::Start, K::EndPlate, |p| (p.width, p.gauge, p.first) = (0.2, 0.12, 0.075));
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::NotFlat));
    s.doc.edit("off", |e| e.remove_element(id));
    let id = s.join(b, MemberEnd::Start, K::FinPlate, |p| (p.first, p.spacing, p.clearance) = (0.075, 0.075, 0.01));
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    let start = g.plates[0].blocks[0];
    assert!(near(start.center.x - start.size.x / 2.0, 0.1619), "from the pipe's face: {}", start.center.x);
    // Concrete: neither welded nor bolted through.
    let mut s = Site::new();
    let name = s.doc.project.materials.iter().find(|m| m.identity.class == cc_core::MaterialClass::Concrete);
    let concrete = name.expect("the template has concrete").name.clone();
    let data = TypeData::Column {
        section: ColumnSection::Rectangular { width: 0.2, depth: 0.2 },
        material: concrete,
        profile: None,
        profile_rotation_deg: 0.0,
        profile_mirror: false,
    };
    let square = cc_core::Column {
        position: DVec2::ZERO,
        rotation_deg: 0.0,
        base_offset: 0.0,
        height: 4.0,
        top: WallTop::Unconnected,
        structural: true,
        base_support: Default::default(),
    };
    let c = s.add(data, ElementKind::Column(square));
    let b = s.beam(W360, (0.0, 0.0), (5.0, 0.0));
    for (m, end, kind) in [
        (b, MemberEnd::Start, K::EndPlate),
        (b, MemberEnd::Start, K::FlangeWelds),
        (b, MemberEnd::Start, K::FinPlate),
        (c, MemberEnd::Base, K::BasePlate),
    ] {
        let id = s.join(m, end, kind, |_| {});
        assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::NotSteel), "{kind:?}");
        s.doc.edit("off", |e| e.remove_element(id));
    }
}

/// On a sloped beam the plate goes up with its bolts.
#[test]
fn a_shear_tab_follows_a_slope() {
    let mut s = Site::new();
    s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 3.0);
    line.end_offset = Some(5.0);
    let b = s.beam_of(W360.1, W360.0, SectionShape::I { web: W360.2, flange: W360.3 }, line);
    let id = s.join(b, MemberEnd::Start, K::FinPlate, |p| {
        (p.rows, p.first, p.spacing, p.standoff, p.clearance, p.edge) = (3, 0.09, 0.075, 0.075, 0.01, 0.04);
    });
    let (g, _) = s.build(id);
    assert_eq!(g.warning, None);
    let (ring, holes, _) = &g.plates[0].drilled()[0];
    assert_eq!(holes.len(), 3);
    for q in holes {
        let edge = (0..ring.len())
            .map(|i| cc_geom::polygon::closest_on_segment(ring[i], ring[(i + 1) % ring.len()], *q).0.distance(*q))
            .fold(f64::INFINITY, f64::min);
        assert!(edge > 0.036, "{edge}");
    }
}

/// Without a base plate a gusset at a column's foot is welded to the column alone.
#[test]
fn a_gusset_is_welded_to_the_base_plate_only_where_there_is_one() {
    let mut s = Site::new();
    let c = s.column(H310, (0.0, 0.0), (0.0, 4.0), true);
    let mut line = Beam::new(DVec2::ZERO, DVec2::new(5.0, 0.0), 0.1);
    line.end_offset = Some(2.8);
    let brace = s.beam_of(0.076, 0.076, SectionShape::Angle { thickness: 0.0064 }, line);
    let id = s.join(brace, MemberEnd::Start, K::Gusset, |_| {});
    let (g, _) = s.build(id);
    assert_eq!((g.warning, g.welds.len()), (None, 1));
    let foot = g.plates[0].prisms[0].outline.iter().map(|q| q.y).fold(f64::INFINITY, f64::min);
    assert!(foot >= s.z0() - 1e-9, "{foot}");
    // A plate 450 long along the brace: welded as far as it goes.
    s.join(c, MemberEnd::Base, K::BasePlate, |p| (p.length, p.width) = (0.45, 0.35));
    let (g, _) = s.build(id);
    assert_eq!(g.welds.len(), 2);
    assert!(near(g.welds[1].length, 0.225 - 0.303 / 2.0), "{}", g.welds[1].length);
}

#[test]
fn a_heavier_column_does_not_stand_on_a_lighter_one() {
    let mut s = Site::new();
    s.column(H200, (0.0, 0.0), (0.0, 4.0), true);
    let up = s.column((0.216, 0.206, 0.0102, 0.0174), (0.0, 0.0), (4.0, 8.0), true);
    let over = |p: &mut ConnectionParams| (p.extend_top, p.extend_bottom, p.thickness) = (0.02, 0.01, 0.0375);
    let id = s.join(up, MemberEnd::Base, K::ColumnSplice, over);
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::DoesNotMatch));
    // Nor one much smaller.
    let mut s = Site::new();
    s.column((0.608, 0.228, 0.0112, 0.0173), (0.0, 0.0), (0.0, 4.0), true);
    let up = s.column(W360, (0.0, 0.0), (4.0, 8.0), true);
    let id = s.join(up, MemberEnd::Base, K::ColumnSplice, over);
    assert_eq!(s.build(id).0.warning, Some(ConnectionWarning::DoesNotMatch));
}
