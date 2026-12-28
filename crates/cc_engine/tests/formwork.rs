//! Slabs that are not solid, beams against them, and foundations: what they
//! are made of against what a hand adds up.

use cc_core::{ElementId, ElementKind, ViewId};
use cc_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Value {
    s.execute(name, args.clone()).unwrap_or_else(|e| panic!("{name} {args}: {e}"))
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

fn id_of(v: &Value) -> u64 {
    v["id"].as_u64().unwrap_or_else(|| panic!("{v}"))
}

fn near(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v}"))
}

/// The volume its body encloses, face by face.
fn mesh(s: &mut Session, id: u64) -> f64 {
    let g = s.geometry();
    g.solids.iter().filter(|x| x.element == ElementId(id) && !x.secondary).map(|x| x.volume()).sum()
}

fn volume(s: &mut Session, id: u64) -> f64 {
    s.geometry().volume(ElementId(id))
}

fn slab(s: &mut Session, kind: &str, sizes: Value, (w, l): (f64, f64)) -> u64 {
    let t = run(s, "slab_type_create", json!({"kind": kind, "sizes": sizes}))["type"].clone();
    let ring = json!([[0, 0], [w, 0], [w, l], [0, l]]);
    id_of(&run(s, "floor_create", json!({"boundary": ring, "type": t, "structural": true, "offset": 3})))
}

/// P. S. Bastos, "Lajes de Concreto", figure 66: ribs of 8 cm both ways 48 cm
/// apart, 20 + 4 cm: 23,296 cm³ a cell, 10.11 cm of concrete and 3.36 kN/m²
/// with a filler of 6 kN/m³.
#[test]
fn ribs_both_ways_weigh_what_the_book_says() {
    let mut s = Session::default();
    let sizes = json!({"fill": 0.20, "topping": 0.04, "spacing": 0.48, "rib": 0.08, "cross_spacing": 0.48,
        "cross_rib": 0.08, "both": true, "foot_width": 0, "foot_height": 0,
        "filler": {"material": "Bloco", "length": 0, "weight": 6}});
    // Ten rooms each way and a rib at each side: ten whole cells and a rib.
    let id = slab(&mut s, "joists", sizes, (4.88, 4.88));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert_eq!(r["rooms"], 100, "{r}");
    let cell = 0.48 * 0.48 * 0.24 - num(&r["voids"]) / 100.0;
    assert!(near(cell, 0.023_296, 1e-9), "{cell}");
    let (mean, filler) = (cell / 0.2304, 0.24 - cell / 0.2304);
    assert!(near(mean, 0.1011, 1e-4) && near(mean * 25.0 + filler * 6.0, 3.36, 0.005));
    let net = 4.88 * 4.88 * 0.24 - 100.0 * 0.4 * 0.4 * 0.2;
    assert!(near(num(&r["concrete"]), net, 1e-9) && near(volume(&mut s, id), net, 1e-9));
    assert!(near(mesh(&mut s, id), net, 1e-6), "the rooms are open in its body: {}", mesh(&mut s, id));
    assert!(near(num(&r["weight"]), (net * 25.0 + 100.0 * 0.032 * 6.0) / (4.88 * 4.88), 1e-9));
}

