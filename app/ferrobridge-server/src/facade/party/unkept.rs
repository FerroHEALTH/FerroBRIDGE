// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An element of a person or an organisation that the record has no place for and
//! that changes what the resource says, and what its sender can do.
//!
//! A write with one is refused ([`crate::facade::ingest::meaning`]). A sender who
//! reads only that there is no place for it takes it out and sends the rest,
//! which for a merged patient registers a patient in use that nobody can tell
//! from the one who survived. So each type of `Patient.link`
//! (<https://hl7.org/fhir/R4/valueset-link-type.html>) and `Patient.active` say
//! what to do. No specification governs the words: our own design.

use fhir_types::codec::Value;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::kept::Weight;

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// Returns an issue for each of `missing` whose loss changes what `document`
/// says.
pub(crate) fn issues(document: &Value, missing: &[Missing]) -> Vec<Issue> {
    missing
        .iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .map(|missing| issue(document, missing))
        .collect()
}

/// Returns the issue that names `missing`, an element of `document`.
fn issue(document: &Value, missing: &Missing) -> Issue {
    let path = missing.path();
    let what = missing.code().map_or_else(
        || format!("`{path}`"),
        |code| format!("the value `{code}` of `{path}`"),
    );
    let advice = advice(document, path).map_or_default(|advice| format!(". {advice}"));
    Issue::error(IssueType::NotSupported)
        .diagnosing(format!(
            "the record has no place for {what}. It would then say something else than the resource does, so nothing is stored{advice}"
        ))
        .at(path)
}

/// Returns what the sender of `document` can do about the element at `path`,
/// `None` where nothing is known of it.
fn advice(document: &Value, path: &str) -> Option<&'static str> {
    let element = path.strip_prefix("Patient.")?;
    if element == "active" {
        return Some("Without it the patient reads as one in use");
    }
    let place = element.strip_prefix("link[")?.split(']').next()?;
    let link = document
        .get("link")?
        .as_array()?
        .get(place.parse::<usize>().ok()?)?;
    match link.get("type")?.as_str()? {
        "replaced-by" => Some(
            "This patient was merged into another one. Do not send it again without the link: it would be registered as a patient in use. Tell the patient index of the merge; a read then says it",
        ),
        "replaces" => Some(
            "The record holds no merge. Tell the patient index of it, and send this patient without the link",
        ),
        "refer" | "seealso" => Some(
            "The record holds no link between patients; without it nobody reading this patient is sent to the other one",
        ),
        _ => None,
    }
}
