// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The words a sender has for a medicine or a ward beside the name the record holds.
//!
//! A `Medication` with a code keeps the name of that code, and its product name or the words of the
//! reference to it can say more, such as a strength. HDR 1.0.0 `medication-obl-eu-hdr` gives the
//! product name `SHALL:display`, and the template has no place for either, so the comment shows
//! them to the reader of the record: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::medicine;
use fhirconnect::engine::member;

use crate::receive::reference::Entry;
use crate::receive::reference::Target;
use crate::receive::reference::resolve_in;

/// The words of the reference of an order or a dispense to its medicine.
const OF_A_MEDICINE: [&str; 2] = [
    "MedicationRequest.medication.display",
    "MedicationDispense.medication.display",
];

/// Whether `path` is the words of a reference that the comment shows with their value.
pub(super) fn is_shown(path: &str) -> bool {
    OF_A_MEDICINE.contains(&path)
        || (path.starts_with("Encounter.location") && path.ends_with(".display"))
}

/// Returns a line for each medicine and each ward of `entries` that its sender has other words
/// for, `is_stored` saying of the entry at a place that the record holds it.
pub(super) fn shown(entries: &[Entry<'_>], is_stored: &dyn Fn(usize) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    for (holder, entry) in entries.iter().enumerate().filter(|(at, _)| is_stored(*at)) {
        match entry.resource.zip(entry.resource_type()) {
            Some((order, "MedicationRequest" | "MedicationDispense")) => {
                lines.extend(of_the_medicine(order, entries, holder));
            }
            Some((stay, "Encounter")) => lines.extend(of_the_wards(stay, entries, holder)),
            _ => {}
        }
    }
    lines
}

/// Returns the lines of the medicine the `order` of the entry at `holder` references.
fn of_the_medicine(order: &Object, entries: &[Entry<'_>], holder: usize) -> Vec<String> {
    let reference = order.get("medicationReference").and_then(Value::as_object);
    let Some(medicine) = reference.and_then(|held| target(order, held, entries, holder)) else {
        return Vec::new();
    };
    let label = reference.and_then(medicine::label_of);
    let Some(name) = medicine::named(&medicine, label) else {
        return Vec::new();
    };
    let product = medicine::product(&medicine).map(|(_, product)| product);
    [
        ("Other words of the sender for the medicine", label),
        ("Product name the sender gives the medicine", product),
    ]
    .into_iter()
    .filter_map(|(lead, words)| Some((lead, words?)))
    .filter(|(_, words)| medicine::says_otherwise(words, &name))
    .map(|(lead, words)| format!("{lead} \"{name}\": \"{words}\""))
    .collect()
}

/// Returns the lines of the wards of the `stay` of the entry at `holder`.
fn of_the_wards(stay: &Object, entries: &[Entry<'_>], holder: usize) -> Vec<String> {
    let wards = stay.get("location").and_then(Value::as_array);
    (wards.unwrap_or_default().iter())
        .filter_map(|ward| {
            let reference = ward.get("location")?.as_object()?;
            let name = member::name_of(&target(stay, reference, entries, holder)?)?;
            let label = medicine::label_of(reference)?;
            medicine::says_otherwise(label, &name)
                .then(|| format!("Other words of the sender for the ward \"{name}\": \"{label}\""))
        })
        .collect()
}

/// Returns the resource that `reference`, held by `resource` of the entry at `holder`, names.
fn target(
    resource: &Object,
    reference: &Object,
    entries: &[Entry<'_>],
    holder: usize,
) -> Option<Value> {
    // NOTE: a reference that resolves to no entry is no error here: its words are the name.
    match resolve_in(entries, holder, reference).ok()? {
        Target::Entry(at) => Some(Value::Object(entries.get(at)?.resource?.clone())),
        Target::Contained { id, .. } => (resource.get("contained")?.as_array()?.iter())
            .find(|held| held.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .cloned(),
    }
}
