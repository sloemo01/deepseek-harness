//! Share plugin-endpoint exposure rules and the native segmented picker.

use std::{cmp::Ordering, rc::Rc};

use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, Locale, div,
    gpui::{
        self, AnyElement, Context, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
        KeyDownEvent, MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement,
        Styled, Window,
    },
    icon, px,
};

use crate::units::u049a::liveshare_t;
use crate::units::u049d::{ViewerPluginAccess, ViewerPluginPolicy, ViewerPluginPolicyMode};

use super::OfferedPlugin;

/// JavaScript's default string sort compares UTF-16 code units, not Unicode scalar values.
fn utf16_cmp(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

fn sort_js_strings(values: &mut [String]) {
    values.sort_by(|left, right| utf16_cmp(left, right));
}

/// How one plugin's offered methods appear for one share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginExposure {
    None,
    All,
    Partial,
}

impl PluginExposure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::All => "all",
            Self::Partial => "partial",
        }
    }
}

/// The share's global switch over installed plugin methods.
pub type PluginAccess = ViewerPluginAccess;

/// The language primary subtag, or `en` when no document/system language exists.
pub fn active_language_from_tag(tag: Option<&str>) -> String {
    tag.filter(|tag| !tag.is_empty())
        .and_then(|tag| tag.split('-').next())
        .map(str::to_lowercase)
        .filter(|tag| !tag.is_empty())
        .unwrap_or_else(|| "en".to_owned())
}

/// Native equivalent of the browser document-language read.
pub fn active_language() -> String {
    Locale::detect().code().to_owned()
}

/// Turn a package or namespace identifier into a readable fallback label.
pub fn humanize(value: &str) -> String {
    let segment = value.rsplit('/').next().unwrap_or(value);
    let segment = segment.strip_prefix("dsh-").unwrap_or(segment);
    let segment = segment.strip_prefix("experimental-").unwrap_or(segment);
    let mut spaced = String::with_capacity(segment.len() + 8);
    let mut previous = '\0';
    for character in segment.chars() {
        if (previous.is_ascii_lowercase() || previous.is_ascii_digit())
            && character.is_ascii_uppercase()
        {
            spaced.push(' ');
        }
        spaced.push(character);
        previous = character;
    }
    let mut words = String::with_capacity(spaced.len());
    let mut in_separator = false;
    for character in spaced.chars() {
        if character == '-' || character == '_' {
            if !in_separator {
                words.push(' ');
                in_separator = true;
            }
        } else {
            words.push(character);
            in_separator = false;
        }
    }
    let sentence = words.trim().to_lowercase();
    if sentence.is_empty() {
        return value.to_owned();
    }
    let mut chars = sentence.chars();
    let Some(first) = chars.next() else {
        return value.to_owned();
    };
    first.to_uppercase().collect::<String>() + chars.as_str()
}

/// The product name to show for one plugin group.
pub fn plugin_display_name(group: &OfferedPlugin, language: &str) -> String {
    if let Some(localized) = group
        .titles
        .as_ref()
        .and_then(|titles| titles.get(language))
        .filter(|title| !title.is_empty())
    {
        return localized.clone();
    }
    let english = group
        .titles
        .as_ref()
        .and_then(|titles| titles.get("en"))
        .filter(|title| !title.is_empty());
    let package_segment = group
        .package
        .as_deref()
        .and_then(|package| package.rsplit('/').next());
    let package_words = package_segment.map(|segment| {
        segment
            .strip_prefix("dsh-")
            .or_else(|| segment.strip_prefix("experimental-"))
            .unwrap_or(segment)
    });
    if let Some(english) = english
        && Some(english.as_str()) != package_segment
        && Some(english.as_str()) != package_words
    {
        return english.clone();
    }
    humanize(package_segment.unwrap_or(&group.plugin))
}

/// The exposure one plugin has in a share's policies.
pub fn plugin_exposure(selection: &[ViewerPluginPolicy], plugin: &str) -> PluginExposure {
    let Some(policy) = selection.iter().find(|entry| entry.plugin == plugin) else {
        return PluginExposure::None;
    };
    match policy.mode {
        ViewerPluginPolicyMode::None => PluginExposure::None,
        ViewerPluginPolicyMode::All => PluginExposure::All,
        ViewerPluginPolicyMode::Selected => PluginExposure::Partial,
    }
}

