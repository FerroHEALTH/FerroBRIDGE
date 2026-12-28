// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a result without a value brings beside it: the words of a test that gives
//! none, and a flag and a range that judge nothing.
//!
//! HL7 table 0085 has `X` as "Results cannot be obtained for this observation", and
//! laboratories write the reason, such as "HAEMOLYSED", where the value stands. The
//! words contradict nothing, so the test stands without a value and they are stored
//! as a comment of it. A number beside `X` can be the result all the same: such a
//! message is refused ([`crate::hl7v2::status`]). In doubt they are words: a comment
//! shows all that was sent, and a refusal hides the other results of the message. No specification says what a
//! receiver does with either: our own design, which reads no word of any language.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Component, Field, Location, Message, Repetition, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::correction::read::{Line, lines};
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::origin;
use crate::hl7v2::status::{ABSENT, NULL};

/// The field of the value.
const VALUE: usize = 5;

/// The fields that judge a value: the reference range and the flags.
const OF_A_VALUE: [usize; 2] = [7, 8];

/// The flags that can stand behind a number.
// NOTE: HL7 table 0078: below and above the normal and the critical limits, abnormal and normal.
const FLAGS: [&str; 6] = ["L", "H", "LL", "HH", "A", "N"];

/// What the sender is told of the words of a test that gives no result.
pub(super) const WORDS: &str = "this test gives no result (OBX-11 `X`): its words are stored as a comment and not as a value, and a code beside them is not stored";

/// What the sender is told of the flag and the range of a result without a value.
const JUDGES_NOTHING: &str = "this result has no value, so its reference range (OBX-7) and its flag (OBX-8) judge nothing and are not stored";

/// Returns the words of each OBX of `message`, by its place from one, that says that its
/// test gives no result (OBX-11 `X`).
///
/// One with a further line of the same result that holds something else is left out, and
/// so is one that can be the result all the same. The OBX of a document hold its content
/// and are no results. The times are read in `zones`.
#[must_use]
pub(super) fn words(message: &Message, zones: &Zones<'_>) -> BTreeMap<usize, String> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    if !origin::carries_results(message) || is_document {
        return BTreeMap::new();
    }
    let is_valued = |line: &Line<'_>| line.segment.field(VALUE).is_some_and(Field::is_valued);
    let valued: Vec<Line<'_>> = lines(message, zones)
        .into_iter()
        .filter(is_valued)
        .collect();
    let found: Vec<(&Line<'_>, Option<String>)> = valued
        .iter()
        .map(|line| (line, words_of(line.segment)))
        .collect();
    let is_contradicted = |line: &Line<'_>| {
        let mut others = found.iter().filter(|(_, words)| words.is_none());
        others.any(|(other, _)| line.is_of_one_result(other))
    };
    found
        .iter()
        .filter(|(line, _)| !is_contradicted(line))
        .filter_map(|(line, words)| Some((line.sequence, words.clone()?)))
        .collect()
}

/// Returns the words `result` has in the place of its value, `None` for a result that does
/// not say that there is none, for a number, and for a time, a file or a pointer.
// NOTE: HL7 v2.5.1 §7.4.2.2 asks for OBX-2 only when OBX-11 is not `X`, so it can be empty here,
// and a test that is set up as a number (`NM`) keeps its type beside words.
fn words_of(result: &Segment) -> Option<String> {
    if result.text(11) != Some(ABSENT) {
        return None;
    }
    let read: fn(&Repetition) -> Option<String> = match result.text(2) {
        None | Some("ST" | "TX" | "FT" | "NM" | "SN") => text_of,
        Some("CE" | "CWE" | "CNE" | "CF") => name_of,
        Some(_) => return None,
    };
    let repetitions = result.field(VALUE)?.repetitions().iter();
    let texts: Option<Vec<String>> = repetitions
        .filter(|repetition| repetition.is_valued())
        .map(|repetition| read(repetition).filter(|text| !is_number(text)))
        .collect();
    texts
        .filter(|texts| !texts.is_empty())
        .map(|texts| texts.join("; "))
}

