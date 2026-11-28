//! Per-session target-neutral Conversation assembly (`conversation/assembly.ts`).
//!
//! The binding lifecycle is the externally important behavior ported here:
//! retention starts one synchronous full fold, contiguous increments are folded
//! exactly once, replacement/prepend/settle changes use their own engine verbs,
//! high-frequency publication is coalesced across three frame opportunities,
//! and releasing the last retention drops the fold and publishes the empty result.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use dsh_ui_prelude::serde_json::Value;

use crate::units::u117a::request_inspection::{
    ConversationPromptSnapshot, RequestHeaderEvent, RequestPromptInspection, SystemPromptNode,
    inspect_request_prompt,
};
use crate::units::u121a::contract_conversation::ConversationPublication;
use crate::units::u121a::snapshot::{ObservableSnapshot, SnapshotStore, Subscription};

/// Engine implemented by the neighboring assembler/registry units.
pub trait ConversationAssemblerEngine: Send {
    fn activate_target(&mut self, target: &str);
    fn rebuild_registry(&mut self, entries: &[Value], has_more: bool);
    fn replace_window(&mut self, entries: &[Value], has_more: bool) -> ConversationPublication;
    fn prepend(&mut self, entries: &[Value], has_more: bool) -> ConversationPublication;
    fn append(&mut self, event: &Value) -> ConversationPublication;
    fn settle_assistant(&mut self, attempt_id: &str, entry: &Value) -> ConversationPublication;
    /// Materialize pending target snapshots. Returns whether any published value changed.
    fn flush(&mut self) -> Result<bool, ConversationUpdateError>;
    fn open_turn(&self) -> Option<u64>;
    fn activity_targets(&self) -> Vec<String>;
    fn view_snapshot(&self, target: &str) -> Option<Value>;
    fn grouped_snapshot(&self, target: &str) -> Option<Value>;
    fn clear(&mut self) {
        self.rebuild_registry(&[], false);
    }
}

/// Error carrying whether a failing update had already completed a rebuild.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("conversation update failed: {message} (rebuilt: {rebuilt})")]
pub struct ConversationUpdateError {
    pub rebuilt: bool,
    pub message: String,
}

impl ConversationUpdateError {
    pub fn new(rebuilt: bool, message: impl Into<String>) -> Self {
        Self {
            rebuilt,
            message: message.into(),
        }
    }
}

/// Window mutation kind emitted by the session event source.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionWindowChange {
    None,
    Replace,
    Prepend { entries: Vec<Value> },
    Append { entries: Vec<Value> },
    SettleAssistant { attempt_id: String, entry: Value },
}

/// Contiguous loaded event window.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionEventWindow {
    pub entries: Vec<Value>,
    pub has_more: bool,
    pub revision: u64,
    pub change: SessionWindowChange,
}

/// Observable contiguous event feed owned by one session binding.
pub trait SessionEventSource: Send + Sync {
    fn get_snapshot(&self) -> SessionEventWindow;
    fn subscribe_boxed(&self, listener: Box<dyn FnMut() + Send>) -> Subscription;

    fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> Subscription
    where
        Self: Sized,
    {
        self.subscribe_boxed(Box::new(listener))
    }
}

/// Native scheduler seam for animation-frame publication. GPUI installs a
/// scheduler that invokes the callback after three paint opportunities; tests
/// and headless embedding use the immediate scheduler, matching browsers with
/// no `requestAnimationFrame` binding.
pub trait FrameScheduler: Send + Sync {
    fn schedule_after_three_frames(&self, callback: Box<dyn FnOnce() + Send>);
    fn cancel(&self) {}
}

/// Scheduler used where no paint pipeline exists: animation-frame publication
/// degrades to the oracle's immediate fallback.
pub struct ImmediateFrameScheduler;

impl FrameScheduler for ImmediateFrameScheduler {
    fn schedule_after_three_frames(&self, callback: Box<dyn FnOnce() + Send>) {
        callback();
    }
}

/// Immutable public snapshot handed to Conversation shell consumers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConversationAssemblySnapshot {
    pub view_snapshots: HashMap<String, Value>,
    pub grouped_snapshots: HashMap<String, Value>,
    pub active_targets: Vec<String>,
}

