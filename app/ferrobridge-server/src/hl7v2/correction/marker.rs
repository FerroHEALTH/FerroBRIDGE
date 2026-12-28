// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The line of a test whose result arrived and is not stored, for what the message alone
//! shows to be wrong with it.
//!
//! Without a line the report would read as complete, and the test as one that nobody asked
//! for. Where the record holds nothing of the test, it stands by its name as registered,
//! without a value and with a comment that says who speaks, so its report is partial. It is
//! a pending result to the bridge: the right one takes its place without a correction and
//! closes its entry in the failures queue. No specification governs it: our own design.
// NOTE: openEHR-EHR-CLUSTER.laboratory_test_analyte.v1, at0015 "Registered": "registered in the
// Laboratory Information System, but there is nothing yet available".

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::bundle::{of_kind, paired};
use super::held::Fault;
use super::meant::{late, of_test};
use super::plan::Said;
use super::plan::status::Status;
use super::read::{Unit, Written, lines};
use super::sent::Sent;
use super::stored::{RESULT, Settling};
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::groups;
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Mark, Report, Stored};

/// The comment of such a line.
const ARRIVED: &str =
    "FerroBRIDGE: a result of this test arrived and was not stored. Ask the laboratory.";

/// The FHIR status of a result that is still to come.
// NOTE: HL7 v2-to-FHIR, ConceptMap table-hl70085-to-observation-status: `I` is `registered`.
const REGISTERED: &str = "registered";

/// Returns what the message says of the result `unit` once only its line is stored, which
/// the failures queue knows by `key` when it lists it.
pub(super) fn of(unit: &Unit, key: Option<&str>) -> Unit {
    let comment = Digest::of(ARRIVED.as_bytes());
    let said = &unit.said;
    Unit {
        segments: unit.segments.first().copied().into_iter().collect(),
        measured: unit.measured.clone(),
        ended: unit.ended,
        code: unit.code.clone(),
        pending: key.map(|key| (comment.clone(), key.to_owned())),
        withdraws: false,
        timed: unit.timed,
        noted: true,
        written: Written::Whole,
        kin: unit.kin.clone(),
        said: Said {
            status: Status::Open,
            what: said.what.clone(),
            apart: said.apart.clone(),
            value: None,
            values: BTreeSet::new(),
            verified: BTreeMap::new(),
            number: None,
            is_bare: false,
            fills: Vec::new(),
            quantities: None,
            clears: false,
            content: BTreeSet::from([comment.clone()]),
            mark: Mark {
                device: said.mark.device.clone(),
                read: BTreeSet::from([comment]),
            },
            at: said.at,
        },
    }
}

