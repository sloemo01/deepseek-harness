//! Fold-transition timing and geometry math (`flow-motion.ts`).
//!
//! The oracle drives box writes through CSS transitions and one frame clock;
//! the native port keeps the exact geometry and timing math platform-neutral
//! so the GPUI adapter can apply the same sizes, opacities, and translates to
//! its rows on its own frame clock. Constants are protocol-level behavior:
//! `FADE_OUT_MS`, `CLOSE_DELAY_MS`, `CLOSE_MS`, `SETTLE_SLACK_MS`, and the
//! smoothstep easing are user-visible motion timing and MUST NOT diverge.

/// Fade duration of a closing row before and during its shrink.
pub const FADE_OUT_MS: f64 = 70.0;
/// The box starts closing while the fade finishes; by then the row is nearly
/// transparent.
pub const CLOSE_DELAY_MS: f64 = 50.0;
/// Shrink/grow duration of one fold box.
pub const CLOSE_MS: f64 = 110.0;
/// Settle slack after the transition before the fallback timer commits.
pub const SETTLE_SLACK_MS: f64 = 80.0;

/// Shared eased progress of one fold batch frame (`tick` in the oracle):
/// linear progress after the close delay, smoothed as `t²(3 − 2t)`.
///
/// @returns `(linear, progress)` — linear in `[0, 1]`, eased in `[0, 1]`.
pub fn batch_progress(elapsed_ms: f64) -> (f64, f64) {
    let linear = ((elapsed_ms - CLOSE_DELAY_MS) / CLOSE_MS).clamp(0.0, 1.0);
    let progress = linear * linear * (3.0 - 2.0 * linear);
    (linear, progress)
}

/// Elapsed time a reduced-motion batch reports for its single frame.
pub const REDUCED_MOTION_ELAPSED_MS: f64 = CLOSE_DELAY_MS + CLOSE_MS;

/// Opacity of a revealing box at batch progress, continuing from the share its
/// own transition had reached (`revealedShare`).
pub fn revealed_share(from_height: f64, height: f64, progress: f64) -> f64 {
    let start = if height == 0.0 {
        0.0
    } else {
        from_height / height
    };
    start + (1.0 - start) * progress
}

/// Geometry captured before one fold batch changes its boxes (`InputFoldBox`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputFoldBox<Row> {
    pub element: Row,
    /// Full size: a closing box shrinks from it, a revealing box grows to it.
    pub height: f64,
    pub margin_top: f64,
    /// Size a revealing box had already reached on its own transition when the
    /// batch took it over (zero for closing boxes and fresh reveals).
    pub from_height: f64,
    pub from_margin_top: f64,
    pub closing: bool,
}

/// Per-frame box write computed by the batch (`tick` in the oracle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldBoxFrame {
    pub height: f64,
    pub margin_top: f64,
    pub opacity: f64,
    /// Visual translate of a closing box that is not travelling with the
    /// content: pixels, not flow contribution.
    pub translate_y: f64,
}

/// Compute one frame's writes for every member box, in document order.
///
/// Exact port of the per-box write block in the oracle's `tick`:
/// closing boxes shrink and fade (travelling boxes stay opaque), revealing
/// boxes grow; `displacement` and the accumulating `removed_before` place the
/// visual translates of fading boxes.
///
/// @param boxes - batch members with their full sizes.
/// @param travelling - boxes scrolling with the content (stay opaque).
/// @param progress - eased shared progress.
/// @param elapsed_ms - frame elapsed time for the fade curve.
/// @param displacement - viewport scroll displacement this frame.
pub fn fold_box_frames<Row: Copy + Eq>(
    boxes: &[InputFoldBox<Row>],
    travelling: &dyn Fn(Row) -> bool,
    progress: f64,
    elapsed_ms: f64,
    displacement: f64,
) -> Vec<(Row, FoldBoxFrame)> {
    let mut frames = Vec::with_capacity(boxes.len());
    let mut removed_before = 0.0;
    for fold_box in boxes {
        if fold_box.closing {
            let opacity = if travelling(fold_box.element) {
                1.0
            } else {
                (1.0 - elapsed_ms / FADE_OUT_MS).max(0.0)
            };
            let translate_y = if travelling(fold_box.element) {
                0.0
            } else {
                displacement + removed_before
            };
            frames.push((
                fold_box.element,
                FoldBoxFrame {
                    height: fold_box.height * (1.0 - progress),
                    margin_top: fold_box.margin_top * (1.0 - progress),
                    opacity,
                    translate_y,
                },
            ));
            removed_before += (fold_box.height + fold_box.margin_top) * progress;
        } else {
            frames.push((
                fold_box.element,
                FoldBoxFrame {
                    height: fold_box.from_height
                        + (fold_box.height - fold_box.from_height) * progress,
                    margin_top: fold_box.from_margin_top
                        + (fold_box.margin_top - fold_box.from_margin_top) * progress,
                    opacity: revealed_share(fold_box.from_height, fold_box.height, progress),
                    translate_y: 0.0,
                },
            ));
            removed_before -= (fold_box.height - fold_box.from_height + fold_box.margin_top
                - fold_box.from_margin_top)
                * progress;
        }
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_delayed_smoothstep() {
        let (linear, progress) = batch_progress(0.0);
        assert_eq!((linear, progress), (0.0, 0.0));
        let (linear, progress) = batch_progress(CLOSE_DELAY_MS + CLOSE_MS / 2.0);
        assert!((linear - 0.5).abs() < 1e-9);
        assert!((progress - 0.5).abs() < 1e-9);
        let (linear, progress) = batch_progress(CLOSE_DELAY_MS + CLOSE_MS);
        assert_eq!((linear, progress), (1.0, 1.0));
        // Before the delay elapses nothing moves.
        assert_eq!(batch_progress(CLOSE_DELAY_MS / 2.0).0, 0.0);
    }

    #[test]
    fn reveal_share_continues_own_transition() {
        assert_eq!(revealed_share(0.0, 100.0, 0.0), 0.0);
        assert_eq!(revealed_share(0.0, 100.0, 1.0), 1.0);
        assert!((revealed_share(50.0, 100.0, 0.5) - 0.75).abs() < 1e-9);
        assert_eq!(revealed_share(0.0, 0.0, 0.5), 0.5);
    }

    #[test]
    fn closing_frames_shrink_fade_and_translate() {
        let boxes = [InputFoldBox {
            element: 1u32,
            height: 100.0,
            margin_top: 10.0,
            from_height: 0.0,
            from_margin_top: 0.0,
            closing: true,
        }];
        let frames = fold_box_frames(&boxes, &|_| false, 0.5, CLOSE_DELAY_MS + 20.0, 8.0);
        let (_, frame) = frames[0];
        assert_eq!(frame.height, 50.0);
        assert_eq!(frame.margin_top, 5.0);
        assert_eq!(frame.translate_y, 8.0);
        assert!(frame.opacity < 1.0);
    }
}
