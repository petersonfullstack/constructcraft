//! The steel structure through the engine: joints between rolled sections,
//! their drawings and lists, platforms, racks, ladders and guardrails.

use cc_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Value {
    s.execute(name, args.clone()).unwrap_or_else(|e| panic!("{name} {args}: {e}"))
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

fn kind(s: &mut Session, category: &str, series: &str, row: &str) -> u64 {
    run(s, "profile_import", json!({"series": series, "designations": [row]}));
    let made = run(s, "profile_type_create", json!({"category": category, "profile": row}));
    made["id"].as_u64().or(made["type"].as_u64()).unwrap_or_else(|| panic!("{made}"))
}

fn id_of(v: &Value) -> u64 {
    v["id"].as_u64().unwrap_or_else(|| panic!("{v}"))
}

/// A portal of 6 m by 3 m: two columns on their webs' plane and a beam.
fn portal(s: &mut Session) -> ([u64; 2], u64) {
    let c = kind(s, "column", "HP", "HP310x93 (H)");
    let b = kind(s, "beam", "W", "W360x51");
    let columns = [0.0, 6.0]
        .map(|x| id_of(&run(s, "column_create", json!({"position": [x, 0], "type": c, "height": 4, "rotation": 90}))));
    let beam = run(s, "beam_create", json!({"start": [0, 0], "end": [6, 0], "type": b, "top_offset": 3}));
    (columns, id_of(&beam))
}

#[test]
fn joints_say_where_they_do_not_go() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    let r = run(
        &mut s,
        "connections_create",
        json!({"kind": "clip_angle", "members": [beam], "end": "start",
        "params": {"rows": 3}, "spec": {"steel": "A36", "bolts": "A325", "standard": "LCPP 30-B", "forces": {"v": 200}}}),
    );
    assert_eq!(ids(&r["created"]).len(), 1, "{r}");
    let one = ids(&r["created"])[0];
    let got = run(&mut s, "element_get", json!({"id": one}));
    assert_eq!(got["derived"]["bolt_count"], 9, "{got}");
    assert_eq!(got["params"]["spec"]["forces"]["v"], 200.0, "{got}");
    // An end that has one is left as it is, or gets another in its place.
    let again = json!({"kind": "end_plate", "members": [beam]});
    let r = run(&mut s, "connections_create", again.clone());
    assert_eq!((ids(&r["created"]).len(), r["skipped"].as_u64()), (1, Some(1)), "{r}");
    let mut other = again;
    (other["replace"], other["end"]) = (json!(true), json!("start"));
    let r = run(&mut s, "connections_create", other);
    assert_eq!(ids(&r["created"]).len(), 1);
    assert!(s.execute("element_get", json!({"id": one})).is_err(), "replaced");
    assert!(s.doc.undo());
    assert!(s.execute("element_get", json!({"id": one})).is_ok(), "in one step");
    // Nothing to splice, and why.
    let r = run(&mut s, "connections_create", json!({"kind": "column_splice", "members": columns}));
    assert_eq!(r["refused"][0]["why"], "no_partner", "{r}");
    for bad in [json!({"kind": "gusset", "spec": {"steal": "A36"}}), json!({"kind": "gusset", "end": "middle"})] {
        assert!(s.execute("connections_create", bad).is_err());
    }
}

