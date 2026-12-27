//! Shapes a structural design asks for: tapered pads, belled piles and
//! sloping slabs, their volumes, bars and IFC bodies.

use cc_core::ElementId;
use cc_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Value {
    s.execute(name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A copy of the first type of a category with some values of its own.
fn own_type(s: &mut Session, category: &str, set: Value) -> u64 {
    let types = run(s, "types_list", json!({"category": category}));
    let id = types.as_array().unwrap().iter().find_map(|t| t["id"].as_u64()).unwrap();
    let id = run(s, "type_duplicate", json!({"type": id, "name": "own"}))["id"].as_u64().unwrap();
    run(s, "type_set", json!({"type": id, "params": set}));
    id
}

fn volume(s: &mut Session, id: u64) -> f64 {
    s.geometry().solids.iter().filter(|x| x.element == ElementId(id)).map(|x| x.volume()).sum()
}

#[test]
fn a_pad_as_a_truncated_pyramid() {
    let mut s = Session::default();
    let taper = json!({"edge": 0.2, "top_width": 0.4, "top_length": 0.6});
    let t = own_type(
        &mut s,
        "foundation",
        json!({"kind": "Pad", "width": 1.6, "length": 2.0, "thickness": 0.6, "taper": taper}),
    );
    let pad = run(&mut s, "footing_create", json!({"position": [1.0, 2.0], "type": t}))["id"].as_u64().unwrap();
    // 1.6 × 2.0 × 0.2, and 0.4 high from 3.2 to 0.24 m² with 1.0 × 1.3 between.
    let want = 0.64 + 0.4 * (3.2 + 4.0 * 1.3 + 0.24) / 6.0;
    assert!((volume(&mut s, pad) - want).abs() < 1e-9);
    assert!((s.geometry().foundations[&ElementId(pad)].volume() - want).abs() < 1e-9);
    let ifc = cc_ifc::export(s.project(), &Default::default());
    assert!(ifc.contains("IFCFACETEDBREP"));
    // One that makes no body is refused.
    let bad = json!({"type": t, "params": {"taper": {"edge": 0.9, "top_width": 0.4, "top_length": 0.6}}});
    assert!(s.execute("type_set", bad).is_err());
}

#[test]
fn a_pile_with_a_bell() {
    let mut s = Session::default();
    let bell = json!({"diameter": 1.6, "height": 0.7, "foot": 0.2});
    run(&mut s, "pile_type_create", json!({"name": "shaft", "diameter": 0.8}));
    let t = own_type(&mut s, "pile", json!({"bell": bell}));
    let pile = run(&mut s, "pile_create", json!({"position": [0.0, 0.0], "type": t, "length": 6.0}));
    let id = pile["id"].as_u64().or_else(|| pile["ids"][0].as_u64()).unwrap();
    let pi = std::f64::consts::PI;
    let cone = 0.5 * (0.64 + 0.8 * 0.4 + 0.16) / 3.0;
    let want = pi * (0.2 * 0.64 + cone + 5.3 * 0.16);
    assert!((s.geometry().piles[&ElementId(id)].volume() - want).abs() < 1e-9);
    assert!((volume(&mut s, id) - want).abs() < 3e-3 * want, "drawn in facets");
}

#[test]
fn a_sloping_slab() {
    let mut s = Session::default();
    let made = run(&mut s, "floor_create", json!({"boundary": [[0, 0], [6, 0], [6, 4], [0, 4]], "structural": true}));
    let id = made["id"].as_u64().unwrap();
    let level = volume(&mut s, id);
    run(&mut s, "element_set", json!({"id": id, "params": {"slope": [0.5, 0.0]}}));
    let k = 1.25_f64.sqrt();
    assert!((volume(&mut s, id) - level * k).abs() < 1e-9, "as thick across it as before");
    let out = run(
        &mut s,
        "rebar_place",
        json!({"sets": [{"host": id, "layout": "slab_bottom", "spacing": 0.2, "cover": 0.02}]}),
    );
    let bars = s.geometry().rebar[&ElementId(out["ids"][0].as_u64().unwrap())].bars.clone();
    let run_of = 6.0 - 2.0 * (0.02 + 0.005);
    assert!((bars[0].length() - run_of * k).abs() < 1e-6, "{}", bars[0].length());
    // Turned a quarter, it rises along Y.
    run(&mut s, "elements_rotate", json!({"ids": [id], "center": [0.0, 0.0], "angle": 90.0}));
    let cc_core::ElementKind::Floor(f) = &s.project().element(ElementId(id)).unwrap().kind else { panic!() };
    let slope = f.slope.unwrap();
    assert!(slope.x.abs() < 1e-9 && (slope.y - 0.5).abs() < 1e-9);
    assert!(cc_ifc::export(s.project(), &Default::default()).contains("IFCFACETEDBREP"));
}