/// The endpoints one policy effectively exposes for one offered plugin.
pub fn policy_endpoints(offered: &[OfferedPlugin], policy: &ViewerPluginPolicy) -> Vec<String> {
    let endpoints = offered
        .iter()
        .find(|group| group.plugin == policy.plugin)
        .map(|group| group.endpoints.as_slice())
        .unwrap_or(&[]);
    match policy.mode {
        ViewerPluginPolicyMode::All => endpoints.to_vec(),
        ViewerPluginPolicyMode::None => Vec::new(),
        ViewerPluginPolicyMode::Selected => policy
            .endpoints
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|endpoint| endpoints.contains(endpoint))
            .cloned()
            .collect(),
    }
}

/// Whether one endpoint is exposed by a share's policies.
pub fn endpoint_selected(
    offered: &[OfferedPlugin],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    endpoint: &str,
) -> bool {
    selection
        .iter()
        .find(|entry| entry.plugin == plugin)
        .is_some_and(|policy| {
            policy_endpoints(offered, policy)
                .iter()
                .any(|candidate| candidate == endpoint)
        })
}

/// Replace one plugin's policy, keeping other plugins in their current order.
fn replace_policy(
    selection: &[ViewerPluginPolicy],
    policy: ViewerPluginPolicy,
) -> Vec<ViewerPluginPolicy> {
    let mut next: Vec<_> = selection
        .iter()
        .filter(|entry| entry.plugin != policy.plugin)
        .cloned()
        .collect();
    next.push(policy);
    next
}

/// Set one plugin's exposure.
pub fn set_plugin_exposure(
    offered: &[OfferedPlugin],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    exposure: PluginExposure,
) -> Vec<ViewerPluginPolicy> {
    if exposure == PluginExposure::None {
        return selection
            .iter()
            .filter(|policy| policy.plugin != plugin)
            .cloned()
            .collect();
    }
    if exposure == PluginExposure::All {
        return replace_policy(
            selection,
            ViewerPluginPolicy {
                plugin: plugin.to_owned(),
                mode: ViewerPluginPolicyMode::All,
                endpoints: None,
            },
        );
    }
    let mut endpoints = selection
        .iter()
        .find(|policy| policy.plugin == plugin)
        .map(|existing| policy_endpoints(offered, existing))
        .unwrap_or_default();
    sort_js_strings(&mut endpoints);
    replace_policy(
        selection,
        ViewerPluginPolicy {
            plugin: plugin.to_owned(),
            mode: ViewerPluginPolicyMode::Selected,
            endpoints: Some(endpoints),
        },
    )
}

/// Select or clear one endpoint for a plugin.
pub fn set_endpoint_selected(
    offered: &[OfferedPlugin],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    endpoint: &str,
    selected: bool,
) -> Vec<ViewerPluginPolicy> {
    let Some(group) = offered.iter().find(|group| group.plugin == plugin) else {
        return selection.to_vec();
    };
    if !group
        .endpoints
        .iter()
        .any(|candidate| candidate == endpoint)
    {
        return selection.to_vec();
    }
    let mut endpoints: Vec<String> = selection
        .iter()
        .find(|policy| policy.plugin == plugin)
        .map(|existing| policy_endpoints(offered, existing))
        .unwrap_or_default();
    endpoints.retain(|candidate| candidate != endpoint);
    if selected {
        endpoints.push(endpoint.to_owned());
    }
    sort_js_strings(&mut endpoints);
    replace_policy(
        selection,
        ViewerPluginPolicy {
            plugin: plugin.to_owned(),
            mode: ViewerPluginPolicyMode::Selected,
            endpoints: Some(endpoints),
        },
    )
}