/// The list of a small portal, against what a hand adds up.
#[test]
fn the_list_weighs_a_portal() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    run(
        &mut s,
        "connections_create",
        json!({"kind": "base_plate", "members": columns,
        "params": {"width": 0.5, "length": 0.55, "thickness": 0.05}, "spec": {"steel": "A36", "bolts": "A36"}}),
    );
    run(
        &mut s,
        "connections_create",
        json!({"kind": "end_plate", "members": [beam], "params": {
        "thickness": 0.0063, "width": 0.2, "gauge": 0.12, "first": 0.075, "spacing": 0.075, "rows": 3, "columns": 2,
        "bolt_diameter": 0.019}, "spec": {"steel": "A36", "bolts": "A325"}}),
    );
    let r = run(&mut s, "steel_list", json!({}));
    let member = |id: u64| r["members"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap().clone();
    // 6 m less half a column (303 / 2) and a plate (6,3) at each end; 51 kg/m to the area's rounding.
    let b = member(beam);
    let length = 6.0 - 0.303 - 2.0 * 0.0063;
    assert!((b["length"].as_f64().unwrap() - length).abs() < 1e-6, "{b}");
    assert!((b["mass_per_meter"].as_f64().unwrap() - 51.0).abs() < 0.5, "{b}");
    let c = member(columns[0]);
    assert!((c["mass"].as_f64().unwrap() - c["length"].as_f64().unwrap() * 93.0).abs() < 2.0, "{c}");
    let mass = |k: &str| r["mass"][k].as_f64().unwrap();
    let plates = 7850.0 * (2.0 * 0.5 * 0.55 * 0.05 + 2.0 * 0.2 * 0.355 * 0.0063);
    assert!((mass("plates") - plates).abs() < 0.05, "{} vs {plates}", mass("plates"));
    assert!((mass("total") - mass("members") - plates).abs() < 0.05);
    // 12 bolts through 6,3 and 13,1: 19,4 + 19 + 4 + 6,35, up to 50 mm; 8 anchors.
    let bolts = r["bolts"].as_array().unwrap();
    let through = bolts.iter().find(|b| b["anchor"] == false).unwrap();
    assert_eq!((through["count"].as_u64(), through["length"].as_f64()), (Some(12), Some(0.05)), "{through}");
    assert_eq!(bolts.iter().find(|b| b["anchor"] == true).unwrap()["count"], 8);
    // Alike joints share a mark.
    let marks: Vec<&str> = r["joints"].as_array().unwrap().iter().map(|j| j["mark"].as_str().unwrap()).collect();
    assert_eq!(marks.len(), 4);
    assert_eq!((marks[0], marks[2]), (marks[1], marks[3]), "{marks:?}");
}

#[test]
fn drawings_come_one_for_each_kind_of_joint() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    run(&mut s, "connections_create", json!({"kind": "base_plate", "members": columns}));
    run(&mut s, "connections_create", json!({"kind": "fin_plate", "members": [beam]}));
    let r = run(&mut s, "steel_drawings_create", json!({}));
    let views = ids(&r["views"]);
    assert_eq!(views.len(), 4, "the bases, a base, a fin plate and the list: {r}");
    assert!(!ids(&r["sheets"]).is_empty());
    for v in &views {
        let d = s.drawing(cc_core::ViewId(*v)).unwrap();
        assert!(d.prims.len() > 20, "{v}: {}", d.prims.len());
        let (lo, hi) = d.bounds().unwrap();
        assert!(lo.is_finite() && hi.is_finite());
    }
    for sheet in ids(&r["sheets"]) {
        assert!(s.sheet(cc_core::ViewId(sheet)).is_some());
    }
    // Asked again, nothing is missing.
    assert!(ids(&run(&mut s, "steel_drawings_create", json!({}))["views"]).is_empty());
    assert!(s.doc.undo() && s.project().views.keys().all(|v| v.0 != views[0]), "one step");
}

#[test]
fn a_platform_stands_with_its_deck_at_its_height() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "steel_platform_create",
        json!({"origin": [1, 2], "length": 6, "width": 3, "height": 3,
        "deck_thickness": 0.03, "deck_weight": 30, "guardrails": ["front", "right", "back"]}),
    );
    assert_eq!((ids(&r["columns"]).len(), ids(&r["beams"]).len()), (6, 4 + 3), "{r}");
    // Bays of 3 m with joists 1 m apart: two in each.
    assert_eq!((ids(&r["joists"]).len(), ids(&r["railings"]).len()), (4, 1));
    let list = run(&mut s, "steel_list", json!({}));
    let deck = list["pieces"].as_array().unwrap().iter().find(|p| p["id"] == r["floor"]).unwrap().clone();
    let area = list["floors"].as_f64().unwrap();
    assert!((deck["mass"].as_f64().unwrap() - 30.0 * area).abs() < 0.1, "{deck} over {area}");
    // A guardrail of tubes 42,4 x 3: 2,91 kg/m a rail and 7,46 kg/m of toe board.
    let rail = list["pieces"].as_array().unwrap().iter().find(|p| p["id"] == ids(&r["railings"])[0]).unwrap().clone();
    let mass = rail["mass"].as_f64().unwrap();
    // Two sides of 6 m and one of 3 m, past the beams' axes; a post at most 1.5 m from the next.
    let long = 2.0 * 6.15 + 3.15;
    assert!((mass - (long * (2.0 * 2.91 + 7.46) + 12.0 * 3.08)).abs() < 9.0, "{mass}");
    assert!(s.doc.undo());
    assert!(s.project().elements.values().all(|e| e.category() != cc_core::Category::Railing), "one step");
    assert!(s.execute("steel_platform_create", json!({"origin": [0, 0], "guardrails": ["up"]})).is_err());
}

