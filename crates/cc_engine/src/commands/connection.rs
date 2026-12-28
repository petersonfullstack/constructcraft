//! Steel and timber connections (see `cc_core::connection`): placing them
//! on member ends, the checks `element_set` runs on them and the values
//! `element_get` derives.

use super::{add_element, edit, ids_json};
use crate::error::{EngineError, Result};
use crate::refs::{self, Ref};
use crate::registry::{Command, CommandKind};
use crate::session::Session;
use crate::t;
use cc_core::connection::{self as cn, Connection, ConnectionKind, ConnectionParams, JointSpec, MemberEnd};
use cc_core::{Category, ElementId, ElementKind, ElementType, ElementTypeId, LevelId, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The type a project gets with its first connection.
pub fn new_connection_type(id: ElementTypeId) -> ElementType {
    cn::host_type(id, t!("tpl-type-connection"))
}

fn kind_arg(code: &str) -> Result<ConnectionKind> {
    ConnectionKind::from_code(code).ok_or_else(|| {
        let codes: Vec<&str> = ConnectionKind::ALL.iter().map(|k| k.code()).collect();
        EngineError::invalid(format!("unknown kind '{code}' ({})", codes.join(", ")))
    })
}

/// `kind`'s defaults with `patch` merged in, every name known and every value in range.
pub(crate) fn params_arg(kind: ConnectionKind, patch: &Value) -> Result<ConnectionParams> {
    let defaults = kind.defaults();
    let known = serde_json::to_value(defaults).map_err(|e| EngineError::invalid(e.to_string()))?;
    let (Value::Object(given), Value::Object(names)) = (patch, &known) else {
        return Err(EngineError::invalid("params must be an object"));
    };
    if let Some(bad) = given.keys().find(|k| !names.contains_key(*k)) {
        let all: Vec<&String> = names.keys().collect();
        return Err(EngineError::invalid(format!("unknown parameter '{bad}' ({all:?})")));
    }
    let params: ConnectionParams = super::patch_value(&defaults, patch)?;
    params.check().map_err(EngineError::invalid)?;
    Ok(params)
}

/// Place steel or timber connections of one `kind` at every member end that
/// suits it: `base_plate` under columns and `column_splice` under those that
/// stand on another; `end_plate`, `flange_plates`, `flange_welds`, `knee`
/// (a rafter's end plate with a haunch) and `timber_bolts` at beam ends that
/// stop at a column; `fin_plate` and `clip_angle` at beam ends at a column or
/// another beam, whose flanges the beam is notched for; `beam_splice` where
/// two beams meet in line; `gusset` at brace ends; `hanger` at beam ends at
/// another beam. Ends that already have a connection are skipped, unless
/// `replace`. Plates and bolts follow their member, which is cut to them.
/// One undo step; returns the new ids (`created`) and the member of each
/// (`members`), how many ends were `skipped` and whose (`skipped_members`),
/// and the ends it does not go on (`refused`: `member`, `end` and `why`).
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ConnectionsCreate {
    /// `base_plate`, `end_plate`, `fin_plate`, `timber_bolts`, `hanger`, `clip_angle`, `flange_plates`,
    /// `flange_welds`, `beam_splice`, `column_splice`, `gusset` or `knee`.
    pub kind: String,
    /// Column ids (base plates and column splices) or beam ids (the other kinds); default: every one of `level`.
    #[serde(default)]
    pub members: Vec<u64>,
    /// Level id or name when no `members` are given (default: the active level, else every level); ignored with `members`.
    #[serde(default)]
    pub level: Option<Ref>,
    /// Sizes to change from the kind's defaults, meters: `thickness`, `width` and `length` (0: from the
    /// member's section plus `edge`), `bolt_diameter`, `hole`, `rows` and `columns` (1 to 10), `spacing`,
    /// `gauge`, `gauge_outer`, `first`, `pitch`, `edge`, `edge_end`, `clearance`, `standoff`, `extend_top`,
    /// `extend_bottom`, `weld`, `weld_flange`, `penetration`, `web_penetration`, `shop_welded`, `leg`, `leg_thickness`,
    /// `flange_thickness`, `flange_width`, `flange_rows`, `flange_first`, `stiffener`, `haunch_length`,
    /// `haunch_depth`, `anchor_length`, `projection`, `grout`. Lengths are 0.001 to 2 (a haunch's up to 10);
    /// but for the first ones, 0 means none or worked out.
    #[serde(default)]
    pub params: Option<Value>,
    /// What it is made of and carries: `steel`, `bolts`, `electrode`, `standard` (texts) and `forces`
    /// (`n`, `v`, `m`: design values at the member's end, kN and kN·m). Its `profile` is written by itself:
    /// the member's, which its sizes are for.
    #[serde(default)]
    pub spec: Option<Value>,
    /// Beams: only their `start` or `end` (default: both).
    #[serde(default)]
    pub end: Option<String>,
    /// Put it in the place of the connection an end already has.
    #[serde(default)]
    pub replace: bool,
}

impl Command for ConnectionsCreate {
    const NAME: &'static str = "connections_create";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let kind = kind_arg(&self.kind)?;
        let params = match &self.params {
            Some(v) => params_arg(kind, v)?,
            None => kind.defaults(),
        };
        let spec: JointSpec = match &self.spec {
            Some(v) => super::from_value_strict(v.clone(), "spec")?,
            None => JointSpec::default(),
        };
        spec.check().map_err(EngineError::invalid)?;
        let only = match self.end.as_deref() {
            None => None,
            Some("start") => Some(MemberEnd::Start),
            Some("end") => Some(MemberEnd::End),
            Some(other) => return Err(EngineError::invalid(format!("unknown end '{other}' (start, end)"))),
        };
        let wanted = if kind.at_column() { Category::Column } else { Category::Beam };
        let p = s.project();
        let mut members: Vec<ElementId> = if self.members.is_empty() {
            let level = match &self.level {
                Some(r) => Some(refs::level(p, r)?),
                None => s.active_level(),
            };
            p.elements_of(wanted).filter(|e| level.is_none_or(|l| e.level == l)).map(|e| e.id).collect()
        } else {
            let mut out = Vec::new();
            for &raw in &self.members {
                let id = refs::element(p, raw)?;
                if p.element(id).map(|e| e.category()) != Some(wanted) {
                    let what = if kind.at_column() { "column" } else { "beam" };
                    return Err(EngineError::invalid(format!("element {raw} is not a {what}")));
                }
                out.push(id);
            }
            out
        };
        members.sort();
        members.dedup();
        let (p, geom) = s.project_and_geometry();
        let mut todo: Vec<(LevelId, Connection)> = Vec::new();
        let mut skipped: Vec<ElementId> = Vec::new();
        let mut old: Vec<ElementId> = Vec::new();
        let mut taken: Vec<(ElementId, MemberEnd)> = Vec::new();
        let mut refused: Vec<Value> = Vec::new();
        // The beams as they are without the connections to be replaced.
        let bare = self.replace.then(|| {
            let mut p = p.clone();
            p.elements.retain(|_, e| !matches!(&e.kind, ElementKind::Connection(c) if members.contains(&c.member)));
            cc_geom::ModelGeometry::build(&p).beams
        });
        let beams = bare.as_ref().unwrap_or(&geom.beams);
        for id in members {
            let Some(e) = p.element(id) else { continue };
            let ends: Vec<MemberEnd> = if kind.at_column() {
                vec![MemberEnd::Base]
            } else {
                // Not in the session geometry (a beam of an option not being shown): nothing to place on.
                if !beams.contains_key(&id) {
                    skipped.push(id);
                    continue;
                }
                let both = [MemberEnd::Start, MemberEnd::End];
                both.into_iter().filter(|end| only.is_none_or(|o| o == *end)).collect()
            };
            for end in ends {
                let there = p.connection_at(id, end);
                if (there.is_some() && !self.replace) || taken.contains(&(id, end)) {
                    skipped.push(id);
                    continue;
                }
                let mut c = Connection::new(id, end, kind);
                (c.params, c.spec) = (params, spec.clone());
                c.spec.profile = profile_of(p, id);
                let made = cc_geom::connection::connection_geom(p, beams, ElementId(0), &c);
                if let Some(why) = made.warning {
                    refused.push(json!({"member": id.0, "end": end.code(), "why": why.code()}));
                    continue;
                }
                // A splice takes the end of both its members.
                if let Some(other) = made.partner.filter(|_| kind == ConnectionKind::BeamSplice) {
                    if p.connection_at(other.0, other.1).is_some_and(|c| !old.contains(&c)) {
                        skipped.push(id);
                        continue;
                    }
                    taken.push(other);
                }
                old.extend(there);
                todo.push((e.level, c));
            }
        }
        if todo.is_empty() {
            return Ok(json!({
                "created": [], "members": [], "skipped": skipped.len(), "skipped_members": ids_json(&skipped),
                "refused": refused,
            }));
        }
        let on: Vec<ElementId> = todo.iter().map(|(_, c)| c.member).collect();
        let host_type = p.default_type(Category::Connection);
        let created = edit(s, t!("tx-create-connections"), |e| {
            for id in old {
                e.remove_element(id);
            }
            let type_id = match host_type {
                Some(t) => t,
                None => {
                    let id = ElementTypeId(e.alloc_id());
                    e.add_type(new_connection_type(id))
                }
            };
            Ok(todo
                .into_iter()
                .map(|(level, c)| add_element(e, level, type_id, ElementKind::Connection(c)))
                .collect::<Vec<_>>())
        })?;
        Ok(json!({
            "created": ids_json(&created), "members": ids_json(&on), "skipped": skipped.len(),
            "skipped_members": ids_json(&skipped), "refused": refused,
        }))
    }
}

