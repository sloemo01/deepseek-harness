//! Measurement side of the room rule, ported from `components/measure.ts`.
//!
//! Browsers answer these queries with DOM nodes; GPUI answers them with its
//! layout tree. To keep the rule itself exact and headlessly testable, this
//! module uses a tiny measured-node model: rectangles, the few computed-style
//! fields the rule reads, attributes, and document-order children. The GPUI
//! render adapter projects its measured layout into that shape (or supplies
//! the same values directly), while all arithmetic and fallback behavior stays
//! here.

use indexmap::IndexMap;

use crate::units::u128b::types::PaneId;
use crate::units::u128c::geometry::{HalvesFit, Rect, SPLIT_MINIMUMS, SplitMinimums, halves_fit};

/// What an unmeasured pane is taken to be: fitting, until a reading says otherwise.
pub const UNMEASURED: HalvesFit = HalvesFit {
    row: true,
    column: true,
};

/// A zero rectangle, matching `getBoundingClientRect` on a node layout has not
/// placed.
pub const NO_RECT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 0.0,
    height: 0.0,
};

/// Parse a CSS pixel quantity with JavaScript `Number.parseFloat` semantics:
/// the numeric prefix is accepted, trailing units are ignored, and invalid or
/// non-finite input is zero.
pub fn px(value: &str) -> f64 {
    let trimmed = value.trim_start();
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    if matches!(bytes.get(index), Some(b'+') | Some(b'-')) {
        index += 1;
    }
    let mut digits = 0;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
        digits += 1;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }
    let mantissa_end = index;
    if matches!(bytes.get(index), Some(b'e') | Some(b'E')) {
        let mut exponent_end = index + 1;
        if matches!(bytes.get(exponent_end), Some(b'+') | Some(b'-')) {
            exponent_end += 1;
        }
        let digits_start = exponent_end;
        while bytes.get(exponent_end).is_some_and(u8::is_ascii_digit) {
            exponent_end += 1;
        }
        if exponent_end > digits_start {
            index = exponent_end;
        } else {
            index = mantissa_end;
        }
    }
    trimmed[..index]
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

/// The computed-style fields `measure.ts` reads from a chip or strip. Values
/// stay as CSS strings so `px` keeps the exact parsing fallback.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct MeasuredStyle {
    /// `min-width` of a chip.
    pub min_width: String,
    /// `padding-left` of a chip.
    pub padding_left: String,
    /// `padding-right` of a chip.
    pub padding_right: String,
    /// `border-left-width` of a chip.
    pub border_left_width: String,
    /// `border-right-width` of a chip.
    pub border_right_width: String,
    /// `box-sizing` of a chip.
    pub box_sizing: String,
    /// `column-gap` of a strip.
    pub column_gap: String,
}

/// A measured render node. Attribute names are the dockkit `data-*` names
/// without the `data-` prefix (`dockkit-pane`, `dockkit-strip`, ...), matching
/// the DOM dataset keys one-to-one.
#[derive(Clone, PartialEq, Debug)]
pub struct MeasureNode {
    /// Node rectangle in viewport coordinates.
    pub rect: Rect,
    /// Computed-style subset.
    pub style: MeasuredStyle,
    /// Rendered attributes.
    pub attributes: IndexMap<String, String>,
    /// Children in document/render order.
    pub children: Vec<MeasureNode>,
}

impl MeasureNode {
    /// A measured node with no attributes or children.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            style: MeasuredStyle::default(),
            attributes: IndexMap::new(),
            children: Vec::new(),
        }
    }

    /// Builder helper for one `data-*` attribute.
    pub fn with_attr(mut self, name: &str, value: &str) -> Self {
        self.attributes.insert(name.to_string(), value.to_string());
        self
    }

    /// Builder helper for one child.
    pub fn with_child(mut self, child: MeasureNode) -> Self {
        self.children.push(child);
        self
    }

    /// Depth-first document-order descendants carrying `attribute`.
    pub fn descendants_with_attr<'a>(&'a self, attribute: &str, out: &mut Vec<&'a MeasureNode>) {
        for child in &self.children {
            if child.attributes.contains_key(attribute) {
                out.push(child);
            }
            child.descendants_with_attr(attribute, out);
        }
    }

    /// First document-order descendant carrying `attribute`.
    pub fn first_descendant_with_attr(&self, attribute: &str) -> Option<&MeasureNode> {
        for child in &self.children {
            if child.attributes.contains_key(attribute) {
                return Some(child);
            }
            if let Some(found) = child.first_descendant_with_attr(attribute) {
                return Some(found);
            }
        }
        None
    }
}

