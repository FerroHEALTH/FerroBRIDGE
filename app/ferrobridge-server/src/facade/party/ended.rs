// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An address or a number of a patient that is over on the day it is sent.
//!
//! "Time period when address was/is in use" (R4 `datatypes.html`,
//! `Address.period`): a sender ends one to say that the patient has moved. The
//! mapping does not store a `period`, so the record would show the address as the
//! current one, and a letter would go there. A write with one is refused, as one with
//! the `use` `old` is. An update may repeat a `period` the server gave itself, since
//! the record keeps that one. No specification governs this: our own design.

use fhir_types::codec::Value;
use jiff::Timestamp;

use super::names;
use super::provision::PATIENT;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// The lists of a `Patient` whose items have a `period`, with what one item is.
const LISTS: [(&str, &str); 2] = [("address", "address"), ("telecom", "number")];

/// Returns an issue for each address and number of the `Patient` `document` whose
/// `period` is over at `now`, but for the ones an update repeats from `shown`, the
/// resource as the server gives it before the update.
pub(crate) fn issues(document: &Value, shown: Option<&Value>, now: &Timestamp) -> Vec<Issue> {
    if document.get("resourceType").and_then(Value::as_str) != Some(PATIENT) {
        return Vec::new();
    }
    LISTS
        .iter()
        .flat_map(|&(list, what)| {
            let shown = shown.map_or_default(|shown| items(shown, list));
            unrepeated(items(document, list), shown)
                .into_iter()
                .filter_map(move |(place, item)| {
                    issue(
                        item,
                        &format!("{PATIENT}.{list}[{place}].period"),
                        what,
                        now,
                    )
                })
        })
        .collect()
}

/// Returns the items of the list `name` of `resource`.
fn items<'v>(resource: &'v Value, name: &str) -> &'v [Value] {
    resource
        .get(name)
        .and_then(Value::as_array)
        .unwrap_or_default()
}

/// Returns each of `sent` whose `period` does not come from `shown`, with its place.
///
/// An item sent as it was shown repeats its `period`. One whose other content
/// changed repeats it when a shown item that was not sent as it was has the same. An
/// item shown with another `period` or with none has a new one.
fn unrepeated<'v>(sent: &'v [Value], shown: &[Value]) -> Vec<(usize, &'v Value)> {
    let mut left: Vec<&Value> = shown.iter().collect();
    let changed: Vec<(usize, &Value)> = sent
        .iter()
        .enumerate()
        .filter(|(_, item)| !take(&mut left, |shown| shown == *item))
        .collect();
    changed
        .into_iter()
        .filter(|(_, item)| {
            let known = shown
                .iter()
                .any(|shown| without_period(shown) == without_period(item));
            known || !take(&mut left, |shown| shown.get("period") == item.get("period"))
        })
        .collect()
}

/// Takes the first of `left` that is the `same` out of it; whether there was one.
fn take(left: &mut Vec<&Value>, same: impl Fn(&Value) -> bool) -> bool {
    let found = left.iter().position(|item| same(item));
    if let Some(place) = found {
        left.remove(place);
    }
    found.is_some()
}

/// Returns `item` without its `period`.
fn without_period(item: &Value) -> Value {
    let mut item = item.clone();
    if let Value::Object(ref mut members) = item {
        members.remove("period");
    }
    item
}

/// Returns the issue of `item`, `what` it is, when its `period`, at `path`, is over
/// at `now` or ends at no date.
fn issue(item: &Value, path: &str, what: &str, now: &Timestamp) -> Option<Issue> {
    let end = item.get("period")?.get("end")?.as_str()?;
    let (code, words) = match names::ended(end, now) {
        Some(false) => return None,
        Some(true) => (
            IssueType::NotSupported,
            format!(
                "`{path}` has ended. The record would show the {what} as the current one, so nothing is stored. Leave out an address or a number that has ended"
            ),
        ),
        None => (
            IssueType::Invalid,
            format!("`{path}.end` is no date of FHIR R4"),
        ),
    };
    Some(Issue::error(code).diagnosing(words).at(path))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Object;
    use fhir_types::codec::Value;
    use jiff::Timestamp;

    use super::issues;

    /// An address in `city` that ends at `end`.
    fn address(city: &str, end: Option<&str>) -> Value {
        let text = |text: &str| Value::String(String::from(text));
        let mut address = Object::from_iter([(String::from("city"), text(city))]);
        if let Some(end) = end {
            let period = Object::from_iter([(String::from("end"), text(end))]);
            address.insert(String::from("period"), Value::Object(period));
        }
        Value::Object(address)
    }

    /// A patient with `addresses`.
    fn patient(addresses: Vec<Value>) -> Value {
        Value::Object(Object::from_iter([
            (
                String::from("resourceType"),
                Value::String(String::from("Patient")),
            ),
            (String::from("address"), Value::Array(addresses)),
        ]))
    }

    /// The paths refused of `sent` on 27 December 2026 over `shown`.
    fn refused(sent: Vec<Value>, shown: Option<Vec<Value>>) -> Vec<String> {
        let now: Timestamp = "2026-12-27T12:00:00Z".parse().expect("a moment");
        let shown = shown.map(patient);
        issues(&patient(sent), shown.as_ref(), &now)
            .iter()
            .flat_map(|issue| issue.locations().to_vec())
            .collect()
    }

    #[test]
    fn a_period_is_over_after_the_last_day_it_names() {
        for (end, over) in [
            ("2026-12-26", true),
            ("2026-12-27", false),
            ("2026-12", false),
            ("2026-11", true),
            ("2025", true),
            ("2026-12-27T11:59:59Z", true),
            ("2026-12-27T12:30:00+01:00", true),
            ("2026-12-27T12:00:01Z", false),
            ("soon", true),
        ] {
            let paths = refused(vec![address("Oudstede", Some(end))], None);
            assert_eq!(over, !paths.is_empty(), "{end}: {paths:?}");
        }
    }

    #[test]
    fn an_update_repeats_only_the_period_it_was_shown_for_that_address() {
        let over = Some("2019");
        let shown = || vec![address("Oudstede", over), address("Nieuwstede", None)];
        let turned = vec![address("Nieuwstede", None), address("Oudstede", over)];
        assert!(refused(turned, Some(shown())).is_empty(), "another order");
        let spelled = vec![address("Oudestede", over), address("Nieuwstede", None)];
        assert!(refused(spelled, Some(shown())).is_empty(), "another city");
        let second = vec![String::from("Patient.address[1].period")];
        let both = vec![address("Oudstede", over), address("Nieuwstede", over)];
        assert_eq!(second, refused(both, Some(shown())), "both have ended");
        let moved = vec![address("Nieuwstede", over)];
        assert_eq!(
            vec![String::from("Patient.address[0].period")],
            refused(moved, Some(shown())),
            "the period of another address"
        );
        let later = vec![
            address("Nieuwstede", None),
            address("Oudstede", Some("2020")),
        ];
        assert_eq!(second, refused(later, Some(shown())), "another end");
    }
}
