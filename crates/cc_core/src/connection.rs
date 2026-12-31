//! Steel and timber connections: an element at one end of a column or beam
//! (`member`, `end`) of a standard kind, whose plates and bolts
//! `cc_geom::connection` derives from the member's geometry on every build.
//! It has no placement of its own: it is removed with its member
//! ([`crate::EditCtx::remove_element`]), follows its phases and design option
//! ([`crate::phase::phase_host`]), is never copied ([`Project::copy_set`]),
//! and a member end carries at most one ([`Project::repair_connections`]
//! keeps the lowest id).

use crate::{Element, ElementId, ElementKind, ElementType, ElementTypeId, Project, StructuralMaterial, TypeData};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Every length of a connection, meters. A plate's `width` and `length`
/// may also be 0: taken from the member's section plus `edge`; so may every
/// length of [`ConnectionParams::optional`], which then does not apply.
pub const LENGTH: RangeInclusive<f64> = 0.001..=2.0;
/// A haunch's length and depth, meters.
pub const HAUNCH: RangeInclusive<f64> = 0.01..=10.0;
/// Longest name of a steel, a bolt grade, an electrode or a standard.
pub const MAX_NAME: usize = 40;
/// Bolt rows and columns.
pub const COUNT: RangeInclusive<u32> = 1..=10;

/// The standard joints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum ConnectionKind {
    /// A steel plate under a column with anchor bolts.
    #[default]
    BasePlate,
    /// A steel plate on a beam end that stops at a column face, bolted through.
    EndPlate,
    /// A steel plate along the web of a beam end at a column or a beam.
    FinPlate,
    /// A group of bolts with washers through a timber beam end at a column.
    TimberBolts,
    /// A bent steel plate under a timber beam end at a beam.
    Hanger,
    /// One or two angles on the web of a beam end, bolted (or shop welded)
    /// to it and bolted to the column or the beam it meets.
    ClipAngle,
    /// A plate over and one under a beam end, welded to the column and
    /// bolted to the beam's flanges, with a fin plate on its web.
    FlangePlates,
    /// The beam's flanges welded to the column in the field, with a fin
    /// plate on its web.
    FlangeWelds,
    /// Two beams in line joined by plates bolted on both flanges and both
    /// sides of the web.
    BeamSplice,
    /// A column standing on another: butted on a plate with positioning
    /// angles and welded, or joined by bolted plates like a beam splice.
    ColumnSplice,
    /// A brace end on a gusset plate in the corner of its column and beam
    /// (or base plate): an angle or a flat bolted, a tube slotted and welded.
    Gusset,
    /// The corner of a portal frame: the rafter's end plate bolted to the
    /// column, with a haunch under it and stiffeners in the column.
    Knee,
}

impl ConnectionKind {
    pub const ALL: [ConnectionKind; 12] = [
        ConnectionKind::BasePlate,
        ConnectionKind::EndPlate,
        ConnectionKind::FinPlate,
        ConnectionKind::TimberBolts,
        ConnectionKind::Hanger,
        ConnectionKind::ClipAngle,
        ConnectionKind::FlangePlates,
        ConnectionKind::FlangeWelds,
        ConnectionKind::BeamSplice,
        ConnectionKind::ColumnSplice,
        ConnectionKind::Gusset,
        ConnectionKind::Knee,
    ];

