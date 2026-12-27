// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue lists of what is not in the record. No specification
//! governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::{Aside, Why};
use crate::hl7v2::known::open::Open;

/// What the queue says beside the one composition an entry can name.
const EVERY_COMPOSITION: &str = "Every composition of this message is meant, not only the one named: find the others by the message number in their `feeder_audit`";

/// Returns what the failures queue lists of `asides`, which a message of `sender`
/// (MSH-3 and MSH-4) says and the record does not hold.
///
/// There is one item for each segment and kind of reason, the same for every message
/// of the sender, so the queue counts them. It names fields and no value. What the
/// record keeps as it was sent is left out.
///
/// The kind is of the key, since closing one must not hide another: a site that
/// needs no reference ranges still sees that a result is pending. For the same reason
/// each field without a place is an item of its own, so closing a specimen's
/// description leaves its condition open, and each death is one of its own by
/// `control`, the message's MSH-10, so none is hidden behind the death of another.
/// Each final result without a value is one of its own too, since a person asks the
/// laboratory for that value. Those that have a comment are one item for the sender:
/// the record holds the comment, and a laboratory that sends its headings as final
/// results would else fill the queue and hide the deaths.
/// So is what restricts who may see the message, one item with every field that says
/// it, naming `composition`, the one the message is stored in.
#[must_use]
pub fn listed(
    asides: &[Aside],
    (application, facility): (&str, &str),
    (control, composition): (&str, Option<&str>),
) -> Vec<Open> {
    let mut open = BTreeMap::new();
    for (places, why) in asides {
        let Some(code) = why.code() else {
            continue;
        };
        if *why == Why::Restriction {
            let named: BTreeSet<String> = (places.iter())
                .filter_map(|at| Some(format!("{}-{}", at.segment, at.field?)))
                .collect();
            let named: Vec<String> = named.into_iter().collect();
            let key = format!("not-in-record/{application}^{facility}/{code}/{control}");
            let reason = format!("{}: {}. {EVERY_COMPOSITION}", named.join(", "), why.text());
            open.insert(key, (code, reason, composition));
            continue;
        }
        let mut fields: BTreeMap<&str, BTreeSet<(usize, Option<usize>)>> = BTreeMap::new();
        for place in places {
            let of_segment = fields.entry(place.segment.as_ref()).or_default();
            of_segment.extend(place.field.map(|field| (field, place.component)));
        }
        for (segment, fields) in fields {
            let named: Vec<String> = if fields.is_empty() {
                vec![segment.to_owned()]
            } else {
                fields
                    .iter()
                    .map(|(field, component)| match component {
                        Some(component) => format!("{segment}-{field}.{component}"),
                        None => format!("{segment}-{field}"),
                    })
                    .collect()
            };
            let key = format!("not-in-record/{application}^{facility}/{segment}/{code}");
            let keyed: Vec<(String, String)> = match why {
                Why::Field => named
                    .into_iter()
                    .map(|field| (format!("{key}/{field}"), field))
                    .collect(),
                Why::Death
                | Why::DeathUnread
                | Why::DeathOfAccident
                | Why::NoValue
                | Why::ValueDeleted => {
                    vec![(format!("{key}/{control}"), named.join(", "))]
                }
                Why::NoValueCommented => {
                    vec![(format!("{key}/with-comment"), named.join(", "))]
                }
                _ => vec![(key, named.join(", "))],
            };
            for (key, named) in keyed {
                let reason = format!("{named}: {}", why.text());
                let composition =
                    composition.filter(|_| matches!(why, Why::NoValue | Why::ValueDeleted));
                open.entry(key).or_insert((code, reason, composition));
            }
        }
    }
    open.into_iter()
        .map(|(key, (code, reason, composition))| Open {
            key,
            code,
            reason: Cow::Owned(reason),
            composition: composition.map(str::to_owned),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::inbound::{Received, receive};
    use ferrobridge_hl7v2::parse::structure::structure_for;

    use ferrobridge_hl7v2::parse::Location;

    use super::{Why, listed};
    use crate::facade::ingest::arrived::Arrived;
    use crate::hl7v2::known::open::Open;
    use crate::hl7v2::stamped::Stamped;
    use crate::hl7v2::untold::{About, untold};

    const PATIENT: &str = "EVN||20260925090000\rPID|1||1^^^NORTHLAB^MR||Synthetic^Sam";

    /// Returns what the queue lists of `segments` in the message `control` of `event`,
    /// when the record holds nothing of them.
    fn queued(event: &str, control: &str, segments: &str) -> Vec<Open> {
        let text = format!(
            "MSH|^~\\&|APP|NORTHLAB|EHR|SOUTHCLINIC|20260925090000||{event}|{control}|P|2.5.1\r{segments}\r"
        );
        let stamped = Stamped::now();
        let charset = ferrobridge_hl7v2::decode::Charset::Ascii;
        let received = receive(text.as_bytes(), charset, structure_for, stamped.stamp());
        let Received::Parsed(inbound) = received else {
            panic!("a message the parser takes");
        };
        let message = inbound.parsed().message();
        let asides = untold(message, &About::default(), &Arrived::default());
        listed(
            &asides,
            ("APP", "NORTHLAB"),
            (control, Some("composition-1")),
        )
    }

    #[test]
    fn the_queue_names_each_segment_once_and_no_value() {
        let segments = format!("{PATIENT}\rPV1|1|I\rAL1|1||^Synthetic one\rAL1|2||^Synthetic two");
        let open = queued("ADT^A01^ADT_A01", "M-1", &segments);
        let [one] = open.as_slice() else {
            panic!("one item for both allergies: {open:?}");
        };
        assert_eq!(
            (
                "not-in-record/APP^NORTHLAB/AL1/segment-not-in-record",
                "segment-not-in-record"
            ),
            (one.key.as_str(), one.code)
        );
        assert!(one.reason.starts_with("AL1: "), "{}", one.reason);
        assert!(!one.reason.contains("Synthetic"), "{}", one.reason);
    }

    #[test]
    fn each_death_the_record_lacks_is_an_item_of_its_own() {
        let dead = format!("{PATIENT}{}Y\rPV1|1|I", "|".repeat(25));
        let keys: BTreeSet<String> = ["M-1", "M-2", "M-1"]
            .into_iter()
            .flat_map(|control| queued("ADT^A08^ADT_A01", control, &dead))
            .map(|open| open.key)
            .collect();
        assert_eq!(
            2,
            keys.len(),
            "one item for each message, and a repeat is the same: {keys:?}"
        );
    }

    #[test]
    fn each_final_result_without_a_value_is_an_item_of_its_own_message() {
        let aside = |why| (vec![Location::segment("OBX", 2).with_field(5)], why);
        let listed_for = |control| {
            let asides = [aside(Why::NoValue), aside(Why::ValueDeleted)];
            listed(
                &asides,
                ("APP", "NORTHLAB"),
                (control, Some("synthetic-version")),
            )
        };
        let (first, second) = (listed_for("M-1"), listed_for("M-2"));
        let codes: Vec<&str> = first.iter().map(|open| open.code).collect();
        assert_eq!(vec!["result-value-deleted", "result-without-value"], codes);
        for (one, other) in first.iter().zip(&second) {
            assert_ne!(one.key, other.key, "closing one leaves the other open");
            assert!(one.reason.starts_with("OBX-5: "), "{}", one.reason);
            assert_eq!(Some("synthetic-version"), one.composition.as_deref());
        }
    }

    #[test]
    fn the_final_results_with_a_comment_and_no_value_are_one_item_of_their_sender() {
        let listed_for = |control| {
            let at = |sequence| Location::segment("OBX", sequence).with_field(5);
            let asides = [
                (vec![at(1)], Why::NoValue),
                (vec![at(2), at(3)], Why::NoValueCommented),
            ];
            let composition = Some("synthetic-version");
            listed(&asides, ("APP", "NORTHLAB"), (control, composition))
        };
        let items: BTreeSet<(String, Option<String>)> = ["M-1", "M-2"]
            .into_iter()
            .flat_map(listed_for)
            .map(|open| (open.key, open.composition))
            .collect();
        let key =
            |last: &str| format!("not-in-record/APP^NORTHLAB/OBX/result-without-value/{last}");
        let own = Some(String::from("synthetic-version"));
        assert_eq!(
            BTreeSet::from([
                (key("M-1"), own.clone()),
                (key("M-2"), own),
                (key("with-comment"), None),
            ]),
            items
        );
    }

    #[test]
    fn what_restricts_a_message_is_one_item_that_names_its_composition() {
        let segments = format!("{PATIENT}\rPD1{0}Y\rPV1|1|I\rARV|1|A|DEM", "|".repeat(12));
        let open = queued("ADT^A01^ADT_A01", "M-1", &segments);
        let [one] = open.as_slice() else {
            panic!("one item for both fields: {open:?}");
        };
        assert_eq!("restriction-not-kept", one.code);
        assert_eq!(Some("composition-1"), one.composition.as_deref());
        assert!(one.reason.starts_with("ARV-3, PD1-12: "), "{}", one.reason);
    }

    #[test]
    fn closing_one_field_leaves_another_open() {
        let segments =
            format!("{PATIENT}\rPD1|SYNTHETIC-DEPENDENCY|SYNTHETIC-ARRANGEMENT\rPV1|1|I");
        let keys: Vec<String> = queued("ADT^A01^ADT_A01", "M-1", &segments)
            .into_iter()
            .map(|open| open.key)
            .collect();
        assert_eq!(
            vec![
                "not-in-record/APP^NORTHLAB/PD1/field-not-in-record/PD1-1",
                "not-in-record/APP^NORTHLAB/PD1/field-not-in-record/PD1-2",
            ],
            keys
        );
    }

    #[test]
    fn the_side_of_a_specimen_is_one_item_for_every_specimen_and_message() {
        // SPM-9 is the modifier of the source site and OBR-15.5 its place in an order.
        let segments = format!(
            "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rOBR|1||F-1|P^Panel^L{}BLD^^^FOOT^LEFT\rOBX|1|NM|T^Test^L||5.4||||||F",
            "|".repeat(11)
        );
        let items: BTreeSet<(String, String)> = ["M-1", "M-2"]
            .into_iter()
            .flat_map(|control| queued("ORU^R01^ORU_R01", control, &segments))
            .filter(|open| open.code == "field-not-in-record")
            .map(|open| (open.key, open.reason.into_owned()))
            .collect();
        assert_eq!(
            BTreeSet::from([(
                String::from("not-in-record/APP^NORTHLAB/OBR/field-not-in-record/OBR-15.5"),
                String::from("OBR-15.5: these fields are not in the record as data"),
            )]),
            items
        );
    }
}