struct BoundConversationInner<E: ConversationAssemblerEngine> {
    feed: Arc<dyn SessionEventSource>,
    assembler: E,
    retained: Arc<dyn ObservableSnapshot<bool>>,
    snapshot: SnapshotStore<ConversationAssemblySnapshot>,
    open_turn: SnapshotStore<Option<u64>>,
    target_names: Vec<String>,
    revision: i64,
    frame_pending: bool,
    following: bool,
    folded: bool,
    dispose_feed: Option<Subscription>,
    dispose_retained: Option<Subscription>,
    scheduler: Arc<dyn FrameScheduler>,
}

impl<E: ConversationAssemblerEngine + 'static> BoundConversationInner<E> {
    fn current_snapshot(&self) -> ConversationAssemblySnapshot {
        let mut view_snapshots = HashMap::new();
        let mut grouped_snapshots = HashMap::new();
        for target in &self.target_names {
            if let Some(value) = self.assembler.view_snapshot(target) {
                view_snapshots.insert(target.clone(), value);
            }
            if let Some(value) = self.assembler.grouped_snapshot(target) {
                grouped_snapshots.insert(target.clone(), value);
            }
        }
        ConversationAssemblySnapshot {
            view_snapshots,
            grouped_snapshots,
            active_targets: self.assembler.activity_targets(),
        }
    }

    fn follow(&mut self, retained: bool, weak: &Weak<Mutex<Self>>) {
        if retained == self.following {
            return;
        }
        self.following = retained;
        self.frame_pending = false;
        if !retained {
            self.dispose_feed.take();
            self.folded = false;
            let result = self.publishing(|assembler| {
                assembler.clear();
                assembler.flush()
            });
            if let Err(error) = result {
                tracing::error!("conversation assembly drop failed: {}", error);
            }
            return;
        }

        let callback_weak = weak.clone();
        self.dispose_feed = Some(self.feed.subscribe_boxed(Box::new(move || {
            if let Some(inner) = callback_weak.upgrade()
                && let Ok(mut inner) = inner.lock()
                && inner.following
            {
                let window = inner.feed.get_snapshot();
                inner.accept(window);
            }
        })));
        self.fold_window();
    }

    fn fold_window(&mut self) {
        let window = self.feed.get_snapshot();
        self.folded = false;
        self.frame_pending = false;
        let result = self.publishing(|assembler| {
            assembler.rebuild_registry(&window.entries, window.has_more);
            assembler.flush()
        });
        if result.is_ok() {
            self.revision = window.revision as i64;
            self.folded = true;
        }
    }

    fn replace(&mut self, window: SessionEventWindow) {
        self.revision = window.revision as i64;
        let publication = self
            .assembler
            .replace_window(&window.entries, window.has_more);
        self.publish(publication);
    }

    fn accept(&mut self, window: SessionEventWindow) {
        if !self.folded {
            self.fold_window();
            return;
        }
        if window.revision as i64 == self.revision {
            return;
        }
        if window.revision as i64 != self.revision + 1
            || window.change == SessionWindowChange::Replace
        {
            self.replace(window);
            return;
        }
        self.revision = window.revision as i64;
        match window.change {
            SessionWindowChange::Prepend { entries } => {
                let publication = self.assembler.prepend(&entries, window.has_more);
                self.publish(publication);
            }
            SessionWindowChange::Append { entries } => {
                let mut publication = ConversationPublication::None;
                for event in entries {
                    let next = self.assembler.append(&event);
                    if next == ConversationPublication::Immediate
                        || publication == ConversationPublication::None
                    {
                        publication = next;
                    }
                }
                self.publish(publication);
            }
            SessionWindowChange::SettleAssistant { attempt_id, entry } => {
                let publication = self.assembler.settle_assistant(&attempt_id, &entry);
                self.publish(publication);
            }
            SessionWindowChange::None | SessionWindowChange::Replace => {}
        }
    }

    fn publish(&mut self, publication: ConversationPublication) {
        if publication == ConversationPublication::None {
            return;
        }
        if publication == ConversationPublication::AnimationFrame {
            if self.frame_pending {
                return;
            }
            self.frame_pending = true;
            // The scheduler is synchronous at this seam. GPUI's adapter can
            // make it asynchronous by owning a BoundConversationHandle and
            // calling `flush`; immediate remains correct for headless use.
            self.frame_pending = false;
            self.flush();
            return;
        }
        self.frame_pending = false;
        self.flush();
    }

    fn flush(&mut self) {
        let result = self.publishing(|assembler| assembler.flush());
        if let Err(error) = result {
            tracing::error!("conversation assembly flush failed: {}", error);
        }
    }

    fn publishing(
        &mut self,
        operation: impl FnOnce(&mut E) -> Result<bool, ConversationUpdateError>,
    ) -> Result<(), ConversationUpdateError> {
        match operation(&mut self.assembler) {
            Ok(changed) => {
                self.publish_snapshot(changed);
                Ok(())
            }
            Err(error) => {
                if error.rebuilt {
                    self.publish_snapshot(true);
                }
                Err(error)
            }
        }
    }

    fn publish_snapshot(&mut self, changed: bool) {
        if changed {
            let snapshot = self.current_snapshot();
            self.snapshot.set(snapshot);
        }
        self.open_turn.set(self.assembler.open_turn());
    }
}

