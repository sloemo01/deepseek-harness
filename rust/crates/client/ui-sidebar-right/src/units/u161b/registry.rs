//! Stage one of tab-type registration: what a type is.
//!
//! This is a behavior-faithful port of the TypeScript registry: extension,
//! builtin and fallback bands; extension shadowing of a builtin kind; glob
//! narrowing; `can_open` vetoes; ranking by band, longest matched pattern and
//! registration order; fresh thunked copy; and idempotent disposal.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// How strongly a type wants an address it recognizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SidebarRightTabPriority {
    Extension,
    Builtin,
    Fallback,
}

impl SidebarRightTabPriority {
    fn rank(self) -> i32 {
        match self {
            Self::Extension => 3,
            Self::Builtin => 2,
            Self::Fallback => 1,
        }
    }
}

const DEFAULT_BAND: SidebarRightTabPriority = SidebarRightTabPriority::Extension;

pub type CopyThunk = Arc<dyn Fn() -> String + Send + Sync>;
pub type AddressPredicate = Arc<dyn Fn(&str) -> bool + Send + Sync>;
pub type TitleForAddress = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// One entry capsule the guide page offers.
#[derive(Clone)]
pub struct SidebarRightGuideEntry {
    /// Effective shortcut shown on this entry, when the provider registers one.
    pub command_id: Option<String>,
    /// Stable entry identity within its provider.
    pub id: String,
    /// Ascending position among every registered type's entries.
    pub order: f64,
    /// The capsule's title, read in the current language on every use.
    pub title: CopyThunk,
    /// One line under the title, read fresh on every use.
    pub description: Option<CopyThunk>,
    /// Optional registered glyph identity; the guide draws its cube without one.
    pub icon: Option<String>,
}

impl std::fmt::Debug for SidebarRightGuideEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidebarRightGuideEntry")
            .field("command_id", &self.command_id)
            .field("id", &self.id)
            .field("order", &self.order)
            .field("icon", &self.icon)
            .finish_non_exhaustive()
    }
}

/// A guide entry as the registry lists it, including the kind picking it opens.
#[derive(Clone, Debug)]
pub struct SidebarRightGuideBox {
    pub command_id: Option<String>,
    pub id: String,
    pub order: f64,
    pub title: CopyThunk,
    pub description: Option<CopyThunk>,
    pub icon: Option<String>,
    /// Active implementation identity used to dispatch the entry renderer.
    pub provider_id: String,
    pub kind: String,
}

/// One registered tab type: its static face, and nothing else.
#[derive(Clone)]
pub struct SidebarRightTabDefinition {
    /// This implementation's identity, unique across registrations.
    pub id: String,
    /// Type discriminator: what `openTab` names.
    pub kind: String,
    /// Each open by kind creates independent content when true.
    pub multiple: Option<bool>,
    /// Lazily keep a visited body mounted through hiding and docking.
    pub keep_mounted: Option<bool>,
    /// Resource-address globs this type recognizes.
    pub patterns: Option<Vec<String>>,
    /// Defaults to `extension`.
    pub priority: Option<SidebarRightTabPriority>,
    /// Synchronous cheap veto for an address this type's globs matched.
    pub can_open: Option<AddressPredicate>,
    /// Initial chip text captured at open time.
    pub title: TitleForAddress,
    /// Entry boxes for the guide page.
    pub guide: Option<Vec<SidebarRightGuideEntry>>,
}

impl std::fmt::Debug for SidebarRightTabDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidebarRightTabDefinition")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("multiple", &self.multiple)
            .field("keep_mounted", &self.keep_mounted)
            .field("patterns", &self.patterns)
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

/// What a routing decision settles on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRightTabClaim {
    /// The claiming type.
    pub kind: String,
    /// Stable identity of the content, which is the address itself.
    pub content_id: String,
    /// Title for the tab chip.
    pub title: String,
}

#[derive(Clone)]
struct Registered {
    definition: SidebarRightTabDefinition,
    band: SidebarRightTabPriority,
    matchers: Vec<CompiledPattern>,
    order: u64,
}

#[derive(Clone)]
struct CompiledPattern {
    pattern: String,
    variants: Vec<String>,
    whole_address: bool,
}

impl CompiledPattern {
    fn test(&self, address: &str) -> bool {
        if self.whole_address {
            self.variants
                .iter()
                .any(|pattern| glob_match(pattern, address, false))
        } else {
            let Some(path) = path_of(address) else {
                return false;
            };
            self.variants.iter().any(|pattern| {
                let basename_only = !pattern.contains('/');
                if basename_only {
                    let basename = path.rsplit('/').next().unwrap_or(path.as_str());
                    glob_match(pattern, basename, false)
                } else {
                    glob_match(pattern, &path, false)
                }
            })
        }
    }
}