    pub fn code(self) -> &'static str {
        match self {
            ConnectionKind::BasePlate => "base_plate",
            ConnectionKind::EndPlate => "end_plate",
            ConnectionKind::FinPlate => "fin_plate",
            ConnectionKind::TimberBolts => "timber_bolts",
            ConnectionKind::Hanger => "hanger",
            ConnectionKind::ClipAngle => "clip_angle",
            ConnectionKind::FlangePlates => "flange_plates",
            ConnectionKind::FlangeWelds => "flange_welds",
            ConnectionKind::BeamSplice => "beam_splice",
            ConnectionKind::ColumnSplice => "column_splice",
            ConnectionKind::Gusset => "gusset",
            ConnectionKind::Knee => "knee",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code().eq_ignore_ascii_case(code.trim()))
    }

    /// The i18n key of its name.
    pub fn key(self) -> &'static str {
        match self {
            ConnectionKind::BasePlate => "connection-base-plate",
            ConnectionKind::EndPlate => "connection-end-plate",
            ConnectionKind::FinPlate => "connection-fin-plate",
            ConnectionKind::TimberBolts => "connection-timber-bolts",
            ConnectionKind::Hanger => "connection-hanger",
            ConnectionKind::ClipAngle => "connection-clip-angle",
            ConnectionKind::FlangePlates => "connection-flange-plates",
            ConnectionKind::FlangeWelds => "connection-flange-welds",
            ConnectionKind::BeamSplice => "connection-beam-splice",
            ConnectionKind::ColumnSplice => "connection-column-splice",
            ConnectionKind::Gusset => "connection-gusset",
            ConnectionKind::Knee => "connection-knee",
        }
    }

    /// Whether it sits at a column's base (else at a beam's start or end).
    pub fn at_column(self) -> bool {
        matches!(self, ConnectionKind::BasePlate | ConnectionKind::ColumnSplice)
    }

    /// The Structure tab material whose *Connections* group offers it.
    pub fn material(self) -> StructuralMaterial {
        match self {
            ConnectionKind::TimberBolts | ConnectionKind::Hanger => StructuralMaterial::Timber,
            _ => StructuralMaterial::Steel,
        }
    }

    /// The parameters a new connection of this kind gets.
    pub fn defaults(self) -> ConnectionParams {
        let p = |thickness, bolt_diameter, rows, columns, spacing, edge| ConnectionParams {
            thickness,
            width: 0.0,
            length: 0.0,
            bolt_diameter,
            rows,
            columns,
            spacing,
            edge,
            anchor_length: 0.4,
            hole: 0.0,
            gauge: 0.0,
            gauge_outer: 0.0,
            first: 0.0,
            pitch: 0.0,
            edge_end: 0.0,
            clearance: 0.0,
            standoff: 0.0,
            extend_top: 0.0,
            extend_bottom: 0.0,
            weld: 0.0,
            weld_flange: 0.0,
            penetration: false,
            web_penetration: false,
            shop_welded: false,
            leg: 0.0,
            leg_thickness: 0.0,
            flange_thickness: 0.0,
            flange_width: 0.0,
            flange_rows: 0,
            flange_first: 0.0,
            stiffener: 0.0,
            haunch_length: 0.0,
            haunch_depth: 0.0,
            grout: 0.0,
            projection: 0.0,
        };
        match self {
            ConnectionKind::BasePlate => p(0.025, 0.020, 2, 2, 0.15, 0.05),
            ConnectionKind::EndPlate => p(0.016, 0.016, 2, 2, 0.10, 0.04),
            ConnectionKind::FinPlate => p(0.010, 0.016, 3, 1, 0.07, 0.04),
            ConnectionKind::TimberBolts => p(0.005, 0.012, 2, 2, 0.10, 0.08),
            ConnectionKind::Hanger => p(0.002, 0.010, 1, 2, 0.05, 0.10),
            ConnectionKind::ClipAngle => ConnectionParams {
                leg: 0.076,
                gauge: 0.045,
                clearance: 0.010,
                first: 0.075,
                ..p(0.0064, 0.019, 2, 2, 0.075, 0.04)
            },
            ConnectionKind::FlangePlates => ConnectionParams {
                clearance: 0.010,
                standoff: 0.075,
                first: 0.075,
                gauge: 0.09,
                penetration: true,
                flange_thickness: 0.019,
                flange_rows: 3,
                flange_first: 0.05,
                ..p(0.0095, 0.019, 3, 1, 0.075, 0.04)
            },
            ConnectionKind::FlangeWelds => ConnectionParams {
                clearance: 0.010,
                standoff: 0.075,
                first: 0.075,
                penetration: true,
                ..p(0.0063, 0.019, 3, 1, 0.075, 0.04)
            },
            ConnectionKind::BeamSplice => ConnectionParams {
                clearance: 0.010,
                flange_thickness: 0.0125,
                flange_rows: 3,
                ..p(0.0095, 0.019, 3, 2, 0.075, 0.04)
            },
            ConnectionKind::ColumnSplice => ConnectionParams {
                leg: 0.102,
                leg_thickness: 0.0095,
                gauge: 0.065,
                penetration: true,
                weld: 0.008,
                ..p(0.0125, 0.019, 1, 2, 0.08, 0.035)
            },
            ConnectionKind::Gusset => ConnectionParams { clearance: 0.025, ..p(0.0095, 0.016, 1, 3, 0.06, 0.03) },
            ConnectionKind::Knee => ConnectionParams {
                gauge: 0.10,
                pitch: 0.04,
                extend_top: 0.08,
                extend_bottom: 0.08,
                penetration: true,
                stiffener: 0.0095,
                haunch_length: 0.6,
                haunch_depth: 0.25,
                ..p(0.019, 0.019, 2, 2, 0.075, 0.04)
            },
        }
    }
}