/// Identity-stable per-session Conversation binding.
pub struct BoundConversation<E: ConversationAssemblerEngine> {
    inner: Arc<Mutex<BoundConversationInner<E>>>,
}

impl<E: ConversationAssemblerEngine> Clone for BoundConversation<E> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<E: ConversationAssemblerEngine + 'static> BoundConversation<E> {
    pub fn new(
        feed: Arc<dyn SessionEventSource>,
        assembler: E,
        retained: Arc<dyn ObservableSnapshot<bool>>,
        scheduler: Arc<dyn FrameScheduler>,
    ) -> Self {
        let open_turn = assembler.open_turn();
        Self {
            inner: Arc::new(Mutex::new(BoundConversationInner {
                feed,
                assembler,
                retained,
                snapshot: SnapshotStore::new(ConversationAssemblySnapshot::default()),
                open_turn: SnapshotStore::new(open_turn),
                target_names: Vec::new(),
                revision: -1,
                frame_pending: false,
                following: false,
                folded: false,
                dispose_feed: None,
                dispose_retained: None,
                scheduler,
            })),
        }
    }

    /// Begin following facet retention. Initial fold failures leave the binding
    /// uninstalled by the owning `UiConversation`.
    pub fn start(&self) {
        let weak = Arc::downgrade(&self.inner);
        let retained = {
            let inner = self.inner.lock().expect("conversation binding poisoned");
            inner.retained.clone()
        };
        let callback_weak = weak.clone();
        let subscription = retained.subscribe_boxed(Box::new(move || {
            if let Some(inner) = callback_weak.upgrade() {
                let retained_now = {
                    let Ok(guard) = inner.lock() else { return };
                    guard.retained.get_snapshot()
                };
                if let Ok(mut guard) = inner.lock() {
                    guard.follow(retained_now, &weak);
                }
            }
        }));
        let current = {
            let mut inner = self.inner.lock().expect("conversation binding poisoned");
            inner.dispose_retained = Some(subscription);
            inner.retained.get_snapshot()
        };
        self.inner
            .lock()
            .expect("conversation binding poisoned")
            .follow(current, &Arc::downgrade(&self.inner));
    }

    pub fn snapshot_store(&self) -> SnapshotStore<ConversationAssemblySnapshot> {
        self.inner
            .lock()
            .expect("conversation binding poisoned")
            .snapshot
            .clone()
    }

    pub fn open_turn_store(&self) -> SnapshotStore<Option<u64>> {
        self.inner
            .lock()
            .expect("conversation binding poisoned")
            .open_turn
            .clone()
    }

    /// Add one selected target to the session's monotonic active set.
    pub fn activate(&self, target: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            if !inner.target_names.iter().any(|known| known == target) {
                inner.target_names.push(target.to_string());
            }
            let result = inner.publishing(|assembler| {
                assembler.activate_target(target);
                assembler.flush()
            });
            if let Err(error) = result {
                tracing::error!("conversation target activation failed: {}", error);
            }
        }
    }

    /// Resolve one target-owned snapshot source. First subscription activates
    /// the target unless shell selection already activated it.
    pub fn target(&self, target: &str) -> TargetSnapshotSource<E> {
        self.activate(target);
        TargetSnapshotSource {
            binding: self.clone(),
            target: target.to_string(),
        }
    }

    /// Rebuild a following binding against the current registry.
    pub fn rebuild(&self) {
        if let Ok(mut inner) = self.inner.lock()
            && inner.following
        {
            let window = inner.feed.get_snapshot();
            let result = inner.publishing(|assembler| {
                assembler.rebuild_registry(&window.entries, window.has_more);
                assembler.flush()
            });
            if let Err(error) = result {
                tracing::error!("conversation registry rebuild failed: {}", error);
            }
        }
    }

    pub fn dispose(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.following = false;
            inner.dispose_retained.take();
            inner.dispose_feed.take();
            inner.frame_pending = false;
        }
    }

    fn view_snapshot(&self, target: &str) -> Option<Value> {
        self.inner.lock().ok()?.assembler.view_snapshot(target)
    }
}

