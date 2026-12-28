// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What is recorded of the status of a problem, and what a FHIR reader is
//! told (#3222, #3223): the cases every mapping of a problem is held to.
//!
//! The words of each value are those of the CKM `problem_diagnosis.v1` and
//! `problem_qualifier.v2`. FHIR R4 `Condition` holds one `clinicalStatus` and
//! one `verificationStatus`, and `con-4` lets a condition abate only when it
//! is inactive, resolved or in remission.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use serde_json::{Value, json};

/// One record of a problem and what is told of it.
#[derive(Debug)]
pub(crate) struct Case {
    /// The values of the qualifier, each its element, its code and its words. One in
    /// words has no code, and `synthetic::gone` is the code of another terminology.
    pub(crate) qualifier: &'static [(&'static str, &'static str, &'static str)],
    /// The diagnostic certainty.
    pub(crate) certainty: Option<(&'static str, &'static str)>,
    /// Whether a date of resolution or remission is recorded.
    pub(crate) dated: bool,
    /// The `verificationStatus`.
    pub(crate) verification: Option<&'static str>,
    /// The `clinicalStatus`.
    pub(crate) clinical: Option<&'static str>,
    /// Whether the date is told.
    pub(crate) abated: bool,
    /// The notes that quote what no status or date tells, in their order.
    pub(crate) quoted: &'static [&'static str],
    /// The list it stands in, `None` for a refuted one.
    pub(crate) list: Option<List>,
}

/// A list of a patient summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    /// The current problems.
    Current,
    /// The past problems.
    Past,
}

const REFUTED: (&str, &str, &str) = ("at0004", "at0088", "Refuted");
const PRELIMINARY: (&str, &str, &str) = ("at0004", "at0016", "Preliminary");
const WORKING: (&str, &str, &str) = ("at0004", "at0017", "Working");
const ESTABLISHED: (&str, &str, &str) = ("at0004", "at0018", "Established");
const CURRENT: (&str, &str, &str) = ("at0060", "at0062", "Current");
const PAST: (&str, &str, &str) = ("at0060", "at0061", "Past");
const ACTIVE: (&str, &str, &str) = ("at0003", "at0026", "Active");
const INACTIVE: (&str, &str, &str) = ("at0003", "at0027", "Inactive");
const RESOLVED: (&str, &str, &str) = ("at0083", "at0084", "Resolved");
const RELAPSED: (&str, &str, &str) = ("at0083", "at0097", "Relapsed");
const REMISSION: (&str, &str, &str) = ("at0089", "at0090", "In remission");
const NOT_RESOLVING: (&str, &str, &str) = ("at0083", "at0086", "Not resolving");
const RESOLVING: (&str, &str, &str) = ("at0083", "at0085", "Resolving");
const NOT_IN_REMISSION: (&str, &str, &str) = ("at0089", "at0092", "Not in remission");
const ONGOING: (&str, &str, &str) = ("at0001", "at0035", "Ongoing");
const RECURRENCE: (&str, &str, &str) = ("at0071", "at0096", "Recurrence");
/// Parts in words, which have no code.
const RELAPSED_IN_WORDS: (&str, &str, &str) = ("at0083", "", "Relapsed");
const RETURNED_IN_WORDS: (&str, &str, &str) = ("at0089", "", "Came back");
const ONGOING_IN_WORDS: (&str, &str, &str) = ("at0001", "", "Goes on since May");
const FIRST_IN_WORDS: (&str, &str, &str) = ("at0001", "", "First episode");
const SECOND_IN_WORDS: (&str, &str, &str) = ("at0071", "", "Second time");
const SUSPECTED: (&str, &str) = ("at0074", "Suspected");
const PROBABLE: (&str, &str) = ("at0075", "Probable");
const CONFIRMED: (&str, &str) = ("at0076", "Confirmed");

/// Nothing recorded of the status.
const PLAIN: Case = Case {
    qualifier: &[],
    certainty: None,
    dated: false,
    verification: None,
    clinical: None,
    abated: false,
    quoted: &[],
    list: Some(List::Current),
};

/// The quote of a date that goes out beside no status (#3554).
const DATED: &[&str] = &["date of resolution in the record: 2021-04-01T00:00:00Z"];

