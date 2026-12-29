// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An order whose medicine reached the composition under no name.
//!
//! CKM `INSTRUCTION.medication_order.v3` requires the medication item (`at0070`), and an
//! order of nothing would stand in the list of what a patient takes. The name is a
//! `CodeableConcept`, what names the `Medication` the order references
//! ([`crate::engine::medicine`]), or the words of that reference where the `Medication` is not
//! there. No specification says what to do with an order that has none: our own design, which
//! stores no such order and tells its sender.

use fhir_types::codec::Value;

use super::covers;
use super::paths_of;
use super::turned::Taken;
use super::turned::Turned;
use super::turned::taken;
use super::worded::is_named;
use super::worded::medicine_of;
use crate::engine::arrival::Arrival;
use crate::engine::medicine;

/// The element of an order that names its medicine.
const MEDICINE: &str = "MedicationRequest.medication";

/// The words of the reference to a medicine.
const IN_WORDS: &str = "MedicationRequest.medication.display";

/// Returns the element that names the medicine, for each order a run took of which `arrived` says
/// that the composition holds no such name.
///
/// It asks of the resources [`super::turned::turned`] asks of: `document`, what that contains and
/// what `entry` answers, with its place, for a literal reference.
#[must_use]
pub fn orders<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    arrived: &[Arrival],
) -> Vec<Turned> {
    let of = |literal: &str| entry(literal).map(|(_, resource)| resource);
    (taken(document, entry, arrived).iter())
        .filter(|one| is_an_order(one.resource) && !has_a_name(one, &of, arrived))
        .map(|one| Turned::nameless(one.entry, String::from(MEDICINE)))
        .collect()
}

/// Whether `resource` is an order of a medicine.
fn is_an_order(resource: &Value) -> bool {
    resource.get("resourceType").and_then(Value::as_str) == Some("MedicationRequest")
}

/// Whether `arrived` says that the composition holds a name of the medicine of the order `one`.
fn has_a_name<'a>(
    one: &Taken<'a>,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
    arrived: &[Arrival],
) -> bool {
    let holds = |reference: Option<&str>, outer: &str| {
        let held = paths_of(arrived, reference);
        held.iter().any(|path| covers(outer, path))
    };
    let own = one.reference.as_deref();
    let by_its_resource = medicine_of(one.resource, entry).is_some_and(|(literal, medicine)| {
        let reference = one.resource.get("medicationReference");
        let label = (reference.and_then(Value::as_object)).and_then(medicine::label_of);
        medicine::named(medicine, label).is_some() && holds(Some(literal), "Medication.code")
    });
    let by_its_code = (one.resource.get("medicationCodeableConcept"))
        .is_some_and(|concept| is_named(concept) && holds(own, MEDICINE));
    by_its_resource || by_its_code || holds(own, IN_WORDS)
}
