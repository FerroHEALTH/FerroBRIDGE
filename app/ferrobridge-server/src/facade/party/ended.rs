// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An address or a number of a person or an organisation that is over on the day it is
//! sent, and one that the record says is over and its sender says is not.
//!
//! "Time period when address was/is in use" (R4 `datatypes.html`,
//! `Address.period`): a sender ends one to say that the patient has moved. A
//! mapping does not store a `period`, so the record would show the address as the
//! current one, and a letter would go there. A write with one is refused, as one with
//! the `use` `old` is. An update may repeat a `period` the server gave itself, since
//! the record keeps that one, and so an update that takes an end out changes nothing:
//! it is refused too, since the address would still read as one that is over. One the
//! mapping stores nothing of but its `period` refuses nothing. No specification governs
//! this: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use jiff::Timestamp;

use super::names;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// The lists of a party whose items have a `period`, with what one item is.
const LISTS: [(&str, &str); 2] = [("address", "address"), ("telecom", "number")];

/// The members of an address or a number that do not say where it is.
const ABOUT: [&str; 3] = ["period", "use", "extension"];

/// A party resource with the elements of it that the record has no place for.
#[derive(Clone, Copy)]
pub(crate) struct Party<'a> {
    /// The resource, as a client sent it or as the server gives it.
    pub(crate) document: &'a Value,
    /// What the mapping stores nothing of when that resource is written.
    pub(crate) missing: &'a [Missing],
}

/// Returns an issue for each address and number of the party `sent` whose
/// `period` is over at `now`, but for the ones an update repeats from `shown`, the
/// resource as the server gives it before the update, and the ones of which the record
/// holds nothing.
pub(crate) fn issues(sent: Party<'_>, shown: Option<Party<'_>>, now: &Timestamp) -> Vec<Issue> {
    let kind = sent.kind();
    let mut found = Vec::new();
    for (list, what) in LISTS {
        let sent = sent.held(list);
        let shown = shown.map_or_default(|shown| shown.held(list));
        for (place, item) in unrepeated(&sent, &shown) {
            let path = format!("{kind}.{list}[{place}].period");
            if says_where(item) {
                found.extend(issue(item, &path, what, now));
            }
        }
    }
    found
}

/// What an update says of each `period` the server gave with an address or a number and
/// the client took out or gave another end.
#[derive(Debug, Default)]
pub(crate) struct TakenOut {
    /// One for each that is over in the record, which refuses the update.
    pub(crate) refused: Vec<Issue>,
    /// One for each other that was taken out, which stays in the record.
    pub(crate) stays: Vec<Warning>,
}

/// Returns what `sent`, an update of `shown`, says otherwise of the `period` of an
/// address or a number that it repeats, at `now`.
pub(crate) fn taken_out(sent: Party<'_>, shown: Party<'_>, now: &Timestamp) -> TakenOut {
    let kind = sent.kind();
    let mut found = TakenOut::default();
    for (list, what) in LISTS {
        let (sent, shown) = (sent.held(list), shown.held(list));
        for (place, item, period) in reopened(&sent, &shown, now) {
            let path = format!("{kind}.{list}[{place}].period");
            if !says_where(item) || is_over(item.get("period"), now) != Some(false) {
                continue;
            }
            if is_over(Some(period), now) == Some(true) {
                found.refused.push(
                    Issue::error(IssueType::NotSupported)
                        .diagnosing(format!(
                            "the record holds an end to `{path}` that an update over FHIR does not take out. The {what} would still read as one that has ended, so nothing is stored. Leave the {what} out and send it in the next update, or correct it in the CDR"
                        ))
                        .at(path),
                );
            } else if item.get("period").is_none() {
                let at = Location::default().with_fhir(path);
                found.stays.push(Warning::new(Loss::NotStored, at));
            }
        }
    }
    found
}

/// Returns the items of the list `name` of `resource`.
fn items<'v>(resource: &'v Value, name: &str) -> &'v [Value] {
    resource
        .get(name)
        .and_then(Value::as_array)
        .unwrap_or_default()
}

