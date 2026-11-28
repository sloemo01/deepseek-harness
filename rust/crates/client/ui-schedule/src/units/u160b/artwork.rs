//! Native vector artwork ported node-by-node from the schedule package's inline SVGs.

use dsh_ui_prelude::gpui::{Hsla, IntoElement, Styled, canvas, px};

use super::vector::{VectorShape, paint_vector_shapes};

fn stroke(data: &'static str, width: f32, color: Hsla) -> VectorShape {
    VectorShape {
        data,
        fill: None,
        stroke: Some((width, color)),
    }
}

fn fill(data: &'static str, color: Hsla) -> VectorShape {
    VectorShape {
        data,
        fill: Some(color),
        stroke: None,
    }
}

fn filled_stroke(data: &'static str, fill: Hsla, width: f32, color: Hsla) -> VectorShape {
    VectorShape {
        data,
        fill: Some(fill),
        stroke: Some((width, color)),
    }
}

fn vector_element(
    width: f32,
    height: f32,
    view_box: (f32, f32),
    shapes: Vec<VectorShape>,
) -> impl IntoElement {
    canvas(
        move |_, _, _| shapes.clone(),
        move |bounds, shapes, window, _| {
            paint_vector_shapes(bounds, view_box, &shapes, window);
        },
    )
    .w(px(width))
    .h(px(height))
    .flex_none()
}

/// The 14px calendar outline the Date row's trigger carries.
pub fn calendar_icon(color: Hsla) -> impl IntoElement {
    vector_element(
        14.0,
        14.0,
        (14.0, 14.0),
        vec![
            stroke(
                "M3.0 2.6H11.0A1.6 1.6 0 0 1 12.6 4.2V11.0A1.6 1.6 0 0 1 11.0 12.6H3.0A1.6 1.6 0 0 1 1.4 11.0V4.2A1.6 1.6 0 0 1 3.0 2.6Z",
                1.0,
                color,
            ),
            stroke("M1.4 5.6H12.6", 1.0, color),
            stroke("M4.4 1.4V3.6M9.6 1.4V3.6", 1.0, color),
        ],
    )
}

/// Built-in recommendation glyph identities, in the oracle's grid order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecommendationGlyphKind {
    DailyBrief,
    WeeklyReview,
    IssueScan,
    PluginCompat,
    TopicTracking,
    BranchCleanup,
    Weather,
    Workout,
}

impl RecommendationGlyphKind {
    pub const ALL: [Self; 8] = [
        Self::DailyBrief,
        Self::WeeklyReview,
        Self::IssueScan,
        Self::PluginCompat,
        Self::TopicTracking,
        Self::BranchCleanup,
        Self::Weather,
        Self::Workout,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::DailyBrief => "dailyBrief",
            Self::WeeklyReview => "weeklyReview",
            Self::IssueScan => "issueScan",
            Self::PluginCompat => "pluginCompat",
            Self::TopicTracking => "topicTracking",
            Self::BranchCleanup => "branchCleanup",
            Self::Weather => "weather",
            Self::Workout => "workout",
        }
    }
}

