//! Process-tree liveness decisions for package runs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunTree {
    pub pid: Option<i32>,
    pub grouped: bool,
}

pub fn leads_own_group(execution: &str, platform: &str) -> bool {
    execution == "service" && platform != "win32"
}

fn target_of(pid: i32, grouped: bool, platform: &str) -> i32 {
    if platform != "win32" && grouped {
        -pid
    } else {
        pid
    }
}

pub fn tree_alive_with(tree: RunTree, platform: &str, mut alive: impl FnMut(i32) -> bool) -> bool {
    let Some(pid) = tree.pid else { return false };
    alive(target_of(pid, tree.grouped, platform))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn posix_group_target_is_negative() {
        assert!(leads_own_group("service", "linux"));
        assert!(!leads_own_group("service", "win32"));
        assert!(!leads_own_group("cli", "linux"));
        let mut targets = Vec::new();
        assert!(tree_alive_with(
            RunTree {
                pid: Some(42),
                grouped: true
            },
            "linux",
            |target| {
                targets.push(target);
                true
            }
        ));
        assert_eq!(targets, [-42]);
        assert!(!tree_alive_with(
            RunTree {
                pid: None,
                grouped: true
            },
            "linux",
            |_| true
        ));
    }
}