/// Makes the first `Observation` of each result `faults` names in `bundle`, which the maps
/// made of `message`, and of each that is held back with one, its line. The times are read
/// in `zones`.
pub(in crate::hl7v2) fn state(
    bundle: &mut Value,
    (message, zones): (&Message, &Zones<'_>),
    faults: &[Fault],
) {
    if faults.is_empty() {
        return;
    }
    let lines = lines(message, zones);
    let of_one = |place: usize| -> BTreeSet<usize> {
        let line = lines.iter().find(|line| line.sequence == place);
        let others = lines
            .iter()
            .filter(|other| line.is_some_and(|line| line.is_of_one_result(other)));
        others.map(|other| other.sequence).collect()
    };
    let mut refused = BTreeSet::new();
    for at in faults.iter().flat_map(Fault::places) {
        let own = of_one(at.sequence);
        let is_code = groups::is_code(message, &own);
        refused.extend(groups::with(message, &own, is_code));
        refused.extend(own);
    }
    let firsts: BTreeSet<usize> = (refused.into_iter())
        .filter_map(|place| of_one(place).first().copied())
        .collect();
    let places: BTreeSet<usize> = {
        // Without a certain pairing the message is refused whole.
        let pairs = paired(message, &of_kind(bundle, RESULT)).unwrap_or_default();
        let entry = |place: &usize| Some((*pairs.get(place.checked_sub(1)?)?)?.0);
        firsts.iter().filter_map(entry).collect()
    };
    for (place, entry) in entries_of(bundle).into_iter().flatten().enumerate() {
        if let Some(result) = resource_of(entry).filter(|_| places.contains(&place)) {
            result.retain(|name, _| {
                let is_said = [
                    "component",
                    "interpretation",
                    "referenceRange",
                    "dataAbsentReason",
                ];
                !name.starts_with("value") && !is_said.contains(&name.as_str())
            });
            let status = Value::String(REGISTERED.to_owned());
            result.insert(String::from("status"), status);
            let text = Value::String(ARRIVED.to_owned());
            let note = Value::Object(BTreeMap::from([(String::from("text"), text)]));
            result.insert(String::from("note"), Value::Array(vec![note]));
        }
    }
}

impl Settling<'_> {
    /// Whether the line `one` of the ordered `test`, of whose report the message says
    /// `said`, is stored: none of `known`, nor of `lost`, those not found again, holds
    /// something of the test at that time, and it was not taken back since. A line that is
    /// not stored is left out, and what stands in its place is kept in `stood`.
    pub(super) fn takes_line(
        &mut self,
        (known, lost, gone): (&[Report], &[Report], &[Report]),
        (test, said): (&Digest, &Frame),
        one: &Sent<'_>,
    ) -> bool {
        let stands = of_test(known, (test, &one.unit)).chain(of_test(lost, (test, &one.unit)));
        let stands: Vec<&Stored> = stands
            .filter(|(_, report, _)| {
                !report.frame.is_at_two_times(said) && !report.frame.is_of_another_specimen(said)
            })
            .map(|(_, _, stored)| stored)
            .collect();
        let is_free = stands.is_empty() && late(gone, (test, said), one).is_ok();
        // One that is still to come, such as an earlier line, says nothing yet.
        let told = stands
            .into_iter()
            .filter(|stored| stored.value.is_some() || !stored.finality.is_open());
        let told: Vec<Stored> = told.cloned().collect();
        if !told.is_empty() {
            self.stood.insert(one.sequence(), told);
        }
        if !is_free {
            for (place, url, _) in &one.entries {
                self.dropped.insert(*place);
                self.passed.insert(*place);
                self.dropped_urls.insert((*url).to_owned());
            }
        }
        is_free
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{ARRIVED, state};
    use crate::hl7v2::correction::held::Fault;
    use crate::hl7v2::status;

    #[test]
    fn a_line_has_the_name_of_its_test_and_nothing_of_its_result() {
        let text = "MSH|^~\\&|LAB|NORTHLAB\rOBR|1\rOBX|1|NM|K^K^L||5.4|mmol/L|3-5|HH|||X\rOBX|2|NM|Na^Na^L||128||||||F\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let result = |code: &str| {
            format!(
                r#"{{"fullUrl":"urn:{code}","resource":{{"resourceType":"Observation","status":"cancelled","code":{{"coding":[{{"code":"{code}"}}]}},"valueQuantity":{{"value":5.4}},"interpretation":[],"referenceRange":[]}}}}"#
            )
        };
        let bundle = format!(r#"{{"entry":[{},{}]}}"#, result("K"), result("Na"));
        let mut bundle: Value = serde_json::from_str(&bundle).expect("the Bundle is JSON");
        let before = bundle.clone();
        let faults = [Fault::Status(status::Fault::AbsentWithValue(vec![1]))];
        state(&mut bundle, (&message, &Zones::of(&message, None)), &faults);
        let entry = |bundle: &Value, at: usize| {
            let entries = bundle.get("entry").and_then(Value::as_array);
            let entry = entries.and_then(|entries| entries.get(at));
            entry.and_then(|entry| entry.get("resource")).cloned()
        };
        assert_eq!(entry(&before, 1), entry(&bundle, 1), "the other one stays");
        let expected = format!(
            r#"{{"resourceType":"Observation","status":"registered","code":{{"coding":[{{"code":"K"}}]}},"note":[{{"text":"{ARRIVED}"}}]}}"#
        );
        let expected: Value = serde_json::from_str(&expected).expect("the result is JSON");
        assert_eq!(Some(expected), entry(&bundle, 0));
    }
}
