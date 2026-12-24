// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The reference to the message's patient that R4 requires of a resource.
//!
//! The guide's maps write no reference from what a message says to whom it
//! says it of, and leave the relationships between the resources of one
//! message to the implementer (`mapping_guidelines.md`). A resource whose R4
//! definition requires its `patient` or `subject`, an `Immunization` among
//! them, would be left out for lacking it, so it refers to the one `Patient`
//! the message builds. No specification governs which one: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;

use crate::map::run::Resource;

/// The elements R4 names the patient of a resource by.
const PATIENT: [&str; 2] = ["patient", "subject"];

/// Refers each resource of `documents` that requires its patient, and names
/// none, to the message's one `Patient`.
///
/// A message with no `Patient` or with several says of none of them whose the
/// resource is, so nothing is written then.
pub(super) fn refer(documents: &mut [(&Resource, Value)]) {
    let mut patients = documents
        .iter()
        .filter(|(resource, _)| resource.type_name == "Patient")
        .map(|(resource, _)| resource.full_url.clone());
    let (Some(patient), None) = (patients.next(), patients.next()) else {
        return;
    };
    for (resource, document) in documents {
        let Value::Object(object) = document else {
            continue;
        };
        let required = PATIENT.into_iter().find(|name| {
            SCHEMAS
                .element(&format!("{}.{name}", resource.type_name))
                .is_some_and(|(_, field)| {
                    field.min > 0 && !field.many && field.types == ["Reference"]
                })
        });
        if let Some(element) = required
            && !object.contains_key(element)
        {
            let reference =
                BTreeMap::from([(String::from("reference"), Value::String(patient.clone()))]);
            object.insert(String::from(element), Value::Object(reference));
        }
    }
}