/// Which end of its member a connection sits at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MemberEnd {
    /// A column's base.
    Base,
    /// A beam's start.
    Start,
    /// A beam's end.
    End,
}

impl MemberEnd {
    pub const ALL: [MemberEnd; 3] = [MemberEnd::Base, MemberEnd::Start, MemberEnd::End];

    pub fn code(self) -> &'static str {
        match self {
            MemberEnd::Base => "base",
            MemberEnd::Start => "start",
            MemberEnd::End => "end",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            MemberEnd::Base => "member-end-base",
            MemberEnd::Start => "prop-start",
            MemberEnd::End => "prop-end",
        }
    }
}

/// The sizes of a connection, meters (see the kind for what each means).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionParams {
    /// Plate thickness (a bolted joint's washers).
    pub thickness: f64,
    /// Plate width; 0: from the member's section plus `edge`.
    pub width: f64,
    /// Plate length; 0: from the member's section (or bolts) plus `edge`.
    pub length: f64,
    pub bolt_diameter: f64,
    pub rows: u32,
    pub columns: u32,
    /// Bolt to bolt.
    pub spacing: f64,
    /// Bolt to the plate's edge (or to the member's end).
    pub edge: f64,
    /// Anchor bolts below a base plate.
    pub anchor_length: f64,
    /// The holes' diameter (0: the bolt's plus 2 mm).
    pub hole: f64,
    /// Between the two middle lines of bolts, across the plate; from an
    /// angle's heel to its bolts. With 0 the lines spread to the edges.
    pub gauge: f64,
    /// From the middle lines to the outer ones, with more than two (0: `spacing`).
    pub gauge_outer: f64,
    /// From the beam's top to the first row of bolts (0: rows about the middle).
    pub first: f64,
    /// From a flange's face to the rows beside it: an end plate that carries
    /// moment has rows only there (0: rows from `first`, or spread).
    pub pitch: f64,
    /// Bolt to the plate's end along the rows, when not `edge` (0: `edge`).
    pub edge_end: f64,
    /// Between the member's end and what it meets (or the other member).
    pub clearance: f64,
    /// From the support's face to the first line of bolts of a fin plate
    /// (0: `clearance` plus `edge`).
    pub standoff: f64,
    /// How far a plate goes over the member's section; a splice's plate, along the section's depth.
    pub extend_top: f64,
    /// How far it goes under it; a splice's plate, along the section's width.
    pub extend_bottom: f64,
    /// Leg of the fillet welds on the web (0: not sized yet).
    pub weld: f64,
    /// Leg of the fillet welds on the flanges (0: full penetration with
    /// `penetration`, else not sized yet).
    pub weld_flange: f64,
    /// The flanges' welds go through the whole thickness.
    pub penetration: bool,
    /// So does the web's, with no `weld`.
    pub web_penetration: bool,
    /// Angles welded to the member in the shop instead of bolted.
    pub shop_welded: bool,
    /// Leg of the angles.
    pub leg: f64,
    /// Thickness of a splice's positioning angles.
    pub leg_thickness: f64,
    /// Plates on the flanges (0: `thickness`).
    pub flange_thickness: f64,
    /// Their width (0: the flange's).
    pub flange_width: f64,
    /// Their rows of bolts, on each side of a splice (0: no such plates).
    pub flange_rows: u32,
    /// From the support's face to their first row (0: `clearance` plus `edge`).
    pub flange_first: f64,
    /// Thickness of the stiffeners: in the column at the beam's flanges, or
    /// on a base plate at the column's (0: none).
    pub stiffener: f64,
    /// A haunch under the beam: its length along it and its depth at the plate (0: none).
    pub haunch_length: f64,
    pub haunch_depth: f64,
    /// Levelling mortar under a base plate (drawn, not built).
    pub grout: f64,
    /// How far anchor bolts stand over the mortar's bottom (0: to the plate's top).
    pub projection: f64,
}

