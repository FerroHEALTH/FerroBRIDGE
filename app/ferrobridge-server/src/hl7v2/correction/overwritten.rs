// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory says of a result that somebody else changed in the record.
//!
//! The row of an order knows what the laboratory said last, and a client of the facade or of the
//! CDR can have changed the result since. The laboratory is the authority on its own result, so a
//! correction takes the place of what the other one wrote. A final result that only comes again
//! speaks of no change, so it leaves that. The sender and a person are told either way.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result"; it says nothing of a
// change that somebody else than the producer made: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is compared as the canonical JSON it is committed in"
)]

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::Location;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::Value;

use super::changes::{Planned, alters, planned};
use super::plan::status::Status;
use super::plan::{Plan, Refusal, Said};
use super::quantity;
use super::refusal::Unsettled;
use super::sent::Sent;
use super::stored::Settling;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::known::open::Open;
use crate::identity::FhirResourceId;
use crate::identity::placed::Digest;
use crate::identity::record::CompositionBinding;
use crate::identity::result::{Finality, Report, Stored};

/// What the sender is told of a result that takes the place of what somebody else wrote.
const REPLACED: &str = "somebody else changed this result in the record after the laboratory reported it, and what this message says takes the place of that: the version before this one still shows it, and a person is asked to look at it";

/// What the sender is told of a result that comes again as it was before somebody else changed it.
const LEFT: &str = "somebody else changed this result in the record after the laboratory reported it, and this message says again what was reported before, so the changed result still stands and a person is asked to look at it: when the result of the laboratory holds, let it send that as a correction (OBX-11 C)";

/// What somebody else than the laboratory made of the results of one report.
#[derive(Debug, Default)]
pub(super) struct Overwritten {
    /// The version that stands.
    version: String,
    /// Each changed result by its test, with the digests its number can have in a message.
    results: BTreeMap<Digest, Vec<Digest>>,
}

impl Overwritten {
    /// Returns what `said` does to `stood`, the result as the laboratory reported it, when it does
    /// `plan` to one that nobody else changed.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal`] for one a person has to look at.
    pub(super) fn plan(
        &self,
        (stood, said): (&Stored, &Said),
        plan: Result<Plan, Refusal>,
    ) -> Result<Plan, Refusal> {
        let Some(numbers) = self.results.get(&stood.what) else {
            return plan;
        };
        if matches!(plan, Ok(Plan::Older)) {
            return plan;
        }
        if said.status.corrects() {
            return plan.map(|_| Plan::Replace { corrects: true });
        }
        if !matches!(said.status, Status::Final | Status::FinalOpen) || said.value.is_none() {
            return plan;
        }
        let is_one = |quantity: &Digest| numbers.contains(quantity);
        if (said.quantities.as_ref()).is_some_and(|quantities| is_one(&quantities.value)) {
            return Ok(Plan::Replace { corrects: false });
        }
        // A final result is still to come after one that is not, and takes its place.
        match plan {
            Ok(_) if stood.finality == Finality::Final => Ok(Plan::Overwritten),
            plan => plan,
        }
    }

    /// Whether `said` has the value that stands since somebody else changed the result.
    fn is_confirmed_by(&self, said: &Said) -> bool {
        let numbers = self.results.get(&said.what);
        let quantities = said.quantities.as_ref();
        numbers
            .zip(quantities)
            .is_some_and(|(numbers, quantities)| numbers.contains(&quantities.value))
    }
}

/// Returns the node of `value` with the `uid`.
fn node<'v>(value: &'v Value, uid: &str) -> Option<&'v Value> {
    if value.pointer("/uid/value").and_then(Value::as_str) == Some(uid) {
        return Some(value);
    }
    match value {
        Value::Array(items) => items.iter().find_map(|item| node(item, uid)),
        Value::Object(members) => members.values().find_map(|member| node(member, uid)),
        _ => None,
    }
}

/// Returns what `node` says, without what names it and who it came from.
fn content(node: &Value) -> Value {
    match node {
        Value::Array(items) => items.iter().map(content).collect(),
        Value::Object(members) => {
            let said = members
                .iter()
                .filter(|(name, _)| !["uid", "feeder_audit"].contains(&name.as_str()));
            Value::Object(
                said.map(|(name, member)| (name.clone(), content(member)))
                    .collect(),
            )
        }
        value => value.clone(),
    }
}

