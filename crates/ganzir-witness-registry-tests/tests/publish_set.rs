//! The workspace publishes exactly the shipped crates.
//!
//! `[workspace.package]`'s `publish = false` reaches only a member that
//! writes `publish.workspace = true`: a member that leaves `publish` out is
//! publishable, and so is a crate Cargo enrolls as a member because a
//! member depends on it by path. This test asks Cargo itself which members
//! are publishable, so a new crate fails here until it is either listed in
//! [`SHIPPED`] or says `publish = false`.

use std::collections::BTreeSet;
use std::process::Command;

use serde_json::Value;

/// The crates released to crates.io. Add a crate here only together with
/// `publish = true` in its manifest.
const SHIPPED: &[&str] = &[
    "ganzir",
    "ganzir-config",
    "ganzir-config-live",
    "ganzir-config-live-sim",
    "ganzir-config-live-tokio",
    "ganzir-configurable",
    "ganzir-ecosystem-sim",
    "ganzir-ecosystem-tokio",
    "ganzir-log",
    "ganzir-log-sim",
    "ganzir-log-tokio",
    "ganzir-macros",
    "ganzir-requests",
    "ganzir-run",
    "ganzir-signal",
    "ganzir-signal-sim",
    "ganzir-signal-tokio",
    "ganzir-sim",
    "ganzir-test",
    "ganzir-time",
    "ganzir-time-sim",
    "ganzir-time-tokio",
    "ganzir-tokio",
];

#[test]
fn exactly_the_shipped_crates_are_publishable() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON");

    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .expect("workspace_members is an array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = metadata["packages"]
        .as_array()
        .expect("packages is an array");
    assert_eq!(
        packages.len(),
        members.len(),
        "every --no-deps package is a member"
    );

    // Cargo reports `publish` as `null` for a publishable package and as a
    // list of the registries it may go to otherwise (`[]` for `false`).
    let publishable: BTreeSet<&str> = packages
        .iter()
        .filter(|package| members.contains(package["id"].as_str().unwrap_or_default()))
        .filter(|package| package["publish"] != Value::Array(Vec::new()))
        .filter_map(|package| package["name"].as_str())
        .collect();
    let shipped: BTreeSet<&str> = SHIPPED.iter().copied().collect();
    assert_eq!(
        publishable, shipped,
        "the publishable members changed: say `publish = false`, or add the crate to SHIPPED"
    );
}
