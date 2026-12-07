// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[fhirpath]`: the bounds every FHIRPath evaluation of the bridge runs
//! within, the evaluator's own defaults unless a deployment sets them.

use std::collections::BTreeMap;

use ferrobridge_fhirpath::eval::limits::Limits;
use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;

#[test]
fn the_bounds_are_the_evaluators_defaults_until_a_deployment_sets_them()
-> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(""), &BTreeMap::new())?.resolve(Process::Job)?;
    assert_eq!(settings.fhirpath, Limits::default());
    Ok(())
}

#[test]
fn a_deployment_sets_each_bound() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(
        Some(
            "[fhirpath]\noperations = 1000\nitems = 100\nstring_bytes = 4096\nrepeat_rounds = 10\ndepth = 64\n",
        ),
        &BTreeMap::new(),
    )?
    .resolve(Process::Job)?;
    assert_eq!(
        settings.fhirpath,
        Limits {
            operations: 1000,
            items: 100,
            string_bytes: 4096,
            repeat_rounds: 10,
            depth: 64,
        }
    );
    Ok(())
}

#[test]
fn the_environment_sets_a_bound() -> Result<(), Box<dyn std::error::Error>> {
    let environment = BTreeMap::from([(
        String::from("FERROBRIDGE__FHIRPATH__REPEAT_ROUNDS"),
        String::from("5"),
    )]);
    let settings = Config::from_sources(Some(""), &environment)?.resolve(Process::Job)?;
    assert_eq!(settings.fhirpath.repeat_rounds, 5);
    Ok(())
}

#[test]
fn an_unknown_key_refuses_to_boot() {
    assert!(Config::from_sources(Some("[fhirpath]\nseconds = 5\n"), &BTreeMap::new()).is_err());
}