/// Returns the whole of a text.
pub(super) fn text_of(text: &Repetition) -> Option<String> {
    let parts = text.components().iter().flat_map(Component::subcomponents);
    let parts: Vec<&str> = parts
        .map(String::as_str)
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Returns the name of a code: its original text, its name, its alternate name, or the code.
// NOTE: HL7 v2.5.1 chapter 2A, `CWE`: component 9 is the original text, 2 and 5 are the names, 1
// and 4 the codes.
pub(super) fn name_of(code: &Repetition) -> Option<String> {
    let part = |position: usize| code.component(position)?.subcomponent(1);
    [9, 2, 5, 1, 4]
        .into_iter()
        .find_map(part)
        .map(str::to_owned)
}

/// Whether the whole of `text` reads as a number: digits with or without what compares
/// them, then one unit at most, attached or apart, and one of [`FLAGS`] at most. Digits and
/// signs without a letter are one too, such as a range.
pub(super) fn is_number(text: &str) -> bool {
    if !text.contains(char::is_alphabetic) {
        return text.contains(char::is_numeric);
    }
    let is_sign = |one: char| one.is_whitespace() || "<>=≤≥~+-.,".contains(one);
    let digits = text.trim_start_matches(is_sign);
    if !digits.starts_with(char::is_numeric) {
        return false;
    }
    let mut parts = digits.split_whitespace();
    let is_plain = |part: &str| {
        part.chars()
            .all(|one| one.is_numeric() || ".,".contains(one))
    };
    if parts.next().is_some_and(is_plain) {
        // The unit stands apart.
        parts.next();
    }
    parts.next().is_none_or(|flag| FLAGS.contains(&flag)) && parts.next().is_none()
}

/// Whether `result` says that it has no value: its test gives none, or the value is deleted.
pub(super) fn is_bare(result: &Segment) -> bool {
    let is_deleted = result
        .field(VALUE)
        .is_some_and(|value| value.written() == NULL);
    is_deleted || result.text(11) == Some(ABSENT)
}

/// Returns the place of each OBX of `message`, from one, that says that it has no value and
/// brings a flag or a range all the same.
#[must_use]
pub(super) fn judged(message: &Message) -> BTreeMap<usize, Vec<Location>> {
    let results = message.segments().iter().filter(|one| one.id() == "OBX");
    (1_usize..)
        .zip(results)
        .filter(|(_, result)| origin::carries_results(message) && is_bare(result))
        .map(|(sequence, result)| {
            let fields = OF_A_VALUE.into_iter();
            let fields = fields.filter(|field| result.field(*field).is_some_and(Field::is_valued));
            let at = |field| Location::segment("OBX", sequence).with_field(field);
            (sequence, fields.map(at).collect::<Vec<Location>>())
        })
        .filter(|(_, places)| !places.is_empty())
        .collect()
}

/// Returns what the sender is told of `words` and of the flags and ranges that are `judged`.
pub(super) fn told(
    words: &BTreeMap<usize, String>,
    judged: &BTreeMap<usize, Vec<Location>>,
) -> Vec<Aside> {
    let at = |sequence: &usize| Location::segment("OBX", *sequence).with_field(VALUE);
    let words = (words.keys().map(at).collect(), WORDS);
    let judged = (judged.values().flatten().cloned().collect(), JUDGES_NOTHING);
    [words, judged]
        .into_iter()
        .filter(|(places, _): &Aside| !places.is_empty())
        .collect()
}

/// Returns the place of the OBX each resource the run `carried` comes from, by its
/// `fullUrl`, for those of `sequences`.
pub(super) fn resources(
    sequences: impl Fn(&usize) -> bool,
    carried: &[Carried],
) -> BTreeMap<String, usize> {
    carried
        .iter()
        .filter(|one| one.segment == "OBX" && sequences(&one.sequence))
        .map(|one| (one.full_url.to_string(), one.sequence))
        .collect()
}

/// Makes the `words` of each `Observation` of `bundle` a comment of it in the place of its
/// value, and leaves its flag and range out when it is one of those `judged`. `resources`
/// says which OBX each comes from.
pub(super) fn state(
    bundle: &mut Value,
    resources: &BTreeMap<String, usize>,
    (words, judged): (&BTreeMap<usize, String>, &BTreeMap<usize, Vec<Location>>),
) {
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        let Some(sequence) = url.and_then(|url| resources.get(url)) else {
            continue;
        };
        let Some(result) = resource_of(entry).filter(|resource| {
            resource.get("resourceType").and_then(Value::as_str) == Some("Observation")
        }) else {
            continue;
        };
        if judged.contains_key(sequence) {
            result.remove("interpretation");
            result.remove("referenceRange");
        }
        if let Some(words) = words.get(sequence) {
            // A text that repeats has a component for each.
            result.retain(|name, _| !name.starts_with("value") && name != "component");
            note(result, words);
        }
    }
}

