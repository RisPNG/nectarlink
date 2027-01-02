// SPDX-License-Identifier: MPL-2.0
//! Pins the release repository and the build identity at compile time.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../distribution.properties");
    let properties = include_str!("../../distribution.properties");
    let repository = properties.lines().find_map(|s| s.strip_prefix("repository=")).expect("repository");
    let build = properties.lines().find_map(|s| s.strip_prefix("build=")).expect("build");
    let build: u32 = build.parse().expect("distribution build number");
    let (owner, repo) = repository.split_once('/').expect("owner/repository");
    for name in [owner, repo] {
        assert!(
            !name.is_empty()
                && !name.contains("..")
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        );
    }
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    if build > 0 {
        assert!(!version.contains(['+', '-']), "a distribution build needs a release version");
        version.push_str(&format!("+build.{build}"));
    }
    println!("cargo:rustc-env=NECTARLINK_REPOSITORY={repository}");
    println!("cargo:rustc-env=NECTARLINK_VERSION={version}");
    println!("cargo:rustc-check-cfg=cfg(distribution)");
    if build > 0 {
        println!("cargo:rustc-cfg=distribution");
    }
}