/// The cases of `verificationStatus`: refuted wins, then the least certain.
const VERIFIED: &[Case] = &[
    PLAIN,
    Case {
        certainty: Some(SUSPECTED),
        verification: Some("provisional"),
        ..PLAIN
    },
    Case {
        certainty: Some(PROBABLE),
        verification: Some("provisional"),
        ..PLAIN
    },
    Case {
        certainty: Some(CONFIRMED),
        verification: Some("confirmed"),
        ..PLAIN
    },
    Case {
        qualifier: &[PRELIMINARY],
        verification: Some("unconfirmed"),
        ..PLAIN
    },
    Case {
        qualifier: &[WORKING],
        verification: Some("provisional"),
        ..PLAIN
    },
    Case {
        qualifier: &[ESTABLISHED],
        verification: Some("confirmed"),
        ..PLAIN
    },
    Case {
        qualifier: &[ESTABLISHED],
        certainty: Some(CONFIRMED),
        verification: Some("confirmed"),
        ..PLAIN
    },
    Case {
        qualifier: &[ESTABLISHED],
        certainty: Some(SUSPECTED),
        verification: Some("provisional"),
        ..PLAIN
    },
    Case {
        qualifier: &[PRELIMINARY],
        certainty: Some(CONFIRMED),
        verification: Some("unconfirmed"),
        ..PLAIN
    },
    Case {
        qualifier: &[REFUTED],
        verification: Some("refuted"),
        list: None,
        ..PLAIN
    },
    Case {
        qualifier: &[REFUTED],
        certainty: Some(CONFIRMED),
        verification: Some("refuted"),
        list: None,
        ..PLAIN
    },
    Case {
        qualifier: &[REFUTED, ACTIVE],
        certainty: Some(CONFIRMED),
        dated: true,
        verification: Some("refuted"),
        list: None,
        quoted: DATED,
        ..PLAIN
    },
];

