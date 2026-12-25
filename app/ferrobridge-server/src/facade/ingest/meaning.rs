// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A resource a client sends, held against what its composition holds.
//!
//! A `201` tells a client that its resource is in the record, so an element
//! that changes what the resource says has to be there with it
//! ([`fhirconnect::engine::kept`]). One that is not refuses the write before
//! the CDR is asked, and no setting turns that off. Every other element that
//! is not there is named beside the losses the mapping declared. The results
//! of a message have a check of their own ([`super::results`]).

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::kept::Weight;
use fhirconnect::engine::kept::missing;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use http::StatusCode;

use crate::facade::ingest::Provenance;
use crate::facade::ingest::Refused;
use crate::facade::ingest::plan::Mapped;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;

/// Returns a loss for each element of `inbound` that the composition
/// `program` built of it only leaves out, `arrived` naming the elements it
/// holds; none for a message, whose lane checks what it brought.
pub(super) fn left_out(
    provenance: &Provenance,
    (program, inbound): (&Loaded, &Inbound),
    arrived: &[Arrival],
) -> Vec<Warning> {
    if matches!(*provenance, Provenance::Message { .. }) {
        return Vec::new();
    }
    details(program, inbound.document(), arrived)
}

/// Returns a loss for each element of `document` that the composition only
/// leaves out.
pub(crate) fn details(program: &Loaded, document: &Value, arrived: &[Arrival]) -> Vec<Warning> {
    missing(program.program(), document, arrived)
        .iter()
        .filter(|missing| missing.weight() == Weight::Detail)
        .map(|missing| {
            Warning::new(
                Loss::NotStored,
                Location::default().with_fhir(missing.path()),
            )
        })
        .collect()
}

/// Checks that the composition `program` built of `inbound` says what the
/// resource says.
///
/// # Errors
///
/// Returns a `422` with an issue for each element whose loss changes what the
/// resource says.
pub(super) fn kept(
    provenance: &Provenance,
    (program, inbound): (&Loaded, &Inbound),
    arrived: &[Arrival],
) -> Result<(), Refused> {
    if matches!(*provenance, Provenance::Message { .. }) {
        return Ok(());
    }
    refused(changed(program, inbound.document(), arrived))
}

/// Checks [`kept`] for every entry of a Bundle, so nothing of it is committed
/// when one of them would be stored under another meaning.
///
/// # Errors
///
/// Returns a `422` with an issue for each such element of each entry.
pub(super) fn all_kept(provenance: &Provenance, mapped: &[Mapped]) -> Result<(), Refused> {
    if matches!(*provenance, Provenance::Message { .. }) {
        return Ok(());
    }
    refused(
        mapped
            .iter()
            .flat_map(|entry| {
                changed(&entry.program, entry.inbound.document(), &entry.arrived)
                    .into_iter()
                    .map(|issue| issue.at(entry.full_url.clone()))
            })
            .collect(),
    )
}

/// Returns an issue for each element of `document` whose loss changes what
/// the resource says.
pub(crate) fn changed(program: &Loaded, document: &Value, arrived: &[Arrival]) -> Vec<Issue> {
    missing(program.program(), document, arrived)
        .iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .map(issue)
        .collect()
}

/// Returns the refusal that carries `issues`, when there are any.
fn refused(issues: Vec<Issue>) -> Result<(), Refused> {
    if issues.is_empty() {
        return Ok(());
    }
    Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues))
}

/// Returns the issue that names `missing`.
fn issue(missing: &Missing) -> Issue {
    let what = missing.code().map_or_else(
        || String::from("this element"),
        |code| format!("the value `{code}`"),
    );
    Issue::error(IssueType::NotSupported)
        .diagnosing(format!(
            "the record has no place for {what}, and without it the record would say something else than the resource does, so nothing is stored"
        ))
        .at(missing.path())
}