/// A panel of 3.0 by 4.2 m between four beams: joists every 42 cm along the
/// 3 m, blocks 30 x 20 between them, and one stiffener for the 2 m of the rule.
#[test]
fn a_panel_of_joists_is_counted_as_by_hand() {
    let mut s = Session::default();
    let sizes = json!({"fill": 0.12, "topping": 0.04, "spacing": 0.42, "rib": 0.12, "cross_spacing": 2.0,
        "cross_rib": 0.10, "bearing": 0.05, "lattice": "TR 8644",
        "filler": {"material": "Lajota", "length": 0.2, "weight": 13}});
    let id = slab(&mut s, "joists", sizes, (3.4, 4.6));
    let types = run(&mut s, "types_list", json!({"category": "beam"}));
    let like = types.as_array().unwrap()[0]["id"].clone();
    let ty = run(&mut s, "type_duplicate", json!({"type": like, "name": "20x50"}))["id"].clone();
    run(&mut s, "type_set", json!({"type": ty, "params": {"width": 0.2, "height": 0.5}}));
    let beam = |s: &mut Session, a: [f64; 2], b: [f64; 2]| {
        id_of(&run(s, "beam_create", json!({"start": a, "end": b, "top_offset": 3, "type": ty})))
    };
    let frame =
        [([0.1, 0.1], [0.1, 4.5]), ([3.3, 0.1], [3.3, 4.5]), ([0.1, 0.1], [3.3, 0.1]), ([0.1, 4.5], [3.3, 4.5])];
    frame.iter().for_each(|(a, b)| {
        beam(&mut s, *a, *b);
    });
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert!(near(num(&r["span"]), 0.0, 1e-6), "along the shorter side: {r}");
    // 10 rows of blocks, 9 joists between them; 1.45 m each side of the stiffener: 7 blocks.
    assert_eq!((r["rooms"].as_u64(), r["blocks"].as_u64()), (Some(20), Some(140)), "{r}");
    assert_eq!(r["joists"], json!([{"length": 3.1, "count": 9}]));
    // The feet, 1 cm wider than the ribs, take a little of them: two sides of each but the outer ones.
    let voids = 20.0 * 0.30 * 0.12 * 1.4 - 36.0 * 0.005 * 0.03 * 1.4;
    assert!(near(num(&r["voids"]), voids, 1e-9));
    assert!(near(num(&r["precast"]), 9.0 * 3.1 * 0.13 * 0.03, 1e-9));
    // Joined to its beams it loses what they take, and the rooms stay.
    let whole = volume(&mut s, id);
    run(&mut s, "slab_join_supports", json!({"floors": [id]}));
    let left = volume(&mut s, id);
    let ring = 3.4 * 4.6 - 3.0 * 4.2;
    assert!(near(whole - left, ring * 0.16, 1e-6), "{whole} {left}");
    assert!(near(mesh(&mut s, id), left, 1e-6));
    // Turned, they run the long way.
    run(&mut s, "slab_span_set", json!({"floors": [id], "turn": true}));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert_eq!(r["joists"][0]["length"], 4.3, "{r}");
    // Its plan has the way they run, the section and the lists.
    let v = id_of(&run(&mut s, "view_create", json!({"kind": "slab_plan"})));
    let d = s.drawing(ViewId(v)).unwrap();
    let texts: Vec<String> = d
        .prims
        .iter()
        .filter_map(|p| match p {
            cc_views::Prim::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for want in ["TR 8644", "1:20", "Lajota", "h = 16 cm", "300", "120"] {
        assert!(texts.iter().any(|t| t.contains(want)), "{want}: {texts:?}");
    }
}

#[test]
fn panels_cores_and_decks_take_their_rooms_out() {
    let mut s = Session::default();
    // Three panels of 1.25 m and what is left; solid, 4 + 8 cm.
    let sizes = json!({"base": 0.04, "fill": 0, "topping": 0.08, "module": 1.25});
    let id = slab(&mut s, "panels", sizes, (3.0, 4.5));
    let list = run(&mut s, "slab_list", json!({}));
    let r = &list["slabs"][0];
    assert_eq!(r["panels"], json!([{"length": 3.0, "count": 4}]));
    assert!(near(num(&r["precast"]), 3.0 * 4.5 * 0.04, 1e-9) && near(volume(&mut s, id), 3.0 * 4.5 * 0.12, 1e-9));
    // Cores of 15 cm, 19 apart: six in a panel of 1.25 m.
    let mut s = Session::default();
    let id = slab(&mut s, "hollow_core", json!({}), (6.0, 1.25));
    run(&mut s, "slab_span_set", json!({"floors": [id], "angle": 0}));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert_eq!(r["rooms"], 6);
    assert!(near(num(&r["voids"]), 6.0 * 6.0 * std::f64::consts::PI * 0.075 * 0.075, 1e-9), "{r}");
    assert!(near(volume(&mut s, id), 6.0 * 1.25 * 0.225 - num(&r["voids"]), 1e-9));
    assert!(near(mesh(&mut s, id), volume(&mut s, id), 1e-6), "twelve sides hold what the circle does");
    // A deck's ribs: trapezes all along, 7.5 cm high.
    let mut s = Session::default();
    let id = slab(&mut s, "steel_deck", json!({}), (3.0, 2.74));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    let room = 0.075 * ((0.274 - 0.119) + (0.274 - 0.155)) / 2.0;
    let runs = num(&r["voids"]) / room;
    assert!(near(runs, num(&r["rooms"]) * 2.74, 1e-6) || near(runs, num(&r["rooms"]) * 3.0, 1e-6), "{r}");
    assert!(near(mesh(&mut s, id), volume(&mut s, id), 1e-6) && near(num(&r["deck"]), 8.22, 1e-9));
    // Forms lean on their four sides: a prismatoid each.
    let mut s = Session::default();
    let id = slab(&mut s, "waffle", json!({}), (4.0, 4.0));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    let (low, high) = (0.8 - 0.125, 0.8 - 0.17);
    let form = 0.2 / 6.0 * (low * low + (low + high) * (low + high) + high * high);
    assert_eq!(r["rooms"], 25, "{r}");
    assert!(near(num(&r["voids"]), 25.0 * form, 1e-9), "{r}");
    assert!(near(mesh(&mut s, id), volume(&mut s, id), 1e-6), "{} {}", mesh(&mut s, id), volume(&mut s, id));
    let text = cc_ifc::export(s.project(), &Default::default());
    assert!(text.contains("IFCFACETEDBREP"), "its ribs are in the file");
    // What makes no slab is refused, and a depth changed carries its layer along.
    assert!(s.execute("slab_type_create", json!({"kind": "waffle", "sizes": {"rib": 0.9}})).is_err());
    assert!(s.execute("slab_type_create", json!({"kind": "waffle", "sizes": {"ribs": 0.1}})).is_err());
    let ty = s.project().element(ElementId(id)).unwrap().type_id.0;
    run(&mut s, "type_set", json!({"type": ty, "params": {"system": {"fill": 0.3}}}));
    assert!(near(s.project().element_type(cc_core::ElementTypeId(ty)).unwrap().thickness(), 0.35, 1e-9));
    assert_eq!(run(&mut s, "slab_list", json!({}))["slabs"].as_array().unwrap().len(), 1);
}

/// Round a column the slab is solid, and an opening has no forms over it.
#[test]
fn rooms_keep_off_columns_and_openings() {
    let mut s = Session::default();
    let sizes = json!({"solid_column": 0.5});
    let id = slab(&mut s, "waffle", sizes, (8.0, 8.0));
    let before = run(&mut s, "slab_list", json!({}))["slabs"][0]["rooms"].as_u64().unwrap();
    run(&mut s, "column_create", json!({"position": [4, 4], "height": 3.2}));
    let after = run(&mut s, "slab_list", json!({}))["slabs"][0]["rooms"].as_u64().unwrap();
    assert!(after < before && after >= before - 9, "{before} {after}");
    run(&mut s, "element_set", json!({"id": id, "params": {"openings": [[[1, 1], [2, 1], [2, 2], [1, 2]]]}}));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert!(r["rooms"].as_u64().unwrap() < after);
    let g = s.geometry();
    let rooms = &g.slab_ribs[&ElementId(id)].voids;
    let clear = |v: &cc_geom::slab_ribs::Void| {
        let at = (v.a + v.b) / 2.0;
        (at - glam::DVec2::new(4.0, 4.0)).abs().max_element() > 0.5 + 0.3
            && !(at.x > 0.7 && at.x < 2.3 && at.y > 0.7 && at.y < 2.3)
    };
    assert!(rooms.iter().all(clear));
}

#[test]
fn a_slab_slopes_through_three_points() {
    let mut s = Session::default();
    let ring = json!([[0, 0], [5, 0], [5, 4], [0, 4]]);
    let id = id_of(&run(&mut s, "floor_create", json!({"boundary": ring, "offset": 1})));
    let r = run(&mut s, "floor_slope_set", json!({"id": id, "points": [[5, 0, 1.5], [0, 4, 1.0], [0, 0, 1.0]]}));
    assert!(near(num(&r["percent"]), 10.0, 1e-9), "{r}");
    let top = |s: &Session, x: f64, y: f64| match &s.project().element(ElementId(id)).unwrap().kind {
        ElementKind::Floor(f) => f.height_offset + f.rise(glam::DVec2::new(x, y)),
        _ => panic!(),
    };
    assert!(near(top(&s, 5.0, 4.0), 1.5, 1e-9) && near(top(&s, 0.0, 2.0), 1.0, 1e-9));
    run(&mut s, "floor_slope_set", json!({"id": id, "low": [0, 0], "high": [0, 4], "rise": 0.5}));
    assert!(near(top(&s, 5.0, 4.0), 1.5 + 0.0, 1e-9) && near(top(&s, 5.0, 0.0), 1.0, 1e-9), "{}", top(&s, 5.0, 4.0));
    run(&mut s, "floor_slope_set", json!({"id": id}));
    assert!(near(top(&s, 5.0, 4.0), 1.0, 1e-9));
    let line = json!({"id": id, "points": [[0, 0, 0], [1, 0, 0], [2, 0, 1]]});
    assert!(s.execute("floor_slope_set", line).is_err());
}

#[test]
fn beams_go_over_in_and_under_their_slab() {
    let mut s = Session::default();
    let ring = json!([[0, 0], [5, 0], [5, 4], [0, 4]]);
    let floor = id_of(&run(&mut s, "floor_create", json!({"boundary": ring, "offset": 3})));
    let beam = id_of(&run(&mut s, "beam_create", json!({"start": [0, 0.1], "end": [5, 0.1], "top_offset": 3})));
    let z = |s: &mut Session| s.geometry().beams[&ElementId(beam)].z_bounds();
    let layers = |s: &Session| {
        let e = s.project().element(ElementId(floor)).unwrap();
        s.project().element_type(e.type_id).unwrap().layers().to_vec()
    };
    let (screed, deep) = (layers(&s)[0].thickness, layers(&s)[1].thickness);
    let (low, high) = z(&mut s);
    let depth = high - low;
    let level = s.project().levels[0].elevation;
    run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "inverted"}));
    let (low, high) = z(&mut s);
    assert!(near(low, level + 3.0 - screed - deep, 1e-9) && near(high - low, depth, 1e-9));
    run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "flush"}));
    let (low, high) = z(&mut s);
    assert!(near(high, level + 3.0 - screed, 1e-9) && near(high - low, deep, 1e-9));
    let types = s.project().types.len();
    run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "under"}));
    run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "flush"}));
    assert_eq!(s.project().types.len(), types, "one type for each depth");
    let far = id_of(&run(&mut s, "beam_create", json!({"start": [20, 0], "end": [25, 0]})));
    let r = run(&mut s, "beams_fit_slab", json!({"beams": [far], "place": "under"}));
    assert_eq!(ids(&r["no_slab"]), vec![far]);
}