#[derive(Clone)]
struct KindSlot {
    in_force: Registered,
    shadowed: Option<Registered>,
}

fn coexists(slot: &KindSlot, band: SidebarRightTabPriority) -> bool {
    band != SidebarRightTabPriority::Fallback
        && slot.in_force.band != SidebarRightTabPriority::Fallback
        && slot.in_force.band != band
        && slot.shadowed.is_none()
}

/// The address's URI path, or `None` for an address that is not a URI.
fn path_of(address: &str) -> Option<String> {
    let colon = address.find(':')?;
    let scheme = &address[..colon];
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let rest = &address[colon + 1..];
    if let Some(after_slashes) = rest.strip_prefix("//") {
        let without_query = after_slashes.split(['?', '#']).next().unwrap_or("");
        match without_query.find('/') {
            Some(index) => Some(without_query[index..].to_owned()),
            None => Some(String::new()),
        }
    } else {
        let path = rest.split(['?', '#']).next().unwrap_or("");
        if path.is_empty() {
            None
        } else {
            Some(path.to_owned())
        }
    }
}

fn compile_pattern(pattern: &str) -> CompiledPattern {
    CompiledPattern {
        pattern: pattern.to_owned(),
        variants: expand_braces(pattern),
        whole_address: pattern.contains(':'),
    }
}

/// Expand picomatch-style brace alternation. Nested groups are expanded
/// recursively; an unmatched brace is literal, as in picomatch.
fn expand_braces(pattern: &str) -> Vec<String> {
    fn find_group(input: &str) -> Option<(usize, usize, Vec<String>)> {
        let bytes = input.as_bytes();
        let mut start = None;
        let mut depth = 0usize;
        let mut parts = Vec::new();
        let mut part_start = 0usize;
        let mut escaped = false;
        for (index, byte) in bytes.iter().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            if *byte == b'\\' {
                escaped = true;
                continue;
            }
            match byte {
                b'{' if depth == 0 => {
                    start = Some(index);
                    depth = 1;
                    part_start = index + 1;
                    parts.clear();
                }
                b'{' if depth > 0 => depth += 1,
                b'}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        parts.push(input[part_start..index].to_owned());
                        return start.map(|s| (s, index, parts));
                    }
                }
                b',' if depth == 1 => {
                    parts.push(input[part_start..index].to_owned());
                    part_start = index + 1;
                }
                _ => {}
            }
        }
        None
    }
    let Some((start, end, parts)) = find_group(pattern) else {
        return vec![pattern.to_owned()];
    };
    let mut out = Vec::new();
    for part in parts {
        for expanded_part in expand_braces(&part) {
            let combined = format!(
                "{}{}{}",
                &pattern[..start],
                expanded_part,
                &pattern[end + 1..]
            );
            out.extend(expand_braces(&combined));
        }
    }
    out
}

/// Case-insensitive POSIX glob matching with `*`, `**`, `?`, character classes
/// and backslash escapes. Dots are visible (`dot: true` in the oracle).
pub fn glob_match(pattern: &str, value: &str, case_sensitive: bool) -> bool {
    let pattern = if case_sensitive {
        pattern.to_owned()
    } else {
        pattern.to_lowercase()
    };
    let value = if case_sensitive {
        value.to_owned()
    } else {
        value.to_lowercase()
    };
    fn inner(p: &[u8], v: &[u8]) -> bool {
        if p.is_empty() {
            return v.is_empty();
        }
        match p[0] {
            b'\\' if p.len() > 1 => !v.is_empty() && v[0] == p[1] && inner(&p[2..], &v[1..]),
            b'*' if p.get(1) == Some(&b'*') => {
                let mut rest = &p[2..];
                if rest.first() == Some(&b'/') {
                    rest = &rest[1..];
                    if inner(rest, v) {
                        return true;
                    }
                }
                for index in 0..=v.len() {
                    if inner(rest, &v[index..]) {
                        return true;
                    }
                }
                false
            }
            b'*' => {
                let mut index = 0usize;
                loop {
                    if inner(&p[1..], &v[index..]) {
                        return true;
                    }
                    if index >= v.len() || v[index] == b'/' {
                        return false;
                    }
                    index += 1;
                }
            }
            b'?' => !v.is_empty() && v[0] != b'/' && inner(&p[1..], &v[1..]),
            b'[' => {
                if v.is_empty() || v[0] == b'/' {
                    return false;
                }
                let mut index = 1usize;
                let negated = matches!(p.get(index), Some(b'!') | Some(b'^'));
                if negated {
                    index += 1;
                }
                let mut matched = false;
                let mut first = true;
                while index < p.len() && (first || p[index] != b']') {
                    first = false;
                    if index + 2 < p.len() && p[index + 1] == b'-' && p[index + 2] != b']' {
                        if (p[index]..=p[index + 2]).contains(&v[0]) {
                            matched = true;
                        }
                        index += 3;
                    } else {
                        if p[index] == v[0] {
                            matched = true;
                        }
                        index += 1;
                    }
                }
                if index >= p.len() {
                    return false;
                }
                if matched != negated {
                    inner(&p[index + 1..], &v[1..])
                } else {
                    false
                }
            }
            byte => !v.is_empty() && v[0] == byte && inner(&p[1..], &v[1..]),
        }
    }
    inner(pattern.as_bytes(), value.as_bytes())
}