fn glyph_paths(kind: RecommendationGlyphKind) -> &'static [&'static str] {
    match kind {
        RecommendationGlyphKind::DailyBrief => &[
            "M5 14A5 5 0 0 1 15 14Z|fill",
            "M2.5 14H17.5",
            "M6.5 17H13.5",
            "M10 4.75V6.75",
            "M3.92 7.92L5.19 9.19",
            "M16.08 7.92L14.81 9.19",
        ],
        RecommendationGlyphKind::WeeklyReview => &[
            "M5 4.5H15A2 2 0 0 1 17 6.5V15A2 2 0 0 1 15 17H5A2 2 0 0 1 3 15V6.5A2 2 0 0 1 5 4.5Z|fill",
            "M3 8.5H17",
            "M7 2.75V6",
            "M13 2.75V6",
            "M7.5 12.75L9.25 14.5L12.75 11",
        ],
        RecommendationGlyphKind::IssueScan => &[
            "M17 10A7 7 0 1 1 3 10A7 7 0 1 1 17 10Z|fill",
            "M11.75 10A1.75 1.75 0 1 1 8.25 10A1.75 1.75 0 1 1 11.75 10Z|solid",
        ],
        RecommendationGlyphKind::PluginCompat => &[
            "M4.5 6.5H7A2 2 0 1 1 11 6.5H13.5A1 1 0 0 1 14.5 7.5V10A2 2 0 1 1 14.5 14V16.5A1 1 0 0 1 13.5 17.5H4.5A1 1 0 0 1 3.5 16.5V7.5A1 1 0 0 1 4.5 6.5Z|fill",
            "M6.5 12.25L8.25 14L11.5 10.5",
        ],
        RecommendationGlyphKind::TopicTracking => &[
            "M4.5 3.5H15.5A2 2 0 0 1 17.5 5.5V14.5A2 2 0 0 1 15.5 16.5H4.5A2 2 0 0 1 2.5 14.5V5.5A2 2 0 0 1 4.5 3.5Z|fill",
            "M5.5 6.75H9.25V10.25H5.5Z|fill",
            "M11.75 7H14.5",
            "M11.75 10H14.5",
            "M5.5 13.25H14.5",
        ],
        RecommendationGlyphKind::BranchCleanup => &[
            "M8 4.5A2 2 0 1 1 4 4.5A2 2 0 1 1 8 4.5Z|fill",
            "M8 15.5A2 2 0 1 1 4 15.5A2 2 0 1 1 8 15.5Z|fill",
            "M16 6.5A2 2 0 1 1 12 6.5A2 2 0 1 1 16 6.5Z|fill",
            "M6 6.5V13.5",
            "M14 8.5V9A4.5 4.5 0 0 1 9.5 13.5H6",
        ],
        RecommendationGlyphKind::Weather => &[
            "M10.43 8.12A3 3 0 1 0 6.62 10.37",
            "M7.5 1.9V3.1",
            "M1.9 7.5H3.1",
            "M3.54 3.54L4.39 4.39",
            "M11.46 3.54L10.61 4.39",
            "M3.54 11.46L4.39 10.61",
            "M7 16.5H14.5A3 3 0 0 0 14.5 10.5A4.5 4.5 0 0 0 6.2 12.4A2.1 2.1 0 0 0 7 16.5Z|fill",
        ],
        RecommendationGlyphKind::Workout => &[
            "M7.5 10H12.5",
            "M6 4.5H7.5V15.5H6A1.5 1.5 0 0 1 4.5 14V6A1.5 1.5 0 0 1 6 4.5Z|fill",
            "M14 4.5H12.5V15.5H14A1.5 1.5 0 0 0 15.5 14V6A1.5 1.5 0 0 0 14 4.5Z|fill",
            "M4.5 7H3A1 1 0 0 0 2 8V12A1 1 0 0 0 3 13H4.5",
            "M15.5 7H17A1 1 0 0 1 18 8V12A1 1 0 0 1 17 13H15.5",
        ],
    }
}

/// One 20px tile glyph. `accent` is currentColor; the translucent fill is the
/// stylesheet's 16% `fill-opacity` over the same color.
pub fn recommendation_glyph(kind: RecommendationGlyphKind, accent: Hsla) -> impl IntoElement {
    let translucent = accent.opacity(0.16);
    let shapes = glyph_paths(kind)
        .iter()
        .map(|entry| {
            if let Some(data) = entry.strip_suffix("|fill") {
                filled_stroke(data, translucent, 1.25, accent)
            } else if let Some(data) = entry.strip_suffix("|solid") {
                fill(data, accent)
            } else {
                stroke(entry, 1.25, accent)
            }
        })
        .collect();
    vector_element(20.0, 20.0, (20.0, 20.0), shapes)
}

