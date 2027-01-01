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
use std::sync::Arc;

use ferrobridge_hl7v2::parse::Location;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::{Map, Value};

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
use crate::facade::ingest::finish::is_refused_for_good;
use crate::facade::ingest::in_error;
use crate::facade::ingest::nodes::Keeps;
use crate::hl7v2::known::open::Open;
use crate::identity::FhirResourceId;
use crate::identity::message::MessageKey;
use crate::identity::placed::Digest;
use crate::identity::record::CompositionBinding;
use crate::identity::result::{Finality, Report, Stored};
use crate::identity::store::Store;
use crate::identity::wording::Likeness;

/// What the sender is told of a result that is stored while nobody can tell who wrote the one before.
const UNSURE_REPLACED: &str = "the bridge cannot tell whether somebody else changed this result in the record after the laboratory reported it, and what this message says takes the place of what stood: the version before this one still shows it, and a person is asked to look at it";

/// What the sender is told of a result that comes again while nobody can tell who wrote what stands.
const UNSURE_LEFT: &str = "the bridge cannot tell whether somebody else changed this result in the record after the laboratory reported it, and this message says again what was reported before, so nothing is stored and a person is asked to look at it: when the result of the laboratory holds, let it send the whole report as a correction (OBX-11 C)";

/// What the sender is told of a result that takes the place of what somebody else wrote.
const REPLACED: &str = "somebody else changed this result in the record after the laboratory reported it, and what this message says takes the place of that: the version before this one still shows it, and a person is asked to look at it";

/// What the sender is told of a result that stands with what somebody else wrote beside its value.
const JOINED: &str = "somebody else changed this result in the record after the laboratory reported it, and it is stored with what they wrote beside the value: a flag, a range or a method that this message gives takes the place of theirs, the version before this one still shows it, and a person is asked to look at it";

/// What the sender is told of a result that comes again as it was before somebody else changed it.
const LEFT: &str = "somebody else changed this result in the record after the laboratory reported it, and this message says again what was reported before, so the changed result still stands and a person is asked to look at it: when the result of the laboratory holds, let it send that as a correction (OBX-11 C)";

/// What the queue lists a result under that somebody else changed and the laboratory repeats.
const STANDS: &str = "changed-result-stands";

/// What the queue lists a result under that took the place of what somebody else wrote.
const GONE: &str = "changed-result-replaced";

/// What the queue lists a result under of which nobody can tell who wrote what stands.
const UNCLEAR: &str = "changed-result-unclear";

/// What became of a result since the laboratory last set it.
#[derive(Debug, PartialEq, Eq)]
enum Since {
    /// Somebody else changed it.
    Changed {
        /// The digests its number can have in a message when the number or its unit is what
        /// changed, empty otherwise.
        numbers: Vec<Digest>,
        /// Whether the value itself changed, whatever its type.
        is_value: bool,
        /// Whether nothing but the number and its unit changed.
        is_all: bool,
    },
    /// It stands as the laboratory last set it, with what somebody else wrote beside the value.
    Beside,
    /// Nobody can tell: it is not found in the version that set it or in the one that stands, or
    /// that version is not known.
    Unknown,
}

