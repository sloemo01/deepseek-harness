//! npm-flavored SemVer range validation and satisfaction, matching the `semver` package behavior
//! used by the TypeScript implementation (`semver.validRange`, `semver.satisfies` with
//! `includePrerelease`, `semver.gt`, `semver.rcompare`, `semver.prerelease`).
//!
//! Supports the npm range grammar: `||` alternatives, whitespace/comma-separated comparator sets,
//! `^`/`~` ranges, wildcards (`*`, `x`, partial versions), exact versions, comparison operators,
//! and hyphen ranges.

use semver::Version;

/// One parsed comparator inside an and-set.
#[derive(Debug, Clone)]
enum Comparator {
    /// `>= version`
    Gte(Version),
    /// `<= version`
    Lte(Version),
    /// `> version`
    Gt(Version),
    /// `< version`
    Lt(Version),
    /// `= version` or bare exact version.
    Eq(Version),
    /// Any version: `*`, `x`, or empty.
    Any,
}

/// Parse a version npm's lenient `semver.parse` accepts: optional surrounding whitespace and a
/// leading `v` or `=`.
fn parse_version(text: &str) -> Option<Version> {
    let trimmed = text.trim();
    let core = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('='))
        .unwrap_or(trimmed);
    Version::parse(core).ok()
}

/// Expand one wildcard/partial version like `1`, `1.x`, `1.2.*` into its comparator set.
fn partial_comparators(parts: &[&str], caret: bool, tilde: bool) -> Option<Vec<Comparator>> {
    // Parts are the split major/minor/patch with possible wildcards or missing pieces.
    let is_wild = |part: Option<&&str>| matches!(part, None | Some(&"*") | Some(&"x") | Some(&"X"));
    let numeric = |part: Option<&&str>| -> Option<u64> { part?.parse::<u64>().ok() };
    let major_raw = parts.first();
    let minor_raw = parts.get(1);
    let patch_raw = parts.get(2);
    if is_wild(major_raw) {
        return Some(vec![Comparator::Any]);
    }
    let major = numeric(major_raw)?;
    let prerelease = parts.get(3).copied();
    if is_wild(minor_raw) {
        // `1` or `1.x`: `>=1.0.0 <2.0.0`
        return Some(vec![
            Comparator::Gte(Version::new(major, 0, 0)),
            Comparator::Lt(Version::new(major + 1, 0, 0)),
        ]);
    }
    let minor = numeric(minor_raw)?;
    if is_wild(patch_raw) {
        if caret {
            // `^1.2.x` -> `>=1.2.0 <2.0.0` (for major > 0)
            return Some(caret_bounds(major, minor, 0, true));
        }
        // `1.2` or `1.2.x` (also `~1.2`): `>=1.2.0 <1.3.0`
        return Some(vec![
            Comparator::Gte(Version::new(major, minor, 0)),
            Comparator::Lt(Version::new(major, minor + 1, 0)),
        ]);
    }
    let patch = numeric(patch_raw)?;
    let mut version = Version::new(major, minor, patch);
    if let Some(pre) = prerelease {
        version.pre = semver::Prerelease::new(pre).ok()?;
    }
    if let Some(build) = parts.get(4).copied() {
        version.build = semver::BuildMetadata::new(build).ok()?;
    }
    if caret {
        return Some(caret_bounds_with(version, true));
    }
    if tilde {
        return Some(vec![
            Comparator::Gte(version.clone()),
            Comparator::Lt(Version::new(version.major, version.minor + 1, 0)),
        ]);
    }
    Some(vec![Comparator::Eq(version)])
}

/// Caret bounds for a partial version missing its patch (`^1.2.x`).
fn caret_bounds(major: u64, minor: u64, patch: u64, _partial: bool) -> Vec<Comparator> {
    caret_bounds_with(Version::new(major, minor, patch), false)
}

