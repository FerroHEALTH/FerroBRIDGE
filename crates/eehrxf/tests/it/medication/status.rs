// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received prescription whose status has no place in the composition. R4
//! lets no receiver ignore a modifier
//! (<https://hl7.org/fhir/R4/conformance-rules.html#isModifier>), so one that
//! says the medicine is not to be given is refused, and one that says what an
//! order without a status says is stored and named.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::mapped::{REQUEST, held, mapping, request};

/// Returns the refusal of `resource`, with every cause it names.
fn refused(resource: &Value) -> Result<String, Box<dyn Error>> {
    let error = match held(&mapping(REQUEST)?, resource) {
        Ok(stored) => return Err(format!("it is stored: {stored:?}").into()),
        Err(error) => error,
    };
    let mut said = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        said.push_str(": ");
        said.push_str(&inner.to_string());
        cause = inner.source();
    }
    Ok(said)
}

#[test]
fn an_order_that_is_not_to_be_carried_out_is_refused() -> Result<(), Box<dyn Error>> {
    for status in ["cancelled", "entered-in-error", "stopped", "draft"] {
        let mut order = request();
        order["status"] = json!(status);
        let said = refused(&order)?;
        assert!(
            said.contains(&format!("`{status}` of `MedicationRequest.status`")),
            "{said}"
        );
    }
    let mut order = request();
    order["doNotPerform"] = json!(true);
    let said = refused(&order)?;
    assert!(said.contains("MedicationRequest.doNotPerform"), "{said}");
    Ok(())
}

#[test]
fn an_active_order_is_stored_and_its_status_named() -> Result<(), Box<dyn Error>> {
    let mut order = request();
    order["status"] = json!("active");
    let (composition, _) = held(&mapping(REQUEST)?, &order)?;
    let composition: Value = serde_json::from_str(&composition)?;
    let declared = &composition["feeder_audit"]["feeder_system_audit"]["other_details"];
    assert!(
        declared.to_string().contains("MedicationRequest.status"),
        "the record says its status is not in it: {declared}"
    );
    Ok(())
}
