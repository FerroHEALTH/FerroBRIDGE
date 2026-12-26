// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a read of a merged `Patient` says about the one that stands in its
//! place.
//!
//! FHIR R4: a resource with a `replaced-by` link "must no longer be used",
//! and the link "points forward to another patient resource that must be used
//! in lieu" (<https://hl7.org/fhir/R4/valueset-link-type.html>). Who survived is
//! the identity source's to say ([`crate::identity_source::merged`]): the
//! identity map holds one person for both patients after a merge.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;

use crate::facade::context::Context;
use crate::facade::ingest::Refused;
use crate::facade::ingest::refusal::store_refusal;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::patients::on_behalf;
use crate::facade::reply::Refusal;
use crate::identity::subject::{PATIENT, Subject};
use crate::identity_source::merged::{REPLACED_BY, Survivor};

/// Writes `active` false and the `replaced-by` link into `resource`, the
/// `Patient` of the party `id`, when the identity source says that it was
/// merged into another one.
///
/// # Errors
///
/// Returns a `502` when the identity source is to be asked and does not
/// answer: a read never says that a patient stands when nobody could say so.
pub(super) async fn named(
    cx: &Context<'_>,
    id: &str,
    resource: &mut Object,
) -> Result<(), Refusal> {
    let link = &cx.facade.settings().subject;
    // NOTE: a Patient with no identifier the source is asked by legitimately cannot be merged there.
    let Ok(Subject::Identified(number)) = link.patient(&Value::Object(resource.clone())) else {
        return Ok(());
    };
    let on_behalf = on_behalf(cx.access);
    let identity = link.identity();
    let Some(survivor) = identity
        .survivor(&number, &on_behalf)
        .await
        .map_err(|error| {
            Refused::new(
                StatusCode::BAD_GATEWAY,
                Issue::error(IssueType::Exception)
                    .diagnosing(ferrohealth_server::run::chain(&error)),
            )
        })?
    else {
        return Ok(());
    };
    resource.insert(String::from("active"), Value::Bool(false));
    let person = identity
        .recorded(&number, &on_behalf)
        .await
        .map_err(|error| crate::facade::patients::refused(&error))?;
    let address = match person {
        Some(person) => cx
            .facade
            .store()
            .party_of(person.current())
            .await
            .map_err(|error| store_refusal(&error))?
            .filter(|party| party != id),
        None => None,
    };
    if let Some(other) = other(
        address.as_deref(),
        &survivor,
        identity.source_domains().accepted(),
    ) {
        let replaced = Object::from_iter([
            (String::from("other"), Value::Object(other)),
            (
                String::from("type"),
                Value::String(String::from(REPLACED_BY)),
            ),
        ]);
        resource.insert(
            String::from("link"),
            Value::Array(vec![Value::Object(replaced)]),
        );
    }
    Ok(())
}

/// Returns the reference to the survivor: its address when the bridge knows
/// one, and its identifier in the first of `domains` it has one in.
fn other(address: Option<&str>, survivor: &Survivor, domains: &[String]) -> Option<Object> {
    let mut reference = Object::new();
    if let Some(address) = address {
        reference.insert(
            String::from("reference"),
            Value::String(format!("{PATIENT}/{address}")),
        );
    }
    if let Some((system, value)) = survivor.in_domains(domains) {
        let identifier = Object::from_iter([
            (String::from("system"), Value::String(system.to_owned())),
            (String::from("value"), Value::String(value.to_owned())),
        ]);
        reference.insert(String::from("identifier"), Value::Object(identifier));
    }
    (!reference.is_empty()).then_some(reference)
}
