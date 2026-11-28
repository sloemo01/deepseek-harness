//! Parsers for read-only Git porcelain output for migration unit `u050a`.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::units::u044::types::{
    ForgeBaseBranch, ForgeRemoteBranches, ForgeRemoteDefault, ForgeWorktreeBases,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GitRemote {
    pub name: String,
    /// Distinct URLs, fetch URL first.
    pub urls: Vec<String>,
}

pub fn parse_top_level(output: &str) -> Result<String, &'static str> {
    let root = output.split(['\r', '\n']).next().unwrap_or("");
    if root.is_empty() {
        Err("git rev-parse printed no directory")
    } else {
        Ok(root.to_string())
    }
}

pub fn parse_name(output: &str) -> Option<String> {
    let name = output.split(['\r', '\n']).next().unwrap_or("");
    (!name.is_empty()).then(|| name.to_string())
}

pub const BASE_REF_PREFIXES: [&str; 2] = ["refs/heads/", "refs/remotes/"];

/// Select branches the `branch` scope can compare with, preserving Git's ordering.
pub fn parse_base_branches(
    output: &str,
    current: Option<&str>,
    query: &str,
    limit: usize,
) -> (Vec<ForgeBaseBranch>, Vec<ForgeBaseBranch>) {
    let [heads, remotes] = BASE_REF_PREFIXES;
    let needle = query.trim().to_lowercase();
    let mut remote = Vec::new();
    let mut local = Vec::new();
    for line in output.lines() {
        let mut fields = line.split('\0');
        let r#ref = fields.next().unwrap_or("");
        let symref = fields.next().unwrap_or("");
        if !symref.is_empty() {
            continue;
        }
        let (is_local, group_len, prefix) = if r#ref.starts_with(heads) {
            (true, local.len(), heads)
        } else if r#ref.starts_with(remotes) {
            (false, remote.len(), remotes)
        } else {
            continue;
        };
        if group_len >= limit {
            continue;
        }
        let name = &r#ref[prefix.len()..];
        if name.is_empty()
            || (is_local && Some(name) == current)
            || !name.to_lowercase().contains(&needle)
        {
            continue;
        }
        let branch = ForgeBaseBranch {
            r#ref: r#ref.to_string(),
            name: name.to_string(),
        };
        if is_local {
            local.push(branch)
        } else {
            remote.push(branch)
        }
    }
    (remote, local)
}

pub struct UpstreamBranch<'a> {
    pub remote: &'a GitRemote,
    pub branch: String,
}

/// Split `<remote>/<branch>` using the longest configured remote name.
pub fn upstream_branch<'a>(
    upstream: Option<&str>,
    remotes: &'a [GitRemote],
) -> Option<UpstreamBranch<'a>> {
    let upstream = upstream?;
    let remote = remotes
        .iter()
        .filter(|candidate| upstream.starts_with(&format!("{}/", candidate.name)))
        .max_by_key(|candidate| candidate.name.len())?;
    Some(UpstreamBranch {
        remote,
        branch: upstream[remote.name.len() + 1..].to_string(),
    })
}

/// Select branches offered as the base of a new worktree.
pub fn parse_worktree_bases(
    output: &str,
    current: Option<&str>,
    remotes: &[GitRemote],
    query: &str,
    limit: usize,
    repository_of: impl Fn(&GitRemote) -> Option<String>,
) -> ForgeWorktreeBases {
    let [heads, tracking] = BASE_REF_PREFIXES;
    let needle = query.trim().to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&needle);
    let mut listed = Vec::<String>::new();
    let mut remote_heads = HashMap::<String, String>::new();
    for line in output.lines() {
        let mut fields = line.split('\0');
        let r#ref = fields.next().unwrap_or("");
        let symref = fields.next().unwrap_or("");
        if r#ref.is_empty() {
            continue;
        }
        if symref.is_empty() {
            listed.push(r#ref.to_string());
            continue;
        }
        if let Some(rest) = r#ref.strip_prefix(tracking) {
            if let Some(owner) = upstream_branch(Some(rest), remotes) {
                if owner.branch == "HEAD" {
                    remote_heads.insert(owner.remote.name.clone(), symref.to_string());
                }
            }
        }
    }
    let present: HashSet<&str> = listed.iter().map(String::as_str).collect();
    let mut default_refs = HashSet::new();
    let mut defaults = Vec::new();
    for remote in remotes {
        let Some(target) = remote_heads.get(&remote.name) else {
            continue;
        };
        let remote_prefix = format!("{tracking}{}/", remote.name);
        if !present.contains(target.as_str()) || !target.starts_with(&remote_prefix) {
            continue;
        }
        default_refs.insert(target.clone());
        let name = target[tracking.len()..].to_string();
        if matches(&name) {
            defaults.push(ForgeRemoteDefault {
                r#ref: target.clone(),
                name,
                remote: remote.name.clone(),
            });
        }
    }
    let mut local = Vec::new();
    let mut groups: Vec<(&GitRemote, Vec<ForgeBaseBranch>)> =
        remotes.iter().map(|r| (r, Vec::new())).collect();
    for r#ref in &listed {
        if let Some(name) = r#ref.strip_prefix(heads) {
            if Some(name) != current && local.len() < limit && matches(name) {
                local.push(ForgeBaseBranch {
                    r#ref: r#ref.clone(),
                    name: name.to_string(),
                });
            }
            continue;
        }
        if !r#ref.starts_with(tracking) || default_refs.contains(r#ref) {
            continue;
        }
        let name = &r#ref[tracking.len()..];
        let owner = upstream_branch(Some(name), remotes).map(|u| u.remote);
        if let Some((_, branches)) = groups.iter_mut().find(|(remote, _)| Some(*remote) == owner) {
            if branches.len() < limit && matches(name) {
                branches.push(ForgeBaseBranch {
                    r#ref: r#ref.clone(),
                    name: name.to_string(),
                });
            }
        }
    }
    let current_ref = format!("{heads}{}", current.unwrap_or(""));
    ForgeWorktreeBases {
        current: if current.is_some()
            && present.contains(current_ref.as_str())
            && matches(current.unwrap_or(""))
        {
            Some(ForgeBaseBranch {
                r#ref: current_ref,
                name: current.unwrap_or("").to_string(),
            })
        } else {
            None
        },
        defaults,
        local,
        remotes: groups
            .into_iter()
            .filter(|(_, branches)| !branches.is_empty())
            .map(|(remote, branches)| ForgeRemoteBranches {
                name: remote.name.clone(),
                repository: repository_of(remote),
                branches,
            })
            .collect(),
    }
}