/// Returns what `composition` says of `stored`, `None` when it does not hold it.
fn result(composition: &Value, stored: &Stored) -> Option<Vec<Value>> {
    if stored.nodes.is_empty() {
        return Some(vec![content(composition.get("content")?)]);
    }
    let nodes = stored.nodes.iter();
    nodes
        .map(|uid| node(composition, uid).map(content))
        .collect()
}

/// Adds each quantity below `value` to `found`: its number and its unit.
fn quantities(value: &Value, found: &mut Vec<(String, String)>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| quantities(item, found)),
        Value::Object(members) => {
            let number = members.get("magnitude").filter(|one| one.is_number());
            if let (Some(number), Some(unit)) =
                (number, members.get("units").and_then(Value::as_str))
            {
                found.push((number.to_string(), unit.to_owned()));
                return;
            }
            members
                .values()
                .for_each(|member| quantities(member, found));
        }
        _ => {}
    }
}

impl Settling<'_> {
    /// Returns which results of `report`, which `binding` names, somebody else changed since the
    /// laboratory last set them. A result of an earlier release is held against the last version
    /// that the bridge alone wrote, and one that no row dates is not.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal of a read.
    async fn read_overwritten(
        facade: &Facade,
        ingest: &Ingest<'_>,
        (id, binding, report): (&FhirResourceId, &CompositionBinding, &Report),
    ) -> Result<Overwritten, Unsettled> {
        let (ehr_id, container) = (binding.ehr(id)?, binding.container(id)?);
        let latest = ingest.held_at(&ehr_id, (&container, None)).await;
        let Some(latest) = latest.map_err(Unsettled::Upstream)? else {
            return Ok(Overwritten::default());
        };
        let version = latest.uid.value().to_owned();
        let mut found = Overwritten {
            version: version.clone(),
            results: BTreeMap::new(),
        };
        if report.version.as_ref() == Some(&version) {
            return Ok(found);
        }
        let stands = openehr_its::json::to_canonical_value(&latest.composition);
        let mut read: BTreeMap<&str, Option<Value>> = BTreeMap::new();
        for stored in &report.results {
            let set = stored.set_in.as_ref().or(report.version.as_ref());
            // NOTE: no specification governs this: our own design; a copy in another record is a
            // composition of its own, and its history does not begin with what the message set.
            let of_this = |set: &&String| set.split("::").next() == version.split("::").next();
            let Some(set) = set.filter(of_this).filter(|set| **set != version) else {
                continue;
            };
            if !read.contains_key(set.as_str()) {
                let held = Self::composition_at(ingest, &ehr_id, set).await?;
                let held = held.as_ref().map(openehr_its::json::to_canonical_value);
                read.insert(set, held);
            }
            let before = read.get(set.as_str()).and_then(Option::as_ref);
            let before = before.and_then(|before| result(before, stored));
            let (Some(before), Some(now)) = (before, result(&stands, stored)) else {
                continue;
            };
            if before == now {
                continue;
            }
            let mut numbers = Vec::new();
            for node in &now {
                quantities(node, &mut numbers);
            }
            let store = facade.store();
            let digests = match numbers.as_slice() {
                [(number, unit)] => quantity::of_record(store, number, unit),
                _ => Vec::new(),
            };
            found.results.insert(stored.what.clone(), digests);
        }
        Ok(found)
    }

    /// Returns which results of `report` somebody else changed, for the results `sent`, which the
    /// report `takes` or not.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a result that is refused by what the laboratory said itself, also
    /// while the CDR does not answer, and that of the CDR otherwise.
    pub(super) async fn overwritten(
        facade: &Facade,
        ingest: &Ingest<'_>,
        (id, binding, report): (&FhirResourceId, &CompositionBinding, &Report),
        (sent, takes): (&[Sent<'_>], bool),
    ) -> Result<Overwritten, Unsettled> {
        let read = Self::read_overwritten(facade, ingest, (id, binding, report)).await;
        if read.is_err() {
            let alone = planned(report, sent, &Overwritten::default());
            alone.map_err(|refused| refused.of_frame(takes))?;
        }
        read
    }

    /// Returns the composition at the version `uid`, `None` when the CDR does not hold it.
    async fn composition_at(
        ingest: &Ingest<'_>,
        ehr_id: &EhrId,
        uid: &str,
    ) -> Result<Option<Composition>, Unsettled> {
        // NOTE: no specification governs this: our own design; a row whose version is no version
        // id says nothing of who changed the result, so it legitimately has none.
        let Ok(uid) = ObjectVersionId::new(uid) else {
            return Ok(None);
        };
        let container = uid.versioned_object_id();
        let held = ingest.held_at(ehr_id, (&container, Some(&uid))).await;
        Ok(held
            .map_err(Unsettled::Upstream)?
            .map(|held| held.composition))
    }

    /// Notes for the sender and for a person what `planned` does to the results that somebody
    /// else changed. `is_whole` says that the report of the message takes the place of all of it.
    pub(super) fn tell_overwritten(
        &mut self,
        overwritten: &Overwritten,
        (planned, is_whole): (&[Planned<'_, '_>], bool),
    ) {
        for one @ (sent, _, _) in planned {
            let said = &sent.unit.said;
            if !overwritten.results.contains_key(&said.what) || overwritten.is_confirmed_by(said) {
                continue;
            }
            let (code, told) = if is_whole || alters(one) {
                ("changed-result-replaced", REPLACED)
            } else {
                ("changed-result-stands", LEFT)
            };
            let at = Location::segment("OBX", sent.sequence());
            self.open.push(Open {
                key: format!("{code}/{}/{}", overwritten.version, said.what),
                code,
                reason: format!("OBX {}: {told}", sent.sequence()).into(),
                composition: Some(overwritten.version.clone()),
            });
            self.again.push((vec![at], told));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::{Overwritten, content, quantities};
    use crate::hl7v2::correction::plan::tests::{CORRECTS, REPLACES, said, stored};
    use crate::hl7v2::correction::plan::{Plan, Refusal, decide};
    use crate::identity::wording::Quantities;

    /// What `status` and `value` do to a final 5.4 that somebody else made 4.5.
    fn done(status: &str, value: &str, minute: u8) -> Result<Plan, Refusal> {
        let with_number = |status, value, minute| {
            let mut said = said(status, value, minute);
            said.quantities = said.value.clone().map(|value| Quantities {
                parts: BTreeMap::from([(value.clone(), value.clone())]),
                value,
                written: said.content.clone(),
            });
            said
        };
        let stood = stored(&with_number("F", "5.4", 10));
        let theirs = with_number("F", "4.5", 15).value.into_iter().collect();
        let overwritten = Overwritten {
            version: String::from("one::system::2"),
            results: BTreeMap::from([(stood.what.clone(), theirs)]),
        };
        let said = with_number(status, value, minute);
        overwritten.plan((&stood, &said), decide(&stood, &said))
    }

    #[test]
    fn a_correction_takes_the_place_of_what_somebody_else_wrote() {
        for value in ["5.4", "4.5", "4.6"] {
            assert_eq!(CORRECTS, done("C", value, 20), "{value}");
        }
    }

    #[test]
    fn a_final_result_is_a_confirmation_a_repetition_or_another_value() {
        assert_eq!(REPLACES, done("F", "4.5", 20));
        assert_eq!(Ok(Plan::Overwritten), done("F", "5.4", 20));
        assert_eq!(Err(Refusal::AlreadyFinal), done("F", "4.7", 20));
    }

    #[test]
    fn an_older_correction_takes_the_place_of_nothing() {
        assert_eq!(Ok(Plan::Older), done("C", "5.4", 5));
    }

    #[test]
    fn who_a_result_came_from_is_no_change_of_it() {
        let node = |by: &str, magnitude: f64| {
            json!({
                "uid": {"value": by},
                "feeder_audit": {"originating_system_audit": {"system_id": by}},
                "value": {"magnitude": magnitude, "units": "mmol/L"}
            })
        };
        assert_eq!(content(&node("LAB", 5.4)), content(&node("other", 5.4)));
        assert_ne!(content(&node("LAB", 5.4)), content(&node("LAB", 4.5)));
        let mut found = Vec::new();
        quantities(&node("LAB", 4.5), &mut found);
        assert_eq!(vec![(String::from("4.5"), String::from("mmol/L"))], found);
    }
}