/// A connection given other sizes is no longer the one its mark says: the
/// next drawings number it again.
pub(crate) fn forget_mark(x: &mut cc_core::Element, new: &ElementKind) {
    if matches!(x.kind, ElementKind::Connection(_)) && x.kind != *new {
        x.mark.clear();
    }
}

/// What a member's section is called, "" without a name.
fn profile_of(p: &Project, id: ElementId) -> String {
    let ty = p.element(id).and_then(|e| p.element_type(e.type_id));
    ty.and_then(|t| cc_views::section_label(p, &t.data)).unwrap_or_default()
}

/// What a connection would be, without placing it: the values `element_get`
/// derives (`plates`, `bolt_count`, `rooms`…) for the first end of `member`
/// it goes on, with that `end`; else the `warning`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionTry {
    /// As `connections_create` has it.
    pub kind: String,
    /// The column or the beam.
    pub member: u64,
    /// Beams: only their `start` or `end` (default: the first it goes on).
    #[serde(default)]
    pub end: Option<String>,
    /// Sizes to change from the kind's defaults, as `connections_create` has them.
    #[serde(default)]
    pub params: Option<Value>,
}

impl Command for ConnectionTry {
    const NAME: &'static str = "connection_try";
    const KIND: CommandKind = CommandKind::Query;
    fn run(self, s: &mut Session) -> Result<Value> {
        let kind = kind_arg(&self.kind)?;
        let params = self.params.as_ref().map_or(Ok(kind.defaults()), |v| params_arg(kind, v))?;
        let ends = match self.end.as_deref() {
            _ if kind.at_column() => vec![MemberEnd::Base],
            None => vec![MemberEnd::Start, MemberEnd::End],
            Some("start") => vec![MemberEnd::Start],
            Some("end") => vec![MemberEnd::End],
            Some(other) => return Err(EngineError::invalid(format!("unknown end '{other}' (start, end)"))),
        };
        let id = refs::element(s.project(), self.member)?;
        let host = s.project().default_type(Category::Connection);
        let p = s.project();
        // Its member and what is round it, with no other connection.
        let near: Vec<ElementId> = {
            let bare = without_connections(p, |_| true);
            let beams = cc_geom::ModelGeometry::build(&bare).beams;
            let mut near = vec![id];
            for end in &ends {
                let mut c = Connection::new(id, *end, kind);
                c.params = params;
                let g = cc_geom::connection::connection_geom(&bare, &beams, ElementId(0), &c);
                near.extend(g.supports);
                near.extend(g.partner.map(|p| p.0));
            }
            near
        };
        let mut small = without_connections(p, |e| near.contains(&e.id));
        let Some((level, type_id)) = p.element(id).map(|e| (e.level, host.unwrap_or(e.type_id))) else {
            return Ok(json!({"warning": "missing_member"}));
        };
        let mut why = Value::Null;
        for end in ends {
            let mut c = Connection::new(id, end, kind);
            c.params = params;
            let new = ElementId(u64::MAX);
            small.elements.insert(new, super::new_element(new, level, type_id, ElementKind::Connection(c)));
            let geom = cc_geom::ModelGeometry::build(&small);
            let Some(g) = geom.connections.get(&new) else { continue };
            if let Some(w) = g.warning {
                why = json!(w.code());
                continue;
            }
            let mut out = serde_json::Map::new();
            derived(g, &mut out);
            measured(&small, &geom, g, &mut out);
            out.insert("end".into(), json!(end.code()));
            return Ok(Value::Object(out));
        }
        Ok(json!({"warning": why}))
    }
}