/// Group `git remote -v` lines by remote, fetch URL first.
pub fn parse_remotes(output: &str) -> Vec<GitRemote> {
    let line_re = Regex::new(r"^(\S+)\t(.+) \((fetch|push)\)$").expect("remote line regex");
    let mut remotes: Vec<(String, Vec<String>)> = Vec::new();
    for line in output.lines() {
        let Some(captures) = line_re.captures(line) else {
            continue;
        };
        let name = captures.get(1).map_or("", |m| m.as_str());
        let url = captures.get(2).map_or("", |m| m.as_str()).to_string();
        let fetch = captures.get(3).is_some_and(|m| m.as_str() == "fetch");
        if name.is_empty() {
            continue;
        }
        let index = match remotes.iter().position(|(n, _)| n == name) {
            Some(index) => index,
            None => {
                remotes.push((name.to_string(), Vec::new()));
                remotes.len() - 1
            }
        };
        let urls = &mut remotes[index].1;
        if urls.contains(&url) {
            continue;
        }
        if fetch {
            urls.insert(0, url)
        } else {
            urls.push(url)
        }
    }
    remotes
        .into_iter()
        .map(|(name, urls)| GitRemote { name, urls })
        .collect()
}

/// Repository display name of a remote, preferring provider recognition and stripping URL userinfo otherwise.
pub fn remote_repository(
    remote: &GitRemote,
    recognize: impl Fn(&str) -> Option<(String, String)>,
) -> Option<String> {
    for url in &remote.urls {
        if let Some((owner, name)) = recognize(url) {
            return Some(format!("{owner}/{name}"));
        }
    }
    let first = remote.urls.first()?;
    let userinfo = Regex::new(r"^([A-Za-z][A-Za-z0-9+.-]*://)[^/?#]*@").expect("userinfo regex");
    Some(userinfo.replace(first, "$1").into_owned())
}

/// Recognition order: upstream remote, then `origin`, then listed order.
pub fn remote_order(upstream: Option<&str>, remotes: &[GitRemote]) -> Vec<GitRemote> {
    let tracked = upstream_branch(upstream, remotes).map(|u| u.remote.name.clone());
    let mut ordered = remotes.to_vec();
    ordered.sort_by_key(|remote| {
        if Some(&remote.name) == tracked.as_ref() {
            0
        } else if remote.name == "origin" {
            1
        } else {
            2
        }
    });
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remotes_and_upstream() {
        let remotes = parse_remotes(
            "origin\thttps://x (fetch)\norigin\thttps://x (push)\nup/a\tgit@y (fetch)\n",
        );
        assert_eq!(remotes[0].urls, ["https://x"]);
        let upstream = upstream_branch(Some("up/a/feature"), &remotes).unwrap();
        assert_eq!(upstream.remote.name, "up/a");
        assert_eq!(upstream.branch, "feature");
    }

    #[test]
    fn parses_base_branches() {
        let (remote, local) = parse_base_branches(
            "refs/heads/main\0\nrefs/heads/dev\0\nrefs/remotes/origin/main\0\nrefs/remotes/origin/HEAD\0refs/remotes/origin/main\n",
            Some("main"),
            "",
            10,
        );
        assert_eq!(local[0].name, "dev");
        assert_eq!(remote.len(), 1);
    }
}
