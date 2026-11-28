//! Shared menu actions displayed in the reference and included in conflicts.

use std::collections::BTreeSet;

use dsh_ui_prelude::Locale;

use super::{Chord, Group, copy::message};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedCommand {
    pub id: &'static str,
    pub label_key: &'static str,
    pub label: &'static str,
    pub keys: Vec<&'static str>,
    pub bindings: Vec<Chord>,
    pub group: Group,
}

fn binding(code: &str) -> Chord {
    Chord {
        code: code.into(),
        second_code: None,
        modifiers: BTreeSet::new(),
    }
}

/// Describe shared menu actions for display and conflict checking.
pub fn fixed_commands(locale: Locale) -> Vec<FixedCommand> {
    [
        (
            "move",
            vec!["↑", "↓"],
            vec![binding("ArrowUp"), binding("ArrowDown")],
        ),
        ("select", vec!["Enter"], vec![binding("Enter")]),
        ("dismiss", vec!["Esc"], vec![binding("Escape")]),
    ]
    .into_iter()
    .map(|(key, keys, bindings)| FixedCommand {
        id: match key {
            "move" => "fixed.move",
            "select" => "fixed.select",
            _ => "fixed.dismiss",
        },
        label_key: key,
        label: message(locale, key),
        keys,
        bindings,
        group: Group::Menus,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_commands_match_the_product_menu_reservations() {
        let rows = fixed_commands(Locale::En);
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            ["fixed.move", "fixed.select", "fixed.dismiss"]
        );
        assert_eq!(rows[0].label, "Move menu selection");
        assert_eq!(rows[0].keys, ["↑", "↓"]);
        assert_eq!(rows[1].bindings[0].code, "Enter");
        assert_eq!(rows[2].bindings[0].code, "Escape");
        assert!(rows.iter().all(|row| row.group == Group::Menus));
    }
}