/// What somebody else than the laboratory made of the results of one report.
#[derive(Debug, Default)]
pub(super) struct Overwritten {
    /// The report, by its type and its id.
    report: String,
    /// The version that stands.
    version: String,
    /// What the CDR holds as that version, `None` when none stands.
    pub(super) standing: Option<Arc<crate::cdr::held::Stored>>,
    /// Each result that is not known to stand as the laboratory reported it, by its test.
    results: BTreeMap<Digest, Since>,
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
        let Some(since) = self.results.get(&stood.what) else {
            return plan;
        };
        let is_changed = matches!(since, Since::Changed { .. });
        if matches!(plan, Ok(Plan::Older)) {
            // Passed over, the correction would tell its sender to send a correction.
            return if is_changed && said.status.corrects() {
                Err(Refusal::OlderCorrection)
            } else {
                plan
            };
        }
        if said.status.corrects() {
            return plan.map(|_| Plan::Replace { corrects: true });
        }
        if !matches!(said.status, Status::Final | Status::FinalOpen) || said.value.is_none() {
            return plan;
        }
        let adds = matches!(plan, Ok(Plan::Replace { .. }));
        if *since == Since::Beside && !adds {
            // What stands is the last word of the laboratory, so this is judged against that.
            return plan;
        }
        let is_final = stood.finality == Finality::Final;
        if self.is_confirmed_by(said) {
            // What the other one wrote beside the value they gave is no word of the laboratory.
            return Ok(match since {
                Since::Changed { is_all: false, .. } if is_final => Plan::Beside,
                _ => Plan::Replace { corrects: false },
            });
        }
        // A final result is still to come after one that is not, and takes its place.
        if !is_final {
            return plan;
        }
        match (plan, since) {
            (Ok(Plan::Replace { .. }), _) if !judges_anew(stood, said) => Ok(Plan::Overwritten),
            // What the other one wrote beside their own value is not about that of the laboratory.
            (Ok(Plan::Replace { .. }), Since::Changed { is_value: true, .. }) => {
                Ok(Plan::Replace { corrects: false })
            }
            (Ok(Plan::Replace { .. }), _) => Ok(Plan::Beside),
            (Ok(_), _) => Ok(Plan::Overwritten),
            (Err(_), Since::Changed { .. }) => Err(Refusal::ChangedSince),
            (plan, Since::Beside | Since::Unknown) => plan,
        }
    }

    /// Returns how each of `leaves` leaves the version `latest`, in which nothing stays when
    /// `is_last`: what somebody else wrote of a result or beside it stays. It is `None` where
    /// nobody can tell, or where the composition cannot say that a result does not hold.
    pub(super) fn leaving(
        &self,
        latest: &ObjectVersionId,
        (leaves, is_last): (&[&Stored], bool),
    ) -> Option<Vec<Keeps>> {
        let standing = self.standing.as_ref()?;
        if standing.uid.value() != latest.value() {
            return None;
        }
        let stands = openehr_its::json::to_canonical_value(&standing.composition);
        let way = |stored: &&Stored| match self.results.get(&stored.what) {
            Some(Since::Unknown) => None,
            None if !is_last => Some(Keeps::Nothing),
            _ => {
                let mut nodes = stored.nodes.iter().map(|uid| node(&stands, uid));
                let says_so = nodes.all(|node| node.is_some_and(in_error::is_possible));
                (says_so && !stored.nodes.is_empty()).then_some(Keeps::InError)
            }
        };
        leaves.iter().map(way).collect()
    }

    /// Returns whether what stands after `plan` still holds what somebody else wrote of the
    /// result `what`.
    pub(super) fn is_kept(&self, what: &Digest, plan: Option<Plan>) -> bool {
        let is_of_another = matches!(
            self.results.get(what),
            Some(Since::Changed { .. } | Since::Beside)
        );
        is_of_another && !matches!(plan, Some(Plan::Replace { .. }))
    }

    /// Returns what the queue knows a disagreement about the result of `said` by, which it lists
    /// under `code`.
    fn listed_as(&self, code: &str, said: &Said) -> String {
        format!("{code}/{}/{}", self.report, said.what)
    }

    /// Whether `said` has the number that somebody else wrote.
    fn is_confirmed_by(&self, said: &Said) -> bool {
        let quantities = said.quantities.as_ref();
        matches!(
            (self.results.get(&said.what), quantities),
            (Some(Since::Changed { numbers, .. }), Some(quantities))
                if numbers.contains(&quantities.value)
        )
    }
}

/// Whether `said` has a comment, a flag, a range, a method or a unit that `stood`, the result as
/// the laboratory reported it, had not. Who reported it and when it was analysed are none.
fn judges_anew(stood: &Stored, said: &Said) -> bool {
    !said.mark.read.is_subset(&stood.mark.read)
        || said.wording().likeness(stood.wording()) == Likeness::Completes
}

/// Returns the node of `value` with the `uid`.
pub(super) fn node<'v>(value: &'v Value, uid: &str) -> Option<&'v Value> {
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
pub(in crate::hl7v2) fn content(node: &Value) -> Value {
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

/// Whether the `members` are those of a quantity.
fn is_quantity(members: &Map<String, Value>) -> bool {
    members.get("magnitude").is_some_and(Value::is_number)
        && members.get("units").is_some_and(Value::is_string)
}

/// Adds each quantity below `value` to `found`: its number and its unit. One that says it is less
/// or more than its number has none.
fn quantities(value: &Value, found: &mut Vec<(String, String)>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| quantities(item, found)),
        Value::Object(members) if is_quantity(members) => {
            let is_exact = (members.get("magnitude_status")).is_none_or(|status| status == "=");
            let unit = members.get("units").and_then(Value::as_str);
            let number = members.get("magnitude").filter(|_| is_exact);
            found.extend(
                (number.zip(unit)).map(|(number, unit)| (number.to_string(), unit.to_owned())),
            );
        }
        Value::Object(members) => {
            (members.values()).for_each(|member| quantities(member, found));
        }
        _ => {}
    }
}

