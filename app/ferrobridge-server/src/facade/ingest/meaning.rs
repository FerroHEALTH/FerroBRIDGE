// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A resource a client sends, held against what its composition or its party
//! holds.
//!
//! A `201` tells a client that its resource is in the record, so an element
//! that changes what the resource says has to come back with it
//! ([`fhirconnect::engine::kept`]). One that does not refuses the write before
//! the CDR is asked, and no setting turns that off. Every other element that
//! does not is named beside the losses the mapping declared. The results of a
//! message have a check of their own ([`super::results`]).

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::kept::Weight;
use fhirconnect::engine::kept::missing;
use fhirconnect::engine::kept::settled::may_come_back;
use fhirconnect::engine::kept::settled::settled;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::engine::terminology::Terminology;
use fhirconnect::engine::traverse::error::EngineError;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::party::CanonicalParty;

use crate::facade::engine;
use crate::facade::ingest::Refused;
use crate::facade::ingest::plan::Mapped;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::terminology::Direction;
use crate::terminology::Translator;

/// Returns each element of `document` that does not come back from the
/// composition `program` built of it.
///
/// An element no value came from may come back all the same, so the
/// composition is mapped back out when the program writes one of them. A
/// resource that is stored whole, or that lost only what no mapping knows,
/// costs no second run.
///
/// # Errors
///
/// Returns the [`EngineError`] of a terminology server that did not answer,
/// since what comes back is then not known.
pub(crate) async fn not_kept(
    (translator, demographics): (&Translator, &dyn Demographics),
    program: &Loaded,
    document: &Value,
    built: &Outcome<CanonicalComposition>,
) -> Result<Vec<Missing>, EngineError> {
    held(
        translator,
        program,
        (document, built.arrived()),
        |terminology| {
            engine::outbound(
                program.program(),
                program.index(),
                built.value(),
                &DerivedIdentity,
                terminology,
                demographics,
            )
        },
    )
    .await
}

/// Returns each element of `document` that does not come back from the party
/// `program` built of it, as [`not_kept`] does for a composition.
///
/// # Errors
///
/// Returns the errors of [`not_kept`].
pub(crate) async fn not_kept_of_party(
    (translator, demographics): (&Translator, &dyn Demographics),
    program: &Loaded,
    document: &Value,
    built: &Outcome<CanonicalParty>,
) -> Result<Vec<Missing>, EngineError> {
    held(
        translator,
        program,
        (document, built.arrived()),
        |terminology| {
            engine::party_outbound(
                program.program(),
                program.index(),
                built.value(),
                terminology,
                demographics,
            )
        },
    )
    .await
}

/// Returns what `document` lost, `arrived` naming what reached a value and `back`
/// mapping the record out again.
async fn held(
    translator: &Translator,
    program: &Loaded,
    (document, arrived): (&Value, &[Arrival]),
    back: impl FnMut(&dyn Terminology) -> Result<Outcome<Value>, EngineError>,
) -> Result<Vec<Missing>, EngineError> {
    let missing = missing(program.program(), document, arrived);
    if !may_come_back(program.program(), document, &missing) {
        return Ok(missing);
    }
    let back = translator.run(Direction::ToFhir, back).await;
    match back {
        Ok(back) => Ok(settled(missing, document, back.value(), back.created())),
        Err(error) if crate::terminology::failed_upstream(&error) => Err(error),
        // NOTE: no specification governs this: our own design; a record no reader can read
        // back shows none of its values, so each element that reached nothing stays missing.
        Err(_) => Ok(missing),
    }
}

/// Returns a loss for each of `missing` that the composition only leaves out.
pub(crate) fn details(missing: &[Missing]) -> impl Iterator<Item = Warning> + '_ {
    missing
        .iter()
        .filter(|missing| missing.weight() == Weight::Detail)
        .map(|missing| {
            Warning::new(
                Loss::NotStored,
                Location::default().with_fhir(missing.path()),
            )
        })
}

/// Checks that nothing `missing` names changes what the resource says.
///
/// # Errors
///
/// Returns a `422` with an issue for each element that does.
pub(crate) fn kept(missing: &[Missing]) -> Result<(), Refused> {
    refused(changed(missing).collect())
}

/// Checks [`kept`] for every entry of a Bundle, so nothing of it is committed
/// when one of them would be stored under another meaning.
///
/// # Errors
///
/// Returns a `422` with an issue for each such element of each entry.
pub(super) fn all_kept(mapped: &[Mapped]) -> Result<(), Refused> {
    refused(
        mapped
            .iter()
            .flat_map(|entry| changed(&entry.missing).map(|issue| issue.at(entry.full_url.clone())))
            .collect(),
    )
}

/// Returns an issue for each of `missing` whose loss changes what the resource
/// says.
pub(crate) fn changed(missing: &[Missing]) -> impl Iterator<Item = Issue> + '_ {
    missing
        .iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .map(issue)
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
    let path = missing.path();
    let what = missing.code().map_or_else(
        || format!("`{path}`"),
        |code| format!("the value `{code}` of `{path}`"),
    );
    Issue::error(IssueType::NotSupported)
        .diagnosing(format!(
            "the record has no place for {what}, and without it the record would say something else than the resource does, so nothing is stored"
        ))
        .at(path)
}