impl Default for ConnectionParams {
    fn default() -> Self {
        ConnectionKind::BasePlate.defaults()
    }
}

impl ConnectionParams {
    /// The lengths that may be 0, by name.
    pub fn optional(&self) -> [(&'static str, f64); 22] {
        let mut copy = *self;
        copy.optional_mut().map(|(name, v)| (name, *v))
    }

    fn optional_mut(&mut self) -> [(&'static str, &mut f64); 22] {
        [
            ("width", &mut self.width),
            ("length", &mut self.length),
            ("hole", &mut self.hole),
            ("gauge", &mut self.gauge),
            ("gauge_outer", &mut self.gauge_outer),
            ("first", &mut self.first),
            ("pitch", &mut self.pitch),
            ("edge_end", &mut self.edge_end),
            ("clearance", &mut self.clearance),
            ("standoff", &mut self.standoff),
            ("extend_top", &mut self.extend_top),
            ("extend_bottom", &mut self.extend_bottom),
            ("weld", &mut self.weld),
            ("weld_flange", &mut self.weld_flange),
            ("leg", &mut self.leg),
            ("leg_thickness", &mut self.leg_thickness),
            ("flange_thickness", &mut self.flange_thickness),
            ("flange_width", &mut self.flange_width),
            ("flange_first", &mut self.flange_first),
            ("stiffener", &mut self.stiffener),
            ("grout", &mut self.grout),
            ("projection", &mut self.projection),
        ]
    }

    /// The diameter of its holes.
    pub fn hole_diameter(&self) -> f64 {
        if self.hole > self.bolt_diameter { self.hole } else { self.bolt_diameter + 0.002 }
    }

    /// Whether every value is in range.
    pub fn check(&self) -> Result<(), String> {
        use crate::member_host::within;
        for (name, v) in [
            ("thickness", self.thickness),
            ("bolt_diameter", self.bolt_diameter),
            ("spacing", self.spacing),
            ("edge", self.edge),
            ("anchor_length", self.anchor_length),
        ] {
            within(name, v, &LENGTH)?;
        }
        for (name, v) in self.optional() {
            if v != 0.0 {
                within(name, v, &LENGTH).map_err(|e| format!("{e} (or 0: from the member)"))?;
            }
        }
        for (name, v) in [("haunch_length", self.haunch_length), ("haunch_depth", self.haunch_depth)] {
            if v != 0.0 {
                within(name, v, &HAUNCH).map_err(|e| format!("{e} (or 0: none)"))?;
            }
        }
        if self.flange_rows > *COUNT.end() {
            return Err(format!("flange_rows must be between 0 and {}", COUNT.end()));
        }
        for (name, n) in [("rows", self.rows), ("columns", self.columns)] {
            if !COUNT.contains(&n) {
                return Err(format!("{name} must be between {} and {}", COUNT.start(), COUNT.end()));
            }
        }
        Ok(())
    }

    /// Values out of range back to `kind`'s defaults (a bad width or length
    /// to 0); returns how many changed.
    pub fn reset_out_of_range(&mut self, kind: ConnectionKind) -> usize {
        use crate::member_host::reset;
        let d = kind.defaults();
        let mut n = reset(&mut self.thickness, &LENGTH, d.thickness)
            + reset(&mut self.bolt_diameter, &LENGTH, d.bolt_diameter)
            + reset(&mut self.spacing, &LENGTH, d.spacing)
            + reset(&mut self.edge, &LENGTH, d.edge)
            + reset(&mut self.anchor_length, &LENGTH, d.anchor_length);
        let (length, depth) = (d.haunch_length, d.haunch_depth);
        for (v, default) in [(&mut self.haunch_length, length), (&mut self.haunch_depth, depth)] {
            if *v != 0.0 {
                n += reset(v, &HAUNCH, default);
            }
        }
        for (_, v) in self.optional_mut() {
            if *v != 0.0 {
                n += reset(v, &LENGTH, 0.0);
            }
        }
        if self.flange_rows > *COUNT.end() {
            self.flange_rows = d.flange_rows;
            n += 1;
        }
        for (v, default) in [(&mut self.rows, d.rows), (&mut self.columns, d.columns)] {
            if !COUNT.contains(v) {
                *v = default;
                n += 1;
            }
        }
        n
    }
}

/// What a connection has to carry, at its member's end: design values, kN and
/// kN·m. Kept for the check; nothing in the engine reads them.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JointForces {
    /// Axial, positive in tension.
    pub n: f64,
    /// Shear.
    pub v: f64,
    /// Bending moment about the strong axis.
    pub m: f64,
}

/// What a connection is made of and what it follows, as the lists and the
/// drawings name them ("" when not said).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JointSpec {
    /// Steel of the plates and the angles.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub steel: String,
    /// Grade of the bolts or the anchors.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bolts: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub electrode: String,
    /// The standard joint its sizes come from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub standard: String,
    /// The profile of the member its sizes were chosen for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forces: Option<JointForces>,
    /// What it was when whoever checks its strength found it right
    /// ([`Connection::print`]); "" when nobody did.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub checked: String,
}

