//! Slabs that are not solid: precast joists with a filler between them,
//! waffle slabs cast on forms, precast panels, hollow core panels and steel
//! decks. A floor type's [`SlabSystem`] says what is inside its structure
//! layer; the ribs, joists and voids themselves are laid out from each floor
//! when the geometry is built (see `cc_geom::slab_ribs`).

use crate::{Layer, LayerFunction, TypeData};
use serde::{Deserialize, Serialize};

/// How a slab is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum SlabKind {
    /// Precast joists (with a lattice girder or not), a filler between them and a topping.
    #[default]
    Joists,
    /// Ribs both ways or one way, cast on forms that are taken away.
    Waffle,
    /// Precast panels as wide as `module` under a topping, solid or with a filler over them.
    Panels,
    /// Panels as wide as `module` with round cores along them.
    HollowCore,
    /// A corrugated steel deck under the concrete.
    SteelDeck,
}

impl SlabKind {
    pub const ALL: [SlabKind; 5] =
        [SlabKind::Joists, SlabKind::Waffle, SlabKind::Panels, SlabKind::HollowCore, SlabKind::SteelDeck];

    pub fn key(self) -> &'static str {
        match self {
            SlabKind::Joists => "slab-joists",
            SlabKind::Waffle => "slab-waffle",
            SlabKind::Panels => "slab-panels",
            SlabKind::HollowCore => "slab-hollow-core",
            SlabKind::SteelDeck => "slab-steel-deck",
        }
    }

    /// The name commands use.
    pub fn code(self) -> &'static str {
        match self {
            SlabKind::Joists => "joists",
            SlabKind::Waffle => "waffle",
            SlabKind::Panels => "panels",
            SlabKind::HollowCore => "hollow_core",
            SlabKind::SteelDeck => "steel_deck",
        }
    }

    pub fn from_code(code: &str) -> Option<SlabKind> {
        Self::ALL.into_iter().find(|k| k.code() == code)
    }

    /// Whether its voids are filled with blocks that stay.
    pub fn takes_filler(self) -> bool {
        matches!(self, SlabKind::Joists | SlabKind::Panels)
    }
}

/// What stays between the ribs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SlabFiller {
    pub material: String,
    /// Length of one block along the joists, meters (0: cut to any length, as foam is).
    pub length: f64,
    /// What it weighs, kN per cubic meter of the room it takes.
    pub weight: f64,
}

/// What is inside a floor type's structure layer, meters. From the bottom:
/// `base`, then `fill` (the height of the blocks, the forms, the cores or the
/// deck's ribs), then `topping`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlabSystem {
    pub kind: SlabKind,
    pub base: f64,
    pub fill: f64,
    pub topping: f64,
    /// From the axis of a rib to that of the next, across the span.
    pub spacing: f64,
    /// Width of a rib at its bottom (of a hollow core panel: the least between two cores).
    pub rib: f64,
    /// Width of a rib at the topping (0: as at its bottom).
    pub rib_top: f64,
    /// Ribs the other way: from axis to axis (0: none). With `both` they are
    /// ribs of the slab itself; without it, stiffeners at most this far apart.
    pub cross_spacing: f64,
    pub cross_rib: f64,
    pub both: bool,
    /// Width of a precast panel (0: none).
    pub module: f64,
    /// The precast foot of a joist: its width and height (0: cast in place).
    pub foot_width: f64,
    pub foot_height: f64,
    /// The web of a joist that comes made over its foot, as reinforced and
    /// prestressed ones have (0: none, a lattice girder stands on it).
    pub web_width: f64,
    pub web_height: f64,
    /// Two joists side by side in each rib, where one does not carry it.
    pub twin: bool,
    /// The lattice girder of a joist or a panel, as its maker calls it.
    pub lattice: String,
    pub filler: Option<SlabFiller>,
    /// Thickness of a steel deck.
    pub sheet: f64,
    /// Solid concrete left along the beams and walls, and round the columns.
    pub solid_edge: f64,
    pub solid_column: f64,
    /// How far a joist or a panel goes onto its support.
    pub bearing: f64,
}