/// Narrow one policy list to what the host currently offers, dropping closed plugins.
pub fn selection_for_offered(
    offered: &[OfferedPlugin],
    selection: &[ViewerPluginPolicy],
) -> Vec<ViewerPluginPolicy> {
    let mut narrowed = Vec::new();
    for group in offered {
        let Some(policy) = selection.iter().find(|entry| entry.plugin == group.plugin) else {
            continue;
        };
        match policy.mode {
            ViewerPluginPolicyMode::None => {}
            ViewerPluginPolicyMode::All => narrowed.push(ViewerPluginPolicy {
                plugin: group.plugin.clone(),
                mode: ViewerPluginPolicyMode::All,
                endpoints: None,
            }),
            ViewerPluginPolicyMode::Selected => {
                let mut endpoints: Vec<String> = policy
                    .endpoints
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|endpoint| group.endpoints.contains(endpoint))
                    .cloned()
                    .collect();
                sort_js_strings(&mut endpoints);
                if !endpoints.is_empty() {
                    narrowed.push(ViewerPluginPolicy {
                        plugin: group.plugin.clone(),
                        mode: ViewerPluginPolicyMode::Selected,
                        endpoints: Some(endpoints),
                    });
                }
            }
        }
    }
    narrowed
}

/// The endpoints one policy list exposes, as comparable sorted keys.
pub fn selection_keys(offered: &[OfferedPlugin], selection: &[ViewerPluginPolicy]) -> Vec<String> {
    let mut keys = Vec::new();
    for policy in selection {
        for endpoint in policy_endpoints(offered, policy) {
            keys.push(format!("{}\0{endpoint}", policy.plugin));
        }
    }
    keys.sort_by(|left, right| utf16_cmp(left, right));
    keys
}

/// Whether two sorted key lists name exactly the same endpoints once each.
pub fn same_keys(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(left, right)| left == right)
}

/// User intent emitted by the controlled native picker, in the same callback order as React.
#[derive(Clone, Debug, PartialEq)]
pub enum ShareCapabilitiesPickerEvent {
    AccessChanged(PluginAccess),
    SelectionChanged(Vec<ViewerPluginPolicy>),
}

impl EventEmitter<ShareCapabilitiesPickerEvent> for ShareCapabilitiesPickerView {}

/// Pure callback sequence for a global access pick.
pub fn access_pick_events(next: PluginAccess) -> Vec<ShareCapabilitiesPickerEvent> {
    let mut events = Vec::new();
    if next != PluginAccess::Custom {
        events.push(ShareCapabilitiesPickerEvent::SelectionChanged(Vec::new()));
    }
    events.push(ShareCapabilitiesPickerEvent::AccessChanged(next));
    events
}

/// Pure callback sequence for one plugin exposure pick.
pub fn plugin_pick_events(
    offered: &[OfferedPlugin],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    next: PluginExposure,
) -> Vec<ShareCapabilitiesPickerEvent> {
    let policies = set_plugin_exposure(offered, selection, plugin, next);
    vec![
        ShareCapabilitiesPickerEvent::AccessChanged(if policies.is_empty() {
            PluginAccess::None
        } else {
            PluginAccess::Custom
        }),
        ShareCapabilitiesPickerEvent::SelectionChanged(policies),
    ]
}

