//! Session-header lineage component: resolve the direct parent and render one
//! keyed sibling switcher for the addressed subagent.

use std::collections::BTreeMap;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{Context, Entity, Render, Window, div};

use super::copy::SubagentCopy;
use super::model::{
    ProjectionSnapshot, SessionId, Statuses, SubagentAddress, Summaries, derive_catalogs,
    lineage_parent,
};
use super::switcher::SubagentSwitcherView;
use super::tree::{CatalogActions, UiAction};

/// Breadcrumb lineage renderer. It renders nothing for a root Session. When a
/// parent becomes known, the switcher is recreated on parent or current-Session
/// identity changes, matching the oracle's `key={switcher:<session>}` remount.
pub struct SubagentHeaderLineageView {
    lineage_session_id: SessionId,
    display_title: String,
    open_title: Option<UiAction>,
    copy: SubagentCopy,
    actions: CatalogActions,
    parent_id: Option<SessionId>,
    switcher: Option<Entity<SubagentSwitcherView>>,
}

impl SubagentHeaderLineageView {
    pub fn new(
        lineage_session_id: SessionId,
        display_title: String,
        open_title: Option<UiAction>,
        copy: SubagentCopy,
        actions: CatalogActions,
    ) -> Self {
        Self {
            lineage_session_id,
            display_title,
            open_title,
            copy,
            actions,
            parent_id: None,
            switcher: None,
        }
    }

    /// Publish the same three object-layer inputs the oracle reads through the
    /// standard Session hooks. Parent precedence is address, projected catalog
    /// membership, then the listed subagent summary.
    pub fn set_data(
        &mut self,
        address: Option<&SubagentAddress>,
        projections: &BTreeMap<SessionId, ProjectionSnapshot>,
        summaries: Summaries,
        statuses: &Statuses,
        cx: &mut Context<Self>,
    ) {
        let parent = lineage_parent(&self.lineage_session_id, address, projections, &summaries);
        if parent != self.parent_id || self.switcher.is_none() != parent.is_none() {
            self.parent_id = parent.clone();
            self.switcher = parent.map(|parent| {
                cx.new(|cx| {
                    SubagentSwitcherView::new(
                        parent,
                        self.lineage_session_id.clone(),
                        self.display_title.clone(),
                        self.open_title.clone(),
                        self.copy,
                        self.actions.clone(),
                        cx,
                    )
                })
            });
        }
        let catalogs = derive_catalogs(projections, &summaries, statuses);
        if let Some(switcher) = &self.switcher {
            switcher.update(cx, |switcher, cx| {
                switcher.set_data(catalogs, summaries, cx)
            });
        }
        cx.notify();
    }

    pub fn parent_id(&self) -> Option<&str> {
        self.parent_id.as_deref()
    }
}

impl Render for SubagentHeaderLineageView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(switcher) = &self.switcher {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .child(switcher.clone())
                .into_any_element()
        } else {
            div().into_any_element()
        }
    }
}