/// 20 cm wide and 40 deep over 6 m: haunches of 1 m down to 70, and a cantilever from 60 to 30.
#[test]
fn a_beam_changes_of_depth() {
    let mut s = Session::default();
    let beam = id_of(&run(&mut s, "beam_create", json!({"start": [0, 0], "end": [6, 0], "top_offset": 3})));
    let plain = volume(&mut s, beam);
    let (width, depth) = match s.project().types_of(cc_core::Category::Beam).next().unwrap().data {
        cc_core::TypeData::Beam { width, height, .. } => (width, height),
        _ => panic!(),
    };
    assert!(near(plain, 6.0 * width * depth, 1e-9));
    let set = json!({"beams": [beam], "start": depth + 0.3, "end": depth + 0.3, "start_run": 1, "end_run": 1});
    run(&mut s, "beam_depths_set", set);
    let more = 2.0 * width * 0.3 / 2.0;
    assert!(near(volume(&mut s, beam), plain + more, 1e-9) && near(mesh(&mut s, beam), plain + more, 1e-9));
    let g = s.geometry().beams[&ElementId(beam)].clone();
    assert!(near(g.z_bounds().1 - g.z_bounds().0, depth + 0.3, 1e-9));
    run(&mut s, "beam_depths_set", json!({"beams": [beam], "start": 0.6, "end": 0.3}));
    assert!(near(volume(&mut s, beam), 6.0 * width * 0.45, 1e-9) && near(mesh(&mut s, beam), 6.0 * width * 0.45, 1e-9));
    assert!(s.execute("beam_depths_set", json!({"beams": [beam], "start": 0.6, "start_run": 7})).is_err());
    run(&mut s, "beam_depths_set", json!({"beams": [beam]}));
    assert!(near(volume(&mut s, beam), plain, 1e-9));
}

