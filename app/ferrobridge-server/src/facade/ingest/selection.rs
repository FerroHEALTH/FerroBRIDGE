// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which program an inbound resource runs, and whether that one writes.

use fhirconnect::resolve::program::binding::TemplateId;
use http::StatusCode;

use super::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::programs::Programs;
use crate::facade::request::Inbound;

/// Selects the program one inbound resource runs, pinned by `pin`.
///
/// # Errors
///
/// Returns a `422` [`Refused`] located at `Resource.meta.profile` when no
/// program, or more than one, answers; an ambiguous choice lists the
/// candidates the `templateId` pin can name. A program whose template is held
/// answers `503` ([`Programs::ready`]), and one that only reads
/// ([`fhirconnect::resolve::program::Program::read_only`]) answers `405`.
pub fn select<'p>(
    programs: &'p Programs,
    inbound: &Inbound,
    pin: Option<&TemplateId>,
) -> Result<&'p Loaded, Refused> {
    let selected = programs.select(inbound.profiles(), pin).map_err(|error| {
        let candidates = programs.candidates(inbound.profiles());
        let issue = if candidates.len() > 1 {
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "{error}; name the template of one of them in the header X-FerroBRIDGE-Template-Id"
            ))
        } else {
            Issue::error(IssueType::NotSupported).diagnosing(error.to_string())
        };
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            issue.at("Resource.meta.profile"),
        )
    })?;
    programs.ready(selected)?;
    if let Some(issue) = only_reads(selected) {
        return Err(Refused::new(StatusCode::METHOD_NOT_ALLOWED, issue));
    }
    Ok(selected)
}

/// Returns the issue of a write through `selected` when its program writes nothing
/// into openEHR ([`fhirconnect::resolve::program::Program::read_only`]).
///
/// A run of it would build a composition that holds nothing of the resource and
/// name no loss, so every way in asks this first. No specification governs the
/// refusal: our own design.
pub(super) fn only_reads(selected: &Loaded) -> Option<Issue> {
    let program = selected.program();
    program.read_only().then(|| {
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the context {} derives {} from the record and writes nothing into openEHR, so the \
             resource is read-only",
            program.context().as_str(),
            program.resource().as_str()
        ))
    })
}