#[test]
fn a_rack_and_its_joints() {
    let mut s = Session::default();
    let r = run(&mut s, "pipe_rack_create", json!({"start": [0, 0], "end": [12, 0], "tiers": [4, 5.5]}));
    assert_eq!((ids(&r["columns"]).len(), ids(&r["beams"]).len(), ids(&r["sides"]).len()), (6, 6, 8), "{r}");
    // Its beams come on the columns' flanges and its sides on their webs: both take fin plates.
    let all: Vec<u64> = ids(&r["beams"]).into_iter().chain(ids(&r["sides"])).collect();
    let c = run(&mut s, "connections_create", json!({"kind": "fin_plate", "members": all}));
    assert_eq!(ids(&c["created"]).len(), 28, "{c}");
}

/// NR-12, Annex III, 13: rungs 25 to 30 cm apart, rails 1.10 m over, a cage over 3.5 m.
#[test]
fn a_ladder_has_its_rungs_and_its_cage() {
    let mut s = Session::default();
    let short = run(&mut s, "ladder_create", json!({"position": [0, 0], "height": 3}));
    let tall = run(&mut s, "ladder_create", json!({"position": [3, 0], "height": 6}));
    let count = |s: &mut Session, id: u64| {
        let g = s.geometry();
        let id = cc_core::ElementId(id);
        let top = g.solids_of(id).filter_map(|s| s.bounds()).map(|b| b.1.z).fold(0.0, f64::max);
        (g.components[&id].len(), top)
    };
    let (n, _) = count(&mut s, id_of(&short));
    // 2 rails with 3 brackets each and 10 rungs, no cage.
    assert_eq!(n, 2 + 2 * 3 + 10);
    let (n, top) = count(&mut s, id_of(&tall));
    assert!(n > 2 + 2 * 4 + 20 + 5, "{n}");
    assert!((top - (s.project().levels[0].elevation + 7.1)).abs() < 1e-6, "{top}");
    let mass = run(&mut s, "steel_list", json!({}))["mass"]["pieces"].as_f64().unwrap();
    assert!((100.0..600.0).contains(&mass), "{mass}");
    // The same sizes, the same type.
    let other = run(&mut s, "ladder_create", json!({"position": [6, 0], "height": 6}));
    assert_eq!(other["type"], tall["type"]);
    assert!(s.execute("ladder_create", json!({"position": [0, 0], "params": {"wide": 1}})).is_err());
}

/// Plates of any outline, notched beams and nuts go to IFC, and the file reads back.
#[test]
fn joints_go_to_ifc() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    let w = kind(&mut s, "beam", "W", "W530x92");
    let angle = kind(&mut s, "beam", "L-LAM", "L 76x6,4");
    let main =
        id_of(&run(&mut s, "beam_create", json!({"start": [20, -3], "end": [20, 3], "type": w, "top_offset": 3})));
    let other = kind(&mut s, "beam", "W", "W310x38,7");
    let carried =
        id_of(&run(&mut s, "beam_create", json!({"start": [20, 0], "end": [25, 0], "type": other, "top_offset": 3})));
    let brace = id_of(&run(&mut s, "brace_create", json!({"start": [0, 0, 0.1], "end": [6, 0, 2.8], "type": angle})));
    for (kind, member) in [("base_plate", columns[0]), ("clip_angle", carried), ("gusset", brace), ("fin_plate", beam)]
    {
        let r = run(&mut s, "connections_create", json!({"kind": kind, "members": [member]}));
        assert!(!ids(&r["created"]).is_empty(), "{kind}: {r}");
    }
    let whole = s.geometry().solids_of(cc_core::ElementId(main)).map(|x| x.volume()).sum::<f64>();
    assert!(whole > 0.0);
    let path = std::env::temp_dir().join(format!("cc-steel-{}.ifc", std::process::id()));
    run(&mut s, "ifc_export", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let count = |what: &str| text.matches(what).count();
    assert_eq!(count("IFCELEMENTASSEMBLY("), 6, "a base, an angle joint, two gussets and two fin plates");
    assert!(count("IFCMECHANICALFASTENER(") >= 4 + 6 + 6 + 6);
    assert!(count("IFCFACETEDBREP(") >= 1, "the notched beam as it is cut");
}