struct RegistryState {
    kinds: HashMap<String, KindSlot>,
    ids: HashSet<String>,
    listeners: HashMap<usize, Arc<dyn Fn() + Send + Sync>>,
    registrations: u64,
    cached: Arc<Vec<SidebarRightTabDefinition>>,
    guide_entries: Arc<Vec<SidebarRightGuideBox>>,
}

impl RegistryState {
    fn enter(&mut self, kind: &str, entry: Registered) {
        match self.kinds.get_mut(kind) {
            None => {
                self.kinds.insert(
                    kind.to_owned(),
                    KindSlot {
                        in_force: entry,
                        shadowed: None,
                    },
                );
            }
            Some(slot) => {
                if entry.band.rank() > slot.in_force.band.rank() {
                    slot.shadowed = Some(slot.in_force.clone());
                    slot.in_force = entry;
                } else {
                    slot.shadowed = Some(entry);
                }
            }
        }
    }

    fn leave(&mut self, kind: &str, order: u64) {
        let remove = match self.kinds.get_mut(kind) {
            None => false,
            Some(slot) => {
                if slot.in_force.order == order {
                    if let Some(shadowed) = slot.shadowed.take() {
                        slot.in_force = shadowed;
                        false
                    } else {
                        true
                    }
                } else if slot
                    .shadowed
                    .as_ref()
                    .is_some_and(|entry| entry.order == order)
                {
                    slot.shadowed = None;
                    false
                } else {
                    false
                }
            }
        };
        if remove {
            self.kinds.remove(kind);
        }
    }

    fn active(&self) -> Vec<Registered> {
        let mut active: Vec<_> = self
            .kinds
            .values()
            .map(|slot| slot.in_force.clone())
            .collect();
        active.sort_by_key(|entry| entry.order);
        active
    }

    fn refresh(&mut self) {
        let active = self.active();
        self.cached = Arc::new(
            active
                .iter()
                .map(|entry| entry.definition.clone())
                .collect(),
        );
        let mut guide: Vec<SidebarRightGuideBox> = active
            .iter()
            .flat_map(|entry| {
                entry
                    .definition
                    .guide
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|guide| SidebarRightGuideBox {
                        command_id: guide.command_id,
                        id: guide.id,
                        order: guide.order,
                        title: guide.title,
                        description: guide.description,
                        icon: guide.icon,
                        provider_id: entry.definition.id.clone(),
                        kind: entry.definition.kind.clone(),
                    })
            })
            .collect();
        guide.sort_by(|left, right| left.order.total_cmp(&right.order));
        self.guide_entries = Arc::new(guide);
    }
}

/// The registered tab types. Clone the handle to share one registry.
#[derive(Clone)]
pub struct SidebarRightTabRegistry {
    state: Arc<Mutex<RegistryState>>,
    next_listener: Arc<AtomicUsize>,
}

