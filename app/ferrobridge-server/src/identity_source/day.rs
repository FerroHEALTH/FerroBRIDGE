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

/// Returns the earliest day on which something in `resources` was done, `None` when none states
/// one.
pub fn earliest<'a>(resources: impl Iterator<Item = &'a Value>) -> Option<String> {
    let days = resources.flat_map(|resource| {
        let moments = DONE.iter().map(|name| resource.get(name));
        let starts = DONE_FROM
            .iter()
            .map(|name| resource.get(name)?.get("start"));
        moments.chain(starts).flatten().filter_map(Value::as_str)
    });
    days.map(day_of).min().map(str::to_owned)
}

/// Returns the first day on which `patient` has the `number`, `None` when the identity source
/// states none.
pub(super) fn first_of(patient: &Patient, number: &SourceIdentifier) -> Option<String> {
    let its = patient.identifier.iter().find(|one| {
        let system = one.system.as_ref();
        let system = system.and_then(|system| system.value.as_deref());
        let value = one.value.as_ref().and_then(|value| value.value.as_deref());
        system == Some(number.system()) && value == Some(number.value().expose_secret())
    })?;
    let start = its.period.as_ref()?.start.as_ref()?.value.as_ref()?;
    Some(day_of(&start.to_string()).to_owned())
}

/// Whether the day `one` is surely before the day `first`: to the precision both have, so one in
/// the month that `first` names is not. Days are compared as they are written, whatever the zone.
pub(super) fn is_before(one: &str, first: &str) -> bool {
    let shared = one.len().min(first.len());
    matches!((one.get(..shared), first.get(..shared)), (Some(one), Some(first)) if one < first)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{earliest, is_before};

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
    fn the_earliest_day_is_read_from_every_resource() {
        let resources = r#"[
            {"resourceType":"Observation","effectiveDateTime":"2026-02-03T10:00:00+01:00"},
            {"resourceType":"DiagnosticReport","effectivePeriod":{"start":"2025-12-20T08:00:00Z"}},
            {"resourceType":"Condition","recordedDate":"2024-01-01"}
        ]"#;
        let resources: Value = serde_json::from_str(resources).expect("legal JSON");
        let resources = resources.as_array().expect("a list");
        assert_eq!(Some("2025-12-20"), earliest(resources.iter()).as_deref());
        assert_eq!(None, earliest(resources.iter().skip(2)));
    }
}