/// The columns and beams of a project that `keep` takes, and nothing else.
fn without_connections(p: &Project, keep: impl Fn(&cc_core::Element) -> bool) -> Project {
    let mut p = p.clone();
    p.elements.retain(|_, e| matches!(e.kind, ElementKind::Column(_) | ElementKind::Beam(_)) && keep(e));
    p
}

/// `element_set` on a connection: it keeps its member, end and kind, and
/// its sizes stay in range.
pub(crate) fn check(old: &Connection, new: &Connection) -> Result<()> {
    if (new.member, new.end, new.kind) != (old.member, old.end, old.kind) {
        return Err(EngineError::invalid("a connection keeps its member, end and kind: delete it and place another"));
    }
    new.params.check().and_then(|()| new.spec.check()).map_err(EngineError::invalid)
}

/// `rooms`: how far the holes of each plate, of the `member` and of the
/// `support`'s flange are from an edge and from one another.
pub(crate) fn measured(
    p: &Project,
    geom: &cc_geom::ModelGeometry,
    g: &cc_geom::connection::ConnectionGeom,
    out: &mut serde_json::Map<String, Value>,
) {
    let rooms: Vec<Value> = cc_geom::layout::rooms(p, geom, g)
        .iter()
        .map(|r| {
            json!({
                "of": r.of.code(), "thickness": r.thickness, "edge": r.edge, "edge_far": r.edge_far,
                "apart": r.apart, "apart_far": r.apart_far,
            })
        })
        .collect();
    out.insert("rooms".into(), json!(rooms));
}