impl Default for SidebarRightTabRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarRightTabRegistry {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(RegistryState {
                kinds: HashMap::new(),
                ids: HashSet::new(),
                listeners: HashMap::new(),
                registrations: 0,
                cached: Arc::new(Vec::new()),
                guide_entries: Arc::new(Vec::new()),
            })),
            next_listener: Arc::new(AtomicUsize::new(1)),
        }
    }

    /// Register one tab type. The returned closure is idempotent and restores a
    /// shadowed builtin when the extension leaves.
    pub fn register(
        &self,
        definition: SidebarRightTabDefinition,
    ) -> Result<Box<dyn Fn() + Send + Sync>, String> {
        let entries = definition.guide.clone().unwrap_or_default();
        let mut unique = HashSet::new();
        if !entries.iter().all(|entry| unique.insert(entry.id.clone())) {
            return Err(format!(
                "sidebarRight: duplicate guide entry id in \"{}\"",
                definition.id
            ));
        }
        let band = definition.priority.unwrap_or(DEFAULT_BAND);
        let mut state = self.state.lock().expect("sidebar registry poisoned");
        if state.ids.contains(&definition.id) {
            return Err(format!(
                "sidebarRight: tab type id \"{}\" is already registered",
                definition.id
            ));
        }
        if let Some(held) = state.kinds.get(&definition.kind) {
            if !coexists(held, band) {
                return Err(format!(
                    "sidebarRight: tab kind \"{}\" is already registered ({})",
                    definition.kind,
                    band_name(held.in_force.band)
                ));
            }
        }
        state.registrations += 1;
        let order = state.registrations;
        let entry = Registered {
            matchers: definition
                .patterns
                .clone()
                .unwrap_or_default()
                .iter()
                .map(|pattern| compile_pattern(pattern))
                .collect(),
            definition: definition.clone(),
            band,
            order,
        };
        state.ids.insert(definition.id.clone());
        state.enter(&definition.kind, entry);
        state.refresh();
        let listeners: Vec<_> = state.listeners.values().cloned().collect();
        drop(state);
        for listener in listeners {
            listener();
        }

        let disposed = Arc::new(AtomicBool::new(false));
        let weak: Weak<Mutex<RegistryState>> = Arc::downgrade(&self.state);
        let id = definition.id.clone();
        let kind = definition.kind.clone();
        Ok(Box::new(move || {
            if disposed.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Some(state) = weak.upgrade() {
                let listeners = {
                    let mut state = state.lock().expect("sidebar registry poisoned");
                    state.ids.remove(&id);
                    state.leave(&kind, order);
                    state.refresh();
                    state.listeners.values().cloned().collect::<Vec<_>>()
                };
                for listener in listeners {
                    listener();
                }
            }
        }))
    }

    /// Registered types in registration order. The `Arc` identity is stable until a change.
    pub fn entries(&self) -> Arc<Vec<SidebarRightTabDefinition>> {
        self.state
            .lock()
            .expect("sidebar registry poisoned")
            .cached
            .clone()
    }

    /// Every type in force's guide entries in `order`. The `Arc` identity is stable until a change.
    pub fn guide(&self) -> Arc<Vec<SidebarRightGuideBox>> {
        self.state
            .lock()
            .expect("sidebar registry poisoned")
            .guide_entries
            .clone()
    }

    /// The type in force for a kind.
    pub fn get(&self, kind: &str) -> Option<SidebarRightTabDefinition> {
        self.state
            .lock()
            .expect("sidebar registry poisoned")
            .kinds
            .get(kind)
            .map(|slot| slot.in_force.definition.clone())
    }

    /// Every type that would open an address, best first.
    pub fn candidates(&self, address: &str) -> Vec<SidebarRightTabDefinition> {
        #[derive(Clone)]
        struct Ranked {
            definition: SidebarRightTabDefinition,
            rank: i32,
            length: i32,
            order: u64,
        }
        let state = self.state.lock().expect("sidebar registry poisoned");
        let mut ranked = Vec::new();
        for entry in state.active() {
            let mut length = -1i32;
            for matcher in &entry.matchers {
                if matcher.test(address) && matcher.pattern.len() as i32 > length {
                    length = matcher.pattern.len() as i32;
                }
            }
            if length < 0 {
                continue;
            }
            if entry
                .definition
                .can_open
                .as_ref()
                .is_some_and(|can_open| !can_open(address))
            {
                continue;
            }
            ranked.push(Ranked {
                definition: entry.definition,
                rank: entry.band.rank(),
                length,
                order: entry.order,
            });
        }
        ranked.sort_by(|left, right| {
            right
                .rank
                .cmp(&left.rank)
                .then_with(|| right.length.cmp(&left.length))
                .then_with(|| left.order.cmp(&right.order))
        });
        ranked.into_iter().map(|entry| entry.definition).collect()
    }

    /// Decide which type opens an address, and as what.
    pub fn claim(&self, address: &str, kind: Option<&str>) -> Result<SidebarRightTabClaim, String> {
        if let Some(kind) = kind {
            let definition = self
                .get(kind)
                .ok_or_else(|| format!("sidebarRight: no tab type is registered as \"{kind}\""))?;
            if definition
                .can_open
                .as_ref()
                .is_some_and(|can_open| !can_open(address))
            {
                return Err(format!(
                    "sidebarRight: tab type \"{kind}\" refuses \"{address}\""
                ));
            }
            return Ok(SidebarRightTabClaim {
                kind: kind.to_owned(),
                content_id: address.to_owned(),
                title: (definition.title)(address),
            });
        }
        let chosen =
            self.candidates(address).into_iter().next().ok_or_else(|| {
                format!("sidebarRight: no registered tab type claims \"{address}\"")
            })?;
        Ok(SidebarRightTabClaim {
            kind: chosen.kind.clone(),
            content_id: address.to_owned(),
            title: (chosen.title)(address),
        })
    }

    /// Observe low-frequency registry changes.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl Fn() {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst);
        self.state
            .lock()
            .expect("sidebar registry poisoned")
            .listeners
            .insert(id, listener);
        let state = Arc::downgrade(&self.state);
        let removed = Arc::new(AtomicBool::new(false));
        move || {
            if removed.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Some(state) = state.upgrade() {
                state
                    .lock()
                    .expect("sidebar registry poisoned")
                    .listeners
                    .remove(&id);
            }
        }
    }
}