/// Decorative document-and-clock empty-state artwork. The tuple order is the
/// oracle's z-order: background blobs, rotated backing, document, lines,
/// shadow/sparkles, clock inset, and hands.
#[allow(clippy::too_many_arguments)]
pub fn empty_illustration(
    width: f32,
    background: Hsla,
    backing: Hsla,
    surface: Hsla,
    detail: Hsla,
    shadow: Hsla,
    inset: Hsla,
) -> impl IntoElement {
    let height = width;
    let shapes = vec![
        fill(
            "M163.819 97.9382C163.819 126.572 144.48 135.329 115.847 135.329C87.2129 135.329 60.1276 126.572 60.1276 97.9382C60.1276 69.3047 101.003 46.0927 129.637 46.0927C158.27 46.0927 163.819 69.3047 163.819 97.9382Z",
            background,
        ),
        fill(
            "M9.49521 88.6735C20.8278 111.218 39.5801 110.429 62.2137 99.0519C84.8474 87.6748 102.791 70.018 91.4589 47.4731C80.1263 24.9282 38.6291 22.8935 15.9955 34.2706C-6.63818 45.6478 -1.83735 66.1286 9.49521 88.6735Z",
            background,
        ),
        fill(
            "M25.2636 34.442C24.727 29.8132 28.0445 25.6258 32.6733 25.0893L101.373 17.126C106.002 16.5895 110.189 19.9069 110.726 24.5358L120.107 105.466C120.643 110.095 117.326 114.282 112.697 114.818L43.9972 122.782C39.3684 123.318 35.181 120.001 34.6445 115.372L25.2636 34.442Z",
            backing,
        ),
        fill(
            "M40.169 25.1368C40.169 20.477 43.9466 16.6995 48.6064 16.6995H117.766C122.426 16.6995 126.204 20.477 126.204 25.1368V106.609C126.204 111.268 122.426 115.046 117.766 115.046H48.6064C43.9466 115.046 40.169 111.268 40.169 106.609V25.1368Z",
            surface,
        ),
        fill("M110.258 44.9883V50.3516H72.0831V44.9883H110.258Z", detail),
        fill("M110.258 63.2803V68.6436H72.0831V63.2803H110.258Z", detail),
        fill("M91.171 81.5713V86.9346H72.0831V81.5713H91.171Z", detail),
        fill("M56.1124 43.4998H64.0964V51.4838H56.1124V43.4998Z", detail),
        fill("M56.1124 61.97H64.0964V69.954H56.1124V61.97Z", detail),
        fill("M56.1124 80.2607H64.0964V88.2448H56.1124V80.2607Z", detail),
        fill(
            "M126.205 148.002C126.205 149.615 105.321 150.923 79.5592 150.923C53.7973 150.923 32.9132 149.615 32.9132 148.002C32.9132 146.388 53.7973 145.08 79.5592 145.08C105.321 145.08 126.205 146.388 126.205 148.002Z",
            shadow,
        ),
        fill(
            "M13.1544 119.318C14.7101 119.318 16.2657 119.43 17.8214 119.656C17.9942 119.682 18.1671 119.709 18.3399 119.737V120.238C18.1671 120.266 17.9942 120.293 17.8214 120.319C16.2657 120.545 14.7101 120.657 13.1544 120.657C11.5986 120.657 10.0423 120.545 8.48643 120.319C8.31357 120.293 8.14073 120.266 7.96787 120.238V119.737C8.14073 119.709 8.31357 119.682 8.48643 119.656C10.0423 119.43 11.5986 119.318 13.1544 119.318Z",
            detail,
        ),
        fill(
            "M125.197 2.96338C126.287 2.96338 127.378 3.076 128.468 3.30225C128.589 3.32738 128.71 3.3544 128.831 3.38232V3.88428C128.71 3.9122 128.589 3.93922 128.468 3.96436C127.378 4.1906 126.287 4.30322 125.197 4.30322C124.108 4.30319 123.018 4.19057 121.928 3.96436C121.807 3.93922 121.686 3.91221 121.565 3.88428V3.38232C121.686 3.3544 121.807 3.32738 121.928 3.30225C123.018 3.07603 124.108 2.96341 125.197 2.96338Z",
            detail,
        ),
        fill(
            "M145.187 32.6399C146.742 32.6399 148.298 32.7525 149.854 32.9788C150.026 33.0039 150.199 33.0309 150.372 33.0588V33.5608C150.199 33.5887 150.026 33.6157 149.854 33.6409C148.298 33.8671 146.742 33.9797 145.187 33.9797C143.631 33.9797 142.074 33.8671 140.519 33.6409C140.346 33.6157 140.173 33.5887 140 33.5608V33.0588C140.173 33.0309 140.346 33.0039 140.519 32.9788C142.074 32.7525 143.631 32.6399 145.187 32.6399Z",
            detail,
        ),
        fill(
            "M12.4776 119.987C12.4777 118.431 12.5903 116.875 12.8165 115.32C12.8416 115.147 12.8687 114.974 12.8966 114.801H13.3985C13.4265 114.974 13.4535 115.147 13.4786 115.32C13.7048 116.875 13.8175 118.431 13.8175 119.987C13.8175 121.542 13.7049 123.099 13.4786 124.654C13.4535 124.827 13.4265 125 13.3985 125.173H12.8966C12.8687 125 12.8416 124.827 12.8165 124.654C12.5903 123.099 12.4776 121.542 12.4776 119.987Z",
            detail,
        ),
        fill(
            "M124.522 3.63379C124.522 2.54381 124.634 1.45326 124.86 0.363281C124.886 0.242199 124.913 0.121083 124.941 2.19411e-08L125.442 0C125.47 0.121082 125.497 0.242199 125.523 0.363281C125.749 1.45326 125.861 2.54381 125.861 3.63379C125.861 4.72362 125.749 5.81349 125.523 6.90332C125.497 7.02442 125.47 7.1455 125.442 7.2666H124.941C124.913 7.1455 124.886 7.02442 124.86 6.90332C124.634 5.81349 124.522 4.72362 124.522 3.63379Z",
            detail,
        ),
        fill(
            "M144.509 33.3101C144.509 31.7544 144.622 30.1987 144.848 28.6431C144.873 28.4702 144.9 28.2974 144.928 28.1245H145.43C145.458 28.2974 145.485 28.4702 145.51 28.6431C145.736 30.1987 145.849 31.7544 145.849 33.3101C145.849 34.8659 145.736 36.4222 145.51 37.978C145.485 38.1509 145.458 38.3237 145.43 38.4966H144.928C144.9 38.3237 144.873 38.1509 144.848 37.978C144.622 36.4222 144.509 34.8659 144.509 33.3101Z",
            detail,
        ),
        fill(
            "M149.05 98.8527C149.05 112.66 137.857 123.853 124.05 123.853C110.242 123.853 99.0496 112.66 99.0496 98.8527C99.0496 85.0455 110.242 73.8527 124.05 73.8527C137.857 73.8527 149.05 85.0455 149.05 98.8527Z",
            detail,
        ),
        fill(
            "M144.192 98.8529C144.192 109.978 135.174 118.997 124.049 118.997C112.923 118.997 103.905 109.978 103.905 98.8529C103.905 87.7278 112.923 78.709 124.049 78.709C135.174 78.709 144.192 87.7278 144.192 98.8529Z",
            inset,
        ),
        fill(
            "M125.124 86.7281L125.123 99.2824L134.923 104.132L132.824 108.375L122.76 103.395C121.309 102.677 120.39 101.197 120.39 99.5782L120.389 86.7275L125.124 86.7281Z",
            detail,
        ),
    ];
    vector_element(width, height, (170.0, 170.0), shapes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u160b::vector::parse_path;

    #[test]
    fn every_recommendation_path_parses() {
        for kind in RecommendationGlyphKind::ALL {
            for entry in glyph_paths(kind) {
                let data = entry
                    .strip_suffix("|fill")
                    .or_else(|| entry.strip_suffix("|solid"))
                    .unwrap_or(entry);
                assert!(parse_path(data).is_some(), "{kind:?}: {data}");
            }
        }
    }
}