impl JointSpec {
    fn texts(&mut self) -> [&mut String; 5] {
        [&mut self.steel, &mut self.bolts, &mut self.electrode, &mut self.standard, &mut self.profile]
    }

    fn sound(forces: &JointForces) -> bool {
        [forces.n, forces.v, forces.m].iter().all(|f| f.is_finite() && f.abs() <= 1e6)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.checked.len() > 16 {
            return Err("checked is written by connections_checked".into());
        }
        if self.clone().texts().iter().any(|t| t.chars().count() > MAX_NAME) {
            return Err(format!("steel, bolts, electrode, standard and profile take up to {MAX_NAME} characters"));
        }
        if self.forces.is_some_and(|f| !Self::sound(&f)) {
            return Err("the forces must be numbers up to 1,000,000 kN".into());
        }
        Ok(())
    }

    fn repair(&mut self) -> usize {
        let mut n = 0;
        for t in self.texts() {
            if t.chars().count() > MAX_NAME {
                *t = t.chars().take(MAX_NAME).collect();
                n += 1;
            }
        }
        if self.forces.is_some_and(|f| !Self::sound(&f)) {
            self.forces = None;
            n += 1;
        }
        n
    }
}

/// A connection at one end of a column or beam.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    /// The column or beam.
    pub member: ElementId,
    pub end: MemberEnd,
    pub kind: ConnectionKind,
    #[serde(default)]
    pub params: ConnectionParams,
    #[serde(default)]
    pub spec: JointSpec,
}