fn texts(s: &mut Session, view: u64) -> Vec<String> {
    let d = s.drawing(cc_core::ViewId(view)).unwrap();
    let text = |p: &cc_views::Prim| match p {
        cc_views::Prim::Text { text, .. } => Some(text.clone()),
        _ => None,
    };
    d.prims.iter().filter_map(text).collect()
}

/// A joint keeps the mark its drawing gave it while it is as it was.
#[test]
fn marks_stay_as_the_drawings_wrote_them() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    run(&mut s, "connections_create", json!({"kind": "base_plate", "members": columns}));
    let made = ids(&run(&mut s, "connections_create", json!({"kind": "fin_plate", "members": [beam]}))["created"]);
    let first = run(&mut s, "steel_drawings_create", json!({}));
    let mark = |s: &mut Session, id: u64| {
        s.project().element(cc_core::ElementId(id)).map(|e| e.mark.clone()).unwrap_or_default()
    };
    let l1 = mark(&mut s, made[0]);
    assert!(!l1.is_empty() && mark(&mut s, made[1]) == l1);
    // One of the two is changed: its own mark, and its own drawing.
    run(&mut s, "element_set", json!({"id": made[0], "params": {"params": {"rows": 4}}}));
    let list = run(&mut s, "steel_list", json!({}));
    let of = |id: u64| list["joints"].as_array().unwrap().iter().find(|j| j["id"] == id).unwrap()["mark"].clone();
    assert_eq!(of(made[1]), json!(l1), "the one left as it was keeps it: {list}");
    let l2 = of(made[0]);
    assert_ne!(l2, json!(l1));
    let detail =
        ids(&first["views"]).into_iter().find(|v| texts(&mut s, *v).iter().any(|t| t.starts_with(&l1))).unwrap();
    assert!(texts(&mut s, detail).iter().any(|t| t.contains("(1x)")), "{:?}", texts(&mut s, detail));
    let r = run(&mut s, "steel_drawings_create", json!({}));
    assert_eq!(ids(&r["views"]).len(), 1, "{r}");
    // Changed alike, they share the first mark again and its detail shows them as they are now.
    let views = s.project().views.len();
    for id in &made {
        run(&mut s, "element_set", json!({"id": id, "params": {"params": {"rows": 5}}}));
    }
    let r = run(&mut s, "steel_drawings_create", json!({}));
    assert_eq!((ids(&r["views"]).len(), s.project().views.len()), (0, views), "{r}");
    assert_eq!((mark(&mut s, made[0]), mark(&mut s, made[1])), (l1.clone(), l1.clone()));
    assert!(texts(&mut s, detail).iter().any(|t| t.contains("(2x)")), "{:?}", texts(&mut s, detail));
    // The detail nobody has any more goes to the next one that comes.
    run(&mut s, "element_set", json!({"id": made[0], "params": {"params": {"thickness": 0.016}}}));
    let r = run(&mut s, "steel_drawings_create", json!({}));
    assert_eq!((ids(&r["views"]).len(), s.project().views.len()), (0, views), "{r}");
    let l2 = mark(&mut s, made[0]);
    let of_l2 = s.project().views.values().find(|v| v.name.ends_with(&l2)).unwrap().id.0;
    assert!(texts(&mut s, of_l2).iter().any(|t| t.starts_with(&format!("{l2} ")) && t.contains("(1x)")));
}

