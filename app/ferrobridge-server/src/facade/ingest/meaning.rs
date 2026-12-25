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
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;

/// Checks that the composition `program` built of `inbound` says what the
/// resource says, `arrived` naming the elements it holds, and returns a loss
/// for each element it only leaves out.
///
/// # Errors
///
/// Returns a `422` with an issue for each element whose loss changes what the
/// resource says.
pub(super) fn kept(
    provenance: &Provenance,
    (program, inbound): (&Loaded, &Inbound),
    arrived: &[Arrival],
) -> Result<Vec<Warning>, Refused> {
    if matches!(*provenance, Provenance::Message { .. }) {
        return Ok(Vec::new());
    }
    let (changed, left_out): (Vec<Missing>, Vec<Missing>) =
        missing(program.program(), inbound.document(), arrived)
            .into_iter()
            .partition(|missing| missing.weight() == Weight::Meaning);
    if changed.is_empty() {
        return Ok(left_out
            .iter()
            .map(|missing| {
                Warning::new(
                    Loss::NotStored,
                    Location::default().with_fhir(missing.path()),
                )
            })
            .collect());
    }
    Err(Refused::of(
        StatusCode::UNPROCESSABLE_ENTITY,
        changed.iter().map(issue).collect(),
    ))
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