/// The cases of `clinicalStatus`: the first statement that holds, before a
/// date, and the date told only beside a status that ends the illness and quoted beside
/// any other.
const CLINICAL: &[Case] = &[
    Case {
        qualifier: &[NOT_RESOLVING],
        dated: true,
        clinical: Some("active"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[RESOLVING],
        dated: true,
        clinical: Some("active"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[NOT_IN_REMISSION],
        dated: true,
        clinical: Some("active"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[ONGOING],
        dated: true,
        clinical: Some("active"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[ONGOING, RECURRENCE],
        clinical: Some("recurrence"),
        ..PLAIN
    },
    Case {
        qualifier: &[INACTIVE, NOT_RESOLVING],
        clinical: Some("inactive"),
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[PAST, RELAPSED],
        clinical: Some("inactive"),
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[INACTIVE, RELAPSED],
        clinical: Some("relapse"),
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE],
        clinical: Some("active"),
        ..PLAIN
    },
    Case {
        qualifier: &[CURRENT],
        clinical: Some("active"),
        ..PLAIN
    },
    Case {
        qualifier: &[CURRENT, ACTIVE],
        clinical: Some("active"),
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE],
        dated: true,
        clinical: Some("active"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE, RECURRENCE],
        clinical: Some("recurrence"),
        ..PLAIN
    },
    Case {
        qualifier: &[RECURRENCE],
        clinical: Some("recurrence"),
        ..PLAIN
    },
    Case {
        qualifier: &[RELAPSED],
        clinical: Some("relapse"),
        ..PLAIN
    },
    Case {
        qualifier: &[RELAPSED],
        dated: true,
        clinical: Some("relapse"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[REMISSION],
        clinical: Some("remission"),
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE, REMISSION],
        dated: true,
        clinical: Some("remission"),
        abated: true,
        ..PLAIN
    },
    // A cancer in remission in 2021 came back, whatever the other parts say.
    Case {
        qualifier: &[INACTIVE, RELAPSED],
        dated: true,
        clinical: Some("relapse"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE, RECURRENCE],
        dated: true,
        clinical: Some("recurrence"),
        quoted: DATED,
        ..PLAIN
    },
    Case {
        qualifier: &[PAST, RELAPSED],
        dated: true,
        clinical: Some("inactive"),
        abated: true,
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[INACTIVE],
        clinical: Some("inactive"),
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[PAST],
        clinical: Some("inactive"),
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[PAST],
        dated: true,
        clinical: Some("inactive"),
        abated: true,
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[RESOLVED],
        clinical: Some("resolved"),
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE, RESOLVED],
        dated: true,
        clinical: Some("resolved"),
        abated: true,
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        dated: true,
        clinical: Some("inactive"),
        abated: true,
        list: Some(List::Past),
        ..PLAIN
    },
    Case {
        qualifier: &[RECURRENCE],
        dated: true,
        clinical: Some("inactive"),
        abated: true,
        list: Some(List::Past),
        ..PLAIN
    },
];

/// The cases of a part in words (#3417): it may say that the illness came back, so no
/// status that ends it stands beside it, and no list of current problems misses it.
const IN_WORDS: &[Case] = &[
    Case {
        qualifier: &[PAST, RELAPSED_IN_WORDS],
        quoted: &[
            "resolution phase in the record: Relapsed",
            "current or past in the record: Past",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[RESOLVED, FIRST_IN_WORDS],
        dated: true,
        quoted: &[
            "episodicity in the record: First episode",
            "resolution phase in the record: Resolved",
            "date of resolution in the record: 2021-04-01T00:00:00Z",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[RESOLVED, RETURNED_IN_WORDS],
        dated: true,
        quoted: &[
            "remission status in the record: Came back",
            "resolution phase in the record: Resolved",
            "date of resolution in the record: 2021-04-01T00:00:00Z",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[REMISSION, RELAPSED_IN_WORDS],
        dated: true,
        quoted: &[
            "resolution phase in the record: Relapsed",
            "remission status in the record: In remission",
            "date of resolution in the record: 2021-04-01T00:00:00Z",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[INACTIVE, ONGOING_IN_WORDS],
        quoted: &[
            "episodicity in the record: Goes on since May",
            "active or inactive in the record: Inactive",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[RELAPSED_IN_WORDS],
        dated: true,
        quoted: &[
            "resolution phase in the record: Relapsed",
            "date of resolution in the record: 2021-04-01T00:00:00Z",
        ],
        ..PLAIN
    },
    Case {
        qualifier: &[ACTIVE, RETURNED_IN_WORDS],
        clinical: Some("active"),
        quoted: &["remission status in the record: Came back"],
        ..PLAIN
    },
    // A code of another terminology is no code of the archetype, whichever element holds it.
    Case {
        qualifier: &[("at0083", "synthetic::gone", "Gone")],
        quoted: &["resolution phase in the record: Gone"],
        ..PLAIN
    },
    Case {
        qualifier: &[("at0089", "synthetic::gone", "Gone")],
        quoted: &["remission status in the record: Gone"],
        ..PLAIN
    },
    Case {
        qualifier: &[("at0001", "synthetic::gone", "Gone")],
        quoted: &["episodicity in the record: Gone"],
        ..PLAIN
    },
    Case {
        qualifier: &[("at0071", "synthetic::gone", "Gone")],
        quoted: &["occurrence in the record: Gone"],
        ..PLAIN
    },
    // Which time it is says nothing of whether it lasts, in words as in a code.
    Case {
        qualifier: &[PAST, SECOND_IN_WORDS],
        clinical: Some("inactive"),
        list: Some(List::Past),
        quoted: &["occurrence in the record: Second time"],
        ..PLAIN
    },
];

/// Every case.
pub(crate) fn cases() -> impl Iterator<Item = &'static Case> {
    VERIFIED.iter().chain(CLINICAL).chain(IN_WORDS)
}

/// The `value` of an element: one of the archetype's own codes, a code of the
/// terminology before its `::`, or `words` alone without a code.
fn local(code: &str, words: &str) -> Value {
    if code.is_empty() {
        return json!({ "_type": "DV_TEXT", "value": words });
    }
    let (terminology, code) = code.split_once("::").unwrap_or(("local", code));
    json!({
        "_type": "DV_CODED_TEXT", "value": words,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code
        }
    })
}

/// An element at `node` holding `value`.
fn element(node: &str, value: &Value) -> Value {
    json!({
        "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": "Element" },
        "archetype_node_id": node, "value": value
    })
}

/// The structured body site of the wrist on `side`, one of the archetype's
/// codes with its words (`anatomical_location.v1` `at0002`).
pub(crate) fn wrist((code, side): (&str, &str)) -> Value {
    json!({
        "_type": "CLUSTER", "name": { "_type": "DV_TEXT", "value": "Structured body site" },
        "archetype_node_id": "openEHR-EHR-CLUSTER.anatomical_location.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": {
                "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-CLUSTER.anatomical_location.v1"
            },
            "rm_version": "1.1.0"
        },
        "items": [
            element("at0001", &json!({ "_type": "DV_TEXT", "value": "Wrist" })),
            element("at0002", &local(code, side))
        ]
    })
}

/// Returns `problem` with the structured body site [`wrist`] of `side`.
pub(crate) fn on_the_wrist(mut problem: Value, side: (&str, &str)) -> Result<Value, &'static str> {
    problem["data"]["items"]
        .as_array_mut()
        .ok_or("the items")?
        .push(wrist(side));
    Ok(problem)
}

/// The sides of the body a structured site names.
pub(crate) const SIDES: [(&str, &str); 3] = [
    ("at0003", "Left"),
    ("at0004", "Right"),
    ("at0083", "Right and left"),
];

impl Case {
    /// Returns `problem`, a `problem_diagnosis.v1`, with what the case records.
    pub(crate) fn recorded(&self, mut problem: Value) -> Result<Value, &'static str> {
        let items = problem["data"]["items"].as_array_mut().ok_or("the items")?;
        if let Some((code, words)) = self.certainty {
            items.push(element("at0073", &local(code, words)));
        }
        if self.dated {
            items.push(element(
                "at0030",
                &json!({ "_type": "DV_DATE_TIME", "value": "2021-04-01T00:00:00Z" }),
            ));
        }
        if !self.qualifier.is_empty() {
            let held: Vec<Value> = self
                .qualifier
                .iter()
                .map(|(node, code, words)| element(node, &local(code, words)))
                .collect();
            items.push(json!({
                "_type": "CLUSTER", "name": { "_type": "DV_TEXT", "value": "Status" },
                "archetype_node_id": "openEHR-EHR-CLUSTER.problem_qualifier.v2",
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": {
                        "_type": "ARCHETYPE_ID",
                        "value": "openEHR-EHR-CLUSTER.problem_qualifier.v2"
                    },
                    "rm_version": "1.1.0"
                },
                "items": held
            }));
        }
        Ok(problem)
    }

    /// Asserts that `condition` tells what the case says, one coding of each
    /// status.
    pub(crate) fn told(&self, condition: &Value) {
        for (element, system, code) in [
            (
                "verificationStatus",
                "condition-ver-status",
                self.verification,
            ),
            ("clinicalStatus", "condition-clinical", self.clinical),
        ] {
            let expected = code.map_or(Value::Null, |code| {
                json!([{
                    "system": format!("http://terminology.hl7.org/CodeSystem/{system}"),
                    "code": code
                }])
            });
            assert_eq!(
                expected, condition[element]["coding"],
                "{self:?}: {condition}"
            );
        }
        assert_eq!(
            self.abated,
            condition["abatementDateTime"].is_string(),
            "{self:?}: {condition}"
        );
        let quoted: Vec<&str> = condition["note"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|note| note["text"].as_str())
            .filter(|text| text.contains(" in the record: "))
            .collect();
        assert_eq!(self.quoted, quoted, "{self:?}: {condition}");
    }
}

