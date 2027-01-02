// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
//! Versions and the release channels they belong to.
//!
//! A stable release is `1.2.3`; a nightly is `1.2.3-nightly.N`, a build on
//! the way to `1.2.3`, so every nightly of a release sorts before it and
//! after the release before. Pre-release parts compare as semver does:
//! number by number (`nightly.10` is after `nightly.9`).

pub use nectarlink_feed_signature::distribution::VERSION as CURRENT;
use std::cmp::Ordering;

/// Which builds an install follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Releases only.
    Stable,
    /// A build from `main` every couple of hours, and releases.
    Nightly,
}

impl Channel {
    /// Its name in settings, feeds and logs: `stable` or `nightly`.
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Nightly => "nightly",
        }
    }

    pub fn parse(s: &str) -> Option<Channel> {
        match s.trim() {
            "stable" => Some(Channel::Stable),
            "nightly" => Some(Channel::Nightly),
            _ => None,
        }
    }
}

/// A parsed version: its three numbers and its pre-release part, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version<'a> {
    numbers: (u64, u64, u64),
    pre: Option<&'a str>,
    build: u32,
}

fn parse(v: &str) -> Option<Version<'_>> {
    // Only the distribution's increasing build number orders otherwise equal releases.
    let (v, build) = match v.split_once('+') {
        Some((base, metadata)) => (
            base,
            match metadata.strip_prefix("build.") {
                Some(n) if n.bytes().all(|c| c.is_ascii_digit()) => n.parse().ok()?,
                Some(_) => return None,
                None => 0,
            },
        ),
        None => (v, 0),
    };
    let (numbers, pre) = match v.split_once('-') {
        Some((n, p)) if !p.is_empty() => (n, Some(p)),
        Some(_) => return None,
        None => (v, None),
    };
    let mut parts = numbers.split('.').map(str::parse::<u64>);
    let numbers = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next().unwrap_or(Ok(0)).ok()?);
    if parts.next().is_some() {
        return None;
    }
    Some(Version { numbers, pre, build })
}

/// Distribution releases have three numeric fields and an optional positive build number.
pub fn distribution_release(v: &str) -> bool {
    let Some(version) = parse(v) else { return false };
    let (major, minor, patch) = version.numbers;
    let base = format!("{major}.{minor}.{patch}");
    v == base || (version.build > 0 && v == format!("{base}+build.{}", version.build))
}

/// Semver order of two pre-release parts: field by field, numbers as
/// numbers and before words, a shorter list first when the rest is equal.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let mut a = a.split('.');
    let mut b = b.split('.');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// The order of two versions, or `None` if either isn't one.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    let (a, b) = (parse(a)?, parse(b)?);
    Some(
        a.numbers
            .cmp(&b.numbers)
            .then_with(|| match (a.pre, b.pre) {
                (None, None) => Ordering::Equal,
                // A release is newer than its pre-releases.
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(x), Some(y)) => compare_pre(x, y),
            })
            .then_with(|| a.build.cmp(&b.build)),
    )
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare(candidate, current) == Some(Ordering::Greater)
}

/// The nightly build number of `1.2.3-nightly.N`.
pub fn nightly_build(version: &str) -> Option<u32> {
    let pre = parse(version)?.pre?;
    let (word, n) = pre.split_once('.')?;
    (word == "nightly").then(|| n.parse().ok()).flatten()
}

/// The channel a build belongs to: nightlies to Nightly, everything else to Stable.
pub fn channel_of(version: &str) -> Channel {
    if nightly_build(version).is_some() { Channel::Nightly } else { Channel::Stable }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(is_newer("0.1.0", "0.0.1"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.2.0", "0.2.0-beta.1"));
        assert!(is_newer("0.2.0-beta.2", "0.2.0-beta.1"));
        assert!(!is_newer("0.0.1", "0.0.1"));
        assert!(!is_newer("0.0.1", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(!is_newer("0.1.0", "garbage"));
        assert!(!is_newer("0.1.0-", "0.0.1"));
        assert!(!is_newer("1.2.3.4", "0.0.1"));
    }

    #[test]
    fn nightlies_sort_by_number_between_releases() {
        // Numbers, not text: 10 comes after 9.
        assert!(is_newer("0.1.5-nightly.10", "0.1.5-nightly.9"));
        assert!(!is_newer("0.1.5-nightly.9", "0.1.5-nightly.10"));
        // A nightly is newer than the release before and older than its own.
        assert!(is_newer("0.1.5-nightly.1", "0.1.4"));
        assert!(is_newer("0.1.5", "0.1.5-nightly.42"));
        assert!(!is_newer("0.1.5-nightly.42", "0.1.5"));
        assert!(is_newer("0.2.0", "0.1.5-nightly.42"));
        // Build metadata doesn't change the order.
        assert_eq!(compare("0.1.5+abc", "0.1.5+def"), Some(Ordering::Equal));
    }

    /// A build for someone to try: no nightly is offered over it, its release is.
    #[test]
    fn a_test_build_waits_for_its_release() {
        for nightly in ["0.1.8-nightly.9", "0.1.8-nightly.10"] {
            assert!(!is_newer(nightly, "0.1.8-test.2"));
        }
        assert!(is_newer("0.1.8", "0.1.8-test.2"));
        assert!(is_newer("0.1.8-test.3", "0.1.8-test.2"));
        assert!(is_newer("0.1.8-test.2", "0.1.7"));
    }

    #[test]
    fn distribution_builds_are_ordered_within_the_release() {
        assert!(is_newer("0.1.7+build.10", "0.1.7+build.9"));
        assert!(is_newer("0.1.7+build.1", "0.1.7"));
        assert!(!is_newer("0.1.7+build.10", "0.1.7+build.10"));
        assert!(!is_newer("0.1.7+build.10", "0.1.8"));
        assert!(!is_newer("0.1.7+build.deadbeef", "0.1.6"));
        assert_eq!(compare("0.1.7+canary.a", "0.1.7+canary.b"), Some(Ordering::Equal));
    }

    #[test]
    fn channels_come_from_the_version() {
        assert_eq!(channel_of("0.1.5-nightly.3"), Channel::Nightly);
        assert_eq!(channel_of("0.1.5"), Channel::Stable);
        assert_eq!(channel_of("0.2.0-beta.1"), Channel::Stable);
        assert_eq!(nightly_build("0.1.5-nightly.42"), Some(42));
        assert_eq!(nightly_build("0.1.5-nightly"), None);
        assert_eq!(nightly_build("0.1.5"), None);
        assert_eq!(Channel::parse(" nightly\n"), Some(Channel::Nightly));
        assert_eq!(Channel::parse("beta"), None);
    }
}