/// Five, six and seven piles, by figures 21, 24, 28 and 30 of P. S. Bastos, "Blocos de Fundação".
#[test]
fn caps_of_five_to_seven_piles() {
    let e = 0.9;
    let around = |n: f64| {
        // A regular polygon whose sides are 40 cm off those through the piles.
        let apothem = e / 2.0 / (std::f64::consts::PI / n).tan() + 0.4;
        n * apothem * apothem * (std::f64::consts::PI / n).tan()
    };
    let square = (e * 2f64.sqrt() + 0.8) * (e * 2f64.sqrt() + 0.8);
    for (layout, piles, area) in [
        ("quincunx", 5, square),
        ("pentagon", 5, around(5.0)),
        ("pentagon_center", 6, around(5.0)),
        ("hexagon", 6, around(6.0)),
        ("hexagon_center", 7, around(6.0)),
        ("grid", 6, 2.6 * 1.7),
    ] {
        let mut s = Session::default();
        run(&mut s, "pile_type_create", json!({"diameter": 0.3}));
        let sizes = json!({"layout": layout, "spacing": e, "edge_distance": 0.4, "thickness": 0.8});
        let ty = run(&mut s, "pile_cap_type_create", sizes)["id"].clone();
        let cap = id_of(&run(&mut s, "pile_cap_create", json!({"position": [2, 3], "type": ty})));
        let own = run(&mut s, "element_get", json!({"id": cap}))["derived"].clone();
        assert_eq!(own["pile_count"], piles, "{layout}");
        assert!(near(volume(&mut s, cap), area * 0.8, 1e-9), "{layout}: {} {}", volume(&mut s, cap), area * 0.8);
        // No two piles nearer than they should be, and all of them inside.
        let at: Vec<[f64; 2]> = serde_json::from_value(own["pile_positions"].clone()).unwrap();
        let gap = |a: &[f64; 2], b: &[f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let least = at.iter().enumerate().flat_map(|(i, a)| at[i + 1..].iter().map(move |b| gap(a, b)));
        let least = least.fold(f64::INFINITY, f64::min);
        let want = if layout == "pentagon_center" { 0.8507 * e } else { e };
        assert!(near(least, want, 1e-3), "{layout}: {least}");
        // Bars over every pile, a mesh between them, and the cap comes back from a file.
        let bars = run(&mut s, "pile_cap_rebar_create", json!({"caps": [cap]}));
        let first = ElementId(ids(&bars["created"])[0]);
        let count = s.geometry().rebar[&first].bars.len();
        assert!(count > 4 * 4 + 6, "{layout}: {count}");
        let list = run(&mut s, "foundation_list", json!({}));
        assert_eq!(list["foundations"].as_array().unwrap().len(), 1 + piles, "{layout}");
    }
}

/// A shaft of 80 cm on a base of 1.60: its foot 20 cm high and its sides at 60 degrees (NBR 6122, 8.2.3.6.1).
#[test]
fn a_caisson_has_its_base() {
    let mut s = Session::default();
    let ty = run(&mut s, "pile_type_create", json!({"kind": "caisson", "diameter": 0.8, "bell": 1.6}))["id"].clone();
    let id = id_of(&run(&mut s, "pile_create", json!({"position": [0, 0], "type": ty, "length": 8})));
    let lean = 0.4 * 3f64.sqrt();
    let pi = std::f64::consts::PI;
    let want = pi * (0.64 * 0.2 + lean / 3.0 * (0.64 + 0.32 + 0.16) + 0.16 * (8.0 - 0.2 - lean));
    assert!(near(volume(&mut s, id), want, 1e-9), "{} {want}", volume(&mut s, id));
    let bad = json!({"kind": "caisson", "side": 0.8, "bell": 1.6});
    assert!(s.execute("pile_type_create", bad).is_err());
}

#[test]
fn a_footing_under_two_columns() {
    let mut s = Session::default();
    let columns: Vec<u64> =
        [1.0, 4.0].iter().map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 2]})))).collect();
    let ring = |s: &Session, id: u64| {
        let e = s.project().element(ElementId(id)).unwrap();
        let ElementKind::Column(c) = &e.kind else { panic!() };
        let ty = s.project().element_type(e.type_id).unwrap();
        cc_geom::column_outline(s.project(), &ty.data, c.position, c.rotation_deg)
    };
    let half = ring(&s, columns[0]).iter().map(|p| p.x - 1.0).fold(0.0, f64::max);
    run(&mut s, "footings_under_columns", json!({"columns": columns}));
    let r = run(&mut s, "combined_footing_create", json!({"columns": columns, "margin": 0.5, "thickness": 0.6}));
    assert_eq!(ids(&r["removed"]).len(), 2, "the pads that were there go away");
    let long = ((3.0 + 2.0 * half + 1.0) / 0.05 - 1e-6).ceil() * 0.05;
    let wide = ((2.0 * half + 1.0) / 0.05 - 1e-6).ceil() * 0.05;
    assert!(near(num(&r["length"]), long, 1e-9) && near(num(&r["width"]), wide, 1e-9), "{r}");
    let id = id_of(&r);
    assert!(near(volume(&mut s, id), long * wide * 0.6, 1e-9));
    let g = s.geometry().foundations[&ElementId(id)].clone();
    let center = g.footprint.iter().sum::<glam::DVec2>() / 4.0;
    assert!(center.distance(glam::DVec2::new(2.5, 2.0)) < 1e-9, "{center}");
    let across = g.footprint.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 2.0;
    assert!(near(across, wide / 2.0, 1e-9), "long along the columns");
    // With a beam over it: 40 cm wide and 50 high.
    let beam = json!({"columns": columns, "margin": 0.5, "thickness": 0.4, "beam": [0.4, 0.5]});
    let r = run(&mut s, "combined_footing_create", beam);
    assert!(near(volume(&mut s, id_of(&r)), long * (wide * 0.4 + 0.4 * 0.5), 1e-9), "{r}");
    assert!(s.execute("combined_footing_create", json!({"columns": [columns[0]]})).is_err());
}

/// P. S. Bastos, "Sapatas de Fundação", figure 1.119: the pad starts at the
/// boundary, 2.5 cm past the column, and the beam goes to the inner column.
#[test]
fn a_footing_at_the_boundary_has_its_strap_beam() {
    let mut s = Session::default();
    let columns: Vec<u64> =
        [0.2, 5.0].iter().map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 1]})))).collect();
    let args = json!({"column": columns[0], "to": columns[1], "width": 1.2, "length": 2.0, "thickness": 0.6,
        "beam_width": 0.3, "beam_end": 0.4});
    let r = run(&mut s, "strap_footing_create", args);
    let pad = r["pad"].as_u64().unwrap();
    let g = s.geometry().foundations[&ElementId(pad)].clone();
    let reach = |f: fn(&glam::DVec2) -> f64| {
        let all: Vec<f64> = g.footprint.iter().map(f).collect();
        (all.iter().copied().fold(f64::INFINITY, f64::min), all.iter().copied().fold(f64::NEG_INFINITY, f64::max))
    };
    let e = s.project().element(ElementId(columns[0])).unwrap().clone();
    let ElementKind::Column(c) = &e.kind else { panic!() };
    let ty = s.project().element_type(e.type_id).unwrap();
    let face = cc_geom::column_outline(s.project(), &ty.data, c.position, c.rotation_deg);
    let face = face.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let (x, y) = (reach(|p| p.x), reach(|p| p.y));
    assert!(near(x.0, face - 0.025, 1e-9) && near(x.1 - x.0, 1.2, 1e-9), "{x:?}");
    assert!(near(y.1 - y.0, 2.0, 1e-9) && near(y.0 + y.1, 2.0, 1e-9), "on the beam's line: {y:?}");
    // The beam is what is between the two pads: its concrete counts once.
    let beam = r["beam"].as_u64().unwrap();
    let inner = s.geometry().foundations[&ElementId(r["inner"].as_u64().unwrap())].clone();
    let from = inner.footprint.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let (long, at) = (5.0 - face, |x: f64| 0.6 - 0.2 * (x - face) / (5.0 - face));
    assert!(long > 4.0);
    let want = 0.3 * (from - x.1) * (at(from) + at(x.1)) / 2.0;
    assert!(near(volume(&mut s, beam), want, 1e-6), "{} {want}", volume(&mut s, beam));
    let v = id_of(&run(&mut s, "view_create", json!({"kind": "foundation_plan"})));
    assert!(s.drawing(ViewId(v)).unwrap().prims.len() > 40);
    assert!(s.doc.undo() && s.doc.undo());
    assert!(s.project().element(ElementId(pad)).is_none(), "in one step");
}

/// Two joists side by side: twice the pieces and twice their concrete.
#[test]
fn twin_joists_count_twice() {
    let precast = |twin: bool| {
        let mut s = Session::default();
        let sizes = json!({"spacing": 0.55, "rib": 0.24, "twin": twin, "bearing": 0.05});
        slab(&mut s, "joists", sizes, (3.4, 4.6));
        let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
        (r["joists"][0]["count"].as_u64().unwrap(), num(&r["precast"]))
    };
    let (one, two) = (precast(false), precast(true));
    assert_eq!(two.0, 2 * one.0);
    assert!(near(two.1, 2.0 * one.1, 1e-9) && one.1 > 0.0, "{one:?} {two:?}");
}

