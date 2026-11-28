//! Checkout-row labels shown by the Session panel.

use crate::units::u044::{branch_name::branch_label, types::ForgePanelState};

pub struct CheckoutLabel {
    pub name: Option<String>,
    pub detached: bool,
    pub kind: String,
    pub tooltip: String,
    pub missing: bool,
    pub path: String,
    pub worktree: bool,
}

fn abbreviate_home(path: &str, home: Option<&str>) -> String {
    match home {
        Some(home) if path == home => "~".to_string(),
        Some(home)
            if path
                .strip_prefix(home)
                .is_some_and(|rest| rest.starts_with('/')) =>
        {
            format!("~{}", path.strip_prefix(home).unwrap_or(""))
        }
        _ => path.to_string(),
    }
}

/// Describe the checkout exactly in the precedence of the TypeScript row.
pub fn checkout_label(
    state: &ForgePanelState,
    home: Option<&str>,
    mut t: impl FnMut(&str, &[(&str, &str)]) -> String,
) -> Option<CheckoutLabel> {
    let created = state.worktree.created.clone();
    if state.worktree.missing.is_some() {
        if let Some(created) = created {
            let path = abbreviate_home(&created.path, home);
            return Some(CheckoutLabel {
                name: Some(created.branch.clone()),
                detached: false,
                kind: t("missing.title", &[]),
                tooltip: t("branch.missing", &[("path", &path)]),
                missing: true,
                path: created.path,
                worktree: true,
            });
        }
    }
    let crate::units::u044::types::ForgeCheckoutState::Ready { checkout } = &state.checkout else {
        return None;
    };
    let path = abbreviate_home(&checkout.root, home);
    if let Some(created) = created.filter(|created| created.path == checkout.root) {
        let base = created
            .from
            .as_deref()
            .map(|r| branch_label(r).to_string())
            .unwrap_or_else(|| created.base_commit.chars().take(7).collect::<String>());
        return Some(CheckoutLabel {
            name: checkout.branch.clone().or_else(|| checkout.commit.clone()),
            detached: checkout.branch.is_none(),
            kind: t("checkout.worktreeFrom", &[("base", &base)]),
            tooltip: t("branch.worktree", &[("base", &base), ("path", &path)]),
            missing: false,
            path: checkout.root.clone(),
            worktree: true,
        });
    }
    let linked = checkout.linked;
    Some(CheckoutLabel {
        name: checkout.branch.clone().or_else(|| checkout.commit.clone()),
        detached: checkout.branch.is_none(),
        kind: t(
            if linked {
                "checkout.worktree"
            } else {
                "checkout.project"
            },
            &[],
        ),
        tooltip: t(
            if linked {
                "branch.linked"
            } else {
                "branch.project"
            },
            &[("path", &path)],
        ),
        missing: false,
        path: checkout.root.clone(),
        worktree: linked,
    })
}
