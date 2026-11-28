//! Positional surface pricing: plan/commit pairs with attachment occurrences.

use dsh_llm_llm::units::u085a::{ContentBlock, FileAttachmentRef, Message};
use serde::{Deserialize, Serialize};

use super::estimate::{estimate_message, estimate_structural_block};
use super::event::{SessionSeq, SurfaceOp, TokenMeterEvent, derive_event_message};

/// Durable image block in message order. The content value retains its exact
/// `type: "image"` wire shape and optional offload mark.
pub type MeterImageBlock = ContentBlock;

/// One priced surface node with the attachment occurrences route pricing replaces.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeterSurfaceNode {
    pub seq: SessionSeq,
    pub heuristic_tokens: u64,
    pub image_structural_tokens: u64,
    pub file_structural_tokens: u64,
    pub images: Vec<MeterImageBlock>,
    pub files: Vec<FileAttachmentRef>,
}

/// Commit position of one validated surface transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceCommitTarget {
    Append,
    Replace { start_idx: usize, end_idx: usize },
}

/// One validated surface transition that has not mutated the priced surface yet.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceTokenPlan<Node = MeterSurfaceNode> {
    pub tokens: u64,
    pub delta_tokens: i64,
    pub node: Node,
    pub target: SurfaceCommitTarget,
}

pub(crate) struct AttachmentTotals {
    pub image_tokens: u64,
    pub file_tokens: u64,
}

/// Collect projected attachment occurrences and their structural prices.
pub(crate) fn collect_projected_attachments(
    blocks: &[ContentBlock],
    images: &mut Vec<MeterImageBlock>,
    files: &mut Vec<FileAttachmentRef>,
) -> AttachmentTotals {
    let mut image_tokens = 0;
    let mut file_tokens = 0;
    for block in blocks {
        match block {
            ContentBlock::Image { .. } => {
                images.push(block.clone());
                image_tokens += estimate_structural_block(block);
            }
            ContentBlock::File { attachment } => {
                files.push(attachment.clone());
                file_tokens += estimate_structural_block(block);
            }
            _ => {}
        }
    }
    AttachmentTotals {
        image_tokens,
        file_tokens,
    }
}

/// Build one priced node from a surface event's derived message.
pub fn analyze_node(seq: SessionSeq, message: Option<&Message>) -> MeterSurfaceNode {
    let Some(message) = message else {
        return MeterSurfaceNode {
            seq,
            heuristic_tokens: 0,
            image_structural_tokens: 0,
            file_structural_tokens: 0,
            images: Vec::new(),
            files: Vec::new(),
        };
    };
    let heuristic_tokens = estimate_message(message);
    let mut images = Vec::new();
    let mut files = Vec::new();
    let structural = collect_projected_attachments(message.content(), &mut images, &mut files);
    MeterSurfaceNode {
        seq,
        heuristic_tokens,
        image_structural_tokens: structural.image_tokens,
        file_structural_tokens: structural.file_tokens,
        images,
        files,
    }
}

/// Validate and price one surface event without mutating the surface.
pub fn plan_surface_tokens(
    nodes: &[MeterSurfaceNode],
    event: &TokenMeterEvent,
) -> Result<SurfaceTokenPlan, String> {
    let message = derive_event_message(event)?;
    let node = analyze_node(event.seq, message.as_ref());
    let tokens = node.heuristic_tokens;
    match event.parsed_surface_op()?.ok_or_else(|| {
        format!(
            "token surface: {} at seq {} is not a surface event",
            event.kind, event.seq
        )
    })? {
        SurfaceOp::Append => Ok(SurfaceTokenPlan {
            tokens,
            delta_tokens: tokens as i64,
            node,
            target: SurfaceCommitTarget::Append,
        }),
        SurfaceOp::Replace { start_seq, end_seq } => {
            let start_idx = nodes
                .iter()
                .position(|candidate| candidate.seq == start_seq);
            let end_idx = nodes.iter().position(|candidate| candidate.seq == end_seq);
            let (Some(start_idx), Some(end_idx)) = (start_idx, end_idx) else {
                return Err(format!(
                    "token surface: replace at seq {} has invalid current range {start_seq}-{end_seq}",
                    event.seq
                ));
            };
            if start_idx > end_idx {
                return Err(format!(
                    "token surface: replace at seq {} has invalid current range {start_seq}-{end_seq}",
                    event.seq
                ));
            }
            let removed: u64 = nodes[start_idx..=end_idx]
                .iter()
                .map(|candidate| candidate.heuristic_tokens)
                .sum();
            Ok(SurfaceTokenPlan {
                tokens,
                delta_tokens: tokens as i64 - removed as i64,
                node,
                target: SurfaceCommitTarget::Replace { start_idx, end_idx },
            })
        }
    }
}

/// Apply one validated plan to the priced surface in place.
pub fn commit_surface_tokens<Node>(nodes: &mut Vec<Node>, plan: SurfaceTokenPlan<Node>) {
    match plan.target {
        SurfaceCommitTarget::Append => nodes.push(plan.node),
        SurfaceCommitTarget::Replace { start_idx, end_idx } => {
            drop(nodes.splice(start_idx..=end_idx, [plan.node]));
        }
    }
}

/// Public positional token node returned by route pricing.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenSurfaceNode {
    pub seq: SessionSeq,
    pub tokens: u64,
    pub heuristic_tokens: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user_event(seq: u64, text: &str, op: SurfaceOp) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "user/message",
            seq,
            json!({
                "id": format!("m{seq}"),
                "role": "user",
                "content": [{ "type": "text", "text": text }],
                "source": { "kind": "user" }
            }),
        )
        .surface(op)
    }

    #[test]
    fn plans_and_commits_replacements_transactionally() {
        let mut nodes = Vec::new();
        let first = plan_surface_tokens(&nodes, &user_event(0, "abcd", SurfaceOp::Append)).unwrap();
        assert_eq!(first.tokens, 9);
        commit_surface_tokens(&mut nodes, first);
        let replacement = plan_surface_tokens(
            &nodes,
            &user_event(
                1,
                "xy",
                SurfaceOp::Replace {
                    start_seq: 0,
                    end_seq: 0,
                },
            ),
        )
        .unwrap();
        assert_eq!(replacement.delta_tokens, 9 - 9);
        commit_surface_tokens(&mut nodes, replacement);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].seq, 1);
    }
}