/// The sides of an eccentric pad are given from the column's faces, and the
/// flat of a tapered one stays round the column, mirrored too.
#[test]
fn an_eccentric_footing_goes_its_own_way_past_each_face() {
    let mut s = Session::default();
    let column = id_of(&run(&mut s, "column_create", json!({"position": [3, 2]})));
    let face = {
        let e = s.project().element(ElementId(column)).unwrap().clone();
        let ElementKind::Column(c) = &e.kind else { panic!() };
        let ty = s.project().element_type(e.type_id).unwrap();
        let ring = cc_geom::column_outline(s.project(), &ty.data, c.position, c.rotation_deg);
        ring.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.x), a.1.max(p.x)))
    };
    let wide = face.1 - face.0;
    let flat = json!({"columns": [column], "past": [0.025, 0.9, 0.5, 0.5], "thickness": 0.6});
    let r = run(&mut s, "eccentric_footing_create", flat.clone());
    let pad = ElementId(r["created"][0].as_u64().unwrap());
    let g = s.geometry().foundations[&pad].clone();
    let x = |f: &[glam::DVec2]| f.iter().fold((9e9, -9e9), |a: (f64, f64), p| (a.0.min(p.x), a.1.max(p.x)));
    let got = x(&g.footprint);
    assert!(near(got.0, face.0 - 0.025, 1e-9) && near(got.1, face.1 + 0.9, 1e-9), "{got:?}");
    // Again with a sloped top: the first goes away, though its middle is elsewhere.
    let mut sloped = flat;
    sloped["edge"] = json!(0.25);
    let r = run(&mut s, "eccentric_footing_create", sloped);
    assert_eq!(r["removed"], json!([pad.0]));
    let pad = r["created"][0].as_u64().unwrap();
    let g = s.geometry().foundations[&ElementId(pad)].clone();
    let top = x(&g.taper.as_ref().unwrap().outline);
    assert!(near(top.0, face.0 - 0.025, 1e-9) && near(top.1, face.1 + 0.03, 1e-9), "{top:?}");
    // The prismatoid, by hand: its mean section is that of its mean sides.
    let tall = g.footprint.iter().fold((9e9, -9e9), |a: (f64, f64), p| (a.0.min(p.y), a.1.max(p.y)));
    let (w, l) = (wide + 0.925, tall.1 - tall.0);
    let (tw, tl) = (wide + 0.055, l - 1.0 + 0.06);
    let want = w * l * 0.25 + 0.35 / 6.0 * (w * l + (w + tw) * (l + tl) + tw * tl);
    assert!(near(volume(&mut s, pad), want, 1e-6), "{} {want}", volume(&mut s, pad));
    run(&mut s, "elements_mirror", json!({"ids": [pad], "axis": [[0, 0], [0, 1]], "copy": false}));
    let g = s.geometry().foundations[&ElementId(pad)].clone();
    let (all, top) = (x(&g.footprint), x(&g.taper.as_ref().unwrap().outline));
    assert!(near(all.1, -face.0 + 0.025, 1e-6) && near(top.1, all.1, 1e-6), "{all:?} {top:?}");
}

/// At the corner of a lot the pad starts at both boundaries, 2.5 cm past
/// the column, and a beam goes to the inner column of each side.
#[test]
fn a_footing_at_a_corner_has_two_strap_beams() {
    let mut s = Session::default();
    let columns: Vec<u64> = [[0.2, 0.2], [5.0, 0.2], [0.2, 4.0]]
        .iter()
        .map(|p| id_of(&run(&mut s, "column_create", json!({"position": p}))))
        .collect();
    let args = json!({"column": columns[0], "to": columns[1], "also": columns[2], "width": 1.6, "length": 1.4,
        "thickness": 0.6, "beam_width": 0.3});
    let r = run(&mut s, "strap_footing_create", args);
    let pad = r["pad"].as_u64().unwrap();
    let e = s.project().element(ElementId(columns[0])).unwrap().clone();
    let ElementKind::Column(c) = &e.kind else { panic!() };
    let ty = s.project().element_type(e.type_id).unwrap();
    let ring = cc_geom::column_outline(s.project(), &ty.data, c.position, c.rotation_deg);
    let low = |f: &[glam::DVec2]| f.iter().fold(glam::DVec2::INFINITY, |a, p| a.min(*p));
    let high = |f: &[glam::DVec2]| f.iter().fold(glam::DVec2::NEG_INFINITY, |a, p| a.max(*p));
    let g = s.geometry().foundations[&ElementId(pad)].clone();
    let corner = low(&ring) - glam::DVec2::splat(0.025);
    assert!(low(&g.footprint).distance(corner) < 1e-9, "{:?} {corner:?}", low(&g.footprint));
    assert!((high(&g.footprint) - corner).distance(glam::DVec2::new(1.6, 1.4)) < 1e-9);
    assert_eq!((r["beams"].as_array().unwrap().len(), r["inners"].as_array().unwrap().len()), (2, 2));
    // Each beam is what is between its two pads.
    let inner = |s: &mut Session, i: usize| {
        let id = r["inners"][i].as_u64().unwrap();
        low(&s.geometry().foundations[&ElementId(id)].footprint)
    };
    let (a, b) = (inner(&mut s, 0), inner(&mut s, 1));
    let long = [a.x - high(&g.footprint).x, b.y - high(&g.footprint).y];
    for (i, long) in long.into_iter().enumerate() {
        let beam = r["beams"][i].as_u64().unwrap();
        assert!(near(volume(&mut s, beam), long * 0.3 * 0.6, 1e-6), "{i}: {} {long}", volume(&mut s, beam));
    }
    // Wider than the column, a beam stays within the boundary it runs along.
    let across = |s: &mut Session, i: usize| {
        let id = ElementId(r["beams"][i].as_u64().unwrap());
        let all: Vec<glam::DVec2> = s
            .geometry()
            .solids_of(id)
            .flat_map(|b| b.faces.iter().flat_map(|f| &f.verts))
            .map(|p| p.truncate())
            .collect();
        low(&all)
    };
    assert!(near(across(&mut s, 0).y, corner.y, 1e-9) && near(across(&mut s, 1).x, corner.x, 1e-9));
    // Two columns on one line make no corner.
    let more = id_of(&run(&mut s, "column_create", json!({"position": [9, 0.2]})));
    let bad = json!({"column": columns[0], "to": columns[1], "also": more});
    assert!(s.execute("strap_footing_create", bad).is_err());
}