impl Default for SlabSystem {
    fn default() -> Self {
        Self {
            kind: SlabKind::Joists,
            base: 0.0,
            fill: 0.12,
            topping: 0.04,
            spacing: 0.42,
            rib: 0.09,
            rib_top: 0.0,
            cross_spacing: 0.0,
            cross_rib: 0.0,
            both: false,
            module: 0.0,
            foot_width: 0.13,
            foot_height: 0.03,
            web_width: 0.0,
            web_height: 0.0,
            twin: false,
            lattice: String::new(),
            filler: None,
            sheet: 0.0,
            solid_edge: 0.0,
            solid_column: 0.0,
            bearing: 0.0,
        }
    }
}

impl SlabSystem {
    /// Depth of the slab: its base, its fill and its topping.
    pub fn depth(&self) -> f64 {
        self.base + self.fill + self.topping
    }

    /// Whether its joists come made: else they are ribs cast in place.
    pub fn has_joists(&self) -> bool {
        self.kind == SlabKind::Joists && self.foot_width * self.foot_height + self.web_width * self.web_height > 0.0
    }

    /// A steel deck's own weight, kilograms per square meter of slab: its
    /// sheet as long as it is unfolded.
    pub fn deck_mass(&self) -> f64 {
        if self.kind != SlabKind::SteelDeck || self.spacing <= 0.0 {
            return 0.0;
        }
        let lean = (self.rib_at_top() - self.rib).abs() / 2.0;
        let folded = self.spacing + 2.0 * (self.fill.hypot(lean) - lean);
        self.sheet * 7850.0 * folded / self.spacing
    }

    /// Joists in each rib.
    pub fn joists_in_rib(&self) -> u32 {
        if self.twin { 2 } else { 1 }
    }

    /// Width of a rib at the topping.
    pub fn rib_at_top(&self) -> f64 {
        if self.rib_top > 0.0 { self.rib_top } else { self.rib }
    }

    /// Why the sizes make no slab, `None` when they do.
    pub fn problem(&self) -> Option<&'static str> {
        let size = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        let or_none = |v: f64, lo: f64, hi: f64| v == 0.0 || size(v, lo, hi);
        if !size(self.fill, 0.0, 2.0) || !size(self.base, 0.0, 1.0) || !size(self.topping, 0.0, 1.0) {
            return Some("the base, the fill and the topping go from 0 to 1 m (the fill to 2 m)");
        }
        if self.depth() < 0.02 {
            return Some("the slab has no depth");
        }
        if !or_none(self.module, 0.1, 5.0) {
            return Some("a panel is 0.1 to 5 m wide");
        }
        let rest = [self.solid_edge, self.solid_column, self.bearing];
        if rest.iter().any(|v| !size(*v, 0.0, 5.0)) || !size(self.sheet, 0.0, 0.01) {
            return Some("the solid bands and the bearing go up to 5 m, the deck's sheet to 10 mm");
        }
        // A panel with nothing over it but its topping.
        if self.fill == 0.0 {
            return (self.kind != SlabKind::Panels).then_some("the fill has no height");
        }
        if !size(self.spacing, 0.05, 5.0) || !size(self.rib, 0.001, 3.0) || !size(self.rib_top, 0.0, 3.0) {
            return Some("the ribs go from 5 cm to 5 m apart");
        }
        if self.rib.max(self.rib_top) > self.spacing - 0.01 {
            return Some("the ribs leave no room between them");
        }
        if self.kind == SlabKind::HollowCore && self.fill > self.spacing - self.rib + 1e-9 {
            return Some("the cores are wider than the room between them");
        }
        if !or_none(self.cross_spacing, 0.05, 20.0) || !size(self.cross_rib, 0.0, 3.0) {
            return Some("the cross ribs go from 5 cm to 20 m apart");
        }
        if self.cross_spacing > 0.0 && (self.cross_rib < 0.01 || self.cross_rib > self.cross_spacing - 0.01) {
            return Some("the cross ribs leave no room between them");
        }
        if self.both && self.cross_spacing == 0.0 {
            return Some("ribs both ways need the distance between the cross ones");
        }
        // A form leans in at its ends as at its sides.
        let lean = (self.rib_at_top() - self.rib).max(0.0);
        if self.both && self.cross_spacing - self.cross_rib - lean < 0.01 {
            return Some("the cross ribs leave no room between them");
        }
        let feet = or_none(self.foot_width, 0.02, 1.0) && size(self.foot_height, 0.0, 0.5);
        let feet_wide = self.foot_width * f64::from(self.joists_in_rib());
        if !feet || feet_wide > self.spacing || self.foot_height > self.depth() {
            return Some("the joist's foot does not fit between the joists");
        }
        let web = or_none(self.web_width, 0.02, 1.0) && size(self.web_height, 0.0, 1.0);
        if !web
            || self.web_width + if self.twin { self.foot_width } else { 0.0 } > self.rib_at_top().min(self.rib) + 1e-9
        {
            return Some("the joist's web is no wider than the rib it is in");
        }
        if self.foot_height + self.web_height > self.depth() + 1e-9 {
            return Some("the joist is higher than the slab");
        }
        if let Some(f) = &self.filler
            && !(size(f.length, 0.0, 10.0) && size(f.weight, 0.0, 30.0))
        {
            return Some("a block is up to 10 m long and weighs up to 30 kN/m³");
        }
        None
    }
}

