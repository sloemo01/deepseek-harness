# Unit u154a — `ui-agent-preset` presentation

Native GPUI port of `AgentPresetLabel`, `AgentPresetSeat`, `AgentPresetSection`,
`CreatePluginMenuItem`, `PresetGuideDialog`, `analytics.ts`, and the node-half
`apply()` of `packages/client/ui-agent-preset`.

## Modules

- `locales_data.rs` — every `settings.agentPreset` message in all eight languages,
  generated verbatim from `locales.ts` + `guide-locales.ts` (keys in English order).
- `copy.rs` — `AgentPresetCopy::t` / `t_with` (`{name}` placeholders), fallback
  active language → English → `settings.agentPreset:key`.
- `model.rs` — snapshot shapes (`AgentPresetSeatState`, `AgentPresetSectionState`,
  `AgentPresetSettingsState`, `PresetView`) and every rule the TSX components apply:
  display fold, Coding Tools filtering, analytics category and `agent_preset_switch`
  gating, Create plugin enablement copy, group/creator-entry layout, card disabled
  state, viewer title, guide lookup (system trust only), usage example split,
  Tab-trap, introduce timeline (150 ms icon, ≤40 ms stagger in a 200 ms window,
  400 ms fade) and the 8 s refusal hold.
- `style.rs` — geometry from the CSS modules and the two missing alias tokens.
- `views.rs` — `header_label`, `create_plugin_menu_item`, `AgentPresetSeatView`,
  `AgentPresetSectionView`, `PresetGuideDialog`.

## Integration contract

- The controller unit (`settings-store.ts`, `seat-store.ts`, `section-store.ts`,
  `client/index.ts`) publishes snapshots through `AgentPresetSeatView::update` /
  `AgentPresetSectionView::update` and supplies `SeatActions` / `SectionActions`.
  `SeatActions::select` must surface a refusal as `SeatError::Refused` in the next
  snapshot; analytics use `model::preset_switch_event` with the outcome.
- The settings shell calls `AgentPresetSectionView::unmount` when leaving Settings
  and `set_width` with the pane width and whether the pointer is coarse.
- The conversation header calls `header_label` with the session's recorded
  `agentPreset` projection and the title-row width (hidden at ≤ 540 px).
- `plugins.add.actions` hosts `create_plugin_menu_item` with the menu's `onDismiss`.
- Local facades: `style::settings_card_fill` (`bg-layer-2`) and
  `style::settings_card_stroke` (`border-l4`) until the prelude palette carries
  `--dsw-alias-settings-card-*`; disabled chip text uses `label-dimmed` for the
  missing `label-quaternary`.
- `units/mod.rs` is generated and must add `pub mod u154a;`.