/// The bases and the lists say as the details do that nothing is checked, and
/// a detail says when its member is no longer what its sizes are for.
#[test]
fn drawings_say_what_is_not_checked() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    run(&mut s, "connections_create", json!({"kind": "base_plate", "members": columns}));
    let one = run(
        &mut s,
        "connections_create",
        json!({"kind": "clip_angle", "members": [beam], "params": {"rows": 3}, "spec": {"standard": "LCPP 30-B"}}),
    );
    let got = run(&mut s, "element_get", json!({"id": ids(&one["created"])[0]}));
    assert_eq!(got["params"]["spec"]["profile"], "W360x51", "{got}");
    let r = run(&mut s, "steel_drawings_create", json!({}));
    let told = |s: &mut Session, what: &str| -> usize {
        ids(&r["views"])
            .iter()
            .filter(|v| texts(s, **v).iter().any(|t| t.contains(&cc_engine::i18n::tr(what)) || t.contains(what)))
            .count()
    };
    assert_eq!(told(&mut s, "steel-not-checked"), 4, "every one of them: {:?}", texts(&mut s, ids(&r["views"])[0]));
    assert_eq!((told(&mut s, "LCPP 30-B"), told(&mut s, "steel-other-profile")), (1, 0));
    let light = kind(&mut s, "beam", "W", "W410x60");
    run(&mut s, "elements_set_type", json!({"ids": [beam], "type": light}));
    assert_eq!((told(&mut s, "LCPP 30-B"), told(&mut s, "steel-other-profile")), (0, 1));
}

/// What was checked says so, with its forces, till what it is changes.
#[test]
fn a_connection_that_was_checked_says_so_till_it_changes() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    let one =
        run(&mut s, "connections_create", json!({"kind": "clip_angle", "members": [beam], "params": {"rows": 3}}));
    let made = ids(&one["created"]);
    let views = ids(&run(&mut s, "steel_drawings_create", json!({"what": ["joints"]}))["views"]);
    let says = |s: &mut Session, what: &str| views.iter().any(|v| texts(s, *v).iter().any(|t| t.contains(what)));
    let (no, yes) = (cc_engine::i18n::tr("steel-not-checked"), cc_engine::i18n::tr("steel-checked"));
    assert!(says(&mut s, &no) && !says(&mut s, &yes));
    let found: Vec<Value> =
        made.iter().map(|id| json!({"id": id, "n": 0, "v": 81.24, "m": 0, "passes": true})).collect();
    let r = run(&mut s, "connections_checked", json!({"joints": found}));
    assert_eq!(r["changed"], made.len());
    assert!(says(&mut s, &yes) && !says(&mut s, &no) && says(&mut s, "Vd = 81"));
    assert_eq!(run(&mut s, "connections_checked", json!({"joints": found}))["changed"], 0);
    // Another column under it, and then other sizes.
    let light = kind(&mut s, "column", "HP", "HP310x79 (H)");
    run(&mut s, "elements_set_type", json!({"ids": columns, "type": light}));
    assert!(says(&mut s, &no) && !says(&mut s, &yes));
    let back = kind(&mut s, "column", "HP", "HP310x93 (H)");
    run(&mut s, "elements_set_type", json!({"ids": columns, "type": back}));
    assert!(says(&mut s, &yes) && !says(&mut s, &no));
    for id in &made {
        run(&mut s, "element_set", json!({"id": id, "params": {"params": {"rows": 2}}}));
    }
    assert!(says(&mut s, &no) && !says(&mut s, &yes));
}

