// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The first day of a patient number, and the days of what comes under it.
//!
//! What was done before the first day of who has a number is of whoever had it before, or was
//! entered late. No specification governs that reading: our own design over the
//! `Identifier.period` of FHIR R4, which HL7 v2 states as CX-7 (v2.5.1 §2.A.14.7).

use fhir_types::codec::Value;
use fhir_types::r4::patient::Patient;
use ihe_iti::pixm::identifier::SourceIdentifier;
use jiff::Timestamp;
use jiff::tz::Offset;
use secrecy::ExposeSecret as _;

/// The elements that say when a result was taken, or something was given or done (FHIR R4
/// `effective[x]` and `occurrence[x]`).
const DONE: [&str; 3] = [
    "effectiveDateTime",
    "effectiveInstant",
    "occurrenceDateTime",
];

/// The same as a period, which counts from its start.
const DONE_FROM: [&str; 2] = ["effectivePeriod", "occurrencePeriod"];

/// Returns the day of `moment`, a FHIR R4 `date`, `dateTime` or `instant`, as precisely as it is
/// stated.
fn day_of(moment: &str) -> &str {
    moment.get(..10).unwrap_or(moment)
}

/// Returns when each thing in `resources` was done, as it is stated.
pub fn done<'a>(resources: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let moments = resources.flat_map(|resource| {
        let moments = DONE.iter().map(|name| resource.get(name));
        let starts = DONE_FROM
            .iter()
            .map(|name| resource.get(name)?.get("start"));
        moments.chain(starts).flatten().filter_map(Value::as_str)
    });
    moments.map(str::to_owned).collect()
}

/// Returns when `patient` got the `number`, a FHIR R4 `dateTime`, `None` when the identity source
/// states nothing of it.
pub(super) fn first_of(patient: &Patient, number: &SourceIdentifier) -> Option<String> {
    let its = patient.identifier.iter().find(|one| {
        let system = one.system.as_ref();
        let system = system.and_then(|system| system.value.as_deref());
        let value = one.value.as_ref().and_then(|value| value.value.as_deref());
        system == Some(number.system()) && value == Some(number.value().expose_secret())
    })?;
    let start = its.period.as_ref()?.start.as_ref()?.value.as_ref()?;
    Some(start.clone())
}

/// Returns the moment that `stated` is, `None` when it has no time.
fn moment_of(stated: &str) -> Option<Timestamp> {
    stated.parse().ok()
}

/// Whether `stated` is written in UTC, which says nothing of the day it was where it was done.
fn is_utc(stated: &str) -> bool {
    ["Z", "+00:00", "-00:00"]
        .iter()
        .any(|zone| stated.ends_with(zone))
}

/// Whether what was done at `one` can be from before `first`, when the patient got the number.
///
/// Two moments are compared as they are. A moment beside a day alone counts on the day it is
/// written as, in the zone of whoever wrote it. One that is written in UTC can be of the day before
/// or after, so it counts as before when it was that anywhere, from UTC-12 to UTC+14.
pub(super) fn is_before(one: &str, first: &str) -> bool {
    let day_at = |hours: i8, moment: Timestamp| {
        let there = Offset::constant(hours).to_datetime(moment);
        there.date().to_string()
    };
    match (moment_of(one), moment_of(first)) {
        (Some(one), Some(first)) => one < first,
        (Some(moment), None) if is_utc(one) => is_day_before(&day_at(-12, moment), first),
        (None, Some(moment)) if is_utc(first) => is_day_before(day_of(one), &day_at(14, moment)),
        _ => is_day_before(day_of(one), day_of(first)),
    }
}

/// Whether the day `one` is before the day `first`: to the precision both have, so one in the month
/// that `first` names is not.
fn is_day_before(one: &str, first: &str) -> bool {
    let shared = one.len().min(first.len());
    matches!((one.get(..shared), first.get(..shared)), (Some(one), Some(first)) if one < first)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{done, is_before};

    #[test]
    fn a_day_is_before_another_to_the_precision_both_have() {
        assert!(is_before("2025-12-20", "2026-01-01"));
        assert!(is_before("2025-12-20", "2026"));
        assert!(is_before("2025", "2026-01-01"));
        assert!(!is_before("2026-01-01", "2026-01-01"));
        assert!(!is_before("2026-01-03", "2026-01"));
        assert!(!is_before("2026", "2026-05-01"));
    }

    #[test]
    fn a_moment_in_utc_can_be_of_the_day_before_or_after() {
        // A result of 20:00 on 31 December in New York.
        assert!(is_before("2027-01-01T01:00:00Z", "2027-01-01"));
        assert!(!is_before("2027-01-01T12:00:00Z", "2027-01-01"));
        // An index in Amsterdam whose first day is 1 January.
        assert!(is_before("2026-12-31", "2026-12-31T23:00:00Z"));
        assert!(!is_before("2027-01-01", "2026-12-31T23:00:00Z"));
    }

    #[test]
    fn a_moment_beside_a_day_counts_on_the_day_it_is_written_as() {
        assert!(is_before("2026-12-31T23:50:00+01:00", "2027-01-01"));
        assert!(!is_before("2027-01-01T00:10:00+01:00", "2027-01-01"));
        assert!(is_before("2026-12-31T20:00:00-05:00", "2027-01-01"));
        assert!(!is_before("2027-01-01", "2027-01-01T00:00:00+01:00"));
    }

    #[test]
    fn two_moments_are_compared_whatever_their_zones() {
        let first = "2026-12-31T23:00:00Z";
        assert!(is_before("2026-12-31T23:50:00+01:00", first));
        assert!(!is_before("2027-01-01T00:10:00+01:00", first));
    }

    #[test]
    fn what_was_done_is_read_from_every_resource() {
        let resources = r#"[
            {"resourceType":"Observation","effectiveDateTime":"2026-02-03T10:00:00+01:00"},
            {"resourceType":"DiagnosticReport","effectivePeriod":{"start":"2025-12-20T08:00:00Z"}},
            {"resourceType":"Condition","recordedDate":"2024-01-01"}
        ]"#;
        let resources: Value = serde_json::from_str(resources).expect("legal JSON");
        let resources = resources.as_array().expect("a list");
        let stated = ["2026-02-03T10:00:00+01:00", "2025-12-20T08:00:00Z"];
        assert_eq!(stated.as_slice(), done(resources.iter()).as_slice());
        assert_eq!(0, done(resources.iter().skip(2)).len());
    }
}
