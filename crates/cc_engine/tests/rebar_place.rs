//! Bars placed by a design: part of a beam, over a support, by layer, in a
//! part of a slab.

use cc_core::ElementId;
use cc_engine::Session;
use cc_geom::rebar::Bar;
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Value {
    s.execute(name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn bars(s: &mut Session, id: u64) -> Vec<Bar> {
    s.geometry().rebar[&ElementId(id)].bars.clone()
}

fn place(s: &mut Session, sets: Value) -> Vec<u64> {
    let out = run(s, "rebar_place", json!({"sets": sets}));
    out["ids"].as_array().unwrap().iter().filter_map(Value::as_u64).collect()
}

/// A beam type 20 × 50 to host the bars.
fn session() -> (Session, u64) {
    let mut s = Session::default();
    let types = run(&mut s, "types_list", json!({"category": "beam"}));
    let id = types.as_array().unwrap().iter().find_map(|t| t["id"].as_u64()).unwrap();
    let made = run(&mut s, "type_duplicate", json!({"type": id, "name": "20x50"}));
    let t = made["id"].as_u64().unwrap();
    run(&mut s, "type_set", json!({"type": t, "params": {"width": 0.2, "height": 0.5}}));
    let b = run(&mut s, "beam_create", json!({"start": [0.0, 0.0], "end": [6.0, 0.0], "type": t}));
    let b = b["id"].as_u64().unwrap();
    (s, b)
}

#[test]
fn bars_run_from_where_to_where_they_are_told() {
    let (mut s, b) = session();
    let ids = place(
        &mut s,
        json!([
            // Over the first support, from the span before, bent down at the far end.
            {"host": b, "layout": "top", "diameter": 0.0125, "count": 2, "cover": 0.03, "from": -1.2, "to": 1.5, "legs": [0.0, 0.25]},
            {"host": b, "layout": "bottom", "diameter": 0.016, "cover": 0.03, "from": 0.5, "to": 5.5, "layer": 1, "across": [0.02]},
            {"host": b, "layout": "stirrups", "diameter": 0.005, "cover": 0.03, "spacing": 0.10, "from": 0.05, "to": 1.05},
            {"host": b, "layout": "stirrups", "diameter": 0.005, "cover": 0.03, "spacing": 0.20, "from": 1.25, "to": 4.85},
        ]),
    );
    let top = bars(&mut s, ids[0]);
    assert_eq!(top.len(), 2);
    assert!((top[0].points[0].x + 1.2).abs() < 1e-9 && (top[0].points[1].x - 1.5).abs() < 1e-9);
    assert!((top[0].points[1].z - top[0].points[2].z - 0.25).abs() < 1e-9, "down into the beam");
    assert!((top[0].length() - 2.95).abs() < 1e-9);
    let low = bars(&mut s, ids[1]);
    assert_eq!(low.len(), 1);
    assert!((low[0].length() - 5.0).abs() < 1e-9 && (low[0].points[0].y - 0.02).abs() < 1e-9);
    // A layer up from the first: cover, stirrup, half a bar, and a bar and the clear distance.
    let first = 0.03 + 0.005 + 0.008;
    let under = low[0].points[0].z - (top[0].points[0].z - 0.5 + 2.0 * 0.035 + 0.00625);
    assert!(under > first, "{under}");
    let (near, far) = (bars(&mut s, ids[2]), bars(&mut s, ids[3]));
    assert_eq!((near.len(), far.len()), (11, 19));
    assert!((near[0].points[0].x - 0.05).abs() < 1e-9 && (far[18].points[0].x - 4.85).abs() < 1e-9);
    // One step to undo, and the values survive a file.
    let text = cc_core::to_ron(s.project()).unwrap();
    let again = cc_core::from_ron(&text).unwrap();
    assert_eq!(again.element(ElementId(ids[0])).unwrap().kind, s.project().element(ElementId(ids[0])).unwrap().kind);
    assert!(s.doc.undo());
    assert!(s.project().element(ElementId(ids[0])).is_none() && s.project().element(ElementId(ids[3])).is_none());
}

#[test]
fn sets_are_changed_for_others_in_one_step() {
    let (mut s, b) = session();
    let old = place(&mut s, json!([{"host": b, "layout": "bottom", "from": 0.0, "to": 6.0}]));
    let new = run(
        &mut s,
        "rebar_place",
        json!({"remove": old, "sets": [{"host": b, "layout": "bottom", "count": 3, "from": 0.1, "to": 5.9}]}),
    );
    let new = new["ids"][0].as_u64().unwrap();
    assert!(s.project().element(ElementId(old[0])).is_none());
    assert_eq!(bars(&mut s, new).len(), 3);
    s.doc.undo();
    assert!(s.project().element(ElementId(old[0])).is_some());
    for bad in [
        json!({"host": b, "layout": "bottom", "from": 1.0}),
        json!({"host": b, "layout": "bottom", "from": 2.0, "to": 1.0}),
        json!({"host": b, "layout": "slab_top"}),
        json!({"host": b, "layout": "top", "region": [[0, 0], [1, 0], [1, 1]]}),
        json!({"host": b, "layout": "stirrups", "spacing": 0.001}),
    ] {
        assert!(s.execute("rebar_place", json!({"sets": [bad]})).is_err(), "{bad}");
    }
}

#[test]
fn a_part_of_a_slab_is_reinforced() {
    let mut s = Session::default();
    let slab = run(&mut s, "floor_create", json!({"boundary": [[0, 0], [8, 0], [8, 6], [0, 6]], "structural": true}));
    let slab = slab["id"].as_u64().unwrap();
    let ids = place(
        &mut s,
        json!([
            {"host": slab, "layout": "slab_top", "spacing": 0.2, "cover": 0.02, "region": [[3, 2], [5, 2], [5, 4], [3, 4]]},
            {"host": slab, "layout": "slab_bottom", "spacing": 0.2, "cover": 0.02, "angle": 90, "edge_hook": 0.05,
             "region": [[1, -1], [2, -1], [2, 3], [1, 3]]},
        ]),
    );
    let top = bars(&mut s, ids[0]);
    assert_eq!(top.len(), 10);
    for b in &top {
        assert!((b.length() - 2.0).abs() < 1e-9 && b.points.iter().all(|p| p.x > 2.99 && p.x < 5.01 && p.y > 1.99));
    }
    // Cut at the slab's cover, bent there and straight inside.
    let low = bars(&mut s, ids[1]);
    assert_eq!((low.len(), low[0].points.len()), (5, 3));
    // Bent at the two ends of a part, each as long as it is told.
    let two = place(
        &mut s,
        json!([{"host": slab, "layout": "slab_bottom", "spacing": 0.2, "cover": 0.02, "edge_hook": 0.05,
            "edge_hook_far": 0.10, "past_edge": true, "region": [[3, 2], [5, 2], [5, 3], [3, 3]]}]),
    );
    let bent = bars(&mut s, two[0]);
    let legs = |b: &Bar| (b.points[1].z - b.points[0].z, b.points[3].z - b.points[2].z);
    assert!(
        bent.iter().all(|b| b.points.len() == 4 && (legs(b).0 + 0.05).abs() < 1e-9 && (legs(b).1 - 0.10).abs() < 1e-9)
    );
    // The part goes with the slab.
    run(&mut s, "elements_move", json!({"ids": [slab], "delta": [10.0, 0.0]}));
    assert!(bars(&mut s, ids[0]).iter().all(|b| b.points.iter().all(|p| p.x > 12.99)));
}

/// Splices shared among three groups: no more than a third of the bars are
/// spliced at one place.
#[test]
fn splices_are_shared_among_groups() {
    let mut s = cc_core::Splice::new(12.0, 0.6);
    let cuts = |s: &cc_core::Splice, i| s.pieces(30.0, i).iter().skip(1).map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(cuts(&s, 0), cuts(&s, 2), "every other bar, as always");
    s.groups = 3;
    assert!(s.is_valid());
    let (a, b, c) = (cuts(&s, 0), cuts(&s, 1), cuts(&s, 2));
    assert_eq!(a, cuts(&s, 3));
    for (p, q) in [(&a, &b), (&b, &c), (&a, &c)] {
        // Clear of one another by more than a fifth of the lap.
        assert!(p.iter().all(|x| q.iter().all(|y| (x - y).abs() > 1.2 * 0.6)), "{p:?} {q:?}");
    }
    for i in 0..3 {
        let pieces = s.pieces(30.0, i);
        assert!(pieces.iter().all(|(x, y)| y - x <= 12.0 + 1e-9), "{pieces:?}");
        assert!((pieces.last().unwrap().1 - 30.0).abs() < 1e-9);
    }
    s.groups = 0;
    assert!(!s.is_valid());
}

#[test]
fn side_bars_bend_across_the_beam_at_their_ends() {
    let (mut s, b) = session();
    let ids = place(
        &mut s,
        json!([{"host": b, "layout": "sides", "diameter": 0.008, "count": 1, "cover": 0.03, "from": 0.03, "to": 5.0, "legs": [0.10, 0.0]}]),
    );
    let sides = bars(&mut s, ids[0]);
    assert_eq!(sides.len(), 2);
    for bar in &sides {
        assert_eq!(bar.points.len(), 3);
        let (tip, corner) = (bar.points[0], bar.points[1]);
        assert!((tip.z - corner.z).abs() < 1e-9 && (tip.x - corner.x).abs() < 1e-9);
        assert!(
            (corner.y.abs() - tip.y.abs() * tip.y.signum() * corner.y.signum() - 0.10).abs() < 1e-9,
            "{tip} {corner}"
        );
        assert!((bar.length() - 5.07).abs() < 1e-9);
    }
}

#[test]
fn lattice_girders_stand_along_a_beam() {
    let (mut s, b) = session();
    let ids = place(
        &mut s,
        json!([{"host": b, "layout": "girders", "diameter": 0.006, "count": 1, "cover": 0.03, "spacing": 0.20, "height": 0.25, "width": 0.09, "from": 0.05, "to": 5.95}]),
    );
    let web = bars(&mut s, ids[0]);
    assert_eq!(web.len(), 2);
    let p = &web[0].points;
    assert_eq!(p.len(), 60);
    assert!((p[1].z - p[0].z - 0.25).abs() < 1e-9 && (p[1].x - p[0].x - 0.10).abs() < 1e-9);
    assert!(((web[1].points[0].y - p[0].y).abs() - 0.09).abs() < 1e-9 && p[1].y.abs() < 1e-9);
    let text = cc_core::to_ron(s.project()).unwrap();
    assert!(cc_core::from_ron(&text).is_ok());
    let bad = s.execute("rebar_place", json!({"sets": [{"host": b, "layout": "girders", "spacing": 0.2}]}));
    assert!(bad.is_err());
}

#[test]
fn bars_of_a_slab_go_on_into_the_next() {
    let mut s = Session::default();
    let slab = |s: &mut Session, x: f64| {
        let made = run(s, "floor_create", json!({"boundary": [[x, 0.0], [x + 4.0, 0.0], [x + 4.0, 5.0], [x, 5.0]]}));
        made["id"].as_u64().unwrap()
    };
    let (a, _b) = (slab(&mut s, 0.0), slab(&mut s, 4.0));
    let set = |past: bool| {
        json!([{"host": a, "layout": "slab_top", "diameter": 0.008, "spacing": 0.2, "past_edge": past, "edge_hook": 0.06,
                "region": [[3.0, 1.0], [5.0, 1.0], [5.0, 3.0], [3.0, 3.0]]}])
    };
    let whole = place(&mut s, set(true));
    let whole = bars(&mut s, whole[0]);
    assert_eq!(whole.len(), 10);
    assert!((whole[0].length() - 2.12).abs() < 1e-6, "{}", whole[0].length());
    let short = place(&mut s, set(false));
    assert!(bars(&mut s, short[0]).iter().all(|b| b.points.iter().all(|p| p.x < 4.0)));
}

#[test]
fn bars_are_drawn_point_by_point_in_a_footing() {
    let mut s = Session::default();
    let pad = run(&mut s, "footing_create", json!({"position": [2.0, 1.0], "rotation": 30.0}));
    let pad = pad["id"].as_u64().unwrap();
    let line = [[1.5, 1.0, -0.6], [1.5, 1.0, -0.8], [2.5, 1.0, -0.8], [2.5, 1.0, -0.6]];
    let ring = [[1.5, 0.5, -0.4], [2.5, 0.5, -0.4], [2.5, 1.5, -0.4], [1.5, 1.5, -0.4], [1.5, 0.5, -0.4]];
    let ids = place(
        &mut s,
        json!([{"host": pad, "layout": "drawn", "diameter": 0.0125, "spacing": 0.15, "bars": [line]},
               {"host": pad, "layout": "drawn", "diameter": 0.008, "bars": [ring]}]),
    );
    let bar = bars(&mut s, ids[0]);
    assert!((bar[0].length() - 1.4).abs() < 1e-9 && !bar[0].closed);
    for (p, q) in bar[0].points.iter().zip(line) {
        assert!((p.x - q[0]).abs() < 1e-9 && (p.y - q[1]).abs() < 1e-9 && (p.z - q[2]).abs() < 1e-9, "{p} {q:?}");
    }
    let loops = bars(&mut s, ids[1]);
    assert!(loops[0].closed && (loops[0].length() - 4.0).abs() < 1e-9);
    // They go with it.
    run(&mut s, "elements_move", json!({"ids": [pad], "delta": [1.0, 0.0]}));
    assert!((bars(&mut s, ids[0])[0].points[0].x - 2.5).abs() < 1e-9);
    let wrong = json!({"sets": [{"host": pad, "layout": "drawn", "diameter": 0.01, "bars": [[[0.0, 0.0, 0.0]]]}]});
    assert!(s.execute("rebar_place", wrong).is_err());
}
