// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Two entries of a list that end in one place of the composition never leave a
//! value of one beside a value of the other.
//!
//! `recurrence/TransformingList.adoc` maps the last entry of a list whose place
//! holds one, and says nothing of an entry that fills several nodes: that the
//! last one then stands alone, and that the others are named as displaced, is
//! our own design.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_openehr;

use crate::laws;
use crate::support::compiled;
use crate::support::template;

/// Maps a synthetic `Condition` with `notes`, and returns the paths of the
/// notes' elements that the composition holds and of those it lost.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mapped(notes: &str) -> Result<(Vec<String>, Vec<String>), Box<dyn Error>> {
    let mut condition: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    condition
        .as_object_mut()
        .ok_or("the synthetic Condition is an object")?
        .insert(String::from("note"), serde_json::from_str(notes)?);
    let built = to_openehr(
        &*compiled("ferrobridge_shared_place")?,
        &SCHEMAS,
        &template()?,
        &Value::from_serde_json(condition),
        &Seams::default(),
        &laws::defaults(),
        &CallContext::new(),
    )?;
    let notes = |of: &[Arrival]| {
        of.iter()
            .filter_map(|one| one.location().fhir())
            .filter(|path| path.starts_with("Condition.note"))
            .map(String::from)
            .collect()
    };
    Ok((notes(built.arrived()), notes(built.displaced())))
}

#[test]
fn a_time_of_the_first_note_never_stands_beside_the_text_of_the_second()
-> Result<(), Box<dyn Error>> {
    let (held, lost) = mapped(
        r#"[
        { "time": "2026-09-12T06:00:00Z" },
        { "text": "The second synthetic note" }
    ]"#,
    )?;
    assert_eq!(held, ["Condition.note[1].text"]);
    assert_eq!(lost, ["Condition.note[0].time"]);
    Ok(())
}

#[test]
fn a_text_of_the_first_note_never_stands_beside_the_time_of_the_second()
-> Result<(), Box<dyn Error>> {
    let (held, lost) = mapped(
        r#"[
        { "text": "The first synthetic note" },
        { "time": "2026-09-12T06:00:00Z" }
    ]"#,
    )?;
    assert_eq!(held, ["Condition.note[1].time"]);
    assert_eq!(lost, ["Condition.note[0].text"]);
    Ok(())
}

#[test]
fn one_note_keeps_its_time_and_its_text() -> Result<(), Box<dyn Error>> {
    let (held, lost) = mapped(
        r#"[
        { "time": "2026-09-12T06:00:00Z", "text": "One synthetic note" }
    ]"#,
    )?;
    assert_eq!(held, ["Condition.note[0].time", "Condition.note[0].text"]);
    assert!(lost.is_empty(), "{lost:?}");
    Ok(())
}
