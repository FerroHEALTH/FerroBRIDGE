// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A request that names the entry it maps: the program is selected by that
//! entry alone, and the other entries are the Bundle its references resolve
//! in.

use core::error::Error;

use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::seam::Seams;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::run;

use crate::operations::SUBJECT_CONTEXT;
use crate::operations::SUBJECT_PROFILE;
use crate::operations::bundle;
use crate::operations::condition;
use crate::operations::program_set;
use crate::operations::settings;

/// Returns the synthetic `Condition` claiming the subject profile, as `id`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition_as(id: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut resource = condition(SUBJECT_PROFILE)?;
    resource
        .as_object_mut()
        .ok_or("the Condition is a JSON object")?
        .insert(String::from("id"), serde_json::json!(id));
    Ok(resource)
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_bundle_of_two_mapped_resources_maps_the_one_the_request_names() -> Result<(), Box<dyn Error>> {
    let set = program_set(&[SUBJECT_CONTEXT])?;
    let two = || bundle(vec![condition_as("c-1")?, condition_as("c-2")?]);
    let unnamed = run::to_openehr(
        &set,
        &SCHEMAS,
        &Seams::default(),
        &settings(),
        &ToOpenehrRequest::new(two()?),
    )
    .expect_err("one run maps one resource");
    assert!(
        matches!(
            unnamed,
            OperationError::SeveralSubjectResources { count: 2, .. }
        ),
        "{unnamed:?}"
    );
    let named = run::to_openehr(
        &set,
        &SCHEMAS,
        &Seams::default(),
        &settings(),
        &ToOpenehrRequest::new(two()?).with_focus(1),
    )?;
    let built: serde_json::Value = serde_json::from_str(named.composition())?;
    assert_eq!(
        Some("c-2"),
        built
            .pointer("/feeder_audit/originating_system_item_ids/0/id")
            .and_then(serde_json::Value::as_str),
        "{built}"
    );
    Ok(())
}

#[test]
fn a_named_entry_the_bundle_does_not_hold_is_refused() -> Result<(), Box<dyn Error>> {
    let set = program_set(&[SUBJECT_CONTEXT])?;
    let error = run::to_openehr(
        &set,
        &SCHEMAS,
        &Seams::default(),
        &settings(),
        &ToOpenehrRequest::new(bundle(vec![condition_as("c-1")?])?).with_focus(3),
    )
    .expect_err("the Bundle holds one entry");
    assert!(
        matches!(
            error,
            OperationError::Focus {
                index: 3,
                entries: 1
            }
        ),
        "{error:?}"
    );
    assert_eq!("invalid", error.issue_type());
    Ok(())
}