impl Connection {
    /// What its strength goes by — its kind, its sizes, its materials, the
    /// forces said and the `profiles` it joins —, as a short text that
    /// changes when any of it does.
    pub fn print(&self, profiles: &str) -> String {
        let of = (self.kind, &self.params, &self.spec.steel, &self.spec.bolts, &self.spec.electrode, &self.spec.forces);
        let text = serde_json::to_string(&of).unwrap_or_default() + profiles;
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for b in text.bytes() {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// Whether its strength was checked, as it is now.
    pub fn is_checked(&self, profiles: &str) -> bool {
        !self.spec.checked.is_empty() && self.spec.checked == self.print(profiles)
    }

    /// A connection with the kind's default parameters.
    pub fn new(member: ElementId, end: MemberEnd, kind: ConnectionKind) -> Self {
        Self { member, end, kind, params: kind.defaults(), spec: JointSpec::default() }
    }

    /// Whether it can sit on `member` at its end: a base plate or a column
    /// splice on a column's base, the other kinds on a beam's start or end.
    pub fn fits(&self, member: &ElementKind) -> bool {
        match (member, self.end) {
            (ElementKind::Column(_), MemberEnd::Base) => self.kind.at_column(),
            (ElementKind::Beam(_), MemberEnd::Start | MemberEnd::End) => !self.kind.at_column(),
            _ => false,
        }
    }
}

/// The type a project gets with its first connection.
pub fn host_type(id: ElementTypeId, name: String) -> ElementType {
    ElementType { id, name, data: TypeData::Connection {}, info: Default::default(), uid: Default::default() }
}

impl Project {
    /// The connections on `member`.
    pub fn connections_of(&self, member: ElementId) -> impl Iterator<Item = (&Element, &Connection)> {
        self.elements.values().filter_map(move |e| match &e.kind {
            ElementKind::Connection(c) if c.member == member => Some((e, c)),
            _ => None,
        })
    }

    /// The connection at `member`'s `end`, if it has one.
    pub fn connection_at(&self, member: ElementId, end: MemberEnd) -> Option<ElementId> {
        self.connections_of(member).find(|(_, c)| c.end == end).map(|(e, _)| e.id)
    }

    /// From a file: one connection per member end (the lowest id stays),
    /// numbers back in range; returns the repairs.
    pub(crate) fn repair_connections(&mut self) -> usize {
        let mut repairs = 0;
        let mut seen = std::collections::BTreeSet::new();
        let mut extra = Vec::new();
        for e in self.elements.values_mut() {
            let ElementKind::Connection(c) = &mut e.kind else { continue };
            if !seen.insert((c.member, c.end)) {
                extra.push(e.id);
                continue;
            }
            repairs += c.params.reset_out_of_range(c.kind) + c.spec.repair();
        }
        repairs += extra.len();
        for id in extra {
            self.elements.remove(&id);
        }
        repairs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Column, Document, Element, LevelId, WallTop};
    use glam::DVec2;

    fn element(id: ElementId, level: LevelId, type_id: ElementTypeId, kind: ElementKind) -> Element {
        Element {
            id,
            level,
            type_id,
            mark: String::new(),
            comments: String::new(),
            uid: Default::default(),
            kind,
            phase_created: Default::default(),
            phase_demolished: None,
            design_option: None,
            paints: Vec::new(),
            plugin_data: Default::default(),
            params: Default::default(),
        }
    }

    /// A template project with one column at (2, 3) and a base plate under
    /// it: `(document, column, connection)`.
    fn site() -> (Document, ElementId, ElementId) {
        let mut doc = Document::new(Project::from_template());
        let level = doc.project.levels[0].id;
        let (column, connection) = doc.edit("site", |e| {
            let column_type = e.project().default_type(crate::Category::Column).expect("a column type");
            let ty = ElementTypeId(e.alloc_id());
            e.add_type(host_type(ty, "Connection".into()));
            let col = Column {
                position: DVec2::new(2.0, 3.0),
                rotation_deg: 0.0,
                base_offset: 0.0,
                height: 3.0,
                top: WallTop::Unconnected,
                structural: true,
                base_support: Default::default(),
            };
            let column = ElementId(e.alloc_id());
            e.add_element(element(column, level, column_type, ElementKind::Column(col)));
            let id = ElementId(e.alloc_id());
            let c = Connection::new(column, MemberEnd::Base, ConnectionKind::BasePlate);
            e.add_element(element(id, level, ty, ElementKind::Connection(c)));
            (column, id)
        });
        (doc, column, connection)
    }

    #[test]
    fn codes_round_trip() {
        for k in ConnectionKind::ALL {
            assert_eq!(ConnectionKind::from_code(k.code()), Some(k));
            assert_eq!(k.defaults().check(), Ok(()), "{k:?} defaults are in range");
        }
        assert_eq!(ConnectionKind::from_code(" End_Plate "), Some(ConnectionKind::EndPlate));
        assert_eq!(ConnectionKind::from_code("weld"), None);
        assert!(ConnectionKind::BasePlate.at_column() && !ConnectionKind::Hanger.at_column());
        assert!(ConnectionKind::ColumnSplice.at_column() && !ConnectionKind::BeamSplice.at_column());
        assert_eq!(ConnectionKind::TimberBolts.material(), crate::StructuralMaterial::Timber);
        assert_eq!(ConnectionKind::FinPlate.material(), crate::StructuralMaterial::Steel);
    }

    #[test]
    fn bounds_are_checked() {
        let ok = ConnectionKind::EndPlate.defaults();
        let bad = |f: fn(&mut ConnectionParams)| {
            let mut p = ok;
            f(&mut p);
            p.check()
        };
        assert!(bad(|p| p.width = 0.0).is_ok(), "0: from the member");
        assert!(bad(|p| p.width = 0.0005).is_err());
        assert!(bad(|p| p.length = 2.5).is_err());
        assert!(bad(|p| p.thickness = 0.0).is_err(), "only width and length may be 0");
        assert!(bad(|p| p.bolt_diameter = f64::NAN).is_err());
        assert!(bad(|p| p.rows = 0).is_err());
        assert!(bad(|p| p.columns = 11).is_err());
        assert!(bad(|p| p.anchor_length = 2.0).is_ok());
        assert!(bad(|p| p.gauge = 0.0).is_ok() && bad(|p| p.gauge = -0.1).is_err());
        assert!(bad(|p| p.haunch_length = 3.0).is_ok() && bad(|p| p.haunch_length = 11.0).is_err());
        assert!(bad(|p| p.flange_rows = 0).is_ok() && bad(|p| p.flange_rows = 11).is_err());
        let spec = |standard: &str, v| JointSpec {
            standard: standard.into(),
            forces: Some(JointForces { v, ..Default::default() }),
            ..Default::default()
        };
        assert!(spec("LCPP 30-B", 120.0).check().is_ok());
        assert!(spec(&"x".repeat(41), 0.0).check().is_err() && spec("", f64::NAN).check().is_err());
    }

    /// A file from before the steel joints had more than plates and bolts.
    #[test]
    fn an_older_connection_reads_as_it_was() {
        let old = r#"{"member": 7, "end": "Start", "kind": "EndPlate", "params": {"thickness": 0.016, "width": 0.0,
            "length": 0.0, "bolt_diameter": 0.016, "rows": 2, "columns": 2, "spacing": 0.1, "edge": 0.04,
            "anchor_length": 0.4}}"#;
        let c: Connection = serde_json::from_str(old).unwrap();
        assert_eq!(c, Connection::new(ElementId(7), MemberEnd::Start, ConnectionKind::EndPlate));
    }

