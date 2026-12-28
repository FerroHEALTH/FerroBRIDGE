// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The identifier several requests share, on its way into an order and out of it.
//!
//! R4 `MedicationRequest.groupIdentifier` is "a shared identifier common to all
//! requests that were authorized more or less simultaneously by a single
//! author", and `INSTRUCTION.medication_order` has one element for that one and
//! for the identifier of a request. Each request is stored as an order of its
//! own, so the shared one says what it is by its type, `PGN` of HL7 v2-0203
//! ("Placer Group Number", "Unique identifier assigned to a group of orders by
//! the placer application"), and never comes back as the identifier of one
//! medicine. The type is the record's own mark: `groupIdentifier` says the same
//! by its name, so it goes out without one nobody may have stated. No
//! specification defines the function: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::identifier::Identifier;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;

use crate::engine::lens::Lens as _;
use crate::engine::lens::party::IdentifierLens;
use crate::engine::library::datum;
use crate::engine::library::encode;
use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;
use crate::engine::traverse::functions::SELF_PORT;

/// The function of the identifier several requests share.
pub const GROUP_IDENTIFIER: &str = "groupIdentifier";

/// The one port, the identifier of the order.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The type of a shared identifier, as `DV_IDENTIFIER.type` holds a coding
/// (FHIRconnect `String.adoc`, §Coding).
pub const GROUP_TYPE: &str = "http://terminology.hl7.org/CodeSystem/v2-0203::PGN";

/// The class of the identifier of an order.
const CLASS: &str = "DV_IDENTIFIER";

/// Returns the identifier of the order as the one its requests share: that of an
/// order of several, or one that came in as shared. `None` for any other, which is
/// the identifier of the one request.
///
/// # Errors
///
/// Returns [`MappingCodeError::Cell`] when the cell refuses the identifier.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let Some(mut held) = port_value::<DvIdentifier>(GROUP_IDENTIFIER, ports, SELF_PORT)? else {
        return Ok(None);
    };
    let typed_as_shared = held.r#type.as_deref() == Some(GROUP_TYPE);
    if !typed_as_shared && !ports.is_one_of_several() {
        return Ok(None);
    }
    if typed_as_shared {
        held.r#type = None;
    }
    let shared = IdentifierLens
        .get(&held)
        .map_err(|source| super::cell(GROUP_IDENTIFIER, source))?;
    encode(GROUP_IDENTIFIER, &shared).map(Some)
}

/// Stores a shared identifier as one, typed [`GROUP_TYPE`].
///
/// One the sender typed as something else is stored nowhere, since the order
/// holds one type and either would be lost; the run then names it as left out,
/// as it does an identifier with no value.
///
/// # Errors
///
/// Returns [`MappingCodeError::FhirDecode`] when the element is no
/// `Identifier`, and [`MappingCodeError::Cell`] when the cell refuses it.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let sent: Identifier = super::decode(GROUP_IDENTIFIER, "Identifier", element)?;
    if sent
        .value
        .as_ref()
        .is_none_or(|value| value.value.is_none())
    {
        return Ok(Ports::new());
    }
    let typed = sent.r#type.is_some();
    let mut held = IdentifierLens
        .put(&sent, None)
        .map_err(|source| super::cell(GROUP_IDENTIFIER, source))?;
    if typed && held.r#type.as_deref() != Some(GROUP_TYPE) {
        return Ok(Ports::new());
    }
    held.r#type = Some(String::from(GROUP_TYPE));
    Ok(Ports::new().with(SELF_PORT, datum(CLASS, &held)))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;
    use serde_json::json;

    use super::GROUP_TYPE;
    use super::to_fhir;
    use super::to_openehr;
    use crate::engine::traverse::functions::Datum;
    use crate::engine::traverse::functions::Ports;
    use crate::engine::traverse::functions::SELF_PORT;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_shared_identifier_is_stored_as_one_and_another_type_is_not_replaced() {
        let stored = |sent: serde_json::Value| {
            let ports = to_openehr(&Value::from_serde_json(sent)).expect("it reads");
            ports.get(SELF_PORT).map(|held| held.value().clone())
        };
        let system = "http://example.org/fhir/sid/ferrobridge-prescriptions";
        let held = stored(json!({ "system": system, "value": "synthetic-1" }))
            .expect("the identifier is stored");
        assert_eq!(json!(system), held["issuer"], "{held}");
        assert_eq!(json!("synthetic-1"), held["id"], "{held}");
        assert_eq!(json!(GROUP_TYPE), held["type"], "{held}");
        let typed = json!({ "type": { "text": "requisition" }, "value": "synthetic-1" });
        assert_eq!(None, stored(typed));
        assert_eq!(None, stored(json!({ "system": system })));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_shared_identifier_goes_out_without_the_type_that_marks_it() {
        let given = |kind: Option<&str>, several: bool| {
            let mut held = json!({ "_type": "DV_IDENTIFIER", "id": "synthetic-1" });
            if let Some(kind) = kind {
                held["type"] = json!(kind);
            }
            let ports = Ports::new()
                .with(SELF_PORT, Datum::new("DV_IDENTIFIER", held))
                .of_several(several);
            to_fhir(&ports).expect("it reads")
        };
        let shared = Some(Value::from_serde_json(json!({ "value": "synthetic-1" })));
        assert_eq!(shared, given(Some(GROUP_TYPE), false));
        assert_eq!(shared, given(Some(GROUP_TYPE), true));
        assert_eq!(shared, given(None, true));
        assert_eq!(None, given(None, false), "it is the one request's own");
        let typed = json!({ "type": { "text": "requisition" }, "value": "synthetic-1" });
        assert_eq!(
            Some(Value::from_serde_json(typed)),
            given(Some("requisition"), true)
        );
    }
}