/// Adds the value of each result below `node` to `found`, without its flag and its range.
// NOTE: openEHR CLUSTER.laboratory_test_analyte.v1, at0001 "Analyte result".
fn values(node: &Value, found: &mut Vec<Value>) {
    match node {
        Value::Array(items) => items.iter().for_each(|item| values(item, found)),
        Value::Object(members)
            if members.get("_type").is_some_and(|kind| kind == "ELEMENT")
                && members
                    .get("archetype_node_id")
                    .is_some_and(|id| id == "at0001") =>
        {
            let mut value = members.get("value").cloned();
            if let Some(Value::Object(value)) = &mut value {
                value.retain(|name, _| {
                    !["normal_status", "normal_range", "other_reference_ranges"]
                        .contains(&name.as_str())
                });
            }
            found.extend(value);
        }
        Value::Object(members) => members.values().for_each(|member| values(member, found)),
        _ => {}
    }
}

/// Returns what `value` says beside the number and the unit of each quantity.
fn beside(value: &Value) -> Value {
    match value {
        Value::Array(items) => items.iter().map(beside).collect(),
        Value::Object(members) => {
            let is_quantity = is_quantity(members);
            let kept = members.iter().filter(|(name, _)| {
                !(is_quantity && ["magnitude", "units", "precision"].contains(&name.as_str()))
            });
            Value::Object((kept.map(|(name, member)| (name.clone(), beside(member)))).collect())
        }
        value => value.clone(),
    }
}

/// Returns how somebody else changed the result `before` to what it is `now`.
fn changed(store: &dyn Store, before: &[Value], now: &[Value]) -> Since {
    let numbers = |nodes: &[Value]| {
        let mut numbers = Vec::new();
        for node in nodes {
            quantities(node, &mut numbers);
        }
        numbers
    };
    let valued = |nodes: &[Value]| {
        let mut found = Vec::new();
        for node in nodes {
            values(node, &mut found);
        }
        found
    };
    let own = numbers(now);
    let is_value = own != numbers(before) || valued(now) != valued(before);
    let digests = match own.as_slice() {
        [(number, unit)] if own != numbers(before) => quantity::of_record(store, number, unit),
        _ => Vec::new(),
    };
    Since::Changed {
        numbers: digests,
        is_value,
        is_all: before.iter().map(beside).eq(now.iter().map(beside)),
    }
}

/// Returns the version `number` of the composition of `version`.
pub(in crate::hl7v2) fn numbered(
    version: &ObjectVersionId,
    number: u64,
) -> Option<ObjectVersionId> {
    let (of, _) = version.value().rsplit_once("::")?;
    ObjectVersionId::new(format!("{of}::{number}")).ok()
}

/// Returns the version `made` follows, `None` when it is the first.
pub(in crate::hl7v2) fn version_before(made: &ObjectVersionId) -> Option<ObjectVersionId> {
    // NOTE: no specification governs this: our own design; a version on a branch is none the
    // bridge makes, so it legitimately has no number here.
    let number = made.version_tree_id().value().parse::<u64>().ok()?;
    let before = number.checked_sub(1).filter(|number| *number > 0)?;
    numbered(made, before)
}