/// Adds the comment `words` to `result`, unless it has that one.
fn note(result: &mut BTreeMap<String, Value>, words: &str) {
    let notes = result
        .entry(String::from("note"))
        .or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(notes) = notes else {
        return;
    };
    let is_same = |note: &Value| note.get("text").and_then(Value::as_str) == Some(words);
    if !notes.iter().any(is_same) {
        let text = (String::from("text"), Value::String(words.to_owned()));
        notes.push(Value::Object(BTreeMap::from([text])));
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::Message;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use std::collections::BTreeMap;

    use super::{judged, state, words};
    use crate::hl7v2::status::{Fault, absent_with_value};

    /// A report whose results are `lines`, each a type, a test, a value, a flag and a status.
    fn report(lines: &[(&str, &str, &str, &str, &str)]) -> Message {
        let results: Vec<String> = lines
            .iter()
            .map(|(kind, test, value, flag, status)| {
                format!("OBX|1|{kind}|{test}^Test^L||{value}|||{flag}|||{status}\r")
            })
            .collect();
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBR|1\r{}", results.concat());
        lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message
    }

    /// The words of `message` by their place, and the places that are refused.
    fn read(message: &Message) -> (Vec<(usize, String)>, Vec<usize>) {
        let zones = Zones::of(message, None);
        let refused = match absent_with_value(message, &zones) {
            Some(Fault::AbsentWithValue(places)) => places,
            _ => Vec::new(),
        };
        (words(message, &zones).into_iter().collect(), refused)
    }

    #[test]
    fn the_words_of_a_test_that_gives_none_are_no_value() {
        for (kind, value, expected) in [
            ("ST", "HAEMOLYSED", "HAEMOLYSED"),
            ("ST", "HAEMOLYSED 3+", "HAEMOLYSED 3+"),
            ("TX", "0.2 mL, insufficient", "0.2 mL, insufficient"),
            ("FT", "geen materiaal", "geen materiaal"),
            ("", "clotted", "clotted"),
            ("ST", "one~two", "one; two"),
            ("CWE", "HEM^Haemolysed^L", "Haemolysed"),
            ("CE", "HEM", "HEM"),
            ("NM", "HAEMOLYSED", "HAEMOLYSED"),
            ("SN", "HAEMOLYSED", "HAEMOLYSED"),
            ("ST", "haemolysed 3+", "haemolysed 3+"),
            ("ST", "sample 2 clotted", "sample 2 clotted"),
            ("ST", "3+ haemolysis", "3+ haemolysis"),
            ("NM", "3+ haemolysis", "3+ haemolysis"),
            ("ST", ">2 h old", ">2 h old"),
            ("ST", "24h oud", "24h oud"),
            ("ST", "2+ lipaemic", "2+ lipaemic"),
        ] {
            let message = report(&[("NM", "A", "128", "", "F"), (kind, "B", value, "", "X")]);
            assert_eq!(
                (vec![(2, String::from(expected))], Vec::new()),
                read(&message),
                "{kind} {value}"
            );
        }
    }

    #[test]
    fn a_number_of_a_test_that_gives_none_is_refused() {
        for (kind, value) in [
            ("NM", "5.4"),
            ("SN", "<^5"),
            ("ST", "5.4"),
            ("ST", "<5"),
            ("ST", "< 5.0"),
            ("ST", ".5"),
            ("ST", "-1,5"),
            ("ST", "5.4 mmol/L"),
            ("ST", "5.4 mmol/L H"),
            ("ST", "5.4 mmol/L HH"),
            ("ST", "5.4mmol/L"),
            ("ST", "3+"),
            ("SN", "^2^-^3"),
            ("", "5.4"),
            ("CWE", "5.4^5.4 mmol/L^L"),
            ("ST", "HAEMOLYSED~5.4"),
            ("TS", "20260925"),
        ] {
            let message = report(&[(kind, "A", value, "", "X")]);
            assert_eq!((Vec::new(), vec![1]), read(&message), "{kind} {value}");
        }
    }

    #[test]
    fn words_beside_a_line_with_a_value_are_refused() {
        let words = ("ST", "A", "HAEMOLYSED", "", "X");
        assert_eq!(
            (Vec::new(), vec![2]),
            read(&report(&[("NM", "A", "5.4", "", "F"), words]))
        );
        let two = [words, ("ST", "A", "tube broken", "", "X")];
        assert_eq!(2, read(&report(&two)).0.len(), "two lines of words");
        assert_eq!(
            (Vec::new(), Vec::new()),
            read(&report(&[
                ("ST", "A", "\"\"", "", "X"),
                ("ST", "B", "", "", "X")
            ]))
        );
    }

    #[test]
    fn the_flag_of_a_deleted_value_judges_nothing() {
        let message = report(&[
            ("NM", "A", "5.4", "HH", "F"),
            ("NM", "B", "\"\"", "HH", "P"),
            ("NM", "C", "\"\"", "HH", "C"),
            ("NM", "D", "", "HH", "X"),
            ("NM", "E", "", "HH", "F"),
            ("NM", "F", "\"\"", "", "P"),
        ]);
        assert_eq!(
            vec![2, 3, 4],
            judged(&message).into_keys().collect::<Vec<usize>>()
        );
    }

    #[test]
    fn the_words_take_the_place_of_the_value_as_a_comment() {
        let bundle = |result: &str| -> Value {
            let text = format!(
                r#"{{"entry":[{{"fullUrl":"urn:1","resource":{{"resourceType":"Observation","status":"cancelled"{result}}}}}]}}"#
            );
            serde_json::from_str(&text).expect("a JSON document")
        };
        let message = report(&[("ST", "A", "HAEMOLYSED", "HH", "X")]);
        let words = words(&message, &Zones::of(&message, None));
        let resources = BTreeMap::from([(String::from("urn:1"), 1)]);
        let noted = r#","note":[{"text":"HAEMOLYSED"}]"#;
        for sent in [
            r#","valueString":"HAEMOLYSED","interpretation":[{"text":"HH"}]"#,
            r#","valueCodeableConcept":{"text":"HAEMOLYSED"},"referenceRange":[{"text":"1-2"}]"#,
            "",
            noted,
        ] {
            let mut stated = bundle(sent);
            state(&mut stated, &resources, (&words, &judged(&message)));
            assert_eq!(bundle(noted), stated, "{sent}");
        }
    }
}