/// npm caret semantics: `^1.2.3` -> `>=1.2.3 <2.0.0`; `^0.2.3` -> `>=0.2.3 <0.3.0`; `^0.0.3` -> `>=0.0.3 <0.0.4`.
fn caret_bounds_with(version: Version, partial: bool) -> Vec<Comparator> {
    let upper = if version.major > 0 {
        Version::new(version.major + 1, 0, 0)
    } else if version.minor > 0 {
        Version::new(0, version.minor + 1, 0)
    } else if partial && version.patch == 0 {
        // `^0.0.x` or `^0.0`: `<0.1.0`
        Version::new(0, 1, 0)
    } else {
        Version::new(0, 0, version.patch + 1)
    };
    vec![Comparator::Gte(version), Comparator::Lt(upper)]
}

/// Split a version-ish token into dot-separated parts plus prerelease/build, preserving wildcard spelling.
fn split_version_parts(token: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    let (main, rest) = match token.find('-') {
        Some(position) => token.split_at(position),
        None => (token, ""),
    };
    let (main, build) = match main.find('+') {
        Some(position) => {
            let (head, tail) = main.split_at(position);
            (head, Some(&tail[1..]))
        }
        None => (main, None),
    };
    parts.extend(main.split('.'));
    if !rest.is_empty() {
        // rest starts with '-'; prerelease may itself carry build.
        let pre = &rest[1..];
        let pre = match pre.find('+') {
            Some(position) => &pre[..position],
            None => pre,
        };
        parts.push(pre);
    }
    if let Some(build) = build {
        parts.push(build);
    }
    parts
}