/// WAI-ARIA tab walk over enabled segments: arrows wrap, Home/End jump.
pub fn walk_segment_index(
    option_count: usize,
    enabled: impl Fn(usize) -> bool,
    from: usize,
    key: &str,
) -> Option<usize> {
    if option_count == 0 {
        return None;
    }
    if key == "home" {
        return (0..option_count).find(|index| enabled(*index));
    }
    if key == "end" {
        return (0..option_count).rev().find(|index| enabled(*index));
    }
    let step: isize = if key == "arrowright" || key == "arrowdown" {
        1
    } else if key == "arrowleft" || key == "arrowup" {
        -1
    } else {
        return None;
    };
    let count = option_count as isize;
    for offset in 1..count {
        let candidate = ((from as isize + step * offset) % count + count) % count;
        let candidate = candidate as usize;
        if enabled(candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Controlled GPUI counterpart of `ShareCapabilitiesPicker`. The owner owns the values;
/// clicks and tab-walk keys emit the exact callback sequence instead of mutating them here.
pub struct ShareCapabilitiesPickerView {
    pub focus_handle: FocusHandle,
    pub offered: Vec<OfferedPlugin>,
    pub access: PluginAccess,
    pub selection: Vec<ViewerPluginPolicy>,
    pub disabled: bool,
    pub control_id: String,
    pub locale: Locale,
}

impl ShareCapabilitiesPickerView {
    pub fn new(cx: &mut Context<Self>, control_id: impl Into<String>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            offered: Vec::new(),
            access: PluginAccess::None,
            selection: Vec::new(),
            disabled: false,
            control_id: control_id.into(),
            locale: Locale::detect(),
        }
    }

    pub fn groups(&self) -> Vec<&OfferedPlugin> {
        self.offered
            .iter()
            .filter(|group| !group.endpoints.is_empty())
            .collect()
    }

    pub fn renders_anything(&self) -> bool {
        self.offered.iter().any(|group| !group.endpoints.is_empty())
    }

    fn text(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    fn emit_events(&self, events: Vec<ShareCapabilitiesPickerEvent>, cx: &mut Context<Self>) {
        for event in events {
            cx.emit(event);
        }
    }

    pub fn pick_access(&self, next: PluginAccess, cx: &mut Context<Self>) {
        if next == self.access || self.disabled {
            return;
        }
        self.emit_events(access_pick_events(next), cx);
    }

    pub fn pick_plugin(&self, plugin: &str, next: PluginExposure, cx: &mut Context<Self>) {
        if self.disabled || plugin_exposure(&self.selection, plugin) == next {
            return;
        }
        self.emit_events(
            plugin_pick_events(&self.offered, &self.selection, plugin, next),
            cx,
        );
    }

    pub fn pick_endpoint(
        &self,
        plugin: &str,
        endpoint: &str,
        selected: bool,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let next =
            set_endpoint_selected(&self.offered, &self.selection, plugin, endpoint, selected);
        if next != self.selection {
            cx.emit(ShareCapabilitiesPickerEvent::SelectionChanged(next));
        }
    }

    fn segmented_access(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.access;
        let options = [
            (
                PluginAccess::None,
                "none",
                self.text("dialog.capabilities.global.none"),
            ),
            (
                PluginAccess::Custom,
                "custom",
                self.text("dialog.capabilities.global.custom"),
            ),
            (
                PluginAccess::All,
                "all",
                self.text("dialog.capabilities.global.all"),
            ),
        ];
        let choose_options = options.clone();
        self.segmented(
            cx,
            &format!("{}-global", self.control_id),
            options.len(),
            |index| options[index].1,
            |index| options[index].2.clone(),
            |index| options[index].0 == selected,
            Rc::new(move |view, index, cx| {
                let next = choose_options[index].0;
                view.pick_access(next, cx);
            }),
        )
    }

    fn segmented_exposure(
        &self,
        plugin: &str,
        index: usize,
        exposure: PluginExposure,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plugin = plugin.to_owned();
        let options = [
            (
                PluginExposure::None,
                "none",
                self.text("dialog.capabilities.tier.none"),
            ),
            (
                PluginExposure::All,
                "all",
                self.text("dialog.capabilities.tier.all"),
            ),
            (
                PluginExposure::Partial,
                "partial",
                self.text("dialog.capabilities.partial"),
            ),
        ];
        let choose_values: Vec<PluginExposure> = options.iter().map(|option| option.0).collect();
        self.segmented(
            cx,
            &format!("{}-plugin-{index}", self.control_id),
            options.len(),
            |option| options[option].1,
            |option| options[option].2.clone(),
            |option| options[option].0 == exposure,
            Rc::new(move |view, option, cx| {
                let next = choose_values[option];
                let plugin = plugin.clone();
                view.pick_plugin(&plugin, next, cx);
            }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn segmented(
        &self,
        cx: &mut Context<Self>,
        id: &str,
        count: usize,
        value_at: impl Fn(usize) -> &'static str,
        label_at: impl Fn(usize) -> String,
        selected_at: impl Fn(usize) -> bool,
        choose: Rc<dyn Fn(&mut Self, usize, &mut Context<Self>) + 'static>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let entity = cx.entity();
        let selected = (0..count).find(|index| selected_at(*index)).unwrap_or(0);
        let mut tabs = Vec::with_capacity(count);
        for index in 0..count {
            let active = selected_at(index);
            let choose = choose.clone();
            let entity = entity.clone();
            let tab_id = SharedString::from(format!("{id}-{}", value_at(index)));
            tabs.push(
                div()
                    .id(tab_id)
                    .row_start(1)
                    .col_start(index as i16 + 1)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(28.0))
                    .px(px(16.0))
                    .rounded(px(6.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(if active || !self.disabled {
                        if active {
                            palette.alias_label_primary
                        } else {
                            palette.alias_label_secondary
                        }
                    } else {
                        palette.alias_label_tertiary
                    })
                    .when(!active, |tab| {
                        tab.hover(move |style| {
                            if self.disabled {
                                style
                            } else {
                                style.text_color(palette.alias_label_primary)
                            }
                        })
                    })
                    .when(self.disabled, |tab| tab.opacity(0.4))
                    .when(!self.disabled, |tab| {
                        tab.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let choose = choose.clone();
                                let _ = entity.update(cx, |view, cx| choose(view, index, cx));
                            })
                    })
                    .child(label_at(index))
                    .into_any_element(),
            );
        }
        let keydown_id = id.to_owned();
        div()
            .id(SharedString::from(format!("{keydown_id}-tablist")))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let mut selected_index = selected;
                if let Some(target) =
                    walk_segment_index(count, |_| !view.disabled, selected_index, key)
                {
                    if target != selected_index {
                        choose(view, target, cx);
                    }
                    selected_index = target;
                    let _ = selected_index;
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .grid()
            .grid_cols(count as u16)
            .grid_rows(1)
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(palette.alias_interactive_bg_hover)
            .child(
                div()
                    .row_start(1)
                    .col_start(selected as i16 + 1)
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .bg(palette.alias_bg_layer_1)
                    .shadow(cx.theme().elevation_soft(palette.alias_border_l2)),
            )
            .children(tabs)
            .into_any_element()
    }

    fn render_group(
        &self,
        group: &OfferedPlugin,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let exposure = plugin_exposure(&self.selection, &group.plugin);
        let name = plugin_display_name(group, &active_language());
        let mut method_list = div()
            .id(SharedString::from(format!(
                "{}-methods-{index}",
                self.control_id
            )))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(180.0))
            .overflow_y_scroll()
            .pl(px(8.0));
        if exposure == PluginExposure::Partial {
            for endpoint in &group.endpoints {
                let selected =
                    endpoint_selected(&self.offered, &self.selection, &group.plugin, endpoint);
                let endpoint_leaf = endpoint
                    .rsplit('/')
                    .next()
                    .unwrap_or(endpoint.as_str())
                    .to_owned();
                let plugin = group.plugin.clone();
                let endpoint_name = endpoint.clone();
                let entity = cx.entity();
                let description = group
                    .descriptions
                    .as_ref()
                    .and_then(|descriptions| descriptions.get(endpoint))
                    .cloned()
                    .unwrap_or_default();
                method_list = method_list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "{}-method-{index}-{}",
                                    self.control_id,
                                    endpoint.replace('/', "-")
                                )))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .text_color(palette.alias_label_primary)
                                .when(self.disabled, |row| row.opacity(0.5))
                                .when(!self.disabled, |row| {
                                    row.cursor_pointer().on_mouse_down(
                                        MouseButton::Left,
                                        move |_, _, cx| {
                                            let plugin = plugin.clone();
                                            let endpoint_name = endpoint_name.clone();
                                            let _ = entity.update(cx, |view, cx| {
                                                view.pick_endpoint(
                                                    &plugin,
                                                    &endpoint_name,
                                                    !selected,
                                                    cx,
                                                );
                                            });
                                        },
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(16.0))
                                        .rounded(px(3.0))
                                        .border(px(0.5))
                                        .border_color(if selected {
                                            palette.alias_button_primary_fill
                                        } else {
                                            palette.alias_border_l4
                                        })
                                        .bg(if selected {
                                            palette.alias_button_primary_fill
                                        } else {
                                            palette.alias_bg_layer_1
                                        })
                                        .when(selected, |box_| {
                                            box_.flex().items_center().justify_center().child(
                                                icon("check-outline")
                                                    .size(12.0)
                                                    .color(palette.alias_label_primary_foreground),
                                            )
                                        }),
                                )
                                .child(endpoint_leaf),
                        )
                        .when(!description.is_empty(), |item| {
                            item.child(
                                div()
                                    .ml(px(24.0))
                                    .mb(px(4.0))
                                    .text_size(px(11.0))
                                    .line_height(px(14.85))
                                    .line_clamp(2)
                                    .text_color(palette.alias_label_secondary)
                                    .overflow_hidden()
                                    .child(description),
                            )
                        }),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .text_size(px(13.0))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(palette.alias_label_primary)
                            .child(name.clone()),
                    )
                    .child(self.segmented_exposure(&group.plugin, index, exposure, cx)),
            )
            .when(exposure == PluginExposure::Partial, |plugin| {
                plugin.child(method_list)
            })
            .into_any_element()
    }
}

impl Render for ShareCapabilitiesPickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.renders_anything() {
            return div().w_0().h_0().into_any_element();
        }
        let palette = cx.theme().palette;
        let groups = self.groups();
        let custom = self.access == PluginAccess::Custom;
        let rows = groups
            .iter()
            .enumerate()
            .map(|(index, group)| self.render_group(group, index, cx))
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .text_size(px(13.0))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(palette.alias_label_primary)
                            .child(self.text("dialog.capabilities.global")),
                    )
                    .child(self.segmented_access(cx)),
            )
            .when(custom, |root| {
                root.child(
                    div()
                        .id(SharedString::from(format!(
                            "{}-capability-list",
                            self.control_id
                        )))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .pr(px(4.0))
                        .children(rows),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "mekGit/getGraph";
    const B: &str = "mekGit/graphMeta";

    fn offered() -> Vec<OfferedPlugin> {
        vec![
            OfferedPlugin {
                plugin: "mekGit".into(),
                package: None,
                titles: None,
                endpoints: vec![A.into(), B.into()],
                descriptions: None,
            },
            OfferedPlugin {
                plugin: "job".into(),
                package: None,
                titles: None,
                endpoints: vec!["job/list".into()],
                descriptions: None,
            },
        ]
    }

    fn policy(
        plugin: &str,
        mode: ViewerPluginPolicyMode,
        endpoints: Option<Vec<String>>,
    ) -> ViewerPluginPolicy {
        ViewerPluginPolicy {
            plugin: plugin.into(),
            mode,
            endpoints,
        }
    }

    #[test]
    fn display_names_follow_locale_english_package_then_namespace() {
        let group = OfferedPlugin {
            plugin: "forgePanel".into(),
            package: Some("@deepseek-ai/dsh-experimental-client-ui-forge".into()),
            titles: Some(
                [
                    ("zh".to_owned(), "变更请求面板".to_owned()),
                    ("en".to_owned(), "Change request panel".to_owned()),
                ]
                .into_iter()
                .collect(),
            ),
            endpoints: vec!["forgePanel/follow".into()],
            descriptions: None,
        };
        assert_eq!(plugin_display_name(&group, "zh"), "变更请求面板");
        assert_eq!(plugin_display_name(&group, "fr"), "Change request panel");
        assert_eq!(humanize("officeToPdf"), "Office to pdf");
        assert_eq!(
            plugin_display_name(
                &OfferedPlugin {
                    plugin: "forgePanel".into(),
                    package: None,
                    titles: None,
                    endpoints: vec![],
                    descriptions: None,
                },
                "en"
            ),
            "Forge panel"
        );
    }

    #[test]
    fn exposure_switches_and_endpoint_subsets_match_the_owner_contract() {
        let offered = offered();
        assert_eq!(
            set_plugin_exposure(&offered, &[], "mekGit", PluginExposure::None),
            vec![]
        );
        assert_eq!(
            set_plugin_exposure(&offered, &[], "mekGit", PluginExposure::All),
            vec![policy("mekGit", ViewerPluginPolicyMode::All, None)]
        );
        assert_eq!(
            set_plugin_exposure(
                &offered,
                &[policy("mekGit", ViewerPluginPolicyMode::All, None)],
                "mekGit",
                PluginExposure::Partial
            ),
            vec![policy(
                "mekGit",
                ViewerPluginPolicyMode::Selected,
                Some(vec![A.into(), B.into()])
            )]
        );
        let one = set_endpoint_selected(&offered, &[], "mekGit", A, true);
        let both = set_endpoint_selected(&offered, &one, "mekGit", B, true);
        assert_eq!(
            both,
            vec![policy(
                "mekGit",
                ViewerPluginPolicyMode::Selected,
                Some(vec![A.into(), B.into()])
            )]
        );
        assert_eq!(
            set_endpoint_selected(&offered, &both, "mekGit", A, false),
            vec![policy(
                "mekGit",
                ViewerPluginPolicyMode::Selected,
                Some(vec![B.into()])
            )]
        );
        assert!(endpoint_selected(&offered, &both, "mekGit", A));
        assert_eq!(
            set_endpoint_selected(&offered, &[], "absent", A, true),
            vec![]
        );
    }

    #[test]
    fn selections_are_narrowed_sorted_and_compared_by_endpoint_key() {
        let offered = offered();
        let narrowed = selection_for_offered(
            &offered,
            &[
                policy("mekGit", ViewerPluginPolicyMode::All, None),
                policy(
                    "job",
                    ViewerPluginPolicyMode::Selected,
                    Some(vec!["job/list".into()]),
                ),
                policy("gone", ViewerPluginPolicyMode::All, None),
            ],
        );
        assert_eq!(narrowed.len(), 2);
        assert!(
            selection_for_offered(
                &offered,
                &[policy(
                    "mekGit",
                    ViewerPluginPolicyMode::Selected,
                    Some(vec!["mekGit/gone".into()])
                )]
            )
            .is_empty()
        );
        assert_eq!(
            selection_keys(
                &offered,
                &[policy("mekGit", ViewerPluginPolicyMode::All, None)]
            ),
            vec![format!("mekGit\0{A}"), format!("mekGit\0{B}")]
        );
        assert!(same_keys(
            &["a".into(), "b".into()],
            &["a".into(), "b".into()]
        ));
        assert!(!same_keys(&["a".into()], &["a".into(), "b".into()]));
    }

    #[test]
    fn picker_callback_order_is_exact() {
        assert_eq!(
            access_pick_events(PluginAccess::All),
            vec![
                ShareCapabilitiesPickerEvent::SelectionChanged(vec![]),
                ShareCapabilitiesPickerEvent::AccessChanged(PluginAccess::All),
            ]
        );
        assert_eq!(
            access_pick_events(PluginAccess::Custom),
            vec![ShareCapabilitiesPickerEvent::AccessChanged(
                PluginAccess::Custom
            ),]
        );
        let events = plugin_pick_events(
            &offered(),
            &[policy("mekGit", ViewerPluginPolicyMode::All, None)],
            "mekGit",
            PluginExposure::None,
        );
        assert_eq!(
            events[0],
            ShareCapabilitiesPickerEvent::AccessChanged(PluginAccess::None)
        );
        assert_eq!(
            events[1],
            ShareCapabilitiesPickerEvent::SelectionChanged(vec![])
        );
    }

    #[test]
    fn tab_walk_wraps_and_jumps_like_the_wai_pattern() {
        assert_eq!(walk_segment_index(3, |_| true, 0, "arrowright"), Some(1));
        assert_eq!(walk_segment_index(3, |_| true, 0, "arrowleft"), Some(2));
        assert_eq!(
            walk_segment_index(3, |index| index != 1, 0, "arrowright"),
            Some(2)
        );
        assert_eq!(
            walk_segment_index(3, |index| index != 0, 0, "home"),
            Some(1)
        );
        assert_eq!(walk_segment_index(3, |index| index != 2, 0, "end"), Some(1));
        assert_eq!(walk_segment_index(3, |_| true, 0, "enter"), None);
    }
}