/// Thirty-six columns 8 m apart: at 1:50 their plan is wider than any sheet.
#[test]
fn a_large_plan_is_drawn_smaller() {
    let mut s = Session::default();
    let c = kind(&mut s, "column", "HP", "HP310x93 (H)");
    let mut columns = Vec::new();
    for i in 0..6 {
        for k in 0..6 {
            let at = json!({"position": [8 * i, 8 * k], "type": c, "height": 4});
            columns.push(id_of(&run(&mut s, "column_create", at)));
        }
    }
    run(&mut s, "connections_create", json!({"kind": "base_plate", "members": columns}));
    let r = run(&mut s, "steel_drawings_create", json!({"what": ["bases"]}));
    let view = cc_core::ViewId(ids(&r["views"])[0]);
    let scale = s.project().view(view).unwrap().scale;
    assert!(scale > 50, "{scale}");
    let (lo, hi) = s.drawing(view).unwrap().bounds().unwrap();
    let size = (hi - lo) * (1000.0 / f64::from(scale));
    let paper = s.project().view(cc_core::ViewId(ids(&r["sheets"])[0])).unwrap().paper_mm().unwrap();
    assert!(size.x < paper.x && size.y < paper.y, "{size} on {paper} at 1:{scale}");
}

/// What stood there is in no list, and a joint that draws nothing is told.
#[test]
fn the_list_tells_what_it_leaves_out() {
    let mut s = Session::default();
    let (columns, beam) = portal(&mut s);
    let made = ids(&run(&mut s, "connections_create", json!({"kind": "fin_plate", "members": [beam]}))["created"]);
    run(&mut s, "elements_delete", json!({"ids": [columns[1]]}));
    let r = run(&mut s, "steel_list", json!({}));
    assert_eq!((r["idle"].as_array().unwrap().len(), r["idle"][0]["id"].as_u64()), (1, Some(made[1])), "{r}");
    assert_eq!((r["existing"].as_f64(), r["covered"].as_f64()), (Some(0.0), Some(0.0)));
    let building = json!({"origin": [40, 0], "span": 12, "bays": 2, "bay_spacing": 6, "eave_height": 5});
    run(&mut s, "steel_building_create", building);
    let r = run(&mut s, "steel_list", json!({}));
    assert!((r["covered"].as_f64().unwrap() - 144.0).abs() < 1e-6, "{}", r["covered"]);
}

/// Tried or made, the same holes at the same distances.
#[test]
fn a_joint_is_measured_before_it_is_made() {
    let mut s = Session::default();
    let (_, beam) = portal(&mut s);
    let params = json!({"thickness": 0.0063, "width": 0.2, "gauge": 0.12, "first": 0.075, "spacing": 0.075,
        "rows": 3, "columns": 2, "bolt_diameter": 0.019, "edge": 0.04});
    let tried = run(&mut s, "connection_try", json!({"kind": "end_plate", "member": beam, "params": params}));
    let room = |v: &Value, of: &str| v["rooms"].as_array().unwrap().iter().find(|r| r["of"] == of).unwrap().clone();
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-6;
    // A plate as high as the beam (355): its last row at 225, 130 from its bottom.
    let end = room(&tried, "end");
    assert!(near(&end["edge"], 0.04) && near(&end["edge_far"], 0.13), "{end}");
    assert!(near(&end["apart"], 0.075) && near(&end["apart_far"], 0.075), "{end}");
    // The column ends with the beam, its first row 75 under; farther apart, by the flange 308 wide.
    assert!(near(&room(&tried, "support")["edge"], 0.075), "{tried}");
    let mut wide = params.clone();
    (wide["width"], wide["gauge"]) = (json!(0.28), json!(0.2));
    let other = run(&mut s, "connection_try", json!({"kind": "end_plate", "member": beam, "params": wide}));
    assert!(near(&room(&other, "support")["edge"], (0.308 - 0.2) / 2.0), "{other}");
    let made = run(&mut s, "connections_create", json!({"kind": "end_plate", "members": [beam], "params": params}));
    assert_eq!(ids(&made["members"]), vec![beam, beam]);
    let got = run(&mut s, "element_get", json!({"id": ids(&made["created"])[0]}));
    assert_eq!(got["derived"]["rooms"], tried["rooms"]);
    // Bolts through the beam's web, from its end.
    let tab = json!({"rows": 3, "standoff": 0.075, "clearance": 0.010});
    let tried = run(&mut s, "connection_try", json!({"kind": "fin_plate", "member": beam, "params": tab}));
    assert!(near(&room(&tried, "member")["edge"], 0.065), "{tried}");
    let r = run(&mut s, "connection_try", json!({"kind": "beam_splice", "member": beam}));
    assert_eq!(r["warning"], "no_partner");
}

