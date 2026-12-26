// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a context that gives way takes with it.
//!
//! Of two contexts over one template the one that creates the resources of the
//! other goes out in its place (`Program::creates_every`), so an element only
//! the other maps would be lost at the receiver, as the order number of a
//! laboratory report once was. No specification governs it: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::model::ast::keyword::DataType;
use fhirconnect::model::ast::keyword::Direction;
use fhirconnect::model::semantic::MappingCodeRegistry as _;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::mapping::Derived;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::FhirTarget;
use fhirconnect::resolve::program::target::Target;

use crate::one_place::shipped_but;

/// Returns the element `target` names, below the resource it is in.
fn element(target: &FhirTarget) -> String {
    format!("{} {}", target.resolved().resource(), target.expression())
}

/// Returns the place in the record `mapping` reads, and whether it asks a
/// condition of it.
fn source(mapping: &Mapping) -> String {
    let place = mapping.openehr().map_or_else(String::new, |target| {
        format!(
            " from {} {}",
            target.node().aql_path().as_str(),
            target.tail()
        )
    });
    let asks = if mapping.openehr_condition().is_some() {
        " (under a condition)"
    } else {
        ""
    };
    format!("{place}{asks}")
}

/// Collects each element `mappings` write out of openEHR, with where its value
/// comes from.
fn written(mappings: &[Mapping], found: &mut BTreeSet<String>) {
    let inward = Some(Direction::FhirToOpenehr);
    for mapping in mappings {
        if mapping.direction() == inward {
            continue;
        }
        for row in mapping.manual() {
            if row.direction() == inward {
                continue;
            }
            for path in row.fhir() {
                if let Target::Fhir(target) = path.target() {
                    let (element, value) = (element(target), path.value());
                    found.insert(format!("{element} = {value}{}", source(mapping)));
                }
            }
        }
        let anchors = mapping.data_type() == Some(DataType::None)
            || matches!(mapping.derived(), Some(Derived::Anchor));
        let whole = mapping.fhir().map(element);
        match mapping.method() {
            Method::Value => {
                if let Some(element) = whole.filter(|_| !anchors && mapping.manual().is_empty()) {
                    found.insert(format!("{element}{}", source(mapping)));
                }
            }
            Method::Programmed { code, .. } => {
                // One that only chooses an entry leaves the writing to the rows below it.
                if let Some(element) = whole.filter(|_| !(anchors && Library.chooses(code))) {
                    found.insert(format!("{element} by {code}{}", source(mapping)));
                }
            }
            Method::Reference { resource, mappings } => {
                found.insert(format!("{} names a {resource}", whole.unwrap_or_default()));
                written(mappings, found);
            }
            Method::Slot { mappings, .. } | Method::SlotContext { mappings, .. } => {
                written(mappings, found);
            }
            Method::Link { .. } | Method::Participation { .. } => {
                found.extend(whole.map(|element| format!("{element}{}", source(mapping))));
            }
        }
        written(mapping.followed_by(), found);
    }
}

/// Returns each element `program` writes out of openEHR.
fn elements(program: &Program) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for root in program.roots() {
        written(root.mappings(), &mut found);
    }
    found
}

#[tokio::test]
async fn a_context_gives_way_only_to_one_that_maps_every_element_it_maps()
-> Result<(), Box<dyn Error>> {
    let mut gave_way = BTreeSet::new();
    let mut lost = BTreeMap::new();
    for apart in ["annex-x", "laboratory"] {
        let programs = shipped_but(apart).await?;
        for part in programs.programs() {
            for whole in programs.programs() {
                if !whole.creates_every(part) {
                    continue;
                }
                let own = elements(part);
                assert!(!own.is_empty(), "{} writes nothing", part.context());
                gave_way.insert(part.context().as_str().to_owned());
                let missing: Vec<String> = own.difference(&elements(whole)).cloned().collect();
                if !missing.is_empty() {
                    lost.insert(
                        format!("{} to {}", part.context(), whole.context()),
                        missing,
                    );
                }
            }
        }
    }
    for expected in [
        "ferrobridge_ehds_laboratory_observation.context",
        "ferrobridge_ehds_specimen.context",
        "ferrobridge_eu_laboratory.context",
        "ferrobridge_hl7v2_laboratory_result.context",
    ] {
        assert!(gave_way.contains(expected), "{expected}: {gave_way:?}");
    }
    assert!(lost.is_empty(), "elements that no longer go out: {lost:#?}");
    Ok(())
}
