//! GPUI render adapter for the official home whale.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use dsh_prelude::tracing;
use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{
        self, App, Bounds, Canvas, FontFallbacks, FontWeight, IntoElement, Pixels, Point,
        RenderImage, Rgba, Window, canvas, div, hsla, point, prelude::*, px, size,
    },
};

use crate::units::u144a::{
    artwork::{WHALE_ARTWORK, WhaleArtwork},
    atlas::{WhaleAtlas, decode_embedded_atlas},
    model::{
        BlankClickInput, CodeLayout, Fill, PlaybackFrame, SceneLayout, playback_frame_at,
        redraw_due,
    },
    raster::{grayscale, lettering_render_image, rasterize_dot_frame, rasterize_lettering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LetteringKey {
    width: u32,
    height: u32,
    scale: u32,
    color: [u32; 4],
}

impl LetteringKey {
    fn new(layout: SceneLayout, color: Rgba) -> Self {
        Self {
            width: layout.scene_width.to_bits(),
            height: layout.scene_height.to_bits(),
            scale: layout.scale_factor.to_bits(),
            color: [
                color.r.to_bits(),
                color.g.to_bits(),
                color.b.to_bits(),
                color.a.to_bits(),
            ],
        }
    }
}

struct LetteringCache {
    key: LetteringKey,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

struct Runtime {
    artwork: WhaleArtwork,
    atlas: Option<WhaleAtlas>,
    failed: bool,
    disposed: bool,
    visible: bool,
    window_active: bool,
    reduced_motion: bool,
    layout: SceneLayout,
    fill: Fill,
    started: Option<Instant>,
    last_paint: Option<Instant>,
    last_frame: Option<PlaybackFrame>,
    lettering: Option<LetteringCache>,
}

impl Runtime {
    fn new(artwork: WhaleArtwork) -> Self {
        Self {
            artwork,
            atlas: None,
            failed: false,
            disposed: false,
            visible: true,
            window_active: true,
            reduced_motion: false,
            layout: SceneLayout::new(0.0, 0.0, 1.0),
            fill: Fill::Code,
            started: None,
            last_paint: None,
            last_frame: None,
            lettering: None,
        }
    }

    fn moving(&self) -> bool {
        !self.reduced_motion
    }

    fn drawable(&self) -> bool {
        !self.disposed && self.window_active && self.visible && self.layout.drawable()
    }

    fn fail(&mut self, error: &dsh_prelude::anyhow::Error) {
        if self.disposed {
            return;
        }
        self.failed = true;
        self.started = None;
        self.last_frame = None;
        tracing::warn!(
            error = ?error,
            "Home whale animation is unavailable; home remains usable. Reload the page to retry."
        );
    }

    fn play(&mut self, now: Instant) -> bool {
        if self.failed || !self.moving() || !self.drawable() || self.started.is_some() {
            return false;
        }
        if self.atlas.is_none() {
            match decode_embedded_atlas() {
                Ok(atlas) => self.atlas = Some(atlas),
                Err(error) => {
                    self.fail(&error);
                    return false;
                }
            }
        }
        self.fill = self.fill.next();
        self.started = Some(now);
        self.last_paint = None;
        self.last_frame = None;
        true
    }

    fn frame(&mut self, now: Instant) -> Option<PlaybackFrame> {
        if !self.moving() {
            self.started = None;
            self.last_paint = None;
            self.last_frame = None;
            return None;
        }
        // Intersection, window-active, and zero-size states stop scheduling but do not pause the
        // wall-clock animation. If the elapsed ripple completes while hidden, the next drawable
        // frame expires it exactly as the browser renderer does.
        if !self.drawable() {
            // A later resume repaints immediately even if less than one frame interval elapsed.
            self.last_paint = None;
            return None;
        }
        let started = self.started?;
        let frame = playback_frame_at(
            std::time::Duration::ZERO,
            now.duration_since(started),
            self.fill,
            self.artwork,
        );
        if frame.is_none() {
            self.started = None;
            self.last_paint = None;
            self.last_frame = None;
            return None;
        }
        let repaint = match self.last_paint {
            None => true,
            Some(last) => redraw_due(
                last.duration_since(started),
                now.duration_since(started),
                self.artwork.frame_rate,
            ),
        };
        if repaint {
            self.last_paint = Some(now);
            self.last_frame = frame;
        }
        self.last_frame
    }

    fn clear(&mut self) {
        self.started = None;
        self.last_paint = None;
        self.last_frame = None;
    }
}

/// Control of one attached whale decoration. Cloning the handle clones the attachment, not the
/// playback; all clones control the same native canvas state.
#[derive(Clone)]
pub struct PixelWhaleHandle {
    inner: Arc<Mutex<Runtime>>,
}

impl Default for PixelWhaleHandle {
    fn default() -> Self {
        Self::new(WHALE_ARTWORK)
    }
}

impl PixelWhaleHandle {
    pub fn new(artwork: WhaleArtwork) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Runtime::new(artwork))),
        }
    }

    /// Request one playback; ignored while playing, failed, hidden, zero-sized, or under reduced motion.
    pub fn play(&self) -> bool {
        self.inner
            .lock()
            .map(|mut runtime| runtime.play(Instant::now()))
            .unwrap_or(false)
    }

    /// Stop visible playback without releasing the attachment. Browser unmount/remount creates a
    /// fresh attachment, so conditional hero absence also restores the initial fill alternation.
    pub fn stop(&self) {
        if let Ok(mut runtime) = self.inner.lock() {
            runtime.clear();
            runtime.fill = Fill::Code;
        }
    }

    /// Release frame work, atlas pixels, and cached lettering; late work is ignored.
    pub fn dispose(&self) {
        if let Ok(mut runtime) = self.inner.lock() {
            runtime.disposed = true;
            runtime.clear();
            runtime.atlas = None;
            runtime.lettering = None;
        }
    }

    pub fn set_visible(&self, visible: bool) {
        if let Ok(mut runtime) = self.inner.lock() {
            runtime.visible = visible;
        }
    }

    pub fn set_window_active(&self, active: bool) {
        if let Ok(mut runtime) = self.inner.lock() {
            runtime.window_active = active;
        }
    }

    pub fn set_reduced_motion(&self, reduced: bool) {
        if let Ok(mut runtime) = self.inner.lock() {
            runtime.reduced_motion = reduced;
            if reduced {
                runtime.clear();
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.inner
            .lock()
            .map(|runtime| runtime.started.is_some())
            .unwrap_or(false)
    }

    pub fn is_failed(&self) -> bool {
        self.inner
            .lock()
            .map(|runtime| runtime.failed)
            .unwrap_or(true)
    }

    fn render(
        &self,
        layout: SceneLayout,
        cx: &App,
        dot_color: Rgba,
        code_ink: Rgba,
    ) -> Option<(Arc<RenderImage>, PlaybackFrame)> {
        let mut runtime = self.inner.lock().ok()?;
        runtime.layout = layout;
        let frame = runtime.frame(Instant::now())?;
        let atlas = runtime.atlas.clone()?;
        match frame.fill {
            Fill::Pixels => rasterize_dot_frame(layout, &atlas, &frame, runtime.artwork, dot_color)
                .map(|image| (image, frame)),
            Fill::Code => {
                let key = LetteringKey::new(layout, code_ink);
                if runtime
                    .lettering
                    .as_ref()
                    .is_none_or(|cache| cache.key != key)
                {
                    let text_system = cx.text_system().clone();
                    let mut font = gpui::font("SF Mono");
                    font.weight = FontWeight::MEDIUM;
                    font.fallbacks = Some(FontFallbacks::from_fonts(
                        [
                            "JetBrains Mono",
                            "Fira Code",
                            "Consolas",
                            "Liberation Mono",
                            "Menlo",
                            "Courier",
                            "PingFang SC",
                            "Microsoft YaHei",
                        ]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    ));
                    let font_id = text_system.resolve_font(&font);
                    let artwork = runtime.artwork;
                    let measure = |text: &str| {
                        text.chars()
                            .map(|ch| {
                                text_system
                                    .advance(font_id, px(artwork.font_size), ch)
                                    .map(|advance| f32::from(advance.width))
                                    .unwrap_or(artwork.font_size * 0.6)
                            })
                            .sum()
                    };
                    let code_layout = CodeLayout::new(artwork, layout.scene_width, measure);
                    let Some(rendered) =
                        rasterize_lettering(&code_layout, artwork, code_ink, layout.scale_factor)
                    else {
                        let error = dsh_prelude::anyhow::anyhow!(
                            "Home whale code Canvas context is unavailable"
                        );
                        runtime.fail(&error);
                        return None;
                    };
                    runtime.lettering = Some(LetteringCache {
                        key,
                        width: rendered.0,
                        height: rendered.1,
                        pixels: rendered.2,
                    });
                }
                let cache = runtime.lettering.as_ref()?;
                let mut pixels = cache.pixels.clone();
                lettering_render_image(
                    &mut pixels,
                    cache.width,
                    cache.height,
                    &atlas,
                    &frame,
                    runtime.artwork,
                    layout.scale_factor,
                )
                .map(|image| (image, frame))
            }
        }
    }
}

/// The noninteractive canvas below Conversation content. Its raster already includes the CSS
/// opacity and grayscale filter; the element itself takes no pointer events or accessibility role.
pub fn pixel_whale_canvas(
    handle: PixelWhaleHandle,
    window: &mut Window,
    _cx: &App,
) -> Canvas<SceneLayout> {
    if handle.is_playing() {
        window.request_animation_frame();
    }
    let paint_handle = handle.clone();
    canvas(
        move |bounds, window, _| {
            SceneLayout::new(
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
                window.scale_factor(),
            )
        },
        move |bounds, layout, window, cx| {
            let palette = cx.theme().palette;
            let dot_color = palette.alias_label_secondary;
            let code_ink = grayscale(palette.alias_label_primary);
            if let Some((image, _)) = paint_handle.render(layout, cx, dot_color, code_ink) {
                let origin = bounds.origin + point(px(layout.left), px(layout.top));
                let scene_bounds = Bounds::new(
                    origin,
                    size(px(layout.scene_width), px(layout.scene_height)),
                );
                let _ = window.paint_image(scene_bounds, Default::default(), image, 0, false);
            }
            if paint_handle.is_playing() {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Wrap Conversation content with the whale layer. The `classifier` is the host integration point
/// for facts the browser derived from DOM hit targets and the document selection: control ancestry,
/// portaled-overlay membership, and whether the click ended a selection inside this frame.
pub fn pixel_whale_frame(
    hero: bool,
    content: impl IntoElement,
    handle: PixelWhaleHandle,
    classifier: impl Fn(Point<Pixels>, &mut Window, &mut App) -> BlankClickInput + 'static,
    window: &mut Window,
    cx: &App,
) -> impl IntoElement {
    let mut layer = div()
        .id("conversation.hero.frame.pixel-whale")
        .relative()
        .size_full();
    if hero {
        layer = layer.child(pixel_whale_canvas(handle.clone(), window, cx));
    } else {
        handle.stop();
    }
    layer.child(content).on_click(move |event, window, cx| {
        let Some(position) = event.mouse_position() else {
            return;
        };
        let mut input = classifier(position, window, cx);
        input.primary = event.standard_click() && !event.is_keyboard();
        input.inside_frame = true;
        if input.is_blank() && handle.play() {
            window.request_animation_frame();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inert_handle_rejects_disposed_playback() {
        let handle = PixelWhaleHandle::default();
        handle.dispose();
        assert!(!handle.play());
        assert!(handle.is_failed() == false);
    }
}