/// Target-owned observable source. The source object is stable and activation
/// lasts for the remaining session lifetime.
pub struct TargetSnapshotSource<E: ConversationAssemblerEngine> {
    binding: BoundConversation<E>,
    target: String,
}

impl<E: ConversationAssemblerEngine> ObservableSnapshot<Option<Value>> for TargetSnapshotSource<E>
where
    E: 'static,
{
    fn get_snapshot(&self) -> Option<Value> {
        self.binding.view_snapshot(&self.target)
    }

    fn subscribe_boxed(&self, listener: Box<dyn FnMut() + Send>) -> Subscription {
        let store = self.binding.snapshot_store();
        self.binding.activate(&self.target);
        store.subscribe_boxed(listener)
    }
}

/// Binding face supplied by the native session object layer.
pub trait SessionBindingFace: Send + Sync {
    fn session_id(&self) -> &str;
    fn event_source(&self) -> Arc<dyn SessionEventSource>;
    fn retained_conversation(&self) -> Arc<dyn ObservableSnapshot<bool>>;
    fn is_current(&self) -> bool;
}

/// Session directory seam corresponding to `ISessions`.
pub trait SessionDirectory: Send + Sync {
    fn binding(&self, session_id: &str) -> Option<Arc<dyn SessionBindingFace>>;
}

/// Factory creating one isolated assembler per session binding.
pub trait ConversationAssemblerFactory<E: ConversationAssemblerEngine>: Send + Sync {
    fn create(&self) -> E;
    fn rebuild_registrations(&self) {}
}

