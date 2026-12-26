// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The choice among the nodes that accept a segment, by the cardinalities
//! of the group members the `HL7/v2ig` message structures give.

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{ErrorCode, Item, Parsed};

use crate::{fixtures, support};

/// The group names from the top level down to the placed segment at
/// message index `index`, `None` when no node holds it.
fn groups_of(parsed: &Parsed, index: usize) -> Option<Vec<&'static str>> {
    fn walk(items: &[Item], index: usize, path: &mut Vec<&'static str>) -> bool {
        for item in items {
            match item {
                Item::Segment(placed) if placed.index == index => return true,
                Item::Segment(_) => {}
                Item::Group(instance) => {
                    path.push(instance.group.name);
                    if walk(&instance.items, index, path) {
                        return true;
                    }
                    path.pop();
                }
            }
        }
        false
    }
    let mut path = Vec::new();
    walk(parsed.items(), index, &mut path).then_some(path)
}

/// The refusals as code, ERL location and detail.
fn refusals(parsed: &Parsed) -> Vec<(ErrorCode, String, String)> {
    parsed
        .refusals()
        .iter()
        .map(|refusal| {
            (
                refusal.code,
                refusal.location.erl('^'),
                refusal.detail.clone(),
            )
        })
        .collect()
}

/// An OUL^R22 from a 2.9.1 sender: one specimen, its order and the order's
/// common order, then one result.
fn oul_r22_with_orc() -> Vec<u8> {
    fixtures::message(&[
        b"MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260926101500+0200||OUL^R22^OUL_R22|MSG00343|P|2.9.1",
        b"SPM|1|SPC-343||BLD^Whole blood^HL70487",
        b"OBR|1|PLC-343|FIL-343|2345-7^Glucose^LN",
        b"ORC|SC|PLC-343|FIL-343",
        b"OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|3.9-5.8|N|||F",
    ])
}

#[test]
fn an_obx_after_the_common_order_goes_to_the_result_group_when_no_txa_follows() {
    let parsed = support::parsed(&oul_r22_with_orc());
    assert_eq!(
        groups_of(&parsed, 4),
        Some(vec!["SPECIMEN", "ORDER", "RESULT"]),
        "the OBX opens a RESULT, since ORDER_DOCUMENT requires a TXA none follows"
    );
    assert_eq!(
        groups_of(&parsed, 3),
        Some(vec!["SPECIMEN", "ORDER", "COMMON_ORDER"])
    );
    assert_eq!(refusals(&parsed), []);
}

#[test]
fn an_obx_followed_by_its_txa_opens_the_order_document() {
    let mut bytes = oul_r22_with_orc();
    bytes.extend(fixtures::message(&[
        b"TXA|1|CN|TX|20260926100000+0200||||||||DOC-0343|||||AU",
    ]));
    let parsed = support::parsed(&bytes);
    assert_eq!(
        groups_of(&parsed, 4),
        Some(vec!["SPECIMEN", "ORDER", "COMMON_ORDER", "ORDER_DOCUMENT"])
    );
    assert_eq!(
        groups_of(&parsed, 5),
        Some(vec!["SPECIMEN", "ORDER", "COMMON_ORDER", "ORDER_DOCUMENT"])
    );
    assert_eq!(refusals(&parsed), []);
}

#[test]
fn a_group_left_with_a_required_member_missing_is_a_refusal_naming_both() {
    let bytes = fixtures::message(&[
        b"MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260926101500+0200||OUL^R22^OUL_R22|MSG00344|P|2.9.1",
        b"SPM|1|SPC-344||BLD^Whole blood^HL70487",
    ]);
    let parsed = support::parsed(&bytes);
    assert_eq!(groups_of(&parsed, 1), Some(vec!["SPECIMEN"]));
    assert_eq!(
        refusals(&parsed),
        [(
            ErrorCode::SegmentSequence,
            String::from("SPM^1"),
            String::from(
                "the required group OUL_R22.8-SPECIMEN.4-ORDER of group SPECIMEN is missing"
            ),
        )]
    );
}