/// `element_get`'s derived values of a connection; `short`: it lacks what
/// goes over the beam, for its column ends there.
pub(crate) fn derived(g: &cc_geom::connection::ConnectionGeom, out: &mut serde_json::Map<String, Value>) {
    let copes: Vec<Value> =
        g.copes.iter().map(|c| json!({"top": c.top, "length": c.length, "depth": c.depth})).collect();
    out.insert("copes".into(), json!(copes));
    out.insert("plate_volume".into(), json!(g.plate_volume()));
    out.insert("plate_mass".into(), json!(g.plate_mass()));
    out.insert("bolt_count".into(), json!(g.bolt_count()));
    out.insert("bolt_diameter".into(), json!(g.bolt_diameter));
    out.insert("bolt_length".into(), json!(g.bolt_length()));
    let plates: Vec<Value> = g
        .plates
        .iter()
        .map(|p| {
            let (t, w, l) = p.sizes();
            json!({"part": p.part.code(), "thickness": t, "width": w, "length": l, "holes": p.holes.len()})
        })
        .collect();
    out.insert("plates".into(), json!(plates));
    let welds: Vec<Value> = g
        .welds
        .iter()
        .map(|w| json!({"kind": w.kind.code(), "leg": w.leg, "length": w.length, "both": w.both, "field": w.field}))
        .collect();
    out.insert("welds".into(), json!(welds));
    out.insert("short".into(), json!(g.short));
    out.insert("partner".into(), json!(g.partner.map(|p| p.0.0)));
    out.insert("warning".into(), json!(g.warning.map(|w| w.code())));
}