/// Returns `problem` with no name but the reason that it is not known (RM
/// `ELEMENT.null_flavour`).
pub(crate) fn unnamed(mut problem: Value) -> Result<Value, &'static str> {
    let name = problem["data"]["items"]
        .as_array_mut()
        .and_then(|items| {
            items
                .iter_mut()
                .find(|item| item["archetype_node_id"] == "at0002")
        })
        .ok_or("the name")?;
    unvalued(name)?;
    Ok(problem)
}

/// Takes the value of `element` away, and says that it is not known (RM
/// `ELEMENT.null_flavour`).
pub(crate) fn unvalued(element: &mut Value) -> Result<(), &'static str> {
    let name = element.as_object_mut().ok_or("the element")?;
    name.remove("value");
    name.insert(
        String::from("null_flavour"),
        json!({
            "_type": "DV_CODED_TEXT", "value": "unknown",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "253"
            }
        }),
    );
    Ok(())
}

/// The two projects that map a problem to a resource of its own and to a
/// summary read one text, so a case of the one holds for the other.
#[test]
fn the_summary_and_the_single_resources_map_a_problem_alike() {
    macro_rules! mapping {
        ($project:literal, $file:literal) => {
            include_str!(concat!("../../mappings/", $project, "/", $file))
        };
    }
    assert_eq!(
        mapping!("eps", "ferrobridge_problem_diagnosis.v1.Condition.yml"),
        mapping!("annex-x", "ferrobridge_problem_diagnosis.v1.Condition.yml")
    );
    assert_eq!(
        mapping!("eps", "ferrobridge_problem_qualifier.v2.Condition.yml"),
        mapping!("annex-x", "ferrobridge_problem_qualifier.v2.Condition.yml")
    );
    let opening = "  - name: \"certainty\"\n";
    let rows = |text: &'static str| text.split_once(opening).map(|(_, rows)| rows);
    assert!(
        rows(mapping!("hdr", "ferrobridge_problem_diagnosis.v1.yml")).is_some(),
        "the rows are found"
    );
    assert_eq!(
        rows(mapping!(
            "eps",
            "ferrobridge_problem_diagnosis.v1.Condition.yml"
        )),
        rows(mapping!("hdr", "ferrobridge_problem_diagnosis.v1.yml")),
        "the discharge report decides a status by the same rows"
    );
}