/// A steel stair is of steel whatever the project had, and is weighed.
#[test]
fn a_steel_stair_is_in_the_list() {
    let mut s = Session::default();
    let t = run(&mut s, "steel_stair_type_create", json!({"grating": 25}));
    assert_eq!(run(&mut s, "steel_stair_type_create", json!({"grating": 25})), t, "made once");
    let id =
        id_of(&run(&mut s, "stair_create", json!({"start": [0, 0], "direction": 90, "type": t["type"], "height": 3})));
    let r = run(&mut s, "steel_list", json!({}));
    let piece = r["pieces"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("{r}")).clone();
    // Two stringers of 250 x 9,5 up 3 m and 3,5 m along, and 14 or 15 treads of 0,8 x 0,25 m at 25 kg/m².
    let stringers = 2.0 * 4.6 * 0.25 * 0.0095 * 7850.0;
    let mass = piece["mass"].as_f64().unwrap();
    assert!((mass - stringers - 14.0 * 5.0).abs() < 0.15 * mass, "{mass} against {}", stringers + 70.0);
    assert!(s.execute("steel_stair_type_create", json!({"max_riser": 0.3})).is_err());
}

/// Each thing welded has its arrow, a gusset is dimensioned along its brace,
/// and a joint inside a column's flanges is seen past the nearer one.
#[test]
fn a_detail_shows_what_is_welded_bolted_and_hidden() {
    let mut s = Session::default();
    let (_, beam) = portal(&mut s);
    let angle = kind(&mut s, "beam", "L-LAM", "L 76x6,4");
    let cross = kind(&mut s, "beam", "W", "W200x15");
    let brace = id_of(&run(&mut s, "brace_create", json!({"start": [0, 0, 0.1], "end": [6, 0, 2.8], "type": angle})));
    let at_web =
        id_of(&run(&mut s, "beam_create", json!({"start": [0, 0], "end": [0, 4], "type": cross, "top_offset": 3})));
    let detail = |s: &mut Session, kind: &str, member: u64, params: Value| -> cc_core::ViewId {
        let args = json!({"kind": kind, "members": [member], "end": "start", "params": params});
        let made = run(s, "connections_create", args);
        let c = *ids(&made["created"]).first().unwrap_or_else(|| panic!("{kind}: {made}"));
        cc_core::ViewId(id_of(&run(s, "view_create", json!({"kind": "joint_detail", "connection": c}))))
    };
    let gusset = detail(
        &mut s,
        "gusset",
        brace,
        json!({"columns": 3, "spacing": 0.06, "edge": 0.03, "bolt_diameter": 0.016, "weld": 0.006}),
    );
    let says = texts(&mut s, gusset.0);
    let count = |all: &[String], what: &str| all.iter().filter(|t| *t == what).count();
    // Its bolts and its end along the brace; its fillets on the column (the beam is not there yet).
    assert_eq!((count(&says, "60"), count(&says, "30")), (2, 1), "{says:?}");
    assert!(count(&says, "6") >= 1, "{says:?}");
    let rigid = json!({"thickness": 0.0315, "width": 0.2, "gauge": 0.1, "pitch": 0.04, "extend_top": 0.02,
        "extend_bottom": 0.02, "bolt_diameter": 0.025, "weld": 0.007, "penetration": true, "stiffener": 0.0095});
    let plate = detail(&mut s, "end_plate", beam, rigid);
    let says = texts(&mut s, plate.0);
    // The web's fillet and the stiffeners', and the flanges' full penetration.
    assert_eq!(count(&says, "7"), 2, "{says:?}");
    let shear = json!({"thickness": 0.0063, "width": 0.16, "gauge": 0.1, "first": 0.05, "spacing": 0.06, "rows": 2,
        "bolt_diameter": 0.016, "weld": 0.005});
    let inside = detail(&mut s, "end_plate", at_web, shear);
    // Its elevation, the first view, is cut before the plate; one on the flange is seen whole.
    let cuts = |s: &mut Session, v: cc_core::ViewId| {
        let d = s.drawing(v).unwrap();
        let middle = d.bounds().map(|(lo, hi)| (lo.x + hi.x) / 2.0).unwrap();
        let cut = |p: &&cc_views::Prim| match p {
            cc_views::Prim::Line { a, style, .. } => *style == cc_views::LineStyle::Cut && a.x < middle,
            _ => false,
        };
        d.prims.iter().filter(cut).count()
    };
    assert!(cuts(&mut s, inside) > 0 && cuts(&mut s, plate) == 0);
}

