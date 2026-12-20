// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's crate boundary, read from the graph Cargo resolves: the
//! console links `ferrobridge-operator-api`, the `openehr-mapping-core` its
//! documents carry and the `fhir-types` model of the facade's
//! `CapabilityStatement`, and no other workspace crate, so it draws the
//! bridge's documents from one definition and never compiles or runs a
//! mapping itself (`docs/architecture.md` section 4.10).
//!
//! The walk follows normal and build edges from the console through the
//! whole resolved graph, so a workspace crate reached through a third-party
//! crate counts as well; dev-dependencies link into no shipped artifact and
//! are not followed. The tests that inject an edge into the real graph show
//! the check refuses what it exists to refuse.
#![expect(
    clippy::disallowed_types,
    reason = "the wire seam of `cargo metadata`, whose resolved graph is read as JSON"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde_json::{Value, json};

/// The console's package name.
const CONSOLE: &str = "ferrobridge-console";

/// The workspace crates the console may link.
const ALLOWED: [&str; 3] = [
    "ferrobridge-operator-api",
    "fhir-types",
    "openehr-mapping-core",
];

/// The resolved graph `cargo metadata` answers for the workspace.
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
fn metadata() -> Value {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
            manifest,
        ])
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata answers JSON")
}

/// The package id of `name` among the workspace members.
fn member_id(metadata: &Value, name: &str) -> String {
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .expect("a member list")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    metadata["packages"]
        .as_array()
        .expect("a package list")
        .iter()
        .find(|package| {
            package["name"] == name && members.contains(package["id"].as_str().unwrap_or_default())
        })
        .and_then(|package| package["id"].as_str())
        .unwrap_or_else(|| panic!("{name} is a workspace member"))
        .to_owned()
}

/// Every package `root` reaches through normal and build edges, by name,
/// split into workspace members and the rest.
fn closure(metadata: &Value, root: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let names: BTreeMap<&str, &str> = metadata["packages"]
        .as_array()
        .expect("a package list")
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package["name"].as_str()?)))
        .collect();
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .expect("a member list")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("a resolved graph")
        .iter()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let root = member_id(metadata, root);
    let mut seen = BTreeSet::from([root.clone()]);
    let mut queue = vec![root.clone()];
    while let Some(id) = queue.pop() {
        let node = nodes.get(id.as_str()).expect("every reached id is a node");
        for dep in node["deps"].as_array().expect("a dependency list") {
            let linked = dep["dep_kinds"]
                .as_array()
                .expect("dependency kinds")
                .iter()
                .any(|kind| kind["kind"] != "dev");
            let pkg = dep["pkg"].as_str().expect("a package id");
            if linked && seen.insert(pkg.to_owned()) {
                queue.push(pkg.to_owned());
            }
        }
    }
    seen.remove(&root);
    let (workspace, other): (Vec<&String>, Vec<&String>) =
        seen.iter().partition(|id| members.contains(id.as_str()));
    let name = |id: &String| names[id.as_str()].to_owned();
    (
        workspace.into_iter().map(name).collect(),
        other.into_iter().map(name).collect(),
    )
}

/// The workspace crates in `reached` outside `allowed`.
fn outside(reached: &BTreeSet<String>, allowed: &[&str]) -> BTreeSet<String> {
    reached
        .iter()
        .filter(|name| !allowed.contains(&name.as_str()))
        .cloned()
        .collect()
}

/// Adds an edge of `kind` (`null` for a normal one) from `from` to `to`,
/// both workspace members, to `metadata`'s resolved graph.
fn inject(metadata: &mut Value, from: &str, to: &str, kind: &Value) {
    let from = member_id(metadata, from);
    let to = member_id(metadata, to);
    let node = metadata["resolve"]["nodes"]
        .as_array_mut()
        .expect("a resolved graph")
        .iter_mut()
        .find(|node| node["id"] == from.as_str())
        .expect("the node of the edge's source");
    node["deps"]
        .as_array_mut()
        .expect("a dependency list")
        .push(json!({
            "name": "injected",
            "pkg": to,
            "dep_kinds": [{ "kind": kind.clone(), "target": null }],
        }));
}

#[test]
fn the_console_links_no_workspace_crate_outside_the_boundary() {
    let metadata = metadata();
    let (workspace, other) = closure(&metadata, CONSOLE);
    assert_eq!(
        BTreeSet::new(),
        outside(&workspace, &ALLOWED),
        "the console links a workspace crate the boundary does not allow"
    );
    assert!(
        other.contains("laravel-rust") && other.contains("ferrohealth-session"),
        "the walk reaches the console's own dependencies: {other:?}"
    );
}

#[test]
fn an_injected_direct_dependency_on_another_workspace_crate_is_refused() {
    let mut metadata = metadata();
    inject(&mut metadata, CONSOLE, "ferrobridge-term", &Value::Null);
    let (workspace, _) = closure(&metadata, CONSOLE);
    assert!(
        outside(&workspace, &ALLOWED).contains("ferrobridge-term"),
        "the check names the injected crate: {workspace:?}"
    );
}

#[test]
fn an_injected_dependency_reached_through_another_crate_is_refused() {
    let mut metadata = metadata();
    inject(&mut metadata, CONSOLE, "omop-cdm", &json!("build"));
    inject(&mut metadata, "omop-cdm", "ferrobridge-term", &Value::Null);
    let (workspace, _) = closure(&metadata, CONSOLE);
    assert!(
        outside(&workspace, &ALLOWED).contains("ferrobridge-term"),
        "the check follows the graph past the first crate: {workspace:?}"
    );
}

#[test]
fn a_dev_dependency_links_into_nothing_and_is_not_followed() {
    let mut metadata = metadata();
    inject(&mut metadata, CONSOLE, "ferrobridge-term", &json!("dev"));
    let (workspace, _) = closure(&metadata, CONSOLE);
    assert!(
        !workspace.contains("ferrobridge-term"),
        "a dev-dependency is outside the shipped closure: {workspace:?}"
    );
}

#[test]
fn an_injected_dependency_reached_through_an_allowed_crate_is_refused() {
    let mut metadata = metadata();
    inject(
        &mut metadata,
        "ferrobridge-operator-api",
        "ferrobridge-term",
        &Value::Null,
    );
    let (workspace, _) = closure(&metadata, CONSOLE);
    assert!(
        outside(&workspace, &ALLOWED).contains("ferrobridge-term"),
        "the check follows the graph past an allowed crate: {workspace:?}"
    );
}
