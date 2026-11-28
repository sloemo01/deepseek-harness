//! Sidebar page registry: priority bands, glob claims and guide entries.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RegistryBand {
    Builtin = 0,
    Extension = 1000,
    Fallback = 100000,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarPageRegistration {
    pub id: String,
    pub priority: i32,
    pub order: u64,
    pub patterns: Vec<String>,
    pub title_key: String,
    pub icon: String,
    pub guide: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SidebarPageRegistry {
    entries: Vec<SidebarPageRegistration>,
    next_order: u64,
}

impl SidebarPageRegistry {
    pub fn register(&mut self, mut entry: SidebarPageRegistration) -> usize {
        entry.order = self.next_order;
        self.next_order += 1;
        self.entries.push(entry);
        self.entries.len() - 1
    }

    pub fn entries(&self) -> &[SidebarPageRegistration] {
        &self.entries
    }
    pub fn guide_entries(&self) -> Vec<&SidebarPageRegistration> {
        self.entries.iter().filter(|entry| entry.guide).collect()
    }

    /// Claims sort by ascending priority, longest glob first, then registration
    /// order. Equal candidates therefore reproduce extension override order.
    pub fn claim(&self, resource: &str) -> Option<&SidebarPageRegistration> {
        self.entries
            .iter()
            .filter(|entry| {
                entry
                    .patterns
                    .iter()
                    .any(|pattern| glob_match(pattern, resource))
            })
            .min_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| longest_pattern(b, resource).cmp(&longest_pattern(a, resource)))
                    .then_with(|| a.order.cmp(&b.order))
            })
    }
}

fn longest_pattern(entry: &SidebarPageRegistration, resource: &str) -> usize {
    entry
        .patterns
        .iter()
        .filter(|pattern| glob_match(pattern, resource))
        .map(|pattern| pattern.len())
        .max()
        .unwrap_or(0)
}

/// Segment-aware glob matching supporting `*`, `**` and `?`.
pub fn glob_match(pattern: &str, value: &str) -> bool {
    fn inner(p: &[u8], v: &[u8]) -> bool {
        if p.is_empty() {
            return v.is_empty();
        }
        match p[0] {
            b'*' if p.get(1) == Some(&b'*') => {
                let rest = if p.get(2) == Some(&b'/') {
                    &p[3..]
                } else {
                    &p[2..]
                };
                (0..=v.len()).any(|count| inner(rest, &v[count..]))
            }
            b'*' => {
                let mut count = 0;
                loop {
                    if inner(&p[1..], &v[count..]) {
                        return true;
                    }
                    if count >= v.len() || v[count] == b'/' {
                        return false;
                    }
                    count += 1;
                }
            }
            b'?' => !v.is_empty() && v[0] != b'/' && inner(&p[1..], &v[1..]),
            byte => !v.is_empty() && v[0] == byte && inner(&p[1..], &v[1..]),
        }
    }
    inner(pattern.as_bytes(), value.as_bytes())
}

/// Namespaced command id used by command-target consumers.
pub fn sidebar_command(name: &str) -> String {
    format!("sidebar-right.{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_and_priority_ranking() {
        assert!(glob_match("**/*.rs", "src/lib.rs"));
        assert!(glob_match("src/*", "src/lib.rs"));
        assert!(!glob_match("src/*", "src/x/lib.rs"));
        assert!(
            glob_match("**/x?z", "a/xYz".to_lowercase().as_str()) || glob_match("**/x?z", "a/xyz")
        );
        let mut registry = SidebarPageRegistry::default();
        registry.register(SidebarPageRegistration {
            id: "low".into(),
            priority: 100,
            order: 0,
            patterns: vec!["**/*".into()],
            title_key: "low".into(),
            icon: "file".into(),
            guide: false,
        });
        registry.register(SidebarPageRegistration {
            id: "high".into(),
            priority: 0,
            order: 0,
            patterns: vec!["**/*.rs".into()],
            title_key: "high".into(),
            icon: "file".into(),
            guide: false,
        });
        assert_eq!(registry.claim("src/lib.rs").unwrap().id, "high");
    }
}
