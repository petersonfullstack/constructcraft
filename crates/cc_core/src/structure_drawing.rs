//! Drawings made from the structure each time they are shown.

use crate::{ElementId, LevelId};
use serde::{Deserialize, Serialize};

/// What a drafting view draws of the structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructureDrawing {
    /// A steel connection in detail, with its sizes, bolts and welds; it stands for
    /// those of its `mark`: when it is gone, or no longer has it, another of them is drawn.
    Joint {
        connection: ElementId,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        mark: String,
    },
    /// The base plates of a level's columns: axes, anchors and their table.
    Bases { level: LevelId },
    /// The lists of steel profiles, plates and bolts.
    Materials {},
    /// The slabs of a level that are not solid: which way their joists or
    /// panels run, a section of each type and their lists.
    Slabs { level: LevelId },
    /// The foundations of a level: where each is, and their table.
    Foundations { level: LevelId },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ViewKind;

    /// Files written before the drawings of slabs called these `steel`.
    #[test]
    fn a_drawing_of_an_older_file_is_read() {
        let what = StructureDrawing::Materials {};
        let new = serde_json::to_string(&ViewKind::Drafting { structure: Some(what.clone()) }).unwrap();
        let old = new.replacen("\"structure\"", "\"steel\"", 1);
        assert_ne!(old, new);
        let read: ViewKind = serde_json::from_str(&old).unwrap();
        assert!(matches!(read, ViewKind::Drafting { structure: Some(s) } if s == what));
    }
}
