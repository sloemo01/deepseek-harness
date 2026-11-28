//! Request-projected surface pricing for routed image and file representations.

use dsh_llm_llm::units::u085a::{ContentBlock, FileAttachmentRef, LlmImageRequestPrice};

use super::estimate::estimate_content;
use super::surface::{MeterImageBlock, MeterSurfaceNode, TokenSurfaceNode};

/// Routed image-pricing callback. It must answer exactly one price per input occurrence.
pub type ImagePricing = dyn Fn(&[MeterImageBlock]) -> Vec<LlmImageRequestPrice> + Send + Sync;

/// Route-independent exact file-handle projection used by the mounted LLM runtime.
pub type FileTextProjection = dyn Fn(&FileAttachmentRef) -> String + Send + Sync;

/// One surface priced for a request route: public nodes plus their total.
#[derive(Clone, Debug, PartialEq)]
pub struct PricedSurface {
    pub nodes: Vec<TokenSurfaceNode>,
    pub surface_tokens: u64,
}

fn public_node(node: &MeterSurfaceNode, tokens: u64) -> TokenSurfaceNode {
    TokenSurfaceNode {
        seq: node.seq,
        tokens,
        heuristic_tokens: node.heuristic_tokens,
    }
}

fn heuristic_surface(nodes: &[MeterSurfaceNode]) -> PricedSurface {
    let mut surface_tokens = 0_u64;
    let public_nodes = nodes
        .iter()
        .map(|node| {
            surface_tokens = surface_tokens.saturating_add(node.heuristic_tokens);
            public_node(node, node.heuristic_tokens)
        })
        .collect();
    PricedSurface {
        nodes: public_nodes,
        surface_tokens,
    }
}

fn checked_nonnegative(tokens: i128, seq: u64) -> Result<u64, String> {
    u64::try_from(tokens).map_err(|_| {
        format!("token meter: route pricing made node {seq} negative; surface bookkeeping is inconsistent")
    })
}

/// Price one ordered surface under its model-request attachment projection.
pub fn price_surface(
    nodes: &[MeterSurfaceNode],
    pricing: Option<&ImagePricing>,
    file_text: Option<&FileTextProjection>,
) -> Result<PricedSurface, String> {
    let images: Vec<MeterImageBlock> = if pricing.is_some() {
        nodes
            .iter()
            .flat_map(|node| node.images.iter().cloned())
            .collect()
    } else {
        Vec::new()
    };
    let has_files = file_text.is_some() && nodes.iter().any(|node| !node.files.is_empty());
    if (pricing.is_none() || images.is_empty()) && !has_files {
        return Ok(heuristic_surface(nodes));
    }

    let prices = pricing.map_or_else(Vec::new, |pricing| pricing(&images));
    if pricing.is_some() && prices.len() != images.len() {
        return Err(format!(
            "token meter: route image pricing answered {} prices for {} occurrences",
            prices.len(),
            images.len()
        ));
    }

    let mut cursor = 0_usize;
    let mut surface_tokens = 0_u64;
    let mut public_nodes = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut tokens = node.heuristic_tokens as i128;
        if file_text.is_some() && !node.files.is_empty() {
            tokens -= node.file_structural_tokens as i128;
            for file in &node.files {
                let projected = file_text.expect("checked is_some")(file);
                tokens += estimate_content(&[ContentBlock::Text { text: projected }]) as i128;
            }
        }
        if pricing.is_some() && !node.images.is_empty() {
            tokens -= node.image_structural_tokens as i128;
            for _ in 0..node.images.len() {
                let price = &prices[cursor];
                cursor += 1;
                tokens += price.visual_tokens as i128;
                tokens += estimate_content(&[ContentBlock::Text {
                    text: price.text.clone(),
                }]) as i128;
            }
        }
        let tokens = checked_nonnegative(tokens, node.seq)?;
        surface_tokens = surface_tokens.saturating_add(tokens);
        public_nodes.push(public_node(node, tokens));
    }
    Ok(PricedSurface {
        nodes: public_nodes,
        surface_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u090b::surface::analyze_node;
    use dsh_llm_llm::units::u085a::{
        FileAttachmentRef, ImageAttachmentRef, Message, MessageSource,
    };

    fn message(content: Vec<ContentBlock>) -> Message {
        Message::User {
            id: "m".into(),
            content,
            source: MessageSource::User,
        }
    }

    #[test]
    fn replaces_file_and_image_structural_prices() {
        let image = ContentBlock::Image {
            attachment: ImageAttachmentRef {
                attachment_id: "sha256:abcdefgh".into(),
                width: 10,
                height: 10,
                bytes: 10,
                media_type: "image/png".into(),
                name: None,
            },
            offloaded: None,
        };
        let file = ContentBlock::File {
            attachment: FileAttachmentRef {
                attachment_id: "sha256:abcdefgh".into(),
                bytes: 10,
                name: "a.txt".into(),
                media_type: None,
            },
        };
        let node = analyze_node(0, Some(&message(vec![image, file])));
        let pricing = |_images: &[MeterImageBlock]| {
            vec![LlmImageRequestPrice {
                visual_tokens: 100,
                text: "image handle".into(),
            }]
        };
        let file_text = |_file: &FileAttachmentRef| "file handle".to_owned();
        let priced = price_surface(&[node.clone()], Some(&pricing), Some(&file_text)).unwrap();
        assert_eq!(priced.nodes.len(), 1);
        assert!(priced.nodes[0].tokens > node.heuristic_tokens);
        assert_eq!(priced.surface_tokens, priced.nodes[0].tokens);
    }

    #[test]
    fn mismatched_route_prices_fail_loudly() {
        let pricing = |_images: &[MeterImageBlock]| Vec::new();
        let image = ContentBlock::Image {
            attachment: ImageAttachmentRef {
                attachment_id: "sha256:abcdefgh".into(),
                width: 10,
                height: 10,
                bytes: 10,
                media_type: "image/png".into(),
                name: None,
            },
            offloaded: None,
        };
        let node = analyze_node(0, Some(&message(vec![image])));
        let error = price_surface(&[node], Some(&pricing), None).unwrap_err();
        assert!(error.contains("answered 0 prices for 1 occurrences"));
    }
}