fn rect_of(node: Option<&MeasureNode>) -> Rect {
    node.map(|node| node.rect).unwrap_or(NO_RECT)
}

/// Every docked pane element under `root`, in document order, with the pane id
/// each carries. The attribute is the kit's own PaneId written on render; the
/// brand is restored here and nowhere else.
pub fn pane_elements(root: &MeasureNode) -> Vec<(PaneId, &MeasureNode)> {
    let mut nodes = Vec::new();
    root.descendants_with_attr("dockkit-pane", &mut nodes);
    nodes
        .into_iter()
        .filter_map(|node| {
            node.attributes
                .get("dockkit-pane")
                .map(|id| (PaneId::new(id.clone()), node))
        })
        .collect()
}

/// One chip's minimum footprint from a rendered chip's computed style; the
/// stylesheet fallback where none is rendered or styles are not applied.
pub fn chip_minimum(root: &MeasureNode) -> f64 {
    let Some(chip) = root.first_descendant_with_attr("dockkit-tab") else {
        return SPLIT_MINIMUMS.chip;
    };
    let style = &chip.style;
    let min = px(&style.min_width);
    if min <= 0.0 {
        return SPLIT_MINIMUMS.chip;
    }
    if style.box_sizing == "border-box" {
        return min;
    }
    min + px(&style.padding_left)
        + px(&style.padding_right)
        + px(&style.border_left_width)
        + px(&style.border_right_width)
}

/// A rendered divider's thickness, or the stylesheet fallback before the first split.
pub fn divider_size(root: &MeasureNode) -> f64 {
    let Some(divider) = root.first_descendant_with_attr("dockkit-divider") else {
        return SPLIT_MINIMUMS.divider;
    };
    let thickness = divider.rect.width.min(divider.rect.height);
    if thickness > 0.0 {
        thickness
    } else {
        SPLIT_MINIMUMS.divider
    }
}

/// The rendered split control's footprint in the strip's fixed part: its box
/// plus the strip's own gap. Zero while hidden or unmeasured.
pub fn split_control_footprint(pane: &MeasureNode) -> f64 {
    let Some(control) = pane.first_descendant_with_attr("dockkit-split-button") else {
        return 0.0;
    };
    let width = control.rect.width;
    if !(width > 0.0) {
        return 0.0;
    }
    width
        + pane
            .first_descendant_with_attr("dockkit-strip")
            .map(|strip| px(&strip.style.column_gap))
            .unwrap_or(0.0)
}

/// Measure every docked pane under `root`. `split_hidden_when_blocked` is the
/// embedder's `hideSplitWhenBlocked`; leaving the hidden control's footprint
/// out keeps the reading stable while visibility flips.
pub fn measure_pane_fits(
    root: &MeasureNode,
    split_hidden_when_blocked: bool,
) -> IndexMap<PaneId, HalvesFit> {
    let minimums = SplitMinimums {
        divider: divider_size(root),
        chip: chip_minimum(root),
        body: SPLIT_MINIMUMS.body,
    };
    let mut fits = IndexMap::new();
    for (pane_id, pane) in pane_elements(root) {
        fits.insert(
            pane_id,
            halves_fit(
                &crate::units::u128c::geometry::PaneMeasure {
                    pane: pane.rect,
                    strip: rect_of(pane.first_descendant_with_attr("dockkit-strip")),
                    chips_width: rect_of(pane.first_descendant_with_attr("dockkit-strip-tabs"))
                        .width,
                    fill_width: rect_of(pane.first_descendant_with_attr("dockkit-strip-fill"))
                        .width,
                    split_control_width: Some(if split_hidden_when_blocked {
                        split_control_footprint(pane)
                    } else {
                        0.0
                    }),
                },
                Some(minimums),
            ),
        );
    }
    fits
}

/// One pane's latest reading. A pane the map does not name has not been
/// measured and fits: the rule only blocks on a positive reading.
pub fn fit_of(fits: &IndexMap<PaneId, HalvesFit>, pane_id: &PaneId) -> HalvesFit {
    fits.get(pane_id).copied().unwrap_or(UNMEASURED)
}

/// Whether two measurements agree, so a re-measure that changed nothing
/// re-renders nothing.
pub fn same_fits(a: &IndexMap<PaneId, HalvesFit>, b: &IndexMap<PaneId, HalvesFit>) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(pane_id, fit)| b.get(pane_id) == Some(fit))
}
