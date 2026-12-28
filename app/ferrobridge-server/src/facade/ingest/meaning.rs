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
use fhirconnect::engine::kept::missing_through;
use fhirconnect::engine::kept::settled::may_come_back;
use fhirconnect::engine::kept::settled::settled;
use fhirconnect::engine::kept::settled::settled_through;
use fhirconnect::engine::kept::told;
use fhirconnect::engine::kept::unfit::unfit_alone;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::NoReferenceSource;
use fhirconnect::engine::seam::ReferenceSource;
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

/// The resource type whose words may be an allergy or the statement that there is none.
const ALLERGY: &str = "AllergyIntolerance";

/// Returns each element of `document` that does not come back from `held`, the
/// composition `program` built of it, or the one it takes a place in, and those
/// of each resource of `consumed`, which the run stored with it, by the literal
/// reference to it.
///
/// An element no value came from may come back all the same, so the
/// composition is mapped back out when the program writes one of them. A
/// resource that is stored whole, or that lost only what no mapping knows,
/// costs no second run. `references` is what the run read a resource through that
/// `document` does not hold, and `order` what became of the order it writes
/// ([`super::order`]).
///
/// A result of a report whose note, status or time the one event of the record does not
/// hold is among them ([`fhirconnect::engine::kept::unfit`]), whatever comes back.
///
/// # Errors
///
/// Returns the [`EngineError`] of a terminology server that did not answer,
/// since what comes back is then not known.
pub(crate) async fn not_kept(
    (translator, demographics): (&Translator, &dyn Demographics),
    program: &Loaded,
    (document, references, consumed): (&Value, &dyn ReferenceSource, &[(String, Value)]),
    built: &Outcome<CanonicalComposition>,
    held: &CanonicalComposition,
    order: &Standing,
) -> Result<(Vec<Missing>, Vec<(String, Vec<Missing>)>), EngineError> {
    let (mut missing, through) = held_back(
        translator,
        program,
        (document, references, consumed),
        (built.arrived(), built.displaced()),
        |terminology| {
            engine::outbound(
                program.program(),
                program.index(),
                held,
                (&DerivedIdentity, order),
                terminology,
                demographics,
            )
        },
    )
    .await?;
    let taken = (built.arrived(), built.reads());
    missing.extend(unfit_alone(document, references, taken, program.index()));
    Ok((missing, through))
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
    let (missing, _) = held_back(
        translator,
        program,
        (document, &NoReferenceSource, &[]),
        (built.arrived(), built.displaced()),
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
    .await?;
    Ok(missing)
}

/// Returns what `document` and each resource of `consumed` lost: `took` names what
/// reached a value and what another value took the place of, and `back` maps the
/// record out again.
async fn held_back(
    translator: &Translator,
    program: &Loaded,
    (document, references, consumed): (&Value, &dyn ReferenceSource, &[(String, Value)]),
    took: (&[Arrival], &[Arrival]),
    back: impl FnMut(&dyn Terminology) -> Result<Outcome<Value>, EngineError>,
) -> Result<(Vec<Missing>, Vec<(String, Vec<Missing>)>), EngineError> {
    let missing = missing(program.program(), (document, references), took);
    let through: Vec<(String, Vec<Missing>)> = consumed
        .iter()
        .map(|(literal, resource)| {
            let sent = (literal.as_str(), resource, references);
            let missing = missing_through(program.program(), sent, took);
            (literal.clone(), missing)
        })
        .collect();
    let comes =
        |document: &Value, missing: &[Missing]| may_come_back(program.program(), document, missing);
    if !comes(document, &missing)
        && !(consumed.iter().zip(&through)).any(|((_, one), (_, missing))| comes(one, missing))
    {
        return Ok((missing, through));
    }
    let back = translator.run(Direction::ToFhir, back).await;
    match back {
        Ok(back) => {
            let read = (back.value(), back.created());
            let through = consumed
                .iter()
                .zip(through)
                .map(|((literal, resource), (_, missing))| {
                    let through = (literal.as_str(), resource);
                    let sent = (document, consumed);
                    let left = settled_through(missing, through, sent, read);
                    (literal.clone(), left)
                })
                .collect();
            Ok((settled(missing, (document, consumed), read), through))
        }
        Err(error) if crate::terminology::failed_upstream(&error) => Err(error),
        // NOTE: no specification governs this: our own design; a record no reader can read
        // back shows none of its values, so each element that reached nothing stays missing.
        Err(_) => Ok((missing, through)),
    }
}

/// Returns what the sender of `document` is told was lost: each loss the run
/// declared, and each of `missing` that the record only leaves out and
/// that no declared loss names, and an allergen in words alone.
///
/// `unstored` names what a skipped one-way row of a message is held against
/// ([`fhirconnect::engine::kept::told::of`]), whose `missing` is empty; that of
/// any other resource is held against `missing`.
pub(crate) fn losses<Built>(
    document: &Value,
    built: &Outcome<Built>,
    (missing, unstored): (&[Missing], Option<&[Missing]>),
) -> Vec<Warning> {
    let held = (unstored.unwrap_or(missing), built.arrived());
    let mut told = told::of(built.warnings(), document, held);
    if unstored.is_none() {
        told.retain(|warning| told::loses(warning, document, held));
    }
    let named = |path: &str| {
        built.warnings().iter().any(|warning| {
            matches!(*warning.loss(), Loss::NotStored) && warning.location().fhir() == Some(path)
        })
    };
    told.extend(
        missing
            .iter()
            .filter(|missing| missing.weight() == Weight::Detail && !named(missing.path()))
            .map(not_stored),
    );
    // An allergy of a message is judged by its lane, and one with no code goes to a person.
    if unstored.is_none() {
        told.extend(in_words(document));
    }
    told
}

/// Returns what is said of an allergen that `document`, an `AllergyIntolerance`, states in
/// words, a text or the display of a coding, with no code.
///
/// It is stored, since a true allergy that was left out would harm. No specification
/// governs the warning: our own design.
fn in_words(document: &Value) -> Option<Warning> {
    let kind = document.get("resourceType").and_then(Value::as_str)?;
    let allergen = document.get("code").filter(|_| kind == ALLERGY)?;
    let codings = allergen.get("coding").and_then(Value::as_array);
    let codings = codings.unwrap_or_default();
    let is_coded = codings.iter().any(|coding| coding.get("code").is_some());
    let mut words = std::iter::once(allergen.get("text"))
        .chain(codings.iter().map(|coding| coding.get("display")))
        .filter_map(|words| words.and_then(Value::as_str));
    (!is_coded && words.any(|words| !words.trim().is_empty())).then(|| {
        let at = Location::default().with_fhir(format!("{ALLERGY}.code"));
        Warning::new(Loss::InWords, at)
    })
}

/// Returns the loss of the element `missing` names.
fn not_stored(missing: &Missing) -> Warning {
    Warning::new(
        missing.loss(),
        Location::default().with_fhir(missing.path()),
    )
}

/// Returns what the composition only leaves out of the resources `through`
/// names, each of which it holds with the one that was sent.
pub(super) fn left_out(through: &[(String, Vec<Missing>)]) -> impl Iterator<Item = Warning> + '_ {
    through
        .iter()
        .flat_map(|(_, missing)| missing)
        .filter(|missing| missing.weight() == Weight::Detail)
        .map(not_stored)
}