/// The layer a system is inside of: the structure layer as deep as it is, by its index.
pub fn structure_layer(layers: &[Layer], system: &SlabSystem) -> Option<usize> {
    let depth = system.depth();
    layers.iter().position(|l| l.function == LayerFunction::Structure && (l.thickness - depth).abs() < 1e-6)
}

/// A floor type's system, with how far under the type's top its layer starts.
pub fn system_of(data: &TypeData) -> Option<(&SlabSystem, f64)> {
    let TypeData::Floor { layers, system: Some(s) } = data else { return None };
    let i = structure_layer(layers, s)?;
    Some((s, layers.iter().take(i).map(|l| l.thickness).sum()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_that_make_no_slab_are_told() {
        let good = SlabSystem::default();
        assert!((good.depth() - 0.16).abs() < 1e-12);
        assert_eq!(good.problem(), None);
        let with = |set: fn(&mut SlabSystem)| {
            let mut s = SlabSystem::default();
            set(&mut s);
            s.problem()
        };
        assert!(with(|s| s.rib = 0.5).is_some());
        assert!(with(|s| s.topping = f64::NAN).is_some());
        assert!(with(|s| (s.web_width, s.web_height) = (0.05, 0.08)).is_none());
        assert!(with(|s| (s.web_width, s.web_height) = (0.05, 0.20)).is_some());
        assert!(with(|s| (s.web_width, s.web_height) = (0.12, 0.08)).is_some());
        assert!(with(|s| s.both = true).is_some());
        assert!(with(|s| (s.twin, s.rib) = (true, 0.22)).is_none());
        assert!(with(|s| (s.twin, s.web_width, s.web_height) = (true, 0.05, 0.06)).is_some());
        assert!(with(|s| s.fill = 0.0).is_some());
        assert!(with(|s| (s.kind, s.fill, s.base) = (SlabKind::Panels, 0.0, 0.04)).is_none());
        assert!(with(|s| (s.kind, s.fill, s.base, s.module) = (SlabKind::Panels, 0.0, 0.04, 0.01)).is_some());
        fn form(s: &mut SlabSystem, cross: f64) {
            (s.kind, s.both, s.foot_width) = (SlabKind::Waffle, true, 0.0);
            (s.spacing, s.rib, s.rib_top) = (0.80, 0.125, 0.60);
            (s.cross_spacing, s.cross_rib) = (cross, 0.125);
        }
        assert!(with(|s| form(s, 0.50)).is_some() && with(|s| form(s, 0.80)).is_none());
        assert!(with(|s| (s.kind, s.fill, s.rib) = (SlabKind::HollowCore, 0.4, 0.05)).is_some());
        for k in SlabKind::ALL {
            assert_eq!(SlabKind::from_code(k.code()), Some(k));
        }
    }

    #[test]
    fn a_type_of_an_older_file_is_solid() {
        let old = r#"{"Floor":{"layers":[]}}"#;
        let data: crate::TypeData = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&data).unwrap(), old, "and is written back as it was");
    }
}