/// An open cold formed section is no tube: it is bolted by its web, or not at all.
#[test]
fn an_open_section_is_not_slotted_on_a_gusset() {
    let mut s = Session::default();
    portal(&mut s);
    for row in ["Ue 150x60x20x2,00", "Ue 100x50x17x2,00"] {
        let open = kind(&mut s, "beam", "NBR6355-Ue", row);
        let line = json!({"start": [0, 0, 0.1], "end": [6, 0, 2.8], "type": open});
        let brace = id_of(&run(&mut s, "brace_create", line));
        let r = run(&mut s, "connections_create", json!({"kind": "gusset", "members": [brace]}));
        for id in ids(&r["created"]) {
            let got = run(&mut s, "element_get", json!({"id": id}));
            assert!(got["derived"]["bolt_count"].as_u64().unwrap() > 0, "{row}: {got}");
        }
        run(&mut s, "elements_delete", json!({"ids": [brace]}));
    }
}

/// What was there before the work is weighed apart.
#[test]
fn existing_steel_is_weighed_apart() {
    let mut s = Session::default();
    let (columns, _) = portal(&mut s);
    let all = run(&mut s, "steel_list", json!({}));
    let one = all["members"].as_array().unwrap().iter().find(|m| m["id"] == columns[0]).unwrap()["mass"].clone();
    let phases = run(&mut s, "phases_list", json!({}));
    let first = phases.as_array().or(phases["phases"].as_array()).unwrap()[0]["id"].clone();
    run(&mut s, "elements_phase_set", json!({"ids": [columns[0]], "created": first}));
    let now = run(&mut s, "steel_list", json!({}));
    assert_eq!(now["existing"], one, "{now}");
    assert_eq!(now["members"].as_array().unwrap().len(), all["members"].as_array().unwrap().len() - 1);
}

/// A detail in color: the plates in dark graphite, each with its number, its
/// line in the list and its own drawing.
#[test]
fn a_detail_shows_each_plate_in_graphite_with_its_number() {
    let mut s = Session::default();
    let (_, beam) = portal(&mut s);
    let params = json!({"rows": 3, "bolt_diameter": 0.019, "hole": 0.021, "spacing": 0.075, "edge": 0.04,
        "first": 0.075, "standoff": 0.075, "clearance": 0.01, "thickness": 0.0063, "weld": 0.005, "gauge": 0.091,
        "penetration": true, "flange_thickness": 0.016, "flange_rows": 3, "flange_first": 0.05});
    let args = json!({"kind": "flange_plates", "members": [beam], "end": "start", "params": params});
    let made = run(&mut s, "connections_create", args);
    let c = *ids(&made["created"]).first().unwrap_or_else(|| panic!("{made}"));
    let v = id_of(&run(&mut s, "view_create", json!({"kind": "joint_detail", "connection": c})));
    let says = texts(&mut s, v);
    // Two flange plates alike and the one of the web: two numbers, in a view and in the list.
    for n in ["1", "2"] {
        assert!(says.iter().filter(|t| *t == n).count() >= 1, "{n}: {says:?}");
        assert!(says.iter().any(|t| t.starts_with(&format!("{n} – "))), "{n}: {says:?}");
    }
    assert!(says.iter().any(|t| t.contains("(2x)")) && !says.iter().any(|t| t.starts_with("3 – ")), "{says:?}");
    // Its sides and what is from hole to hole: 240 with 50, 75, 75 and 40.
    assert!(["240", "50", "75", "40"].iter().all(|n| says.iter().any(|t| t == n)), "{says:?}");
    let d = s.drawing(cc_core::ViewId(v)).unwrap();
    let graphite = d.prims.iter().any(|p| matches!(p, cc_views::Prim::Fill { color: [83, 94, 106, 255], .. }));
    assert!(graphite, "the legend's plate");
}