impl Party<'_> {
    /// Returns the type of the resource.
    fn kind(&self) -> &str {
        self.document
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// Returns each item of the list `name` with its `period` and what the record holds
    /// of the rest.
    ///
    /// A program fills in members that the record has no place for, such as the `use`
    /// `home` or a `rank`, and the server gives one itself, the `use` `mobile`. So what
    /// is sent and what was shown are held against each other without them.
    fn held(&self, name: &str) -> Vec<Value> {
        let (kind, missing) = (self.kind(), self.missing);
        let kept = |(place, item): (usize, &Value)| {
            let path = format!("{kind}.{name}[{place}]");
            let is_missing = missing.iter().any(|missing| missing.path() == path);
            let members = item.as_object().into_iter().flatten();
            let kept = members.filter_map(|(member, value)| match member.as_str() {
                "period" => Some((member.clone(), value.clone())),
                "id" => None,
                _ if is_missing => None,
                _ => Some((
                    member.clone(),
                    stored(value, &format!("{path}.{member}"), missing)?,
                )),
            });
            Value::Object(kept.collect())
        };
        items(self.document, name)
            .iter()
            .enumerate()
            .map(kept)
            .collect()
    }
}

/// Returns what the record holds of `value`, at `path`, `None` when it holds nothing.
fn stored(value: &Value, path: &str, missing: &[Missing]) -> Option<Value> {
    if missing.iter().any(|missing| missing.path() == path) {
        return None;
    }
    match value {
        Value::Object(members) => {
            let kept: Object = members
                .iter()
                .filter_map(|(member, value)| {
                    let value = stored(value, &format!("{path}.{member}"), missing)?;
                    Some((member.clone(), value))
                })
                .collect();
            (!kept.is_empty()).then_some(Value::Object(kept))
        }
        Value::Array(parts) => {
            let kept: Vec<Value> = parts
                .iter()
                .enumerate()
                .filter_map(|(place, part)| stored(part, &format!("{path}[{place}]"), missing))
                .collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        _ => Some(value.clone()),
    }
}

/// Whether `item`, as the record holds it, says where it is.
fn says_where(item: &Value) -> bool {
    let mut members = item.as_object().into_iter().flatten();
    members.any(|(member, _)| !ABOUT.contains(&member.as_str()))
}

/// Returns each of `sent` whose `period` does not come from `shown`, with its place.
///
/// An item sent as it was shown repeats its `period`. One whose other content
/// changed repeats it when a shown item that was not sent as it was has the same. An
/// item shown with another `period` or with none has a new one.
fn unrepeated<'v>(sent: &'v [Value], shown: &[Value]) -> Vec<(usize, &'v Value)> {
    let (changed, mut left) = changed(sent, shown);
    changed
        .into_iter()
        .filter(|(_, item)| {
            let known = shown
                .iter()
                .any(|shown| without_period(shown) == without_period(item));
            known || take(&mut left, |shown| shown.get("period") == item.get("period")).is_none()
        })
        .collect()
}

/// Returns each of `sent` that is one of `shown` but for its `period`, with its place
/// and the `period` it was shown with.
///
/// Where the same one was shown twice, a patient lives at an old address again: the one
/// that is not over at `now` is meant first.
fn reopened<'v>(
    sent: &'v [Value],
    shown: &'v [Value],
    now: &Timestamp,
) -> Vec<(usize, &'v Value, &'v Value)> {
    let (changed, mut left) = changed(sent, shown);
    changed
        .into_iter()
        .filter_map(|(place, item)| {
            let same = |shown: &Value| without_period(shown) == without_period(item);
            let holds =
                |shown: &Value| same(shown) && is_over(shown.get("period"), now) == Some(false);
            let taken = take(&mut left, holds).or_else(|| take(&mut left, same));
            Some((place, item, taken?.get("period")?))
        })
        .collect()
}

/// Returns each of `sent` that is not sent as it was shown, with its place, and each of
/// `shown` that was not sent as it was.
fn changed<'v, 's>(
    sent: &'v [Value],
    shown: &'s [Value],
) -> (Vec<(usize, &'v Value)>, Vec<&'s Value>) {
    let mut left: Vec<&Value> = shown.iter().collect();
    let changed = sent
        .iter()
        .enumerate()
        .filter(|(_, item)| take(&mut left, |shown| shown == *item).is_none())
        .collect();
    (changed, left)
}

/// Takes the first of `left` that is the `same` out of it.
fn take<'v>(left: &mut Vec<&'v Value>, same: impl Fn(&Value) -> bool) -> Option<&'v Value> {
    let place = left.iter().position(|item| same(item))?;
    Some(left.remove(place))
}