/// P. S. Bastos, "Sapatas de Fundação", 1.12.3: S = (B1 + B2) A / 2.
#[test]
fn a_combined_footing_is_a_trapezoid_for_unlike_loads() {
    let mut s = Session::default();
    let columns: Vec<u64> =
        [0.0, 4.0].iter().map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 0]})))).collect();
    let args = json!({"columns": columns, "width": 1.2, "end_width": 2.4, "length": 5.0, "thickness": 0.6});
    let r = run(&mut s, "combined_footing_create", args);
    let g = s.geometry().foundations[&ElementId(id_of(&r))].clone();
    let side = |x: f64| {
        let ys: Vec<f64> = g.footprint.iter().filter(|p| near(p.x, x, 1e-9)).map(|p| p.y).collect();
        ys.iter().copied().fold(f64::NEG_INFINITY, f64::max) - ys.iter().copied().fold(f64::INFINITY, f64::min)
    };
    assert!(near(side(-0.5), 1.2, 1e-9) && near(side(4.5), 2.4, 1e-9), "{:?}", g.footprint);
    assert!(near(volume(&mut s, id_of(&r)), (1.2 + 2.4) * 5.0 / 2.0 * 0.6, 1e-9));
    let beam = json!({"columns": columns, "end_width": 2.4, "beam": [0.4, 0.5]});
    assert!(s.execute("combined_footing_create", beam).is_err());
    let thin = json!({"columns": columns, "width": 1.2, "end_width": 0.1, "length": 5.0});
    assert!(s.execute("combined_footing_create", thin).is_err());
}

#[test]
fn a_pad_type_is_made_once() {
    let mut s = Session::default();
    let args = json!({"width": 1.6, "length": 2.0, "thickness": 0.6, "edge": 0.2, "top_width": 0.4, "top_length": 0.6});
    let a = run(&mut s, "footing_type_create", args.clone());
    assert_eq!(a, run(&mut s, "footing_type_create", args));
    assert!(s.execute("footing_type_create", json!({"width": 1, "length": 1, "thickness": 0.3, "edge": 0.4})).is_err());
}

// ---- What the review of 28/12/2026 found ------------------------------------------

fn kinds(s: &mut Session) -> Vec<String> {
    let list = run(s, "foundation_list", json!({}));
    let mut out: Vec<String> =
        list["foundations"].as_array().unwrap().iter().map(|f| f["kind"].as_str().unwrap().to_string()).collect();
    out.sort();
    out
}

fn beams_there(s: &Session) -> usize {
    s.project().elements_of(cc_core::Category::Beam).count()
}

/// A footing goes away only with all the columns on it, whatever their level.
#[test]
fn a_footing_of_a_column_of_another_level_stays() {
    let mut s = Session::default();
    let a = id_of(&run(&mut s, "column_create", json!({"position": [0, 0], "height": 3})));
    let low = id_of(&run(&mut s, "level_create", json!({"name": "Low", "elevation": -1})));
    let b = id_of(&run(&mut s, "column_create", json!({"position": [3, 0], "level": low, "height": 3})));
    run(&mut s, "element_set", json!({"id": b, "params": {"base_offset": 1}}));
    let both = id_of(&run(&mut s, "combined_footing_create", json!({"columns": [a, b]})));
    let past = json!({"columns": [a], "past": [0.025, 0.4, 0.4, 0.4]});
    let r = run(&mut s, "eccentric_footing_create", past);
    assert_eq!(r["removed"], json!([]), "the other column stands on it");
    assert!(s.project().element(ElementId(both)).is_some());
}

/// Made again, a footing takes the place of the one there with its strap
/// beams, and the beam that comes to it stays.
#[test]
fn a_footing_made_again_leaves_nothing_under_it() {
    let mut s = Session::default();
    let c: Vec<u64> = [[0.2, 0.2], [5.0, 0.2], [0.2, 4.0]]
        .iter()
        .map(|p| id_of(&run(&mut s, "column_create", json!({"position": p, "height": 3}))))
        .collect();
    let args = |w: f64| json!({"column": c[0], "to": c[1], "also": c[2], "width": w, "length": 1.4});
    run(&mut s, "strap_footing_create", args(1.4));
    let first = (kinds(&mut s), beams_there(&s));
    assert_eq!(first, (vec!["pad".to_string(); 3], 2));
    run(&mut s, "strap_footing_create", args(1.8));
    assert_eq!((kinds(&mut s), beams_there(&s)), first);
    // Under an inner column: its beam stays, joined to the new pad.
    let past = json!({"columns": [c[1]], "past": [0.5, 0.5, 0.5, 0.5]});
    let r = run(&mut s, "eccentric_footing_create", past);
    let pad = ElementId(r["created"][0].as_u64().unwrap());
    assert_eq!((kinds(&mut s), beams_there(&s)), first);
    assert_eq!(s.project().joined_with(pad).count(), 1);
    // A trapezoid, then a strip with its beam, then a pad each: one at a time.
    let pair = [c[0], c[1]];
    run(&mut s, "combined_footing_create", json!({"columns": pair, "width": 1.2, "end_width": 2.0}));
    assert_eq!((kinds(&mut s), beams_there(&s)), (vec!["pad".into(), "slab".into()], 0));
    run(&mut s, "combined_footing_create", json!({"columns": pair, "beam": [0.4, 0.5]}));
    assert_eq!(kinds(&mut s), ["pad", "strip"]);
    run(&mut s, "eccentric_footing_create", json!({"columns": pair, "past": [0.5, 0.5, 0.5, 0.5]}));
    assert_eq!(kinds(&mut s), ["pad"; 3]);
    // And what carries a column is seen wherever its middle is.
    run(&mut s, "eccentric_footing_create", json!({"columns": pair, "past": [0.0, 0.9, 0.5, 0.5]}));
    let r = run(&mut s, "footings_under_columns", json!({"columns": c}));
    assert_eq!((r["created"].as_array().unwrap().len(), r["skipped"].as_u64()), (0, Some(3)), "{r}");
}

/// A beam that starts on the very boundary goes with its footing, on any side.
#[test]
fn a_strap_beam_goes_with_its_footing_on_every_side() {
    for (at, to) in [([0, 0], [5, 0]), ([5, 0], [0, 0]), ([0, 0], [0, 5]), ([0, 5], [0, 0])] {
        let mut s = Session::default();
        let c = [at, to].map(|p| id_of(&run(&mut s, "column_create", json!({"position": p, "height": 3}))));
        for w in [1.0, 1.4] {
            run(&mut s, "strap_footing_create", json!({"column": c[0], "to": c[1], "gap": 0, "width": w}));
        }
        assert_eq!((kinds(&mut s).len(), beams_there(&s)), (2, 1), "{at:?}");
    }
}