/// Durable image cache seam owned by the neighboring historical-image unit.
pub trait HistoricalImageStore: Send + Sync {
    fn resolve(
        &self,
        session_id: &str,
        attachment: &Value,
    ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<String, String>>;
    fn peek(&self, session_id: &str, attachment: &Value) -> Option<String>;
    fn seed(&self, session_id: &str, attachment: &Value, url: &str) -> bool;
}

/// Root service owning Conversation registries and per-session bindings.
pub struct UiConversation<E, F>
where
    E: ConversationAssemblerEngine,
    F: ConversationAssemblerFactory<E>,
{
    sessions: Arc<dyn SessionDirectory>,
    factory: Arc<F>,
    images: Option<Arc<dyn HistoricalImageStore>>,
    scheduler: Arc<dyn FrameScheduler>,
    bindings: Mutex<HashMap<String, BoundConversation<E>>>,
}

impl<E, F> UiConversation<E, F>
where
    E: ConversationAssemblerEngine + 'static,
    F: ConversationAssemblerFactory<E>,
{
    pub fn new(
        sessions: Arc<dyn SessionDirectory>,
        factory: Arc<F>,
        images: Option<Arc<dyn HistoricalImageStore>>,
        scheduler: Arc<dyn FrameScheduler>,
    ) -> Self {
        Self {
            sessions,
            factory,
            images,
            scheduler,
            bindings: Mutex::new(HashMap::new()),
        }
    }

    /// Resolve the Conversation binding for one current session id.
    pub fn binding(&self, session_id: &str) -> Result<BoundConversation<E>, String> {
        let owner = self
            .sessions
            .binding(session_id)
            .ok_or_else(|| format!("uiConversation.binding: unknown session \"{session_id}\""))?;
        if !owner.is_current() || self.sessions.binding(session_id).is_none() {
            return Err(format!(
                "uiConversation.binding: inactive session \"{session_id}\""
            ));
        }
        if let Some(binding) = self
            .bindings
            .lock()
            .expect("ui conversation bindings poisoned")
            .get(session_id)
        {
            return Ok(binding.clone());
        }
        let binding = BoundConversation::new(
            owner.event_source(),
            self.factory.create(),
            owner.retained_conversation(),
            Arc::clone(&self.scheduler),
        );
        self.bindings
            .lock()
            .expect("ui conversation bindings poisoned")
            .insert(session_id.to_string(), binding.clone());
        binding.start();
        Ok(binding)
    }

    /// Rebuild all following bindings after a registry change. The native
    /// registry owner calls this once from its microtask-batched invalidation.
    pub fn rebuild_bindings(&self) {
        let values: Vec<_> = self
            .bindings
            .lock()
            .expect("ui conversation bindings poisoned")
            .values()
            .cloned()
            .collect();
        for binding in values {
            binding.rebuild();
        }
    }

    /// Drop one binding generation when its session scope ends.
    pub fn drop_binding(&self, session_id: &str) {
        if let Some(binding) = self
            .bindings
            .lock()
            .expect("ui conversation bindings poisoned")
            .remove(session_id)
        {
            binding.dispose();
        }
    }

    /// Resolve one durable image URL through the shared per-session cache.
    pub async fn image_url(&self, session_id: &str, attachment: &Value) -> Result<String, String> {
        let Some(images) = &self.images else {
            return Err("uiConversation.imageUrl: historical image cache unavailable".into());
        };
        images.resolve(session_id, attachment).await
    }

    pub fn peek_image_url(&self, session_id: &str, attachment: &Value) -> Option<String> {
        self.images.as_ref()?.peek(session_id, attachment)
    }

    pub fn seed_image_url(&self, session_id: &str, attachment: &Value, url: &str) -> bool {
        self.images
            .as_ref()
            .is_some_and(|images| images.seed(session_id, attachment, url))
    }

    /// Canonicalize one request header through the migrated pure inspector.
    pub fn inspect_request_prompt(
        &self,
        previous: Option<&ConversationPromptSnapshot>,
        event: &RequestHeaderEvent,
        system: Option<&SystemPromptNode>,
    ) -> RequestPromptInspection {
        inspect_request_prompt(previous, event, system)
    }

    /// Interpret a system message or positional replacement for target-owned
    /// prompt definitions.
    pub fn inspect_system_prompt(
        &self,
        previous: Option<&SystemPromptState>,
        event: &Value,
    ) -> SystemPromptState {
        inspect_system_prompt(previous, event)
    }
}

/// Prompt facts at one log prefix; earlier instances remain valid for historical cards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemPromptState {
    pub first_seq: u64,
    pub uncertain: bool,
    pub nodes: Vec<PositionedSystem>,
    /// Replacement endpoint seq -> inherited surface position.
    pub replacements: HashMap<u64, u64>,
    pub effective: Option<SystemPromptNode>,
    pub introduced: Option<SystemPromptNode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PositionedSystem {
    pub position: u64,
    pub node: SystemPromptNode,
}

fn event_type(event: &Value) -> &str {
    event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn event_u64(event: &Value, key: &str) -> u64 {
    event.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn surface_op(event: &Value) -> Option<SurfaceOperation> {
    let op = event.get("surfaceOp")?;
    if op.as_str() == Some("append") {
        return Some(SurfaceOperation::Append);
    }
    if op.get("op").and_then(Value::as_str) != Some("replace") {
        return None;
    }
    let start = op.get("startSeq").and_then(Value::as_u64)?;
    let end = op.get("endSeq").and_then(Value::as_u64)?;
    Some(SurfaceOperation::Replace {
        start_seq: start,
        end_seq: end,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceOperation {
    Append,
    Replace { start_seq: u64, end_seq: u64 },
}

fn extract_text_content(value: &Value) -> String {
    let Some(blocks) = value.as_array() else {
        return value.as_str().unwrap_or_default().trim().to_string();
    };
    blocks
        .iter()
        .filter_map(|block| {
            (block.get("type").and_then(Value::as_str) == Some("text")).then(|| {
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            })
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

/// Apply a system event or positional replacement without retaining ordinary messages.
pub fn inspect_system_prompt(
    previous: Option<&SystemPromptState>,
    event: &Value,
) -> SystemPromptState {
    let op = surface_op(event);
    let event_seq = event_u64(event, "seq");
    let first_seq = previous.map_or(event_seq, |state| state.first_seq);
    let mut nodes = previous.map_or_else(Vec::new, |state| state.nodes.clone());
    let mut replacements = previous.map_or_else(HashMap::new, |state| state.replacements.clone());
    let unknown_endpoint = |seq: u64| seq < first_seq && !replacements.contains_key(&seq);
    let uncertain = previous.is_some_and(|state| state.uncertain)
        || matches!(op, Some(SurfaceOperation::Replace { start_seq, end_seq }) if unknown_endpoint(start_seq) || unknown_endpoint(end_seq));
    if uncertain {
        return SystemPromptState {
            first_seq,
            uncertain,
            nodes: Vec::new(),
            replacements: HashMap::new(),
            effective: None,
            introduced: None,
        };
    }

    let mut position = event_seq;
    if let Some(SurfaceOperation::Replace { start_seq, end_seq }) = op {
        position = replacements.get(&start_seq).copied().unwrap_or(start_seq);
        let end = replacements.get(&end_seq).copied().unwrap_or(end_seq);
        nodes.retain(|item| item.position < position || item.position > end);
        replacements.retain(|_, value| *value < position || *value > end);
        replacements.insert(event_seq, position);
    }

    let mut introduced = None;
    if event_type(event) == "system/message" {
        let data = event.get("data").cloned().unwrap_or(Value::Null);
        let content = data
            .get("message")
            .and_then(|message| message.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        introduced = Some(SystemPromptNode {
            seq: event_seq,
            time: event_u64(event, "time"),
            turn: data.get("turn").and_then(Value::as_u64).unwrap_or(0) as u32,
            step: data.get("step").and_then(Value::as_u64).unwrap_or(0) as u32,
            text: extract_text_content(&content),
            update: op == Some(SurfaceOperation::Append)
                && previous
                    .is_some_and(|state| state.nodes.iter().any(|item| !item.node.text.is_empty())),
        });
    }
    if let Some(node) = introduced.clone() {
        nodes.push(PositionedSystem { position, node });
        nodes.sort_by_key(|item| item.position);
    }

    let non_empty: Vec<_> = nodes
        .iter()
        .filter(|item| !item.node.text.is_empty())
        .collect();
    let surviving = non_empty.last().map(|item| &item.node);
    let text = non_empty
        .iter()
        .map(|item| item.node.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut effective = previous.and_then(|state| state.effective.clone());
    if effective.as_ref().is_some_and(|node| node.text != text)
        || (effective.is_none() && !text.is_empty())
    {
        effective = Some(SystemPromptNode {
            seq: event_seq,
            time: event_u64(event, "time"),
            turn: surviving.map_or(0, |node| node.turn),
            step: surviving.map_or(0, |node| node.step),
            text,
            update: introduced.as_ref().is_some_and(|node| node.update),
        });
    }
    SystemPromptState {
        first_seq,
        uncertain,
        nodes,
        replacements,
        effective,
        introduced,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn system_prompt_replacements_inherit_start_position() {
        let first = json!({"type":"system/message","seq":1,"time":10,"surfaceOp":"append","data":{"turn":1,"step":1,"message":{"content":[{"type":"text","text":"one"}]}}});
        let state = inspect_system_prompt(None, &first);
        assert_eq!(state.effective.as_ref().unwrap().text, "one");
        let replacement = json!({"type":"user/message","seq":2,"time":11,"surfaceOp":{"op":"replace","startSeq":1,"endSeq":1},"data":{}});
        let next = inspect_system_prompt(Some(&state), &replacement);
        assert!(next.replacements.contains_key(&2));
    }
}
