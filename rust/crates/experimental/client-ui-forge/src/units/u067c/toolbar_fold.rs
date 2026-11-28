//! Width-driven folding of the changes toolbar into its More menu.

/// Deepest fold level: refresh is folded at 3.
pub const DEEPEST_FOLD: u8 = 3;

/// Read a `data-fold` attribute, defaulting to deepest outside a measured toolbar.
pub fn fold_of(data_fold: Option<&str>) -> u8 {
    data_fold
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(DEEPEST_FOLD)
}

/// One toolbar child measurement. `spacer` contributes no width but does count for a gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarItemMeasure {
    pub width: f32,
    pub spacer: bool,
}

/// Width displayed items need on one line: nonzero items plus one column gap between neighbours.
pub fn demand(items: &[ToolbarItemMeasure], gap: f32) -> f32 {
    let mut width = 0.0;
    let mut count = 0usize;
    for item in items {
        let own = if item.spacer { 0.0 } else { item.width };
        if !item.spacer && own == 0.0 {
            continue;
        }
        width += own;
        count += 1;
    }
    width + count.saturating_sub(1) as f32 * gap
}

/// Choose the shallowest level whose demand fits. `measured(level)` must synchronously return the
/// row's item measures at that level, reproducing the browser's attribute-then-measure sequence.
pub fn fold_level(
    available: f32,
    gap: f32,
    mut measured: impl FnMut(u8) -> Vec<ToolbarItemMeasure>,
) -> u8 {
    let mut level = 0;
    while level < DEEPEST_FOLD {
        if demand(&measured(level), gap) <= available {
            break;
        }
        level += 1;
    }
    level
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demand_counts_spacer_gaps_but_not_zero_width_items() {
        let width = demand(
            &[
                ToolbarItemMeasure {
                    width: 20.0,
                    spacer: false,
                },
                ToolbarItemMeasure {
                    width: 0.0,
                    spacer: true,
                },
                ToolbarItemMeasure {
                    width: 30.0,
                    spacer: false,
                },
                ToolbarItemMeasure {
                    width: 0.0,
                    spacer: false,
                },
            ],
            4.0,
        );
        assert_eq!(width, 58.0);
    }

    #[test]
    fn shallowest_fitting_level_wins() {
        let level = fold_level(50.0, 0.0, |level| {
            vec![ToolbarItemMeasure {
                width: if level == 0 { 60.0 } else { 40.0 },
                spacer: false,
            }]
        });
        assert_eq!(level, 1);
    }
}