/// The beam of a corner stands off its columns' axis, and is still theirs.
#[test]
fn a_beam_off_the_axis_joins_the_new_footing() {
    let mut s = Session::default();
    let c = [[0, 0], [5, 0], [0, 5]].map(|p| id_of(&run(&mut s, "column_create", json!({"position": p, "height": 3}))));
    let args = json!({"column": c[0], "to": c[1], "also": c[2], "width": 1.4, "length": 1.4, "beam_width": 0.4});
    run(&mut s, "strap_footing_create", args);
    let past = json!({"columns": [c[1], c[2]], "past": [0.5, 0.5, 0.5, 0.5]});
    let r = run(&mut s, "eccentric_footing_create", past);
    for id in r["created"].as_array().unwrap() {
        assert_eq!(s.project().joined_with(ElementId(id.as_u64().unwrap())).count(), 1, "{r}");
    }
}

/// A grade beam from column to column carries none of them.
#[test]
fn a_grade_beam_is_no_footing_of_the_columns() {
    let mut s = Session::default();
    let c = [[0, 0], [5, 0]].map(|p| id_of(&run(&mut s, "column_create", json!({"position": p, "height": 3}))));
    run(&mut s, "strip_footing_create", json!({"start": [0, 0], "end": [5, 0]}));
    let r = run(&mut s, "strap_footing_create", json!({"column": c[0], "to": c[1]}));
    assert!(r["inner"].is_u64(), "{r}");
    assert_eq!(kinds(&mut s), ["pad", "pad", "strip"]);
}

/// The strap beam comes to what is under the inner column, and is cut by it.
#[test]
fn a_strap_beam_comes_to_the_footing_there_is() {
    for cap in [false, true] {
        let mut s = Session::default();
        let c: Vec<u64> = [0.2, 5.0]
            .iter()
            .map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 0], "height": 3}))))
            .collect();
        let kind = if cap {
            run(&mut s, "pile_caps_under_columns", json!({"columns": [c[1]]}))["created"][0].clone()
        } else {
            let t = run(&mut s, "footing_type_create", json!({"width": 1.2, "length": 1.2, "thickness": 0.4}));
            let args = json!({"columns": [c[1]], "type": t["type"]});
            run(&mut s, "footings_under_columns", args)["created"][0].clone()
        };
        let there = ElementId(kind.as_u64().unwrap());
        let r = run(&mut s, "strap_footing_create", json!({"column": c[0], "to": c[1], "beam_width": 0.3}));
        assert!(r["inner"].is_null(), "{r}");
        let beam = ElementId(r["beam"].as_u64().unwrap());
        assert!(s.project().joined_with(beam).any(|id| id == there));
        if !cap {
            // Under the pad of 40 cm the beam of 60 goes on 20 cm deep, to the column's middle.
            let pads = |s: &mut Session, id: u64| {
                let g = &s.geometry().foundations[&ElementId(id)];
                g.footprint.iter().fold((9e9, -9e9), |a: (f64, f64), p| (a.0.min(p.x), a.1.max(p.x)))
            };
            let (from, to) = (pads(&mut s, r["pad"].as_u64().unwrap()).1, pads(&mut s, there.0).0);
            let want = 0.3 * (0.6 * (to - from) + 0.2 * (5.0 - to));
            assert!(near(volume(&mut s, beam.0), want, 1e-6), "{} {want}", volume(&mut s, beam.0));
        }
    }
}

/// Ribs cast in place have no joists to buy.
#[test]
fn ribs_cast_in_place_are_no_joists() {
    let mut s = Session::default();
    let sizes = json!({"foot_width": 0, "foot_height": 0, "spacing": 0.5, "rib": 0.1});
    slab(&mut s, "joists", sizes, (3.4, 4.6));
    let r = run(&mut s, "slab_list", json!({}));
    assert_eq!(r["slabs"][0]["joists"], json!([]));
    assert!(r["slabs"][0]["rooms"].as_u64().unwrap() > 0 && num(&r["slabs"][0]["precast"]) == 0.0);
}

/// A slope of 50 %: rooms and joists are longer than their plan.
#[test]
fn a_sloping_slab_measures_its_joists_on_the_slope() {
    let level = |slope: bool| {
        let mut s = Session::default();
        let filler = json!({"material": "x", "length": 0, "weight": 1});
        let sizes = json!({"spacing": 0.5, "rib": 0.13, "filler": filler});
        let id = slab(&mut s, "joists", sizes, (4.0, 3.0));
        run(&mut s, "slab_span_set", json!({"floors": [id], "angle": 0}));
        if slope {
            let points = json!([[0, 0, 3], [4, 0, 5], [0, 3, 3]]);
            run(&mut s, "floor_slope_set", json!({"id": id, "points": points}));
        }
        let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
        (num(&r["voids"]), num(&r["joists"][0]["length"]), num(&r["concrete"]))
    };
    let (flat, sloped) = (level(false), level(true));
    let k = 1.25f64.sqrt();
    assert!(near(sloped.0, flat.0 * k, 1e-6) && near(sloped.2, flat.2 * k, 1e-6), "{flat:?} {sloped:?}");
    // Lengths are listed up to the next centimeter.
    assert!(near(sloped.1, flat.1 * k, 0.01) && sloped.1 >= flat.1 * k, "{flat:?} {sloped:?}");
}

/// A beam under the middle parts the panels; what is cast is what is over them.
#[test]
fn panels_stop_at_the_beam_between_them() {
    let mut s = Session::default();
    let sizes = json!({"module": 1.2, "bearing": 0.08});
    let id = slab(&mut s, "hollow_core", sizes, (8.0, 4.8));
    let types = run(&mut s, "types_list", json!({"category": "beam"}));
    let like = types.as_array().unwrap()[0]["id"].clone();
    let ty = run(&mut s, "type_duplicate", json!({"type": like, "name": "20x50"}))["id"].clone();
    run(&mut s, "type_set", json!({"type": ty, "params": {"width": 0.2, "height": 0.5}}));
    for x in [0.1, 4.0, 7.9] {
        run(&mut s, "beam_create", json!({"start": [x, 0], "end": [x, 4.8], "top_offset": 3, "type": ty}));
    }
    run(&mut s, "slab_span_set", json!({"floors": [id], "angle": 0}));
    run(&mut s, "slab_join_supports", json!({"floors": [id]}));
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    // Two spans of 3.70 m, 8 cm onto each beam, in four rows.
    assert_eq!(r["panels"].as_array().unwrap().len(), 1, "{r}");
    assert!(near(num(&r["panels"][0]["length"]), 3.86, 1e-6) && r["panels"][0]["count"] == 8, "{r}");
    // The topping, 5 cm over the slab between the beams.
    assert!(near(num(&r["cast"]), 2.0 * 3.7 * 4.8 * 0.05, 1e-6), "{r}");
}

