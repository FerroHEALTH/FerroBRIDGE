// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two contexts for one FHIR profile: refused where no caller can choose, and
//! left to the caller's pin where FHIRconnect gives it one (`engine/rest-api.adoc`,
//! `templateId`).

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::mappings;
use ferrobridge_server::mappings::Selection;
use ferrobridge_server::mappings::claims;
use ferrobridge_server::mappings::shipped;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::tree::Tree;
use ferrobridge_testkit::fixtures;

/// The model mapping both contexts of the site start at, and their profile.
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures");

/// Writes a mapping directory whose two contexts claim one profile, the second
/// over `template`, and returns it with a directory of both templates.
fn site(template: &str) -> Result<(tempfile::TempDir, tempfile::TempDir), Box<dyn Error>> {
    let own = tempfile::tempdir()?;
    for name in ["ferrobridge_facade.yml", "ferrobridge_facade.context.yml"] {
        std::fs::copy(Path::new(SITE).join(name), own.path().join(name))?;
    }
    let context = std::fs::read_to_string(own.path().join("ferrobridge_facade.context.yml"))?;
    let second = context
        .replace("name: ferrobridge_facade.context", "name: second.context")
        .replace(fixtures::DIAGNOSE_TEMPLATE_ID, template);
    assert_ne!(context, second, "the second context has a name of its own");
    std::fs::write(own.path().join("second.context.yml"), second)?;
    let templates = tempfile::tempdir()?;
    for (name, text) in [
        ("diagnose.opt", fixtures::DIAGNOSE_OPT),
        ("diagnoses.opt", fixtures::DIAGNOSES_OPT),
    ] {
        std::fs::write(templates.path().join(name), text)?;
    }
    Ok((own, templates))
}

/// Loads the mappings of `own` over `templates`, and returns the context names
/// that run.
async fn run(own: &Path, templates: &Path) -> Result<Vec<String>, mappings::Error> {
    let files = ferrobridge_server::walk::mapping_files(own).expect("the directory is read");
    let tree = Tree::read(files).expect("the files are read");
    let programs = mappings::load_selection(Selection {
        own: Some((own, &tree)),
        shipped: &[],
        templates: Some(templates),
        cdr: None,
    })
    .await?;
    Ok(programs
        .programs()
        .iter()
        .map(|program| program.context().as_str().to_owned())
        .collect())
}

/// Returns why a configuration that names `sets` does not resolve, if it does
/// not.
fn refusal(sets: &[&str]) -> Result<Option<String>, Box<dyn Error>> {
    let text = format!(
        "[cdr]\nendpoint.url = \"https://cdr.example.org/openehr/v1\"\n\n[operations]\nenabled = false\n\n[mappings]\nshipped = {sets:?}\n"
    );
    Ok(Config::from_sources(Some(&text), &BTreeMap::new())?
        .resolve(Process::Server)
        .err()
        .map(|error| error.to_string()))
}

#[test]
fn two_shipped_sets_for_one_profile_do_not_start_and_the_error_says_what_to_do()
-> Result<(), Box<dyn Error>> {
    let refused = refusal(&["annex-x", "laboratory"])?.ok_or("the pair is refused")?;
    for named in [
        "`annex-x`",
        "`laboratory`",
        "ferrobridge_ehds_diagnostic_report.context",
        "ferrobridge_eu_laboratory.context",
        "http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab",
        "[mappings] shipped",
    ] {
        assert!(refused.contains(named), "{named} is named: {refused}");
    }
    Ok(())
}

#[test]
fn each_shipped_set_starts_alone_and_the_sets_for_messages_start_together()
-> Result<(), Box<dyn Error>> {
    let messages: Vec<Shipped> = shipped::messages::sets().collect();
    let alone = Shipped::all().map(|set| vec![set]);
    for sets in alone.chain([messages]) {
        let names: Vec<&str> = sets.iter().map(|set| set.name()).collect();
        let clashes: Vec<String> = claims::shared(&shipped::load(&sets)?)
            .iter()
            .map(claims::Shared::explain)
            .collect();
        assert!(clashes.is_empty(), "{names:?}: {clashes:#?}");
        assert_eq!(None, refusal(&names)?, "{names:?}");
    }
    Ok(())
}

#[tokio::test]
async fn two_contexts_over_one_template_are_refused_since_no_pin_tells_them_apart()
-> Result<(), Box<dyn Error>> {
    let (own, templates) = site(fixtures::DIAGNOSE_TEMPLATE_ID)?;
    let refused = run(own.path(), templates.path())
        .await
        .err()
        .ok_or("the pair is refused")?
        .to_string();
    for named in ["ferrobridge_facade.context", "second.context"] {
        assert!(refused.contains(named), "{named} is named: {refused}");
    }
    Ok(())
}

#[tokio::test]
async fn a_site_may_map_one_profile_over_two_templates_and_is_told_the_pin()
-> Result<(), Box<dyn Error>> {
    let (own, templates) = site(fixtures::DIAGNOSES_TEMPLATE_ID)?;
    let running = run(own.path(), templates.path()).await?;
    assert_eq!(2, running.len(), "{running:?}");
    let sets = [ferrobridge_server::facade::programs::read_set(own.path())?];
    let pairs = claims::shared(&sets);
    let [pair] = pairs.as_slice() else {
        return Err(format!("one pair shares a profile: {pairs:?}").into());
    };
    assert!(!pair.is_refused());
    let told = pair.explain();
    for named in [
        fixtures::DIAGNOSE_TEMPLATE_ID,
        fixtures::DIAGNOSES_TEMPLATE_ID,
        "X-FerroBRIDGE-Template-Id",
    ] {
        assert!(told.contains(named), "{named} is named: {told}");
    }
    Ok(())
}
