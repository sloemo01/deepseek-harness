//! Fixed official home-whale artwork values.

use std::time::Duration;

use dsh_ui_prelude::assets::STATIC_ASSETS;

/// Geometry of `assets/breach-atlas.webp`: 137 frames at 192 × 108 cells, in twelve columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasGeometry {
    pub width: usize,
    pub height: usize,
    pub columns: usize,
    pub frames: usize,
}

impl AtlasGeometry {
    pub const fn rows(self) -> usize {
        (self.frames + self.columns - 1) / self.columns
    }

    pub const fn atlas_width(self) -> usize {
        self.width * self.columns
    }

    pub const fn atlas_height(self) -> usize {
        self.height * self.rows()
    }
}

pub const ATLAS_FRAMES: usize = 137;
pub const FRAME_RATE: u32 = 24;
pub const RIPPLE_DURATION: Duration = Duration::from_millis(5700);

pub const ATLAS: AtlasGeometry = AtlasGeometry {
    width: 192,
    height: 108,
    columns: 12,
    frames: ATLAS_FRAMES,
};

/// Visual parameters shared by the dot and code fills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WhaleArtwork {
    /// Maximum fill opacity, multiplied by each frame's water and highlight attenuation.
    pub active_opacity: f32,
    /// Word size in CSS pixels.
    pub font_size: f32,
    /// Authored artwork content, drawn verbatim as complete terms or sentences.
    pub phrases: &'static [&'static str],
    /// Maximum canvas redraw frequency.
    pub frame_rate: u32,
    /// One click's total lifetime.
    pub ripple_duration: Duration,
}

/// The official artwork; these values are part of the design, not deployment settings.
pub const WHALE_ARTWORK: WhaleArtwork = WhaleArtwork {
    active_opacity: 0.65,
    font_size: 7.0,
    phrases: &[
        "// Everything is a plugin",
        "ctx.plugin(Agent)",
        "await agent.run()",
        "ctx.on(\"turn/end\", next)",
        "const tools = ctx.tools",
        "await session.append(event)",
        "return next()",
        "ctx.effect(() => dispose)",
        "const { skills } = ctx",
        "yield tool.result",
        "type Context = Harness",
        "MCP.connect()",
        "useSession()",
        "const workspace = cwd",
        "await runtime.start()",
        "// Creator Mode",
    ],
    frame_rate: FRAME_RATE,
    ripple_duration: RIPPLE_DURATION,
};

/// The stylesheet's canvas opacity. Renderer-level alpha is multiplied by this value because
/// native raster painting has no separate CSS element opacity pass.
pub const CANVAS_OPACITY: f32 = 0.18;

/// Bytes of the packaged atlas, shared with the application asset source rather than embedded twice.
pub fn embedded_breach_atlas() -> &'static [u8] {
    STATIC_ASSETS
        .iter()
        .find_map(|(path, bytes)| {
            (*path == "assets/ui-brand-official/breach-atlas.webp").then_some(*bytes)
        })
        .expect("ui-prelude embeds the official breach atlas")
}