/// Parse one comparator token of an and-set.
fn parse_comparator(token: &str) -> Option<Vec<Comparator>> {
    let token = token.trim();
    if token.is_empty() || token == "*" || token.eq_ignore_ascii_case("x") {
        return Some(vec![Comparator::Any]);
    }
    let (operator, rest) = if let Some(rest) = token.strip_prefix(">=") {
        (">=", rest)
    } else if let Some(rest) = token.strip_prefix("<=") {
        ("<=", rest)
    } else if let Some(rest) = token.strip_prefix('>') {
        (">", rest)
    } else if let Some(rest) = token.strip_prefix('<') {
        ("<", rest)
    } else if let Some(rest) = token.strip_prefix('=') {
        ("=", rest)
    } else if let Some(rest) = token.strip_prefix('^') {
        ("^", rest)
    } else if let Some(rest) = token.strip_prefix('~') {
        ("~", rest)
    } else {
        ("", token)
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let parts = split_version_parts(rest);
    if operator.is_empty() || operator == "^" || operator == "~" {
        return partial_comparators(&parts, operator == "^", operator == "~");
    }
    // Comparison operators with partial versions: `>=1.2` means `>=1.2.0`; `<1.2` means `<1.2.0`.
    let is_wild = |part: Option<&&str>| matches!(part, None | Some(&"*") | Some(&"x") | Some(&"X"));
    let numeric = |part: Option<&&str>| -> Option<u64> { part?.parse::<u64>().ok() };
    if is_wild(parts.first()) {
        // `>=*` etc. match everything or nothing per npm; treat as any for `>=`/`<=`.
        return Some(vec![Comparator::Any]);
    }
    let major = numeric(parts.first())?;
    let minor = if is_wild(parts.get(1)) {
        None
    } else {
        Some(numeric(parts.get(1))?)
    };
    let patch = if minor.is_none() || is_wild(parts.get(2)) {
        None
    } else {
        Some(numeric(parts.get(2))?)
    };
    if operator == "=" {
        return partial_comparators(&parts, false, false);
    }
    let base = Version::new(major, minor.unwrap_or(0), patch.unwrap_or(0));
    let comparator = match operator {
        ">=" => {
            if minor.is_none() || patch.is_none() {
                Comparator::Gte(base)
            } else {
                Comparator::Gte(with_pre(build_full(&parts)?))
            }
        }
        "<=" => {
            if minor.is_none() {
                Comparator::Lt(Version::new(major + 1, 0, 0))
            } else if patch.is_none() {
                Comparator::Lt(Version::new(major, base.minor + 1, 0))
            } else {
                Comparator::Lte(with_pre(build_full(&parts)?))
            }
        }
        ">" => {
            if minor.is_none() {
                Comparator::Gte(Version::new(major + 1, 0, 0))
            } else if patch.is_none() {
                Comparator::Gte(Version::new(major, base.minor + 1, 0))
            } else {
                Comparator::Gt(with_pre(build_full(&parts)?))
            }
        }
        "<" => Comparator::Lt(if patch.is_some() {
            with_pre(build_full(&parts)?)
        } else {
            base
        }),
        _ => return None,
    };
    Some(vec![comparator])
}

/// Rebuild a full exact version from split parts (no wildcards).
fn build_full(parts: &[&str]) -> Option<Version> {
    let numeric = |part: Option<&&str>| -> Option<u64> { part?.parse::<u64>().ok() };
    let mut version = Version::new(
        numeric(parts.first())?,
        numeric(parts.get(1))?,
        numeric(parts.get(2))?,
    );
    if let Some(pre) = parts.get(3).copied() {
        if !pre.is_empty() {
            version.pre = semver::Prerelease::new(pre).ok()?;
        }
    }
    Some(version)
}

/// Attach an empty prerelease when none is present; npm treats `>=1.2.3` as `>=1.2.3` but internally
/// partial comparisons use `-0` suffixed versions. Exact versions keep their own prerelease.
fn with_pre(version: Version) -> Version {
    version
}

/// One and-set of comparators; a version matches when every comparator matches.
#[derive(Debug, Clone)]
struct ComparatorSet(Vec<Comparator>);

impl ComparatorSet {
    fn matches(&self, version: &Version) -> bool {
        self.0.iter().all(|comparator| match comparator {
            Comparator::Any => true,
            Comparator::Gte(bound) => version >= bound,
            Comparator::Lte(bound) => version <= bound,
            Comparator::Gt(bound) => version > bound,
            Comparator::Lt(bound) => version < bound,
            Comparator::Eq(bound) => {
                version.major == bound.major
                    && version.minor == bound.minor
                    && version.patch == bound.patch
                    && version.pre == bound.pre
            }
        })
    }
}

/// Parse one hyphen range `1.2.3 - 2.3.4` or comparator set.
fn parse_set(text: &str) -> Option<ComparatorSet> {
    // Hyphen range: partial - partial, requiring spaces around the hyphen per npm.
    if let Some((left, right)) = split_hyphen(text) {
        let left_parts = split_version_parts(left.trim());
        let right_parts = split_version_parts(right.trim());
        let lower = hyphen_lower(&left_parts)?;
        let upper = hyphen_upper(&right_parts)?;
        return Some(ComparatorSet(vec![lower, upper]));
    }
    let mut comparators = Vec::new();
    let mut any = false;
    for token in text.split(|c: char| c.is_whitespace() || c == ',') {
        if token.is_empty() {
            continue;
        }
        for comparator in parse_comparator(token)? {
            if matches!(comparator, Comparator::Any) {
                any = true;
            } else {
                comparators.push(comparator);
            }
        }
    }
    if comparators.is_empty() && (any || text.trim().is_empty() || text.trim() == "*") {
        comparators.push(Comparator::Any);
    }
    Some(ComparatorSet(comparators))
}

/// Split a hyphen range when the text is exactly `a - b` with both sides version-like.
fn split_hyphen(text: &str) -> Option<(&str, &str)> {
    let mut pieces = text.splitn(2, " - ");
    let left = pieces.next()?;
    let right = pieces.next()?;
    if right.contains(" - ") || left.trim().is_empty() || right.trim().is_empty() {
        return None;
    }
    // Both sides must start with a digit for npm hyphen ranges.
    if !left.trim_start().chars().next()?.is_ascii_digit()
        || !right.trim_start().chars().next()?.is_ascii_digit()
    {
        return None;
    }
    Some((left, right))
}

/// Lower bound of a hyphen range.
fn hyphen_lower(parts: &[&str]) -> Option<Comparator> {
    let numeric = |part: Option<&&str>| -> Option<u64> { part?.parse::<u64>().ok() };
    let major = numeric(parts.first())?;
    let minor = numeric(parts.get(1)).unwrap_or(0);
    let patch = numeric(parts.get(2)).unwrap_or(0);
    let mut version = Version::new(major, minor, patch);
    if let Some(pre) = parts.get(3).copied() {
        if !pre.is_empty() {
            version.pre = semver::Prerelease::new(pre).ok()?;
        }
    }
    Some(Comparator::Gte(version))
}

/// Upper bound of a hyphen range, honoring partial wildcards.
fn hyphen_upper(parts: &[&str]) -> Option<Comparator> {
    let is_wild = |part: Option<&&str>| matches!(part, None | Some(&"*") | Some(&"x") | Some(&"X"));
    let numeric = |part: Option<&&str>| -> Option<u64> { part?.parse::<u64>().ok() };
    if is_wild(parts.first()) {
        return Some(Comparator::Any);
    }
    let major = numeric(parts.first())?;
    if is_wild(parts.get(1)) {
        return Some(Comparator::Lt(Version::new(major + 1, 0, 0)));
    }
    let minor = numeric(parts.get(1))?;
    if is_wild(parts.get(2)) {
        return Some(Comparator::Lt(Version::new(major, minor + 1, 0)));
    }
    let patch = numeric(parts.get(2))?;
    let mut version = Version::new(major, minor, patch);
    if let Some(pre) = parts.get(3).copied() {
        if !pre.is_empty() {
            version.pre = semver::Prerelease::new(pre).ok()?;
        }
    }
    Some(Comparator::Lte(version))
}

/// A parsed npm range: alternatives joined by `||`.
#[derive(Debug, Clone)]
pub struct NpmRange(Vec<ComparatorSet>);

impl NpmRange {
    /// Parse an npm range; None when the grammar is violated.
    pub fn parse(text: &str) -> Option<Self> {
        if text.trim().is_empty() {
            // npm: empty range is the wildcard `*`, valid and matches everything.
            return Some(Self(vec![ComparatorSet(vec![Comparator::Any])]));
        }
        let mut sets = Vec::new();
        for alternative in text.split("||") {
            sets.push(parse_set(alternative)?);
        }
        Some(Self(sets))
    }

    /// npm `satisfies` with `includePrerelease: true`: comparator matching with no prerelease exclusion.
    pub fn satisfies(&self, version: &Version) -> bool {
        self.0.iter().any(|set| set.matches(version))
    }
}

/// Whether the text is a valid npm range (`semver.validRange` is non-null).
pub fn valid_npm_range(text: &str) -> bool {
    NpmRange::parse(text).is_some()
}

/// npm `semver.satisfies(version, range, { includePrerelease: true })`.
pub fn satisfies_include_prerelease(version: &str, range: &str) -> bool {
    if range.trim().is_empty() {
        return false;
    }
    let Some(parsed_version) = parse_version(version) else {
        return false;
    };
    let Some(parsed_range) = NpmRange::parse(range) else {
        return false;
    };
    parsed_range.satisfies(&parsed_version)
}

/// npm `semver.gt`: strict precedence comparison of valid versions.
pub fn gt(left: &str, right: &str) -> bool {
    match (parse_version(left), parse_version(right)) {
        (Some(left), Some(right)) => left.cmp_precedence(&right) == std::cmp::Ordering::Greater,
        _ => false,
    }
}

/// npm `semver.valid`: whether the text is an exact valid version.
pub fn valid(text: &str) -> bool {
    parse_version(text).is_some()
}

/// npm `semver.prerelease`: None when the version has no prerelease tag.
pub fn has_prerelease(text: &str) -> bool {
    parse_version(text).is_some_and(|version| !version.pre.is_empty())
}

/// npm `semver.rcompare`: descending precedence comparator for sorting.
pub fn rcompare(left: &str, right: &str) -> std::cmp::Ordering {
    match (parse_version(left), parse_version(right)) {
        (Some(left), Some(right)) => right.cmp_precedence(&left),
        _ => left.cmp(right),
    }
}