/// Checks that nothing `missing` names changes what the resource says, which is
/// a `part` of an entry or one of its own.
///
/// # Errors
///
/// Returns a `422` with an issue for each element that does.
pub(super) fn kept(missing: &[Missing], part: bool) -> Result<(), Refused> {
    refused(changed(missing, part).collect())
}

/// Checks [`kept`] for every entry of a Bundle and every one another entry
/// consumed, so nothing of it is committed
/// when one of them would be stored under another meaning.
///
/// # Errors
///
/// Returns a `422` with an issue for each such element of each entry.
pub(super) fn all_kept(mapped: &[Mapped]) -> Result<(), Refused> {
    refused(
        mapped
            .iter()
            .flat_map(|entry| {
                let own = (&entry.full_url, &entry.missing, entry.part);
                let consumed = entry
                    .through
                    .iter()
                    .map(|(url, missing)| (url, missing, false));
                std::iter::once(own).chain(consumed)
            })
            .flat_map(|(url, missing, part)| {
                changed(missing, part).map(|issue| issue.at(url.clone()))
            })
            .collect(),
    )
}

/// Returns an issue for each of `missing` whose loss changes what the resource
/// says, a `part` of an entry or one of its own.
pub(crate) fn changed(missing: &[Missing], part: bool) -> impl Iterator<Item = Issue> + '_ {
    missing
        .iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .map(move |missing| issue(missing, part))
}

