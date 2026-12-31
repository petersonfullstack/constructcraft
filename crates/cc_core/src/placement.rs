//! Where a set of bars lies within its host when a design says so: from one
//! place to another along a beam or up a column, in a part of a slab, in a
//! further layer, with bent ends of its own. Sets without a placement fill
//! their host, as `rebar_create` makes them.

use glam::DVec2;
use serde::{Deserialize, Serialize};

/// The part of its host a set takes (see the module documentation).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Placement {
    /// Beams and columns: where the bars start and end, meters along the
    /// beam's axis from its start, or up from the column's base. The bars
    /// along the host may start before it and end past it (over a support,
    /// into the next span or storey); stirrups and ties stay between the two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<(f64, f64)>,
    /// The leg of a 90° bend at each end of the bars along a beam, meters (0:
    /// a straight end), measured to the line of the bar: towards the middle
    /// of the section.
    #[serde(default, skip_serializing_if = "no_legs")]
    pub legs: [f64; 2],
    /// Beams: the layer the bars are in, 0 for the one next to the face.
    #[serde(default, skip_serializing_if = "is_first")]
    pub layer: u32,
    /// Beams: where each bar stands across the section, meters to the left
    /// of the axis (empty: spread over the width).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub across: Vec<f64>,
    /// Slabs: the outline of the part the bars lie in, from the middle of
    /// the slab's box (empty: the whole slab).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub region: Vec<DVec2>,
    /// Slabs: the bars fill the region even past the edge of the slab (over
    /// a beam into the next slab), each of their ends bent by the layout's
    /// hook.
    #[serde(default, skip_serializing_if = "is_not")]
    pub past_edge: bool,
}

fn is_not(v: &bool) -> bool {
    !*v
}

fn no_legs(legs: &[f64; 2]) -> bool {
    *legs == [0.0; 2]
}

fn is_first(layer: &u32) -> bool {
    *layer == 0
}

impl Placement {
    /// Farthest a bar may start or end from its host's start, meters.
    pub const MAX_REACH: f64 = 1000.0;
    /// Longest leg of a bent end, meters.
    pub const MAX_LEG: f64 = 5.0;
    /// Most layers of a beam's bars.
    pub const MAX_LAYER: u32 = 20;
    /// Most bars placed across a beam, and most points of a region.
    pub const MAX_POINTS: usize = 200;

    /// Whether every value can be used.
    pub fn is_valid(&self) -> bool {
        let reach = |v: f64| v.is_finite() && v.abs() <= Self::MAX_REACH;
        self.span.is_none_or(|(a, b)| reach(a) && reach(b) && b - a > 1e-3)
            && self.legs.iter().all(|l| l.is_finite() && (0.0..=Self::MAX_LEG).contains(l))
            && self.layer < Self::MAX_LAYER
            && self.across.len() <= Self::MAX_POINTS
            && self.across.iter().all(|v| reach(*v))
            && (self.region.is_empty() || self.region.len() >= 3)
            && self.region.len() <= Self::MAX_POINTS
            && self.region.iter().all(|p| reach(p.x) && reach(p.y))
    }
}
