//! Native GPUI presentation of dynamic Cordis lifecycle calls and the Cordis panel.
//!
//! The card models are replay-stable derivations from frozen tool-call slices;
//! rendering consumes those models and typed locale dictionaries. No browser or
//! TypeScript UI participates at runtime.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub type CordisDynamicPluginId = String;
pub type CordisDynamicPackageId = String;
pub type CordisDynamicPluginRunId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisVisibleStatus {
    Idle,
    ClientPending,
    Running,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryPackage {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryRow {
    pub plugin_id: CordisDynamicPluginId,
    pub agent_id: String,
    pub packages: Vec<InventoryPackage>,
    pub current_package_id: Option<CordisDynamicPackageId>,
    pub active_run: Option<(CordisDynamicPluginRunId, CordisDynamicPackageId)>,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePackage {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

pub fn package_of<'a>(row: &'a InventoryRow, package_id: &str) -> Option<&'a InventoryPackage> {
    row.packages
        .iter()
        .find(|package| package.package_id == package_id)
}

/// Derive idle, host-running/client-pending, or fully-running for one package.
pub fn cordis_visible_status(
    row: &InventoryRow,
    package_id: &str,
    loaded: &[LivePackage],
) -> CordisVisibleStatus {
    let Some((run_id, active_package)) = &row.active_run else {
        return CordisVisibleStatus::Idle;
    };
    if active_package != package_id {
        return CordisVisibleStatus::Idle;
    }
    if package_of(row, package_id).is_none_or(|package| !package.has_client_half) {
        return CordisVisibleStatus::Running;
    }
    if loaded.iter().any(|live| {
        live.plugin_id == row.plugin_id
            && live.package_id == package_id
            && &live.plugin_run_id == run_id
    }) {
        CordisVisibleStatus::Running
    } else {
        CordisVisibleStatus::ClientPending
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisToolState {
    Running,
    Ok,
    Error,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenToolBlock {
    pub args_raw: String,
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub result_text: Option<String>,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub interrupted: bool,
    #[serde(default)]
    pub meta: Option<Value>,
    #[serde(default)]
    pub seq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisDefineCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub package_id: Option<CordisDynamicPackageId>,
    pub name: Option<String>,
    pub purpose: Option<String>,
    pub host_code: Option<String>,
    pub client_code: Option<String>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRunCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub package_id: Option<CordisDynamicPackageId>,
    pub plugin_run_id: Option<CordisDynamicPluginRunId>,
    pub mode: Option<String>,
    pub seq: Option<u64>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisActionCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

fn first_line(text: &str) -> String {
    text.split('\n').next().unwrap_or(text).to_owned()
}

fn parse_args(raw: &str) -> Option<Value> {
    serde_json::from_str(raw).ok().filter(Value::is_object)
}

fn string_at<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value?.get(key)?.as_str().filter(|text| !text.is_empty())
}

fn meta_string(block: &FrozenToolBlock, key: &str) -> Option<String> {
    block.meta.as_ref()?.get(key)?.as_str().map(str::to_owned)
}

fn state_of(block: &FrozenToolBlock) -> CordisToolState {
    if !block.settled {
        CordisToolState::Running
    } else if block.interrupted {
        CordisToolState::Stopped
    } else if block.is_error {
        CordisToolState::Error
    } else {
        CordisToolState::Ok
    }
}

fn finish(state: CordisToolState, output: Option<String>) -> (Option<String>, Option<String>) {
    let error = if state == CordisToolState::Error {
        output.as_deref().map(first_line)
    } else {
        None
    };
    (output, error)
}

/// Derive a Define card from its frozen call/result slice. Truncated in-flight JSON remains a raw-name running card.
pub fn cordis_define_card(block: &FrozenToolBlock) -> CordisDefineCard {
    let args = parse_args(&block.args_raw);
    let code = args.as_ref().and_then(|args| args.get("code"));
    let state = state_of(block);
    let (output, error_summary) = finish(state, block.result_text.clone());
    let raw_name = if block.args_raw.is_empty() {
        None
    } else {
        Some(first_line(&block.args_raw))
    };
    CordisDefineCard {
        plugin_id: meta_string(block, "pluginId"),
        package_id: meta_string(block, "packageId"),
        name: string_at(args.as_ref(), "name")
            .map(str::to_owned)
            .or(raw_name),
        purpose: string_at(args.as_ref(), "purpose").map(str::to_owned),
        host_code: string_at(code, "host").map(str::to_owned),
        client_code: string_at(code, "client").map(str::to_owned),
        output,
        error_summary,
        state,
    }
}

/// Derive a Run card; successful activation metadata wins over request arguments.
pub fn cordis_run_card(block: &FrozenToolBlock) -> CordisRunCard {
    let args = parse_args(&block.args_raw);
    let state = state_of(block);
    let (output, error_summary) = finish(state, block.result_text.clone());
    let mode = string_at(args.as_ref(), "mode")
        .filter(|mode| *mode == "run" || *mode == "update")
        .map(str::to_owned);
    let arg_plugin = string_at(args.as_ref(), "pluginId").map(str::to_owned);
    let arg_package = string_at(args.as_ref(), "packageId").map(str::to_owned);
    CordisRunCard {
        plugin_id: meta_string(block, "pluginId").or(arg_plugin),
        package_id: meta_string(block, "packageId").or(arg_package),
        plugin_run_id: meta_string(block, "pluginRunId"),
        mode,
        seq: if block.settled { block.seq } else { None },
        output,
        error_summary,
        state,
    }
}

/// Derive a Stop or Remove card from its frozen call/result slice.
pub fn cordis_action_card(block: &FrozenToolBlock) -> CordisActionCard {
    let args = parse_args(&block.args_raw);
    let state = state_of(block);
    let (output, error_summary) = finish(state, block.result_text.clone());
    CordisActionCard {
        plugin_id: string_at(args.as_ref(), "pluginId")
            .or_else(|| string_at(args.as_ref(), "id"))
            .map(str::to_owned),
        output,
        error_summary,
        state,
    }
}

pub const NS: &str = "cordis";

fn zh() -> HashMap<&'static str, &'static str> {
    [
        ("row.defineTitle", "注册 Cordis 插件"),
        ("a11y.preparing", "准备调用 Cordis 工具"),
        ("row.runTitle", "运行 Cordis 插件"),
        ("row.updateTitle", "更新 Cordis 插件"),
        ("row.stopTitle", "停止 Cordis 插件"),
        ("row.removeTitle", "移除 Cordis 插件"),
        ("purpose.missing", "(未填写用途)"),
        ("status.idle", "待激活"),
        ("status.awaitingApproval", "待审批"),
        ("status.failed", "运行失败"),
        ("status.clientPending", "Client 待激活"),
        ("status.running", "运行中"),
        ("status.removed", "已移除"),
        ("status.superseded", "已有更新"),
        ("panel.trigger", "Cordis Plugin"),
        ("panel.title", "Cordis 插件"),
        ("panel.empty", "还没有定义任何插件"),
        ("panel.loading", "读取中…"),
        ("panel.group.current", "当前会话"),
        ("panel.group.others", "其他会话"),
        ("panel.version", "版本"),
        ("panel.current", "当前：{packageId}"),
        ("panel.next", "待切换：{packageId}"),
        ("panel.readFailed", "读取插件清单失败：{message}"),
        ("action.approve", "允许"),
        ("action.decline", "拒绝"),
        ("action.run", "运行"),
        ("action.stop", "停止"),
        ("action.remove", "移除"),
        ("action.retry", "重试"),
        ("action.rollback", "回退"),
        ("action.inspect", "查看"),
        ("body.source", "插件代码"),
        ("body.hostCode", "Host"),
        ("body.clientCode", "Client"),
        ("body.output", "结果"),
        ("body.copy", "复制"),
        ("body.copied", "已复制"),
    ]
    .into_iter()
    .collect()
}

fn en() -> HashMap<&'static str, &'static str> {
    [
        ("row.defineTitle", "Register Cordis Plugin"),
        ("a11y.preparing", "Preparing a Cordis tool call"),
        ("row.runTitle", "Run Cordis Plugin"),
        ("row.updateTitle", "Update Cordis Plugin"),
        ("row.stopTitle", "Stop Cordis Plugin"),
        ("row.removeTitle", "Remove Cordis Plugin"),
        ("purpose.missing", "(no purpose given)"),
        ("status.idle", "Ready"),
        ("status.awaitingApproval", "Awaiting approval"),
        ("status.failed", "Run failed"),
        ("status.clientPending", "Client ready to activate"),
        ("status.running", "Running"),
        ("status.removed", "Removed"),
        ("status.superseded", "Newer run available"),
        ("panel.trigger", "Cordis Plugin"),
        ("panel.title", "Cordis plugins"),
        ("panel.empty", "No plugins defined yet"),
        ("panel.loading", "Reading…"),
        ("panel.group.current", "This session"),
        ("panel.group.others", "Other sessions"),
        ("panel.version", "Version"),
        ("panel.current", "Current: {packageId}"),
        ("panel.next", "Next: {packageId}"),
        (
            "panel.readFailed",
            "Reading the plugin inventory failed: {message}",
        ),
        ("action.approve", "Allow"),
        ("action.decline", "Decline"),
        ("action.run", "Run"),
        ("action.stop", "Stop"),
        ("action.remove", "Remove"),
        ("action.retry", "Retry"),
        ("action.rollback", "Roll back"),
        ("action.inspect", "Inspect"),
        ("body.source", "Plugin source"),
        ("body.hostCode", "Host"),
        ("body.clientCode", "Client"),
        ("body.output", "Result"),
        ("body.copy", "Copy"),
        ("body.copied", "Copied"),
    ]
    .into_iter()
    .collect()
}

fn ja() -> HashMap<&'static str, &'static str> {
    let mut map = en();
    for (key, value) in [
        ("row.defineTitle", "Cordis プラグインを登録"),
        ("row.runTitle", "Cordis プラグインを実行"),
        ("row.updateTitle", "Cordis プラグインを更新"),
        ("row.stopTitle", "Cordis プラグインを停止"),
        ("row.removeTitle", "Cordis プラグインを削除"),
        ("status.running", "実行中"),
        ("panel.title", "Cordis プラグイン"),
        ("panel.empty", "プラグインがまだ定義されていません"),
        ("action.approve", "許可"),
        ("action.decline", "拒否"),
        ("action.run", "実行"),
        ("action.stop", "停止"),
        ("action.remove", "削除"),
        ("action.retry", "再試行"),
    ] {
        map.insert(key, value);
    }
    map
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CordisLocale {
    Zh,
    En,
    Ja,
}

impl CordisLocale {
    pub fn from_language(language: &str) -> Self {
        if language.starts_with("zh") {
            Self::Zh
        } else if language.starts_with("ja") {
            Self::Ja
        } else {
            Self::En
        }
    }
    pub fn t(self, key: &str) -> &'static str {
        let dictionary = match self {
            Self::Zh => zh(),
            Self::En => en(),
            Self::Ja => ja(),
        };
        dictionary
            .get(key)
            .copied()
            .unwrap_or_else(|| en().get(key).copied().unwrap_or(""))
    }
    pub fn format(self, key: &str, replacements: &[(&str, &str)]) -> String {
        let mut text = self.t(key).to_owned();
        for (name, value) in replacements {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

/// One immutable package row in the native panel.
#[derive(Clone, IntoElement)]
pub struct CordisPackageRowView {
    pub row: InventoryRow,
    pub package: InventoryPackage,
    pub status: CordisVisibleStatus,
    pub locale: CordisLocale,
}

impl RenderOnce for CordisPackageRowView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let title = self.package.name.clone();
        let status_key = match self.status {
            CordisVisibleStatus::Idle => "status.idle",
            CordisVisibleStatus::ClientPending => "status.clientPending",
            CordisVisibleStatus::Running => "status.running",
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_xs()
                    .child(SharedString::from(self.package.purpose)),
            )
            .child(div().text_xs().child(SharedString::from(format!(
                "{} · {}",
                self.locale.t("panel.version"),
                self.locale.t(status_key)
            ))))
    }
}

/// Native dynamic-Cordis panel body. The host supplies inventory and dispatch;
/// this view owns presentation state only.
#[derive(Clone, IntoElement)]
pub struct CordisPanelView {
    pub rows: Vec<CordisPackageRowView>,
    pub loading: bool,
    pub read_error: Option<String>,
    pub locale: CordisLocale,
}

impl RenderOnce for CordisPanelView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(px(8.0)).child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(self.locale.t("panel.title")),
        );
        if self.loading {
            body = body.child(div().child(self.locale.t("panel.loading")));
        } else if let Some(error) = self.read_error {
            body = body.child(
                div().child(
                    self.locale
                        .format("panel.readFailed", &[("message", &error)]),
                ),
            );
        } else if self.rows.is_empty() {
            body = body.child(div().child(self.locale.t("panel.empty")));
        } else {
            for row in self.rows {
                body = body.child(row);
            }
        }
        body.p(px(12.0)).min_w(px(280.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_requires_matching_live_client_activation() {
        let row = InventoryRow {
            plugin_id: "p".into(),
            agent_id: "s".into(),
            current_package_id: Some("pkg".into()),
            active_run: Some(("run".into(), "pkg".into())),
            removed: false,
            packages: vec![InventoryPackage {
                package_id: "pkg".into(),
                name: "n".into(),
                purpose: "u".into(),
                has_host_half: true,
                has_client_half: true,
            }],
        };
        assert_eq!(
            cordis_visible_status(&row, "pkg", &[]),
            CordisVisibleStatus::ClientPending
        );
        assert_eq!(
            cordis_visible_status(
                &row,
                "pkg",
                &[LivePackage {
                    plugin_id: "p".into(),
                    package_id: "pkg".into(),
                    plugin_run_id: "run".into()
                }]
            ),
            CordisVisibleStatus::Running
        );
        assert_eq!(
            cordis_visible_status(&row, "other", &[]),
            CordisVisibleStatus::Idle
        );
    }

    #[test]
    fn cards_freeze_arguments_results_and_metadata() {
        let block = FrozenToolBlock {
            args_raw: json!({"name":"Clock","purpose":"time","code":{"host":"h","client":"c"}})
                .to_string(),
            settled: true,
            result_text: Some("done".into()),
            is_error: false,
            interrupted: false,
            meta: Some(json!({"pluginId":"p","packageId":"pkg"})),
            seq: Some(4),
        };
        let card = cordis_define_card(&block);
        assert_eq!(card.name.as_deref(), Some("Clock"));
        assert_eq!(card.plugin_id.as_deref(), Some("p"));
        assert_eq!(card.state, CordisToolState::Ok);
        let failed = FrozenToolBlock {
            result_text: Some("bad\nmore".into()),
            is_error: true,
            ..block.clone()
        };
        assert_eq!(
            cordis_run_card(&failed).error_summary.as_deref(),
            Some("bad")
        );
    }

    #[test]
    fn locale_fallback_and_format_are_keyed() {
        assert_eq!(
            CordisLocale::from_language("zh-CN").t("status.running"),
            "运行中"
        );
        assert_eq!(
            CordisLocale::En.format("panel.current", &[("packageId", "pkg-1")]),
            "Current: pkg-1"
        );
    }
}