/// Returns the version of the composition `container` in `ehr_id` that an earlier delivery of the
/// message `key` names made, when the CDR holds its commit. Its answer can be lost, and then no
/// row says so.
///
/// # Errors
///
/// Returns the refusal of a CDR that has no answer now.
pub(super) async fn made_before(
    ingest: &Ingest<'_>,
    key: Option<&MessageKey>,
    (ehr_id, container): (&EhrId, &HierObjectId),
) -> Result<Option<ObjectVersionId>, Unsettled> {
    let Some(key) = key else {
        return Ok(None);
    };
    match ingest.earlier(key, [ehr_id]).await {
        Ok(earlier) => Ok(earlier.and_then(|earlier| {
            let (_, made) = earlier.version_of(container.value())?;
            Some(made.clone())
        })),
        Err(refused) if is_refused_for_good(&refused) => {
            tracing::warn!(status = ?refused.upstream(), "the CDR does not let the bridge read a contribution, so what somebody else changed before an earlier delivery of a message is not told");
            Ok(None)
        }
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

impl Settling<'_> {
    /// Returns which results of `report`, which `binding` names, are not known to stand as the
    /// laboratory last set them. A result of an earlier release is held against the last version
    /// that the bridge alone wrote. Where an earlier delivery of the message `key` names is in
    /// the CDR, they are those of the version before that.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal of a read.
    pub(super) async fn read_overwritten(
        facade: &Facade,
        (ingest, key): (&Ingest<'_>, Option<&MessageKey>),
        (id, binding, report): (&FhirResourceId, &CompositionBinding, &Report),
    ) -> Result<Overwritten, Unsettled> {
        let (ehr_id, container) = (binding.ehr(id)?, binding.container(id)?);
        let latest = ingest.held_at(&ehr_id, (&container, None)).await;
        let Some(latest) = latest.map_err(Unsettled::Upstream)? else {
            return Ok(Overwritten::default());
        };
        let mut version = latest.uid.value().to_owned();
        let latest = Arc::new(latest);
        let mut found = Overwritten {
            report: format!("{}/{}", report.kind, report.id),
            version: version.clone(),
            standing: Some(Arc::clone(&latest)),
            results: BTreeMap::new(),
        };
        if report.version.as_ref() == Some(&version) {
            return Ok(found);
        }
        let mut stands = openehr_its::json::to_canonical_value(&latest.composition);
        let made = made_before(ingest, key, (&ehr_id, &container)).await?;
        if let Some(before) = made.as_ref().and_then(version_before) {
            let held = ingest.held_at(&ehr_id, (&container, Some(&before))).await;
            if let Some(held) = held.map_err(Unsettled::Upstream)? {
                before.value().clone_into(&mut version);
                found.version.clone_from(&version);
                stands = openehr_its::json::to_canonical_value(&held.composition);
                // The message is judged as the first time, so it makes the change it made then.
                found.standing = Some(Arc::new(held));
            }
            if report.version.as_ref() == Some(&version) {
                return Ok(found);
            }
        }
        let mut read: BTreeMap<&str, Option<Value>> = BTreeMap::new();
        for stored in &report.results {
            let set = stored.set_in.as_ref().or(report.version.as_ref());
            if stored.is_beside {
                found.results.insert(stored.what.clone(), Since::Beside);
            }
            if set == Some(&version) {
                continue;
            }
            // NOTE: no specification governs this: our own design; a copy in another record is a
            // composition of its own, and its history does not begin with what the message set.
            let of_this = |set: &&String| set.split("::").next() == version.split("::").next();
            let set = set.filter(of_this);
            if let Some(set) = set.filter(|set| !read.contains_key(set.as_str())) {
                let held = Self::composition_at(ingest, &ehr_id, set).await?;
                let held = held.as_ref().map(openehr_its::json::to_canonical_value);
                read.insert(set, held);
            }
            let before = set.and_then(|set| read.get(set.as_str())?.as_ref());
            let before = before.and_then(|before| result(before, stored));
            let since = match (before, result(&stands, stored)) {
                (Some(before), Some(now)) if before == now => continue,
                (Some(before), Some(now)) => changed(facade.store(), &before, &now),
                _ => Since::Unknown,
            };
            found.results.insert(stored.what.clone(), since);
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
        (ingest, key): (&Ingest<'_>, Option<&MessageKey>),
        (id, binding, report): (&FhirResourceId, &CompositionBinding, &Report),
        (sent, takes): (&[Sent<'_>], bool),
    ) -> Result<Overwritten, Unsettled> {
        let read = Self::read_overwritten(facade, (ingest, key), (id, binding, report)).await;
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

    /// Leaves out what is told of results that somebody else changed or that nobody can follow, and
    /// closes no entry about them, for a message that is stored already: it puts nothing in the
    /// place of what stands now, and all of it was told the first time.
    pub(super) fn forget_changed(&mut self) {
        let of_a_change = [UNSURE_REPLACED, UNSURE_LEFT, REPLACED, JOINED];
        (self.again).retain(|(_, told)| !of_a_change.contains(told));
        (self.open).retain(|open| ![UNCLEAR, GONE].contains(&open.code));
        let is_closed = |key: &String| [STANDS, UNCLEAR].iter().any(|code| key.starts_with(code));
        self.listing.settled.retain(|key| !is_closed(key));
    }

    /// Notes each result of `planned` that stands with what somebody else wrote of it after the
    /// message. None does when `is_whole`: the report of the message takes the place of all of it.
    pub(super) fn share(
        &mut self,
        overwritten: &Overwritten,
        (planned, is_whole): (&[Planned<'_, '_>], bool),
    ) {
        let kept = planned
            .iter()
            .filter(|(one, _, plan)| !is_whole && overwritten.is_kept(&one.unit.said.what, *plan));
        self.shared
            .extend(kept.filter_map(|(one, _, _)| one.entries.first().map(|(place, _, _)| *place)));
    }

    /// Notes for the sender and for a person what `planned` does to the results that somebody
    /// else changed. `is_whole` says that the report of the message takes the place of all of it.
    pub(super) fn tell_overwritten(
        &mut self,
        overwritten: &Overwritten,
        (planned, is_whole): (&[Planned<'_, '_>], bool),
    ) {
        for one @ (sent, _, plan) in planned {
            let said = &sent.unit.said;
            let is_taken = *plan != Some(Plan::Beside) || overwritten.is_confirmed_by(said);
            if is_whole || (alters(one) && is_taken) {
                // The laboratory stands behind what is stored, so nobody has to look at it.
                let settled = [STANDS, UNCLEAR].map(|code| overwritten.listed_as(code, said));
                self.listing.settled.extend(settled);
            }
            let Some(since) = overwritten.results.get(&said.what) else {
                continue;
            };
            let (is_all, is_unsure) = match since {
                Since::Changed { is_all, .. } => (*is_all, false),
                // Nobody changed it since, and what stands beside it was told before.
                Since::Beside if !is_whole && !alters(one) && *plan != Some(Plan::Overwritten) => {
                    continue;
                }
                Since::Beside => (false, false),
                Since::Unknown => (false, true),
            };
            if is_all && overwritten.is_confirmed_by(said) {
                continue;
            }
            let is_replaced = is_whole || alters(one);
            let (code, told) = match (is_unsure, is_replaced) {
                (false, true) if !is_whole && *plan == Some(Plan::Beside) => (GONE, JOINED),
                (false, true) => (GONE, REPLACED),
                (false, false) => (STANDS, LEFT),
                (true, true) => (UNCLEAR, UNSURE_REPLACED),
                (true, false) => (UNCLEAR, UNSURE_LEFT),
            };
            // A disagreement that goes on is one, and each version that goes is another.
            let key = if is_replaced {
                format!("{code}/{}/{}", overwritten.version, said.what)
            } else {
                overwritten.listed_as(code, said)
            };
            let at = Location::segment("OBX", sent.sequence());
            self.open.push(Open {
                key,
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

    use super::{Overwritten, Since, beside, content, quantities, values};
    use crate::hl7v2::correction::plan::tests::{CORRECTS, REPLACES, said, stored};
    use crate::hl7v2::correction::plan::{Plan, Refusal, decide};
    use crate::identity::placed::Digest;
    use crate::identity::wording::Quantities;

    /// What `status` and `value` do to a final 5.4 that somebody else made 4.5.
    fn done(status: &str, value: &str, minute: u8) -> Result<Plan, Refusal> {
        let theirs = Digest::of(b"4.5");
        let since = Since::Changed {
            numbers: vec![theirs],
            is_value: true,
            is_all: true,
        };
        done_since(since, (status, value, minute))
    }

    /// What a message does to a final 5.4 of which became what `since` says.
    fn done_since(
        since: Since,
        (status, value, minute): (&str, &str, u8),
    ) -> Result<Plan, Refusal> {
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
        let overwritten = Overwritten {
            report: String::from("DiagnosticReport/one"),
            version: String::from("one::system::2"),
            standing: None,
            results: BTreeMap::from([(stood.what.clone(), since)]),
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
        assert_eq!(Err(Refusal::ChangedSince), done("F", "4.7", 20));
    }

    #[test]
    fn an_older_correction_takes_the_place_of_nothing_and_is_shown_to_a_person() {
        assert_eq!(Err(Refusal::OlderCorrection), done("C", "5.4", 5));
        assert_eq!(
            Ok(Plan::Older),
            done_since(Since::Unknown, ("C", "5.4", 5)),
            "nothing says that anybody changed it"
        );
    }

    #[test]
    fn a_correction_is_never_the_same_when_nobody_can_tell_what_stands() {
        for value in ["5.4", "4.6"] {
            let done = done_since(Since::Unknown, ("C", value, 20));
            assert_eq!(CORRECTS, done, "{value}");
        }
        assert_eq!(
            Ok(Plan::Overwritten),
            done_since(Since::Unknown, ("F", "5.4", 20))
        );
    }

    #[test]
    fn a_number_that_nobody_changed_is_not_confirmed() {
        let noted = || Since::Changed {
            numbers: Vec::new(),
            is_value: false,
            is_all: false,
        };
        assert_eq!(
            Ok(Plan::Overwritten),
            done_since(noted(), ("F", "5.4", 20)),
            "the note stays"
        );
        assert_eq!(CORRECTS, done_since(noted(), ("C", "5.4", 20)));
    }

    /// What a final 5.4 that says `content` more does to one that somebody else made 4.5.
    fn done_with(content: &str, is_judged_by: bool) -> Result<Plan, Refusal> {
        let stood = stored(&said("F", "5.4", 10));
        let mut said = said("F", "5.4", 20);
        let content = Digest::of(content.as_bytes());
        said.content.insert(content.clone());
        if is_judged_by {
            said.mark.read.insert(content);
        }
        let since = Since::Changed {
            numbers: vec![Digest::of(b"4.5")],
            is_value: true,
            is_all: true,
        };
        let overwritten = Overwritten {
            results: BTreeMap::from([(stood.what.clone(), since)]),
            ..Overwritten::default()
        };
        overwritten.plan((&stood, &said), decide(&stood, &said))
    }

    #[test]
    fn another_observer_is_no_reason_to_replace_what_somebody_else_wrote() {
        assert_eq!(Ok(Plan::Overwritten), done_with("observer 2", false));
        assert_eq!(REPLACES, done_with("haemolytic", true));
    }

    #[test]
    fn a_confirmed_number_leaves_what_stands_beside_it() {
        let since = |is_all| Since::Changed {
            numbers: vec![Digest::of(b"4.5")],
            is_value: true,
            is_all,
        };
        let message = ("F", "4.5", 20);
        assert_eq!(REPLACES, done_since(since(true), message));
        assert_eq!(Ok(Plan::Beside), done_since(since(false), message));
    }

    #[test]
    fn a_flag_and_a_range_are_no_part_of_a_value_and_a_text_is_one() {
        let value = |value: serde_json::Value| {
            let node = json!({"items": [
                {"_type": "ELEMENT", "archetype_node_id": "at0001", "value": value},
                {"_type": "ELEMENT", "archetype_node_id": "at0003", "value": "a note"}
            ]});
            let mut found = Vec::new();
            values(&node, &mut found);
            found
        };
        let plain = json!({"magnitude": 5.4, "units": "mmol/L"});
        let mut flagged = plain.clone();
        flagged["normal_status"] = json!({"code_string": "HH"});
        flagged["normal_range"] = json!({"upper": {"magnitude": 5.0}});
        assert_eq!(value(plain), value(flagged));
        let text = |words: &str| json!({"_type": "DV_TEXT", "value": words});
        assert_ne!(value(text("clear")), value(text("cloudy")));
    }

    #[test]
    fn a_number_that_is_less_than_what_it_says_is_none() {
        let less = json!({"magnitude": 4.5, "units": "mmol/L", "magnitude_status": "<"});
        let mut found = Vec::new();
        quantities(&less, &mut found);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_number_is_nothing_beside_itself_and_its_range_is() {
        let result = |magnitude: f64, high: f64| {
            json!({"value": {"magnitude": magnitude, "units": "mmol/L", "precision": 1,
                "normal_range": {"upper": {"magnitude": high, "units": "mmol/L"}, "text": high}}})
        };
        assert_eq!(beside(&result(5.4, 5.0)), beside(&result(4.5, 5.0)));
        assert_ne!(beside(&result(5.4, 5.0)), beside(&result(5.4, 6.0)));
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