/// A slab drawn from face to face of its beams: what bears on them is out of it.
#[test]
fn what_bears_on_a_beam_beside_the_slab_is_not_in_it() {
    let mut s = Session::default();
    slab(&mut s, "hollow_core", json!({"module": 1.2, "bearing": 0.08}), (3.8, 4.8));
    let types = run(&mut s, "types_list", json!({"category": "beam"}));
    let like = types.as_array().unwrap()[0]["id"].clone();
    let ty = run(&mut s, "type_duplicate", json!({"type": like, "name": "20x50"}))["id"].clone();
    run(&mut s, "type_set", json!({"type": ty, "params": {"width": 0.2, "height": 0.5}}));
    for x in [-0.1, 3.9] {
        run(&mut s, "beam_create", json!({"start": [x, 0], "end": [x, 4.8], "top_offset": 3, "type": ty}));
    }
    let r = run(&mut s, "slab_list", json!({}))["slabs"][0].clone();
    assert!(near(num(&r["panels"][0]["length"]), 3.96, 1e-6), "{r}");
    assert!(near(num(&r["cast"]), 3.8 * 4.8 * 0.05, 1e-6), "{r}");
}

/// A beam goes along a slab that slopes, and is of one depth when flush.
#[test]
fn beams_follow_a_slab_that_slopes() {
    let mut s = Session::default();
    let id = slab(&mut s, "joists", json!({}), (4.0, 3.0));
    let points = json!([[0, 0, 3], [4, 0, 4], [0, 3, 3]]);
    run(&mut s, "floor_slope_set", json!({"id": id, "points": points}));
    let types = run(&mut s, "types_list", json!({"category": "beam"}));
    let like = types.as_array().unwrap()[0]["id"].clone();
    let ty = run(&mut s, "type_duplicate", json!({"type": like, "name": "20x50"}))["id"].clone();
    run(&mut s, "type_set", json!({"type": ty, "params": {"width": 0.2, "height": 0.5}}));
    let args = json!({"start": [0, 1.5], "end": [4, 1.5], "top_offset": 3, "type": ty});
    let beam = id_of(&run(&mut s, "beam_create", args));
    let short = json!({"beams": [beam], "start": 0.7, "end": 0.6, "start_run": 1});
    assert!(s.execute("beam_depths_set", short).is_err(), "over what length the other end changes");
    run(&mut s, "beam_depths_set", json!({"beams": [beam], "start": 0.7, "start_run": 1}));
    let ends = |s: &Session| {
        let ElementKind::Beam(b) = &s.project().element(ElementId(beam)).unwrap().kind else { panic!() };
        (b.top_offset, b.end_offset.unwrap_or(b.top_offset), b.depths.is_some())
    };
    let r = run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "under"}));
    assert_eq!(r["changed"], json!([beam]), "{r}");
    let e = ends(&s);
    assert!(near(e.0, 3.0, 1e-9) && near(e.1, 4.0, 1e-9) && e.2, "{e:?}");
    run(&mut s, "beams_fit_slab", json!({"beams": [beam], "place": "flush"}));
    assert!(!ends(&s).2, "as deep as the slab from end to end");
}

/// Two pads of one type with their columns on other sides are both dimensioned.
#[test]
fn a_plan_dimensions_each_place_of_a_column() {
    let count = |same: bool| {
        let mut s = Session::default();
        let c: Vec<u64> = [0.0, 6.0]
            .iter()
            .map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 0], "height": 3}))))
            .collect();
        let sides = [[0.025, 0.8, 0.5, 0.5], if same { [0.025, 0.8, 0.5, 0.5] } else { [0.8, 0.025, 0.5, 0.5] }];
        for (c, past) in c.iter().zip(sides) {
            run(&mut s, "eccentric_footing_create", json!({"columns": [c], "past": past}));
        }
        let v = id_of(&run(&mut s, "view_create", json!({"kind": "foundation_plan"})));
        s.drawing(ViewId(v)).unwrap().prims.len()
    };
    assert!(count(false) > count(true) + 8);
}

/// A deck is weighed by its sheet unfolded: 0.8 mm, ribs of 75 mm.
#[test]
fn a_deck_is_listed_with_its_sheet() {
    let mut s = Session::default();
    slab(&mut s, "steel_deck", json!({}), (3.0, 4.0));
    let r = run(&mut s, "slab_list", json!({}));
    let lean: f64 = (0.155 - 0.119) / 2.0;
    let folded = 0.274 + 2.0 * (0.075f64.hypot(lean) - lean);
    let mass = 0.0008 * 7850.0 * folded / 0.274 * 12.0;
    let cells = r["tables"].to_string();
    let want = cc_views::format::number(mass, 1);
    assert!(cells.contains(&format!("\"{want}\"")), "{want} in {cells}");
}

/// One cap under two columns has both on it, or is not made.
#[test]
fn a_shared_cap_has_all_its_columns_on_it() {
    let mut s = Session::default();
    let c: Vec<u64> = [0.0, 4.0]
        .iter()
        .map(|x| id_of(&run(&mut s, "column_create", json!({"position": [x, 1], "height": 3}))))
        .collect();
    run(&mut s, "footings_under_columns", json!({"columns": c}));
    let small = run(&mut s, "pile_cap_type_create", json!({"layout": "pair", "spacing": 0.9, "edge_distance": 0.45}));
    assert!(s.execute("shared_pile_cap_create", json!({"columns": c, "type": small["id"]})).is_err());
    let args = json!({"layout": "grid", "count": 4, "rows": 2, "spacing": 1.3, "edge_distance": 0.45});
    let large = run(&mut s, "pile_cap_type_create", args);
    let r = run(&mut s, "shared_pile_cap_create", json!({"columns": c, "type": large["id"]}));
    assert_eq!((r["piles"].as_array().unwrap().len(), r["removed"].as_array().unwrap().len()), (8, 2));
    assert_eq!(kinds(&mut s).iter().filter(|k| *k != "pile").collect::<Vec<_>>(), ["pile_cap"]);
}

/// A beam with haunches goes out with the body it has, not with a box.
#[test]
fn a_beam_with_haunches_goes_to_ifc_as_it_is() {
    let out = |deep: bool| {
        let mut s = Session::default();
        let beam = id_of(&run(&mut s, "beam_create", json!({"start": [0, 0], "end": [5, 0], "top_offset": 3})));
        if deep {
            let args = json!({"beams": [beam], "start": 0.9, "end": 0.9, "start_run": 1, "end_run": 1});
            run(&mut s, "beam_depths_set", args);
        }
        let path = std::env::temp_dir().join(format!("cc-haunch-{deep}-{}.ifc", std::process::id()));
        run(&mut s, "ifc_export", json!({"path": path}));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        text.matches("IFCFACETEDBREP(").count()
    };
    assert_eq!((out(false), out(true)), (0, 1));
}