fn band_name(band: SidebarRightTabPriority) -> &'static str {
    match band {
        SidebarRightTabPriority::Extension => "extension",
        SidebarRightTabPriority::Builtin => "builtin",
        SidebarRightTabPriority::Fallback => "fallback",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(
        kind: &str,
        patterns: &[&str],
        priority: Option<SidebarRightTabPriority>,
    ) -> SidebarRightTabDefinition {
        let owned = kind.to_owned();
        SidebarRightTabDefinition {
            id: format!("test/{kind}"),
            kind: kind.into(),
            multiple: None,
            keep_mounted: None,
            patterns: Some(
                patterns
                    .iter()
                    .map(|pattern| (*pattern).to_owned())
                    .collect(),
            ),
            priority,
            can_open: None,
            title: Arc::new(move |address| format!("{owned}:{address}")),
            guide: None,
        }
    }

    #[test]
    fn recognition_and_ranking_follow_the_oracle() {
        let registry = SidebarRightTabRegistry::new();
        registry
            .register(definition(
                "text",
                &["dsh-resource://file/**"],
                Some(SidebarRightTabPriority::Fallback),
            ))
            .unwrap();
        registry
            .register(definition(
                "markdown",
                &["*.md"],
                Some(SidebarRightTabPriority::Builtin),
            ))
            .unwrap();
        registry
            .register(definition("third", &["*.md"], None))
            .unwrap();
        let ranked: Vec<_> = registry
            .candidates("dsh-resource://file/session/s/a.md")
            .iter()
            .map(|entry| entry.kind.clone())
            .collect();
        assert_eq!(ranked, ["third", "markdown", "text"]);
        assert_eq!(
            registry
                .claim("dsh-resource://file/session/s/deep/shot.PNG", None)
                .unwrap()
                .kind,
            "text"
        );
    }

    #[test]
    fn extension_shadows_and_restores_builtin() {
        let registry = SidebarRightTabRegistry::new();
        registry
            .register(definition(
                "text",
                &["dsh-resource://file/**"],
                Some(SidebarRightTabPriority::Builtin),
            ))
            .unwrap();
        let mut extension = definition("text", &["*.txt"], None);
        extension.id = "ext/text".into();
        extension.title = Arc::new(|_| "extension text".into());
        let dispose = registry.register(extension).unwrap();
        assert_eq!((registry.get("text").unwrap().title)("x"), "extension text");
        assert!(
            registry
                .candidates("dsh-resource://file/session/s/a.bin")
                .is_empty()
        );
        dispose();
        dispose();
        assert!(
            !registry
                .candidates("dsh-resource://file/session/s/a.bin")
                .is_empty()
        );
    }

    #[test]
    fn path_patterns_match_basenames_case_insensitively() {
        assert!(glob_match("*.png", "shot.PNG", false));
        let registry = SidebarRightTabRegistry::new();
        registry
            .register(definition("image", &["*.png"], None))
            .unwrap();
        assert_eq!(
            registry
                .claim("dsh-resource://file/session/s/deep/shot.PNG", None)
                .unwrap()
                .kind,
            "image"
        );
        assert!(registry.candidates("not a uri/shot.png").is_empty());
    }
}
