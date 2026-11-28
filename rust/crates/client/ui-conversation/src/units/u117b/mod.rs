//! Composer editor node, projection, text-reference, binding, and atom-presentation port.

pub mod nodes;
pub mod projection;
pub mod render;
pub mod text_ref;
pub mod view_binding;

pub use nodes::{
    CommandChipNode, ComposerBlock, ComposerDocument, ComposerNode, ComposerNodeKind, ComposerText,
    QuoteNode, QuoteNodeLabels, ReferenceChipNode, SerializedCommandChipNode, SerializedQuoteNode,
    SerializedReferenceChipNode, SerializedTextRefNode, TextRefNode, create_command_chip_node,
    create_quote_node, create_reference_chip_node, is_command_chip_node, is_quote_node,
    is_reference_chip_node,
};
pub use projection::{
    ATOMIC_CHAR, ATOMIC_STR, ComposerLayout, ComposerPoint, ComposerSegment, ComposerSegmentKind,
    ComposerSelection, DetectRange, EditorProjection, GapBetween, PointKind, composer_layout,
    detect_offset_of_clipboard_offset, detect_offset_of_point, project_composer,
};
pub use text_ref::{
    TextRefRange, decorate_text_refs, first_text_ref_match, rescan_text_refs, scan_text_refs,
};
pub use view_binding::{
    BusyEnterBehavior, ComposerSubmitGesture, DraftBindingEffect, DraftScrollGeometry,
    DraftViewGate, WheelDeltaMode, can_submit, collapsed_end_selection, draft_wheel_delta_y,
    file_picker_available, keep_draft_focus, paste_allowed, recall_history_allowed,
    resolve_submit_mode, reveal_selection_scroll_top, should_dismiss_mobile_keyboard,
    should_forward_draft_wheel, space_allowed, submit_effect,
};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::units::u117a::draft_editor::{ReferenceAppearance, ReferenceInsert};
    use crate::units::u117a::input_machine::CommandClaim;

    use super::*;

    fn session_insert() -> ReferenceInsert {
        ReferenceInsert {
            source: "session-reference".into(),
            ref_id: "session-a".into(),
            label: "随意回复不调用工具".into(),
            appearance: Some(ReferenceAppearance::Session),
            clipboard_text: "@session:随意回复不调用工具".into(),
        }
    }

    fn claim() -> CommandClaim {
        CommandClaim {
            name: "goal".into(),
            token: "/goal ".into(),
            hint: None,
            attachments: None,
        }
    }

    #[test]
    fn reference_chip_carries_owner_projections_and_json() {
        let chip = create_reference_chip_node(session_insert());
        assert_eq!(chip.source(), "session-reference");
        assert_eq!(chip.reference(), "session-a");
        assert_eq!(chip.label(), "随意回复不调用工具");
        assert_eq!(chip.appearance(), Some(ReferenceAppearance::Session));
        assert_eq!(chip.text_content(), "@session:随意回复不调用工具");
        assert!(!chip.is_invalid());
        assert!(chip.is_inline());
        assert!(!chip.is_keyboard_selectable());
        let json = chip.export_json();
        assert_eq!(json.appearance, Some(ReferenceAppearance::Session));
        let round = ReferenceChipNode::import_json(&json);
        assert_eq!(round, chip);
    }

    #[test]
    fn projects_chip_atomically_and_expanded_in_clipboard() {
        let mut document = ComposerDocument::new();
        let before = document.node_key(ComposerNodeKind::Text(ComposerText::new("ask ")));
        let chip = document.node_key(ComposerNodeKind::ReferenceChip(create_reference_chip_node(
            session_insert(),
        )));
        let after = document.node_key(ComposerNodeKind::Text(ComposerText::new(" now")));
        document.blocks[0].children = vec![before, chip, after];
        let mut next = 0u64;
        let projection = project_composer(&document, None, |_| {
            next += 1;
            next
        });
        assert_eq!(projection.detect_text, format!("ask {ATOMIC_CHAR} now"));
        assert_eq!(
            projection.clipboard_text,
            "ask @session:随意回复不调用工具 now"
        );
        assert_eq!(projection.occurrences.len(), 1);
        assert_eq!(projection.occurrences[0].offset, 4);
        assert_eq!(
            projection.occurrences[0].length,
            crate::units::u117a::utf16_len("@session:随意回复不调用工具")
        );
    }

    #[test]
    fn paragraph_gaps_and_linebreaks_project_as_newlines() {
        let mut document = ComposerDocument::new();
        let a = document.node_key(ComposerNodeKind::Text(ComposerText::new("a")));
        let linebreak = document.node_key(ComposerNodeKind::LineBreak);
        let b = document.node_key(ComposerNodeKind::Text(ComposerText::new("b")));
        document.blocks[0].children = vec![a, linebreak, b];
        let c = document.node_key(ComposerNodeKind::Text(ComposerText::new("c")));
        document.append_block(vec![c]);
        let projection = project_composer(&document, None, |_| 1);
        assert_eq!(projection.detect_text, "a\nb\nc");
        assert_eq!(projection.clipboard_text, "a\nb\nc");
    }

    #[test]
    fn command_chip_projects_claim_and_token_without_separator() {
        let mut document = ComposerDocument::new();
        let command = document.node_key(ComposerNodeKind::CommandChip(create_command_chip_node(
            claim(),
        )));
        let tail = document.node_key(ComposerNodeKind::Text(ComposerText::new(" ship")));
        document.blocks[0].children = vec![command, tail];
        let projection = project_composer(&document, None, |_| 1);
        assert_eq!(projection.detect_text, format!("{ATOMIC_CHAR} ship"));
        assert_eq!(projection.clipboard_text, "/goal ship");
        assert_eq!(projection.command, Some(claim()));
    }

    #[test]
    fn displaced_command_chip_releases_to_literal_text() {
        let mut document = ComposerDocument::new();
        let before = document.node_key(ComposerNodeKind::Text(ComposerText::new("x")));
        let command = document.node_key(ComposerNodeKind::CommandChip(create_command_chip_node(
            claim(),
        )));
        document.blocks[0].children = vec![before, command];
        document.normalize_command_chip_seat();
        let projection = project_composer(&document, None, |_| 1);
        assert_eq!(projection.detect_text, "x/goal");
        assert_eq!(projection.command, None);
    }

    #[test]
    fn scan_text_refs_enforces_lexicon_and_path_boundaries() {
        let lexicon = HashMap::from([
            ('/', vec!["goal".to_string()]),
            ('@', vec!["research".to_string()]),
        ]);
        assert!(scan_text_refs("x/goal y@research", &lexicon).is_empty());
        assert_eq!(
            scan_text_refs("/goal @research", &lexicon),
            vec![
                TextRefRange {
                    start: 0,
                    end: 5,
                    trigger: '/'
                },
                TextRefRange {
                    start: 6,
                    end: 15,
                    trigger: '@'
                },
            ]
        );
        assert!(scan_text_refs("/goal.md", &lexicon).is_empty());
        let path = scan_text_refs("open @src/a.ts, now", &lexicon);
        assert_eq!(path.len(), 1);
        assert_eq!(
            &"open @src/a.ts, now"[path[0].start..path[0].end],
            "@src/a.ts"
        );
    }

    #[test]
    fn editor_state_json_round_trips_and_command_imports_as_text() {
        let mut document = ComposerDocument::new();
        let command = document.node_key(ComposerNodeKind::CommandChip(create_command_chip_node(
            claim(),
        )));
        let tail = document.node_key(ComposerNodeKind::Text(ComposerText::new(" ship")));
        document.blocks[0].children = vec![command, tail];
        let imported = ComposerDocument::import_json(&document.export_json()).unwrap();
        let projection = project_composer(&imported, None, |_| 1);
        assert_eq!(projection.clipboard_text, "/goal ship");
        assert_eq!(projection.command, None);
    }

    #[test]
    fn offsets_are_utf16_not_bytes() {
        let mut document = ComposerDocument::new();
        let before = document.node_key(ComposerNodeKind::Text(ComposerText::new("🐳 ")));
        let chip = document.node_key(ComposerNodeKind::ReferenceChip(create_reference_chip_node(
            session_insert(),
        )));
        document.blocks[0].children = vec![before, chip];
        let projection = project_composer(&document, None, |_| 7);
        assert_eq!(projection.occurrences[0].offset, 3);
    }
}
