//! Reinforcement placed bar by bar, as a structural design works it out:
//! each set takes a part of its beam, column or slab.

use super::rebar::{bar_type, stirrup_hooks};
use super::{add_element, edit, ids_json};
use crate::error::{EngineError, Result};
use crate::refs::{self, Ref, finite};
use crate::registry::{Command, CommandKind};
use crate::session::Session;
use crate::t;
use cc_core::{BarFace, Category, ElementId, ElementKind, Placement, Project, Rebar, RebarLayout, wall_bars};
use glam::{DVec2, DVec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One set of equal bars and where it lies.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct PlacedSet {
    /// The beam, column, floor or foundation slab the bars are in; for `drawn`, also a footing, a
    /// cap, a wall, a pile, a stair or a ramp.
    pub host: u64,
    /// `top` or `bottom` (bars along a beam), `perimeter` (a column's vertical bars), `sides`
    /// (a beam's skin bars), `stirrups`, `girders` (the diagonals of lattice girders along a
    /// beam, `spacing` being their pitch), `slab_top` or `slab_bottom` (straight bars of a slab),
    /// or `drawn` (the lines of `bars`).
    pub layout: String,
    /// Bar type id or name (default: the type nearest `diameter`).
    #[serde(default, rename = "type")]
    pub type_ref: Option<Ref>,
    /// Bar diameter, meters, when no type is given (default 0.01).
    #[serde(default)]
    pub diameter: Option<f64>,
    /// Bars of the set (default 2; 4 in a column; for `sides`, on each face).
    #[serde(default)]
    pub count: Option<u32>,
    /// Distance between stirrups or between the bars of a slab, meters.
    #[serde(default)]
    pub spacing: Option<f64>,
    /// `girders`: how high the top chord is over the bottom ones, meters.
    #[serde(default)]
    pub height: Option<f64>,
    /// `girders`: how far apart the two bottom chords are, meters (default 0.08).
    #[serde(default)]
    pub width: Option<f64>,
    /// Concrete cover, meters (default: the project's).
    #[serde(default)]
    pub cover: Option<f64>,
    /// Beams and columns: where the bars start, meters along the beam from its start (which may
    /// be negative: into the support and the next span) or up from the column's base.
    #[serde(default)]
    pub from: Option<f64>,
    /// Where they end, measured the same way (which may be past the beam's end or the column's
    /// top). Given with `from`.
    #[serde(default)]
    pub to: Option<f64>,
    /// Beams: the leg of a 90° bend at the start and at the end of the bars, meters, measured to
    /// the line of the bar, towards the middle of the section (default 0: straight); those of
    /// the sides bend across the beam.
    #[serde(default)]
    pub legs: Option<[f64; 2]>,
    /// Beams: the layer the bars are in, 0 (default) next to the face.
    #[serde(default)]
    pub layer: Option<u32>,
    /// Beams: where each bar stands across the section, meters to the left of the axis (default:
    /// spread over the width); as many as there are bars.
    #[serde(default)]
    pub across: Option<Vec<f64>>,
    /// Slabs: the outline of the part of the slab the bars lie in, in plan (default: the whole
    /// slab).
    #[serde(default)]
    pub region: Option<Vec<[f64; 2]>>,
    /// Slabs: the bars fill `region` even past the edge of the slab, both ends of each bent by
    /// `edge_hook` (default false).
    #[serde(default)]
    pub past_edge: Option<bool>,
    /// `drawn`: the line of each bar, model meters; closed when its last point is its first.
    #[serde(default)]
    pub bars: Option<Vec<Vec<[f64; 3]>>>,
    /// Slabs: the direction of the bars, degrees from the plan's X axis (default 0).
    #[serde(default)]
    pub angle: Option<f64>,
    /// Slabs: the bars lie inside those of the other direction of their layer (default false).
    #[serde(default)]
    pub inner: Option<bool>,
    /// Slabs: the bend of the ends on the slab's edge, meters, as in `slab_rebar_create`.
    #[serde(default)]
    pub edge_hook: Option<f64>,
    /// The same at the end the bars go to along `angle`, when it is another
    /// (default: as `edge_hook`).
    #[serde(default)]
    pub edge_hook_far: Option<f64>,
    /// Columns: the bars on each face, as in `rebar_create`.
    #[serde(default)]
    pub faces: Option<Vec<u32>>,
    /// Columns: which of the bars around the section the set has, as in `rebar_create`.
    #[serde(default)]
    pub part: Option<String>,
    /// Beams: vertical legs of the stirrups, an even number (default 2).
    #[serde(default)]
    pub stirrup_legs: Option<u32>,
    /// `stirrups`: the angle of the closing hooks, degrees (default 135; 0 for none).
    #[serde(default)]
    pub hook: Option<f64>,
    /// `stirrups`: the straight end of each hook, bar diameters (default 10).
    #[serde(default)]
    pub tail: Option<f64>,
    /// The part of the structure the set belongs to, which schedules filter and group by.
    #[serde(default)]
    pub partition: Option<String>,
}

/// Place sets of bars where a design wants them, all in one undo step: along
/// a part of a beam or of a column (`from`, `to`), over a support, in a
/// further layer, or in a part of a slab (`region`). Stirrups at several
/// spacings along a beam are several sets, one after another. The sets in
/// `remove` go in the same step. Lengths are taken as given: nothing is
/// anchored or spliced by itself.
#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct RebarPlace {
    /// The sets to place.
    #[serde(default)]
    pub sets: Vec<PlacedSet>,
    /// Reinforcement sets to take away first (ids).
    #[serde(default)]
    pub remove: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Host {
    Beam,
    Column,
    Slab,
}

fn host(p: &Project, id: u64) -> Result<(ElementId, Host)> {
    let id = refs::element(p, id)?;
    match p.element(id).map(|e| &e.kind) {
        Some(ElementKind::Beam(_)) => Ok((id, Host::Beam)),
        Some(ElementKind::Column(_)) => Ok((id, Host::Column)),
        Some(ElementKind::Floor(_)) => Ok((id, Host::Slab)),
        Some(ElementKind::Foundation(f)) if matches!(f.shape, cc_core::FoundationShape::Slab { .. }) => {
            Ok((id, Host::Slab))
        }
        _ => Err(EngineError::invalid(format!("element {id:?} is not a beam, a column or a slab"))),
    }
}

/// The middle of the box of a slab's boundary: where regions are kept from.
fn middle(p: &Project, id: ElementId) -> DVec2 {
    let outline: &[DVec2] = match p.element(id).map(|e| &e.kind) {
        Some(ElementKind::Floor(f)) => &f.boundary,
        Some(ElementKind::Foundation(f)) => match &f.shape {
            cc_core::FoundationShape::Slab { boundary } => boundary,
            _ => &[],
        },
        _ => &[],
    };
    let lo = outline.iter().fold(DVec2::INFINITY, |m, q| m.min(*q));
    let hi = outline.iter().fold(DVec2::NEG_INFINITY, |m, q| m.max(*q));
    (lo + hi) * 0.5
}

impl PlacedSet {
    /// The bars of `drawn`, from where their host stands.
    fn drawn(&self, p: &Project) -> Result<(ElementId, cc_core::ElementTypeId, Rebar)> {
        let id = refs::element(p, self.host)?;
        let host = p.element(id).and_then(|e| p.rebar_anchor(e));
        let Some((at, turn)) = host else {
            return Err(EngineError::invalid(format!("`drawn` bars do not go in element {}", self.host)));
        };
        let back = DVec2::from_angle(-turn);
        let bars = self.bars.iter().flatten().map(|b| {
            b.iter()
                .map(|q| {
                    let v = DVec3::from_array(*q) - at;
                    back.rotate(v.truncate()).extend(v.z)
                })
                .collect()
        });
        let layout = RebarLayout::Drawn { bars: bars.collect(), spacing: self.spacing.unwrap_or(0.0) };
        let type_id = match &self.type_ref {
            Some(r) => refs::type_of(p, Category::Rebar, Some(r))?,
            None => bar_type(p, finite(self.diameter.unwrap_or(0.01), "diameter")?)?,
        };
        let cover = finite(self.cover.unwrap_or(p.defaults().rebar[0]), "cover")?.max(0.0);
        let set = Rebar {
            partition: super::rebar::partition_arg(self.partition.as_deref())?,
            ..Rebar::new(id, layout, cover)
        };
        if !set.is_valid() {
            return Err(EngineError::invalid(format!("the `bars` of a set in element {} cannot be used", self.host)));
        }
        Ok((id, type_id, set))
    }

    fn kind(&self, p: &Project) -> Result<(ElementId, cc_core::ElementTypeId, Rebar)> {
        if self.layout == "drawn" {
            return self.drawn(p);
        }
        if self.bars.is_some() {
            return Err(EngineError::invalid("`bars` goes with the layout `drawn`"));
        }
        let (id, host) = host(p, self.host)?;
        let count = self.count.unwrap_or(if host == Host::Column { 4 } else { 2 });
        let count = self.across.as_ref().map_or(count, |a| a.len() as u32);
        if !(1..=200).contains(&count) {
            return Err(EngineError::invalid("count must be between 1 and 200"));
        }
        let spacing = || {
            let s = finite(self.spacing.unwrap_or(p.defaults().rebar[1]), "spacing")?;
            if s < wall_bars::MIN_SPACING {
                return Err(EngineError::invalid("spacing must be at least 0.02"));
            }
            Ok(s)
        };
        let straight = |top| -> Result<RebarLayout> {
            Ok(RebarLayout::SlabStraight {
                top,
                angle_deg: finite(self.angle.unwrap_or(0.0), "angle")?,
                spacing: spacing()?,
                inner: self.inner.unwrap_or(false),
                hook: finite(self.edge_hook.unwrap_or(0.0), "edge_hook")?,
                hook_far: self.edge_hook_far.map(|v| finite(v, "edge_hook_far")).transpose()?,
            })
        };
        let layout = match (self.layout.as_str(), host) {
            ("top", Host::Beam) => RebarLayout::Longitudinal { face: BarFace::Top, count },
            ("bottom", Host::Beam) => RebarLayout::Longitudinal { face: BarFace::Bottom, count },
            ("perimeter", Host::Column) => RebarLayout::Longitudinal { face: BarFace::Perimeter, count },
            ("sides", Host::Beam) => RebarLayout::Sides { count, spacing: 0.0 },
            ("girders", Host::Beam) => RebarLayout::Girders {
                count: self.across.as_ref().map_or(self.count.unwrap_or(1), |a| a.len() as u32),
                pitch: spacing()?,
                height: finite(self.height.ok_or_else(|| EngineError::invalid("girders need a `height`"))?, "height")?,
                width: finite(self.width.unwrap_or(0.08), "width")?,
            },
            ("stirrups", Host::Beam | Host::Column) => {
                RebarLayout::Stirrups { spacing: spacing()?, hooks: stirrup_hooks(self.hook, self.tail)? }
            }
            ("slab_top", Host::Slab) => straight(true)?,
            ("slab_bottom", Host::Slab) => straight(false)?,
            (other, _) => {
                return Err(EngineError::invalid(format!("`{other}` bars do not go in element {}", self.host)));
            }
        };
        let type_id = match &self.type_ref {
            Some(r) => refs::type_of(p, Category::Rebar, Some(r))?,
            None => bar_type(p, finite(self.diameter.unwrap_or(0.01), "diameter")?)?,
        };
        let span = match (self.from, self.to) {
            (Some(a), Some(b)) => Some((a, b)),
            (None, None) => None,
            _ => return Err(EngineError::invalid("`from` and `to` go together")),
        };
        if span.is_some() && host == Host::Slab {
            return Err(EngineError::invalid("a slab's bars take a `region`, not `from` and `to`"));
        }
        let from = middle(p, id);
        let placement = Placement {
            span,
            legs: self.legs.unwrap_or_default(),
            layer: self.layer.unwrap_or(0),
            across: self.across.clone().unwrap_or_default(),
            region: self.region.iter().flatten().map(|q| DVec2::new(q[0], q[1]) - from).collect(),
            past_edge: self.past_edge.unwrap_or(false) && self.region.is_some(),
        };
        if host != Host::Beam && (self.legs.is_some() || self.layer.is_some() || self.across.is_some()) {
            return Err(EngineError::invalid("`legs`, `layer` and `across` go with the bars of a beam"));
        }
        if host != Host::Slab && self.region.is_some() {
            return Err(EngineError::invalid("`region` goes with the bars of a slab"));
        }
        if !placement.is_valid() {
            return Err(EngineError::invalid("the bars are placed out of range"));
        }
        let legs = self.stirrup_legs.unwrap_or(2);
        if !Rebar::legs_are_valid(legs)
            || (legs != 2 && !(host == Host::Beam && matches!(layout, RebarLayout::Stirrups { .. })))
        {
            return Err(EngineError::invalid("`stirrup_legs` is an even number, for the stirrups of a beam"));
        }
        let faces = super::rebar::face_bars(p, id, self.faces.as_deref(), None)?;
        let cover = finite(self.cover.unwrap_or(p.defaults().rebar[0]), "cover")?.max(0.0);
        let part = match self.part.as_deref() {
            None => cc_core::BarPart::All,
            Some(name) => super::rebar::part_arg(
                name,
                host == Host::Column && matches!(layout, RebarLayout::Longitudinal { .. }),
            )?,
        };
        let set = Rebar {
            legs,
            part,
            faces,
            partition: super::rebar::partition_arg(self.partition.as_deref())?,
            placement: Some(placement),
            ..Rebar::new(id, layout, cover)
        };
        if !set.is_valid() {
            return Err(EngineError::invalid(format!("the values of a set in element {} are out of range", self.host)));
        }
        Ok((id, type_id, set))
    }
}

impl Command for RebarPlace {
    const NAME: &'static str = "rebar_place";
    const KIND: CommandKind = CommandKind::Edit;
    fn run(self, s: &mut Session) -> Result<Value> {
        let p = s.project();
        if self.sets.is_empty() && self.remove.is_empty() {
            return Err(EngineError::invalid("no sets given"));
        }
        let gone: Vec<ElementId> = self.remove.iter().map(|id| refs::element(p, *id)).collect::<Result<_>>()?;
        if gone.iter().any(|id| p.element(*id).is_none_or(|e| e.category() != Category::Rebar)) {
            return Err(EngineError::invalid("`remove` takes reinforcement sets"));
        }
        let sets: Vec<_> = self.sets.iter().map(|x| x.kind(p)).collect::<Result<_>>()?;
        let levels: Vec<_> = sets.iter().filter_map(|(id, ..)| p.element(*id).map(|e| e.level)).collect();
        let ids = edit(s, t!("tx-create-rebar"), |e| {
            for id in &gone {
                e.remove_element(*id);
            }
            Ok(sets
                .into_iter()
                .zip(levels)
                .map(|((_, type_id, set), level)| add_element(e, level, type_id, ElementKind::Rebar(set)))
                .collect::<Vec<_>>())
        })?;
        Ok(json!({ "ids": ids_json(&ids) }))
    }
}