/// Returns `item` without its `period`.
fn without_period(item: &Value) -> Value {
    let mut item = item.clone();
    if let Value::Object(ref mut members) = item {
        members.remove("period");
    }
    item
}

/// Whether `period` is over at `now`, `None` when its end is no date.
fn is_over(period: Option<&Value>, now: &Timestamp) -> Option<bool> {
    match period.and_then(|period| period.get("end")) {
        None => Some(false),
        Some(end) => names::ended(end.as_str()?, now),
    }
}

/// Returns the issue of `item`, `what` it is, when its `period`, at `path`, is over
/// at `now` or ends at no date.
fn issue(item: &Value, path: &str, what: &str, now: &Timestamp) -> Option<Issue> {
    let (code, words) = match is_over(item.get("period"), now) {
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

    use super::Party;
    use super::issues;
    use super::taken_out;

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
        party("Patient", addresses)
    }

    /// A `kind` with `addresses`.
    fn party(kind: &str, addresses: Vec<Value>) -> Value {
        Value::Object(Object::from_iter([
            (
                String::from("resourceType"),
                Value::String(String::from(kind)),
            ),
            (String::from("address"), Value::Array(addresses)),
        ]))
    }

    /// Noon on 27 December 2026.
    fn noon() -> Timestamp {
        "2026-12-27T12:00:00Z".parse().expect("a moment")
    }

    /// The party `document`, of which the record holds everything.
    fn whole(document: &Value) -> Party<'_> {
        Party {
            document,
            missing: &[],
        }
    }

    /// The paths refused of `sent` on 27 December 2026 over `shown`.
    fn refused(sent: Vec<Value>, shown: Option<Vec<Value>>) -> Vec<String> {
        let shown = shown.map(patient);
        issues(whole(&patient(sent)), shown.as_ref().map(whole), &noon())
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

    #[test]
    fn an_ended_address_is_refused_whatever_party_has_it() {
        for kind in [
            "Practitioner",
            "PractitionerRole",
            "Organization",
            "RelatedPerson",
        ] {
            let sent = party(kind, vec![address("Oudstede", Some("2019"))]);
            let paths: Vec<_> = issues(whole(&sent), None, &noon())
                .iter()
                .flat_map(|issue| issue.locations().to_vec())
                .collect();
            assert_eq!(vec![format!("{kind}.address[0].period")], paths);
        }
    }

    #[test]
    fn an_end_that_is_taken_out_is_refused_and_another_period_is_named() {
        let shown = patient(vec![
            address("Oudstede", Some("2019")),
            address("Nieuwstede", Some("2999")),
        ]);
        let told = |sent: Vec<Value>| {
            let said = taken_out(whole(&patient(sent)), whole(&shown), &noon());
            let refused = said.refused.iter();
            let refused = refused.flat_map(|issue| issue.locations().to_vec());
            let stays = said.stays.iter();
            let stays = stays.filter_map(|loss| loss.location().fhir().map(String::from));
            (refused.collect::<Vec<_>>(), stays.collect::<Vec<_>>())
        };
        let open = || address("Oudstede", None);
        let first = || vec![String::from("Patient.address[0].period")];
        assert_eq!((first(), vec![]), told(vec![open()]));
        assert_eq!(
            (first(), vec![]),
            told(vec![address("Oudstede", Some("2999"))]),
            "a later end"
        );
        assert_eq!((vec![], first()), told(vec![address("Nieuwstede", None)]));
        assert_eq!(
            (vec![], vec![]),
            told(vec![address("Oudstede", Some("2019")), open()]),
            "the one that ended stays, and the patient lives there again"
        );
        let twice = patient(vec![address("Oudstede", Some("2019")), open()]);
        let since =
            Object::from_iter([(String::from("start"), Value::String(String::from("2020")))]);
        let mut again = open();
        if let Value::Object(ref mut members) = again {
            members.insert(String::from("period"), Value::Object(since));
        }
        let said = taken_out(whole(&patient(vec![again])), whole(&twice), &noon());
        assert!(said.refused.is_empty(), "the one that holds is meant");
        let said = taken_out(
            whole(&patient(vec![open(), open()])),
            whole(&twice),
            &noon(),
        );
        assert_eq!(1, said.refused.len(), "one of the two lost its end");
    }
}