/// A VXU^V04 of `version` with one ORC, two RXA and the RXR of the second.
fn two_vaccinations(version: &str) -> Vec<u8> {
    let header = format!(
        "MSH|^~\\&|IIS|NORTHCLINIC|REG|SOUTHREG|20260926090000+0200||VXU^V04^VXU_V04|MSG-1|P|{version}"
    );
    fixtures::message(&[
        header.as_bytes(),
        b"PID|1||PAT-1^^^NORTHCLINIC^MR||Test^Bram",
        b"ORC|RE||IMM-1",
        b"RXA|0|1|20260901|20260901|21^Varicella^CVX|999",
        b"RXA|0|1|20260901|20260901|03^MMR^CVX|999",
        b"RXR|IM^Intramuscular^HL70162",
    ])
}

/// `bytes` as the face receives them: parsed, or the errors of its answer as code
/// and location.
fn received(bytes: &[u8]) -> Result<Parsed, Vec<(ErrorCode, String)>> {
    match inbound::receive(bytes, Charset::Ascii, structure_for, support::STAMP) {
        Received::Parsed(inbound) => Ok(inbound.parsed().clone()),
        Received::Answered { errors, .. } => Err(errors
            .into_iter()
            .map(|error| {
                let places: Vec<String> = error.locations.iter().map(|at| at.erl('^')).collect();
                (error.code, places.join("~"))
            })
            .collect()),
        Received::Unanswerable => Err(Vec::new()),
    }
}

// NOTE: HL7 v2.5.1 §4.17.6 requires the ORC of each vaccination.
#[test]
fn an_rxa_without_a_place_of_its_own_is_a_refusal_at_that_rxa() {
    for version in ["2.5", "2.5.1", "2.8", "2.9.1"] {
        assert_eq!(
            Some(vec![(ErrorCode::SegmentSequence, String::from("RXA^2"))]),
            received(&two_vaccinations(version)).err(),
            "{version}"
        );
    }
}

// NOTE: HL7 v2.3.1 and v2.4 chapter 4, VXU (event V04), give `[ORC] RXA [RXR]`.
#[test]
fn an_rxa_of_an_earlier_version_opens_its_own_order() {
    for version in ["2.3", "2.3.1", "2.4"] {
        let parsed = received(&two_vaccinations(version)).expect("the message parses");
        let orders: Vec<Vec<usize>> = parsed
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Group(order) if order.group.name == "ORDER" => Some(
                    order
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            Item::Segment(placed) => Some(placed.index),
                            Item::Group(_) => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .collect();
        assert_eq!(vec![vec![2, 3], vec![4, 5]], orders, "{version}");
    }
}

/// An OML^O21 from a 2.5.1 sender with three orders, each with its timing,
/// its request and a diagnosis, and no prior result.
fn oml_o21_with_three_orders() -> Vec<u8> {
    fixtures::message(&[
        b"MSH|^~\\&|EHR|SOUTHCLINIC|LAB|NORTHLAB|20261019101500+0200||OML^O21^OML_O21|MSG00638|P|2.5.1",
        b"PID|1||PAT-638^^^SOUTHCLINIC^MR||Doe^Jane",
        b"ORC|NW|ORD-638A^EHR||GRP-638^EHR",
        b"TQ1|1||||||20261019|20261119",
        b"OBR|1|ORD-638A^EHR||2345-7^Glucose^LN",
        b"DG1|1||R53.83^Other fatigue^I10C",
        b"ORC|NW|ORD-638B^EHR||GRP-638^EHR",
        b"TQ1|1||||||20261019|20261119",
        b"OBR|2|ORD-638B^EHR||718-7^Hemoglobin^LN",
        b"DG1|1||R53.83^Other fatigue^I10C",
        b"ORC|NW|ORD-638C^EHR||GRP-638^EHR",
        b"TQ1|1||||||20261019|20261119",
        b"OBR|3|ORD-638C^EHR||3016-3^TSH^LN",
        b"DG1|1||R53.83^Other fatigue^I10C",
    ])
}

#[test]
fn each_later_order_s_orc_opens_an_order_when_no_prior_result_can_complete() {
    let parsed = support::parsed(&oml_o21_with_three_orders());
    assert_eq!(
        groups_of(&parsed, 6),
        Some(vec!["ORDER"]),
        "the ORC opens a second ORDER, since an ORDER_PRIOR needs its OBR before the TQ1"
    );
    assert_eq!(groups_of(&parsed, 7), Some(vec!["ORDER", "TIMING"]));
    assert_eq!(
        groups_of(&parsed, 8),
        Some(vec!["ORDER", "OBSERVATION_REQUEST"])
    );
    assert_eq!(groups_of(&parsed, 10), Some(vec!["ORDER"]));
    assert_eq!(refusals(&parsed), []);
}
