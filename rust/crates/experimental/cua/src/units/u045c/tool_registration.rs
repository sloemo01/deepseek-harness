//! Pure tool-registration contracts of `tool-registration.ts`: the screenshot
//! target projection, prompt text construction, and program tool copy. Cordis
//! registration itself is owned by the integration layer; the exact model-visible
//! strings live here so prompt and tool admission stay pinned in one place.

/// Model-visible description of the dedicated `cua_run_code` tool.
pub const PROGRAM_DESCRIPTION: &str = "Run a TypeScript program to observe and operate desktop applications. The global cua object is ready to use; retain application and window objects across calls. Call other session tools directly outside cua_run_code. Use inspect(...values) to display selected text and images.";

/// Prompt metadata shared by the raw and program registrations.
pub const PROMPT_RETIREMENT: &str = "The CUA instructions no longer apply.";
pub const CUA_PROMPT_SECTION_NAME: &str = "cua";

/// Image dimensions after capping the long edge, exactly as `longEdgeDimensions`:
/// unchanged when the long edge already fits; otherwise proportional with rounding
/// and a minimum of one pixel on the short edge.
pub fn long_edge_dimensions(width: u32, height: u32, long_edge: u32) -> (u32, u32) {
    if long_edge >= width.max(height) {
        return (width, height);
    }
    if width >= height {
        (
            long_edge,
            ((long_edge as u64 * height as u64 + width as u64 / 2) / width as u64).max(1) as u32,
        )
    } else {
        (
            ((long_edge as u64 * width as u64 + height as u64 / 2) / height as u64).max(1) as u32,
            long_edge,
        )
    }
}

/// Validated `screenshotTarget` configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CuaScreenshotTarget {
    pub long_edge: u32,
    pub max_bytes: usize,
}

/// Durable normalized screenshot reference dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageAttachmentDimensions {
    pub width: u32,
    pub height: u32,
}

/// Request-image target delivered for a stored screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageRequestTarget {
    pub width: u32,
    pub height: u32,
    pub max_image_bytes: usize,
    pub image_target_bytes: usize,
}

/// Project a configured screenshot target onto one stored image: maximum screenshot
/// dimensions, with the configured byte value as both the hard limit and soft target.
pub fn fixed_screenshot_target(
    configured: CuaScreenshotTarget,
    image: ImageAttachmentDimensions,
) -> ImageRequestTarget {
    let (width, height) = long_edge_dimensions(image.width, image.height, configured.long_edge);
    ImageRequestTarget {
        width,
        height,
        max_image_bytes: configured.max_bytes,
        image_target_bytes: configured.max_bytes,
    }
}

/// Raw-tool prompt text for the configured preset. `retains_state` selects the
/// persistent/per-call PTC initialization paragraph; `ptc_bridge_url` is the
/// JSON-encoded bridge module URL string (including quotes), matching
/// `JSON.stringify(new URL(...).href)`.
pub fn raw_prompt_text(guidance: &str, retains_state: bool, ptc_bridge_url_json: &str) -> String {
    if guidance.is_empty() {
        // The guidance owner rejects empty guidance at install time; this mirrors the
        // template never emitting an empty leading paragraph.
        return guidance.to_owned();
    }
    let guidance_with_init = format!(
        "{guidance}\n\n{}",
        if retains_state {
            "In persistent PTC, use the host-provided bridge initialization once and retain the returned objects; cua comes from that bridge and is not a preinstalled global."
        } else {
            "If using per-call PTC, include the bridge initialization at the start of every program before using cua; variables and objects do not persist between calls."
        }
    );
    format!(
        "{guidance_with_init}\n\n{} PTC initialization:\n\n```ts\nvar {{ connectCua }} = await import({ptc_bridge_url_json});\nvar cua = connectCua(() => tools.cua);\n```",
        if retains_state {
            "Persistent"
        } else {
            "Per-call"
        }
    )
}

/// Guidance returned when no PTC runtime is mounted: the raw guidance unchanged.
pub fn raw_prompt_text_without_runtime(guidance: &str) -> &str {
    guidance
}

/// Environment initializer injected into the dedicated program runtime.
pub fn program_initializer(program_bridge_url_json: &str) -> String {
    format!(
        "globalThis.cua = (await import({program_bridge_url_json})).connectCua(() => tools.cua);"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_edge_projection() {
        assert_eq!(long_edge_dimensions(100, 50, 200), (100, 50));
        assert_eq!(long_edge_dimensions(100, 50, 50), (50, 25));
        assert_eq!(long_edge_dimensions(50, 100, 50), (25, 50));
        // Short edge never rounds to zero.
        assert_eq!(long_edge_dimensions(1000, 1, 100), (100, 1));
    }

    #[test]
    fn fixed_target_uses_configured_bytes_for_both_limits() {
        let target = fixed_screenshot_target(
            CuaScreenshotTarget {
                long_edge: 100,
                max_bytes: 4096,
            },
            ImageAttachmentDimensions {
                width: 200,
                height: 100,
            },
        );
        assert_eq!((target.width, target.height), (100, 50));
        assert_eq!(target.max_image_bytes, 4096);
        assert_eq!(target.image_target_bytes, 4096);
    }

    #[test]
    fn raw_prompt_selects_mode_paragraphs() {
        let persistent = raw_prompt_text("GUIDE", true, "\"bridge.js\"");
        assert!(
            persistent
                .contains("In persistent PTC, use the host-provided bridge initialization once")
        );
        assert!(persistent.contains("Persistent PTC initialization:"));
        assert!(persistent.contains("var { connectCua } = await import(\"bridge.js\");"));
        let per_call = raw_prompt_text("GUIDE", false, "\"bridge.js\"");
        assert!(per_call.contains(
            "If using per-call PTC, include the bridge initialization at the start of every program"
        ));
        assert!(per_call.contains("Per-call PTC initialization:"));
        assert!(persistent.starts_with("GUIDE\n\n"));
    }

    #[test]
    fn program_initializer_matches_bridge_shape() {
        assert_eq!(
            program_initializer("\"bridge.js\""),
            "globalThis.cua = (await import(\"bridge.js\")).connectCua(() => tools.cua);"
        );
    }
}