    #[test]
    fn a_connection_fits_its_member_end() {
        let column = ElementKind::Column(Column {
            position: DVec2::ZERO,
            rotation_deg: 0.0,
            base_offset: 0.0,
            height: 3.0,
            top: WallTop::Unconnected,
            structural: true,
            base_support: Default::default(),
        });
        let beam = ElementKind::Beam(crate::Beam::new(DVec2::ZERO, DVec2::X, 3.0));
        let c = |end, kind| Connection::new(ElementId(1), end, kind);
        assert!(c(MemberEnd::Base, ConnectionKind::BasePlate).fits(&column));
        assert!(!c(MemberEnd::Start, ConnectionKind::BasePlate).fits(&column));
        assert!(!c(MemberEnd::Base, ConnectionKind::BasePlate).fits(&beam));
        assert!(c(MemberEnd::End, ConnectionKind::Hanger).fits(&beam));
        assert!(!c(MemberEnd::Base, ConnectionKind::EndPlate).fits(&column));
    }

    /// Repair keeps the first connection of a member end and resets numbers
    /// out of range to the kind's defaults.
    #[test]
    fn repair_keeps_one_per_end_and_resets_numbers() {
        let (doc, column, first) = site();
        let mut p = doc.project.clone();
        let mut second = p.element(first).unwrap().clone();
        second.id = ElementId(p.alloc_id());
        second.uid = crate::Uid::generate();
        p.elements.insert(second.id, second.clone());
        if let Some(ElementKind::Connection(c)) = p.elements.get_mut(&first).map(|e| &mut e.kind) {
            c.params.rows = 0;
            c.params.thickness = f64::NAN;
            c.params.gauge = -1.0;
            c.spec.forces = Some(JointForces { m: f64::INFINITY, ..Default::default() });
        }
        assert_eq!(p.repair(), 5, "the second one, rows, thickness, gauge and the forces");
        assert!(p.element(second.id).is_none());
        let Some(ElementKind::Connection(c)) = p.element(first).map(|e| &e.kind) else { panic!("kept") };
        assert_eq!((c.params.rows, c.params.thickness), (2, 0.025));
        assert_eq!(p.connection_at(column, MemberEnd::Base), Some(first));
    }

    #[test]
    fn a_connection_on_the_wrong_member_is_dropped() {
        let (doc, _, first) = site();
        let mut p = doc.project.clone();
        if let Some(ElementKind::Connection(c)) = p.elements.get_mut(&first).map(|e| &mut e.kind) {
            c.end = MemberEnd::Start;
        }
        assert_eq!(p.repair(), 1);
        assert!(p.element(first).is_none());
    }

    #[test]
    fn it_goes_with_its_member_and_is_not_copied() {
        let (mut doc, column, connection) = site();
        assert!(doc.project.copy_set(&[column, connection]).iter().all(|e| e.id != connection));
        assert_eq!(crate::phase::phase_host(doc.project.element(connection).unwrap()), Some(column));
        doc.edit("delete", |e| e.remove_element(column));
        assert!(doc.project.element(connection).is_none());
        assert_eq!(doc.project.repairs_needed(), 0);
    }
}
