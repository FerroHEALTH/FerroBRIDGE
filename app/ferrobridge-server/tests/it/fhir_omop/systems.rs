// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which vocabulary a FHIR code system is looked up in: what the guide's own
//! maps show beside the loaded `CONCEPT` table, and what the site states over
//! it. No specification governs this: our own design. The concepts held here
//! are those the vendored guide names; the codes of another vocabulary are
//! invented.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::structuremap::engine::vocabulary::Systems;

use crate::structuremap::omop_guide::patched;

/// Returns the vocabulary and the code a `CONCEPT` table holds for each.
fn held(rows: &[(i32, &str, &str)]) -> BTreeMap<i32, (String, String)> {
    rows.iter()
        .map(|&(concept, vocabulary, code)| (concept, (vocabulary.to_owned(), code.to_owned())))
        .collect()
}

/// The LOINC system, whose codes the guide maps.
const LOINC: &str = "http://loinc.org";

/// Returns what `settled` reads `system` as, seen beside a vocabulary no
/// table names; `None` when it reads it as none.
fn read_as(settled: &Systems, system: &str) -> Option<String> {
    settled
        .disagreements(&Systems::default().with(system, "NONE OF THEM"))
        .pop()
        .map(|(_, vocabularies, _)| vocabularies)
}

#[test]
fn a_system_is_read_as_the_vocabulary_its_codes_are_held_in() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let settled = guide.evidence().settled(&held(&[
        (36_203_184, "LOINC", "85353-1"),
        // The guide maps the FHIR gender `male` to this one, whose own code is another.
        (8507, "Gender", "M"),
    ]));
    assert_eq!(Some(String::from("LOINC")), read_as(&settled, LOINC));
    let gender = "http://hl7.org/fhir/administrative-gender";
    assert_eq!(
        None,
        read_as(&settled, gender),
        "its concept is no evidence"
    );
    assert!(settled.holds(gender), "and the report may name it");
    assert!(
        !settled.holds("http://unitsofmeasure.org"),
        "the guide maps no unit, so the site states it"
    );
    Ok(())
}

#[test]
fn a_system_whose_codes_lie_in_two_vocabularies_is_settled_by_none() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let settled = guide.evidence().settled(&held(&[
        (36_203_184, "LOINC", "85353-1"),
        (3_024_171, "OTHER", "9279-1"),
    ]));
    assert_eq!(None, read_as(&settled, LOINC));
    Ok(())
}

#[test]
fn the_site_decides_over_what_the_maps_show() {
    let shown = Systems::default().with(LOINC, "LOINC");
    let stated = Systems::default().with(LOINC, "LOCAL");
    assert_eq!(
        vec![(
            LOINC.to_owned(),
            String::from("LOCAL"),
            String::from("LOINC")
        )],
        stated.disagreements(&shown),
        "the disagreement names both"
    );
    assert_eq!(stated, shown.overridden(&stated));
}