/// Returns the refusal that carries `issues`, when there are any.
fn refused(issues: Vec<Issue>) -> Result<(), Refused> {
    if issues.is_empty() {
        return Ok(());
    }
    Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues))
}

/// Returns the issue that names `missing` of a resource that is a `part` of an
/// entry, or one of its own.
///
/// A code that says "No known allergies" is told apart, since no other value of
/// the element would do for its sender (#3405).
fn issue(missing: &Missing, part: bool) -> Issue {
    let path = missing.path();
    if part && path == "Observation.effective" {
        return Issue::error(IssueType::NotSupported)
            .diagnosing(format!(
                "`{path}` is the time of the result this resource is a part of, and it differs from that one, so nothing is changed. Send the time as the server gives it, or change it in the result"
            ))
            .at(path);
    }
    if missing.is_excluded() {
        return Issue::error(IssueType::NotSupported)
            .diagnosing(format!(
                "`{path}` states that there is none, or that nothing is known, and is no entry itself: the record has no place for such a statement yet, so nothing is stored. Send the other resources without this one, or in a `batch`, which stores each of them on its own"
            ))
            .at(path);
    }
    let what = missing.code().map_or_else(
        || format!("`{path}`"),
        |code| format!("the value `{code}` of `{path}`"),
    );
    // R4 encounter.html: a finished encounter has ended, and the record tells that by its end alone.
    let advice = if path == "Encounter.status" && missing.code() == Some("finished") {
        ". Send `period.end`: for a contact of one moment, the same as the start"
    } else if path == "Observation.note" {
        ". Send results of one code whose notes differ, such as one before and one after a drug, in a report each"
    } else {
        ""
    };
    Issue::error(IssueType::NotSupported)
        .diagnosing(format!(
            "the record would not give back {what}: it has no place for it, or a later entry of the record says otherwise. It would then say something else than the resource does, so nothing is stored{advice}"
        ))
        .at(path)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Object;
    use fhir_types::codec::Value;

    use super::in_words;

    /// An object of `members`.
    fn object(members: &[(&str, Value)]) -> Value {
        let members = members.iter().cloned();
        let members = members.map(|(name, value)| (String::from(name), value));
        Value::Object(members.collect::<Object>())
    }

    #[test]
    fn words_are_a_text_or_the_display_of_a_coding_that_has_no_code() {
        let words = || Value::String(String::from("Penicillin"));
        let coding = |members: &[(&str, Value)]| ("coding", Value::Array(vec![object(members)]));
        for (code, told) in [
            (vec![("text", words())], true),
            (vec![coding(&[("display", words())])], true),
            (
                vec![coding(&[("display", words()), ("code", words())])],
                false,
            ),
            (vec![coding(&[("system", words())])], false),
        ] {
            let document = object(&[
                (
                    "resourceType",
                    Value::String(String::from("AllergyIntolerance")),
                ),
                ("code", object(&code)),
            ]);
            assert_eq!(told, in_words(&document).is_some(), "{code:?}");
        }
    }
}
