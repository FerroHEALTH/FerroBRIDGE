// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document or a vaccination that comes again in a message of its own, with
//! a new MSH-10: stored once when it is the same, a new version when a letter is
//! signed, and left for a person when its number brings other content (#3087,
//! #3088).
//!
//! No specification governs how a receiver finds something again: our own
//! design. Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

mod record;

use std::error::Error;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::{Lane, Running, face_settings, segments};
use crate::facade::stub::Echo;
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings of vaccinations and their template.
const VACCINATIONS: Set = Set {
    mappings: concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/eehrxf/mappings/hl7v2-vaccination"
    ),
    name: "ferrobridge_vaccination.v1.0.0",
    template: include_str!(
        "../../../../../../crates/eehrxf/templates/hl7v2-vaccination/ferrobridge_vaccination.opt"
    ),
};

/// The shipped mappings of documents and their template.
const DOCUMENTS: Set = Set {
    mappings: concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/eehrxf/mappings/hl7v2-document"
    ),
    name: "ferrobridge_document.v1.0.0",
    template: include_str!(
        "../../../../../../crates/eehrxf/templates/hl7v2-document/ferrobridge_document.opt"
    ),
};

/// The patient of every message that names no other.
const PATIENT: &str = "synthetic-subject-0001";

/// An influenza vaccination of one lot.
const INFLUENZA: &str = "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||||||||LOT-1|||||CP|A";

/// The same vaccination, told from history.
const TOLD: &str = "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||01^Historical information^NIP001|||||||||||CP|A";

/// A pneumococcal vaccination of the same visit.
const PNEUMOCOCCAL: &str = "RXA|0|1|20261204080000+0100||133^Pneumococcal conjugate^CVX|0.5|mL^mL^UCUM||||||||LOT-2|||||CP|A";

/// The text of a letter.
const LETTER: &str = "OBX|1|TX|1^Findings^L||Seen today.||||||F";

/// A shipped set.
#[derive(Clone, Copy)]
struct Set {
    /// The directory of its mappings.
    mappings: &'static str,
    /// The id of its template.
    name: &'static str,
    /// Its template.
    template: &'static str,
}

/// A source that claims the profiles of both sets.
fn lane() -> Lane {
    let mut lane = face_settings(false);
    let profile =
        |name: &str| format!("https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-{name}");
    lane.source()["profiles"] = json!({
        "Immunization": profile("vaccination"),
        "DocumentReference": profile("document"),
    });
    lane
}

/// Starts the face over the shipped `set` and a stub CDR.
async fn start(set: Set) -> Result<Running, Box<dyn Error>> {
    let lane = lane();
    let routes = lane.routes()?;
    Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(set.mappings), set.name, set.template),
    ))
    .await
}

/// Returns the message `control` of `kind` about `patient` with `body` after its
/// PID, and with its event (EVN) before it when it has one.
fn message((kind, control, patient): (&str, &str, &str), body: &[&str]) -> String {
    let (event, body): (Vec<&str>, Vec<&str>) = body
        .iter()
        .copied()
        .partition(|segment| segment.starts_with("EVN"));
    let mut segments = vec![format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261204100000+0100||{kind}|{control}|P|2.5.1"
    )];
    segments.extend(event.into_iter().map(str::to_owned));
    segments.push(format!(
        "PID|1||{patient}^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M"
    ));
    segments.extend(body.into_iter().map(str::to_owned));
    segments.join("\r") + "\r"
}

/// Returns the vaccination message `control`, each of whose `doses` is an ORC-3
/// and what follows its ORC.
fn vxu(control: &str, doses: &[(&str, &[&str])]) -> String {
    let orders: Vec<String> = doses
        .iter()
        .map(|(number, _)| format!("ORC|RE||{number}"))
        .collect();
    let body: Vec<&str> = orders
        .iter()
        .zip(doses)
        .flat_map(|(order, (_, dose))| [order.as_str()].into_iter().chain(dose.iter().copied()))
        .collect();
    message(("VXU^V04^VXU_V04", control, PATIENT), &body)
}

/// Returns the message `control` of the document `number`, with `status` in
/// TXA-17 and the parts `content`.
fn mdm(control: &str, (number, parent, status): (&str, &str, &str), content: &[&str]) -> String {
    let header = format!(
        "TXA|1|11488-4^Consult note^LN|TX|20261204095000+0100|DR-1^Dokter^Dana^^^^^^NORTHLAB|||||||{number}|{parent}||||{status}"
    );
    let mut body = vec!["EVN||20261204100000+0100", "PV1|1|O", header.as_str()];
    body.extend(content);
    message(("MDM^T02^MDM_T02", control, PATIENT), &body)
}

/// Sends `message` and returns its acknowledgment code and its `ERR` segments.
async fn send(running: &Running, message: &str) -> Result<(String, Vec<String>), Box<dyn Error>> {
    told(&running.send(message.as_bytes()).await?)
}

/// Returns the code of `ack` and its `ERR` segments.
fn told(ack: &str) -> Result<(String, Vec<String>), Box<dyn Error>> {
    let answer = segments(ack, "MSA");
    let code = answer
        .first()
        .and_then(|msa| msa.split('|').nth(1))
        .ok_or_else(|| format!("no answer: {ack}"))?;
    let errors = segments(ack, "ERR").into_iter().map(str::to_owned);
    Ok((code.to_owned(), errors.collect()))
}

/// Returns how many compositions each contribution of `running` held.
async fn stored(running: &Running) -> Result<Vec<usize>, Box<dyn Error>> {
    running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .iter()
        .map(|body| {
            let taken: Value = serde_json::from_slice(body)?;
            Ok(taken["versions"].as_array().ok_or("versions")?.len())
        })
        .collect()
}

/// Asserts that each of `messages` is answered `AA` without a word, and that
/// the CDR then holds `expected`.
async fn accepted(set: Set, messages: &[String], expected: &[usize]) -> Result<(), Box<dyn Error>> {
    let running = start(set).await?;
    for message in messages {
        let answer = send(&running, message).await?;
        assert_eq!((String::from("AA"), Vec::new()), answer, "{message}");
    }
    let held = stored(&running).await?;
    assert_eq!(expected, held, "the compositions of each contribution");
    running.stop().await
}

/// Asserts that `second` is refused after `first` with an error at `place` that
/// says `why` and does not hold `number`, and that nothing of it is stored.
async fn refused(
    set: Set,
    (first, second): (&str, &str),
    (place, why, number): (&str, &str, &str),
) -> Result<(), Box<dyn Error>> {
    let running = start(set).await?;
    let (code, errors) = send(&running, first).await?;
    assert_eq!("AA", code, "the first one is stored: {errors:?}");
    let before = stored(&running).await?;
    // Sent again as it is, it is refused again.
    for _ in 0..2 {
        let (code, errors) = send(&running, second).await?;
        assert_eq!("AE", code, "{errors:?}");
        let [error] = errors.as_slice() else {
            return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
        };
        assert!(error.contains(place) && error.contains(why), "{error}");
        assert!(!error.contains(number), "no value is told: {error}");
    }
    assert_eq!(before, stored(&running).await?, "nothing is overwritten");
    let (code, _) = send(&running, first).await?;
    assert_eq!("AA", code, "the first one is still a repeat");
    assert_eq!(before, stored(&running).await?, "and adds nothing");
    running.stop().await
}

#[tokio::test]
async fn the_same_letter_in_a_new_message_is_stored_once() -> Result<(), Box<dyn Error>> {
    let letter = |control| mdm(control, ("DOC-0087", "", "DI"), &[LETTER]);
    accepted(DOCUMENTS, &[letter("M-1"), letter("M-2")], &[1]).await
}

/// "Document numbers ... are not reused" (HL7 v2.5.1 §9.4).
#[tokio::test]
async fn another_letter_under_a_known_number_is_refused() -> Result<(), Box<dyn Error>> {
    let first = mdm("M-1", ("DOC-0087", "", "DI"), &[LETTER]);
    let other = "OBX|1|TX|1^Findings^L||Seen yesterday.||||||F";
    let signed = mdm("M-1", ("DOC-0087", "", "AU"), &[LETTER]);
    let newer = |message: String| message.replace("20261204100000", "20261204110000");
    for (first, second) in [
        (&first, mdm("M-2", ("DOC-0087", "", "DI"), &[other])),
        (&signed, mdm("M-2", ("DOC-0087", "", "AU"), &[other])),
        // Of one time nothing tells which of two unsigned ones is the later.
        (&first, mdm("M-2", ("DOC-0087", "", "DO"), &[other])),
        // What is newer than the signed letter is no late copy of it.
        (&signed, newer(mdm("M-2", ("DOC-0087", "", "DI"), &[other]))),
    ] {
        refused(
            DOCUMENTS,
            (first, &second),
            ("TXA^1^12|205", "TXA-12", "DOC-0087"),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_unsigned_copy_that_arrives_after_the_signed_letter_changes_nothing()
-> Result<(), Box<dyn Error>> {
    let messages = [
        mdm("M-1", ("DOC-0087", "", "AU"), &[LETTER]),
        mdm(
            "M-2",
            ("DOC-0087", "", "DI"),
            &["OBX|1|TX|1^Findings^L||A first draft.||||||F"],
        ),
        mdm("M-3", ("DOC-0087", "", "DI"), &[LETTER]),
    ];
    accepted(DOCUMENTS, &messages, &[1]).await
}

/// It would take the place of the text that stands.
#[tokio::test]
async fn a_signed_letter_without_a_text_is_refused_and_the_dictated_one_stays()
-> Result<(), Box<dyn Error>> {
    let first = mdm("M-1", ("DOC-0087", "", "DI"), &[LETTER]);
    for text in ["", "\"\"", " "] {
        let empty = LETTER.replace("Seen today.", text);
        let signed = mdm("M-2", ("DOC-0087", "", "AU"), &[&empty]);
        refused(
            DOCUMENTS,
            (&first, &signed),
            ("OBX^1^5", "has no text and no file", "DOC-0087"),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn one_document_number_of_two_authorities_is_two_letters() -> Result<(), Box<dyn Error>> {
    let of = |control, authority: &str, text| {
        let number = format!("DOC-0087^^{authority}^ISO");
        mdm(control, (&number, "", "AU"), &[text])
    };
    let messages = [
        of("M-1", "2.999.7", LETTER),
        of("M-2", "2.999.8", "OBX|1|TX|1^Findings^L||Another.||||||F"),
        of("M-3", "2.999.7", LETTER),
    ];
    accepted(DOCUMENTS, &messages, &[1, 1]).await
}

#[tokio::test]
async fn a_letter_that_names_a_parent_is_stored_and_the_sender_is_told()
-> Result<(), Box<dyn Error>> {
    let running = start(DOCUMENTS).await?;
    let (code, errors) = send(
        &running,
        &mdm("M-1", ("DOC-0088", "DOC-0087", "AU"), &[LETTER]),
    )
    .await?;
    assert_eq!("AA", code, "{errors:?}");
    let [warning] = errors.as_slice() else {
        return Err(format!("{} warnings, not one: {errors:?}", errors.len()).into());
    };
    assert!(
        warning.contains("TXA^1^13") && warning.contains("|W|"),
        "{warning}"
    );
    assert_eq!(vec![1], stored(&running).await?);
    running.stop().await
}

#[tokio::test]
async fn the_same_vaccination_in_a_new_message_is_stored_once() -> Result<(), Box<dyn Error>> {
    for number in ["V-1", ""] {
        let dose = |control| vxu(control, &[(number, &[INFLUENZA])]);
        accepted(VACCINATIONS, &[dose("M-1"), dose("M-2")], &[1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn the_whole_list_again_stores_the_one_new_vaccination() -> Result<(), Box<dyn Error>> {
    let later = PNEUMOCOCCAL.replace("20261204", "20261203");
    for [first, second, third] in [["V-1", "V-2", "V-3"], ["", "", ""]] {
        let list = [
            (first, &[INFLUENZA][..]),
            (second, &[PNEUMOCOCCAL][..]),
            (third, &[later.as_str()][..]),
        ];
        let [one, two, new] = list;
        let messages = [
            vxu("M-1", &[one, two]),
            vxu("M-2", &[one, two]),
            // The new one comes first, so every other one has another place.
            vxu("M-3", &[new, one, two]),
            vxu("M-4", &[new, one, two]),
        ];
        accepted(VACCINATIONS, &messages, &[2, 1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn another_vaccination_under_a_known_number_is_refused() -> Result<(), Box<dyn Error>> {
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    for other in [
        // The sender tells it from history now, once of another vaccine.
        TOLD.to_owned(),
        TOLD.replace("141^", "133^"),
        INFLUENZA.replace("LOT-1", "LOT-9"),
        INFLUENZA.replace("|0.5|", "|0.25|"),
        PNEUMOCOCCAL.to_owned(),
    ] {
        let second = vxu("M-2", &[("V-1", &[&other])]);
        refused(
            VACCINATIONS,
            (&first, &second),
            ("ORC^1^3|205", "ORC-3", "V-1"),
        )
        .await?;
    }
    Ok(())
}

/// Sends each of `messages` after the first to a record that holds the first,
/// and asserts that each is answered `AA` with one warning at `place`, and that
/// the CDR then holds `expected`.
async fn warned(
    messages: &[String],
    place: &str,
    expected: &[usize],
) -> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    for (index, message) in messages.iter().enumerate() {
        let (code, errors) = send(&running, message).await?;
        assert_eq!("AA", code, "{errors:?}");
        if index == 0 {
            assert!(errors.is_empty(), "{errors:?}");
            continue;
        }
        let [warning] = errors.as_slice() else {
            return Err(format!("{} warnings, not one: {errors:?}", errors.len()).into());
        };
        assert!(
            warning.contains(place) && warning.contains("|W|"),
            "{warning}"
        );
        assert!(!warning.contains("LOT-"), "no value is told: {warning}");
    }
    let held = stored(&running).await?;
    assert_eq!(expected, held, "the compositions of each contribution");
    running.stop().await
}

/// A registry sends the whole list each time, so one corrected vaccination may
/// not hold up the others.
#[tokio::test]
async fn a_list_with_a_changed_vaccination_stores_the_new_ones_each_time()
-> Result<(), Box<dyn Error>> {
    let changed = INFLUENZA.replace("LOT-1", "LOT-9");
    let before = PNEUMOCOCCAL.replace("20261204", "20261127");
    // The second sender gives all vaccinations one number.
    for [one, two, three] in [["V-1", "V-2", "V-3"], ["V-1", "V-1", "V-1"]] {
        let list = |control| vxu(control, &[(one, &[&changed]), (two, &[PNEUMOCOCCAL])]);
        let messages = [
            vxu("M-1", &[(one, &[INFLUENZA])]),
            list("M-2"),
            list("M-3"),
            list("M-4"),
            vxu(
                "M-5",
                &[
                    (one, &[&changed]),
                    (two, &[PNEUMOCOCCAL]),
                    (three, &[&before]),
                ],
            ),
        ];
        warned(&messages, "ORC^1^3", &[1, 1, 1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_vaccination_that_was_refused_and_then_given_is_stored_as_both()
-> Result<(), Box<dyn Error>> {
    let refusal = "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999||||||||||||00^Parental decision^NIP002|||A";
    let given = INFLUENZA.replace("20261204080000", "20261204093000");
    let messages = [
        vxu("M-1", &[("V-1", &[refusal])]),
        vxu("M-2", &[("V-1", &[&given])]),
        vxu("M-3", &[("V-1", &[refusal])]),
        vxu("M-4", &[("V-1", &[&given])]),
    ];
    accepted(VACCINATIONS, &messages, &[1, 1]).await
}

#[tokio::test]
async fn another_time_of_the_same_vaccine_day_and_lot_is_stored_with_a_warning()
-> Result<(), Box<dyn Error>> {
    for time in ["20261204080500+0100", "202612040800+0100"] {
        let other = INFLUENZA.replace("20261204080000+0100", time);
        let messages = [
            vxu("M-1", &[("", &[INFLUENZA])]),
            vxu("M-2", &[("", &[&other])]),
        ];
        warned(&messages, "RXA^1^15", &[1, 1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn one_told_from_history_and_the_one_seen_given_are_both_stored() -> Result<(), Box<dyn Error>>
{
    for number in ["P-1", ""] {
        let messages = [
            vxu("M-1", &[(number, &[TOLD])]),
            vxu("M-2", &[("V-1", &[INFLUENZA])]),
        ];
        warned(&messages, "RXA^1^9", &[1, 1]).await?;
    }
    Ok(())
}

/// Each may correct the one that stands, or be another one.
#[tokio::test]
async fn one_that_may_correct_what_stands_is_stored_with_a_warning() -> Result<(), Box<dyn Error>> {
    let lot = INFLUENZA.replace("LOT-1", "LOT-9");
    for (first, second) in [("", ""), ("V-1", "V-2")] {
        let messages = [
            vxu("M-1", &[(first, &[INFLUENZA])]),
            vxu("M-2", &[(second, &[&lot])]),
        ];
        warned(&messages, "RXA^1^15", &[1, 1]).await?;
        let list = vxu("M-3", &[(first, &[INFLUENZA]), (second, &[&lot])]);
        accepted(VACCINATIONS, &[messages[0].clone(), list], &[1, 1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn another_vaccine_under_a_shared_number_is_stored_with_a_warning()
-> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let before = PNEUMOCOCCAL.replace("20261204", "20261127");
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    assert_eq!("AA", send(&running, &first).await?.0);
    let corrected = INFLUENZA.replace("141^Influenza, seasonal, injectable", "20^Another");
    let list = |control| vxu(control, &[("V-1", &[&corrected]), ("V-1", &[&before])]);
    let (code, errors) = send(&running, &list("M-2")).await?;
    assert_eq!(("AA", 2), (code.as_str(), errors.len()), "{errors:?}");
    for (warning, place) in errors.iter().zip(["ORC^1^3", "ORC^2^3"]) {
        assert!(
            warning.contains(place) && warning.contains("|W|"),
            "{warning}"
        );
    }
    assert_eq!(vec![1, 2], stored(&running).await?);
    let again = send(&running, &list("M-3")).await?;
    assert_eq!((String::from("AA"), Vec::new()), again);
    running.stop().await
}

#[tokio::test]
async fn without_a_number_the_same_lot_and_time_with_other_content_is_refused()
-> Result<(), Box<dyn Error>> {
    let first = vxu("M-1", &[("", &[INFLUENZA])]);
    let changed = INFLUENZA.replace("|0.5|", "|0.25|");
    let second = vxu("M-2", &[("", &[&changed])]);
    refused(
        VACCINATIONS,
        (&first, &second),
        ("RXA^1^5|207", "RXA-15", "LOT-1"),
    )
    .await
}

#[tokio::test]
async fn two_vaccinations_of_one_day_are_two() -> Result<(), Box<dyn Error>> {
    let messages = [
        vxu("M-1", &[("", &[INFLUENZA])]),
        vxu("M-2", &[("", &[PNEUMOCOCCAL])]),
    ];
    accepted(VACCINATIONS, &messages, &[1, 1]).await?;
    let numbers = [
        vxu("M-1", &[("V-1^^2.999.7^ISO", &[INFLUENZA])]),
        vxu("M-2", &[("V-1^^2.999.8^ISO", &[PNEUMOCOCCAL])]),
        vxu("M-3", &[("V-1^^2.999.7^ISO", &[INFLUENZA])]),
    ];
    accepted(VACCINATIONS, &numbers, &[1, 1]).await
}

#[tokio::test]
async fn a_vaccination_that_cannot_be_compared_is_stored_and_the_sender_is_told()
-> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let first = vxu("M-1", &[("", &[INFLUENZA])]);
    assert_eq!("AA", send(&running, &first).await?.0);
    let unclear = INFLUENZA.replace("LOT-1", "");
    let (code, errors) = send(&running, &vxu("M-2", &[("", &[&unclear])])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let [warning] = errors.as_slice() else {
        return Err(format!("{} warnings, not one: {errors:?}", errors.len()).into());
    };
    assert!(
        warning.contains("RXA^1^15") && warning.contains("|W|"),
        "{warning}"
    );
    assert_eq!(vec![1, 1], stored(&running).await?);
    let answer = send(&running, &vxu("M-3", &[("", &[&unclear])])).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    assert_eq!(vec![1, 1], stored(&running).await?, "it is known now");
    running.stop().await
}

#[tokio::test]
async fn a_vaccination_without_a_time_is_stored_once() -> Result<(), Box<dyn Error>> {
    let undated = INFLUENZA.replace(time_of(INFLUENZA)?, "");
    let running = start(VACCINATIONS).await?;
    let (code, warnings) = send(&running, &vxu("M-1", &[("V-1", &[&undated])])).await?;
    assert_eq!("AA", code, "{warnings:?}");
    assert!(
        warnings
            .iter()
            .any(|one| one.contains("RXA^1^3") && one.contains("|W|")),
        "{warnings:?}"
    );
    let again = send(&running, &vxu("M-2", &[("V-1", &[&undated])])).await?;
    assert_eq!((String::from("AA"), Vec::new()), again);
    assert_eq!(vec![1], stored(&running).await?);
    running.stop().await
}

/// Two that name neither a day nor a number can be two, so how many there are tells a list that
/// comes again from a new one, and the sender is told of each that is taken as known.
#[tokio::test]
async fn two_undated_vaccinations_that_say_the_same_are_two() -> Result<(), Box<dyn Error>> {
    for time in ["", "2019"] {
        let one = INFLUENZA.replace(time_of(INFLUENZA)?, time);
        let list =
            |control: &str, count: usize| vxu(control, &vec![("", &[one.as_str()][..]); count]);
        let running = start(VACCINATIONS).await?;
        for (message, expected, told) in [
            (list("M-1", 2), vec![2], ""),
            (list("M-2", 2), vec![2], "taken as one of those"),
            (list("M-3", 3), vec![2, 1], "look whether they are one"),
        ] {
            let (code, warnings) = send(&running, &message).await?;
            assert_eq!("AA", code, "{warnings:?}");
            if message.contains("M-2") {
                assert!(
                    matches!(warnings.as_slice(), [one] if one.starts_with("ERR||RXA^1^3~RXA^2^3|")),
                    "one line for the whole list: {warnings:?}"
                );
            }
            assert!(
                told.is_empty()
                    || warnings
                        .iter()
                        .any(|one| one.contains("^3") && one.contains(told)),
                "{warnings:?}"
            );
            assert_eq!(expected, stored(&running).await?, "{time}");
        }
        running.stop().await?;
    }
    Ok(())
}

/// Nothing says whether one without a day is the one of the same vaccine that has one.
#[tokio::test]
async fn an_undated_vaccination_beside_a_dated_one_is_stored_and_told() -> Result<(), Box<dyn Error>>
{
    for time in ["", "2026", "202612"] {
        let undated = INFLUENZA.replace(time_of(INFLUENZA)?, time);
        for (first, second) in [(INFLUENZA, undated.as_str()), (undated.as_str(), INFLUENZA)] {
            let running = start(VACCINATIONS).await?;
            let (code, _) = send(&running, &vxu("M-1", &[("", &[first])])).await?;
            assert_eq!("AA", code);
            let (code, warnings) = send(&running, &vxu("M-2", &[("", &[second])])).await?;
            assert_eq!("AA", code, "{warnings:?}");
            assert!(
                warnings.iter().any(|one| one.contains("RXA^1^3")
                    && one.contains("|W|")
                    && one.contains("look whether they are one")),
                "{warnings:?}"
            );
            assert_eq!(vec![1, 1], stored(&running).await?);
            running.stop().await?;
        }
    }
    Ok(())
}

/// The time of `administration`, its RXA-3.
fn time_of(administration: &str) -> Result<&str, Box<dyn Error>> {
    Ok(administration.split('|').nth(3).ok_or("RXA-3")?)
}

/// The guide of the CDC gives every vaccination that was not given the number `9999`.
#[tokio::test]
async fn two_vaccinations_that_were_not_given_share_a_number() -> Result<(), Box<dyn Error>> {
    let refused = |control, vaccine: &str| {
        let rxa = format!(
            "RXA|0|1|20261204080000+0100||{vaccine}^Synthetic vaccine^CVX|999||||||||||||00^Parental decision^NIP002|||A"
        );
        vxu(control, &[("9999", &[&rxa])])
    };
    let messages = [
        refused("M-1", "141"),
        refused("M-2", "133"),
        refused("M-3", "141"),
    ];
    accepted(VACCINATIONS, &messages, &[1, 1]).await
}

/// The results beside a vaccination are a part of what is said of it.
#[tokio::test]
async fn a_vaccination_with_results_beside_it_is_stored_once() -> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let result = "OBX|1|TX|A-2^Earlier reaction^L|1|Fever||||||F";
    let counted = "OBX|2|TX|A-2^Earlier reaction^L|2|Fever||||||F";
    let both = |control, second| {
        vxu(
            control,
            &[
                ("V-1", &[INFLUENZA, result]),
                ("V-2", &[PNEUMOCOCCAL, second]),
            ],
        )
    };
    for message in [
        both("M-1", result),
        both("M-2", result),
        both("M-3", counted),
    ] {
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AA", code, "{errors:?}");
        assert_eq!(vec![2], stored(&running).await?);
    }
    let changed = both("M-4", "OBX|1|TX|A-2^Earlier reaction^L|1|None||||||F");
    let (code, errors) = send(&running, &changed).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        errors.iter().any(|error| error.contains("ORC^2^3")),
        "{errors:?}"
    );
    let kept = |place: &str| errors.iter().any(|error| error.contains(place));
    assert!(kept("OBX^1|"), "the first is in the record: {errors:?}");
    assert!(!kept("OBX^2|"), "the changed one is not kept: {errors:?}");
    assert_eq!(vec![2], stored(&running).await?);
    running.stop().await
}

#[tokio::test]
async fn a_control_id_used_again_stays_the_first_fault() -> Result<(), Box<dyn Error>> {
    let running = start(DOCUMENTS).await?;
    let letter = |text| mdm("M-1", ("DOC-0087", "", "AU"), &[text]);
    assert_eq!("AA", send(&running, &letter(LETTER)).await?.0);
    let other = letter("OBX|1|TX|1^Findings^L||Seen yesterday.||||||F");
    let (code, errors) = send(&running, &other).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        errors.iter().any(|error| error.contains("MSH^1^10|205")),
        "{errors:?}"
    );
    assert_eq!(vec![1], stored(&running).await?);
    running.stop().await
}

/// Asserts that `first` and `second`, which is sent once the CDR is asked for
/// the EHR of the first, are both taken and stored as one.
async fn stored_as_one(set: Set, (first, second): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let running = start(set).await?;
    let (one, other) = tokio::join!(send(&running, first), async {
        tokio::time::timeout(Duration::from_secs(30), async {
            while running.requests("GET", "/ehr").await.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        send(&running, second).await
    });
    for answer in [one?, other?] {
        assert_eq!((String::from("AA"), Vec::new()), answer, "both are taken");
    }
    assert_eq!(vec![1], stored(&running).await?, "stored once");
    running.stop().await
}

#[tokio::test]
async fn a_letter_sent_again_while_the_first_is_stored_waits_for_it() -> Result<(), Box<dyn Error>>
{
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    stored_as_one(DOCUMENTS, (&letter("M-1"), &letter("M-2"))).await
}

#[tokio::test]
async fn a_vaccination_sent_again_while_the_first_is_stored_waits_for_it()
-> Result<(), Box<dyn Error>> {
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    stored_as_one(VACCINATIONS, (&list("M-1"), &list("M-2"))).await
}

/// Asserts that `message`, whose commit the CDR takes and whose answer is lost, is
/// not acknowledged, and adds nothing when it is sent again, nor does `next`,
/// which says the same under another MSH-10.
async fn lost_and_found(set: Set, (message, next): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let lane = lane();
    let routes = lane.routes()?;
    let running = Box::pin(Running::start_echoing(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            (Path::new(set.mappings), set.name, set.template),
            Echo::Lost,
        ),
    ))
    .await?;
    let (code, errors) = send(&running, message).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");
    for again in [message, message, next] {
        let answer = send(&running, again).await?;
        assert_eq!((String::from("AA"), Vec::new()), answer, "{again}");
    }
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let uids: Vec<Value> = bodies
        .iter()
        .map(|body| Ok(serde_json::from_slice::<Value>(body)?["uid"].clone()))
        .collect::<Result<_, serde_json::Error>>()?;
    let [first, second] = uids.as_slice() else {
        return Err(format!("{} commits were sent, not two", uids.len()).into());
    };
    assert!(first.is_object(), "the message names its contribution");
    assert_eq!(first, second, "so the CDR refuses it the second time");
    running.stop().await
}

#[tokio::test]
async fn a_letter_whose_answer_was_lost_is_stored_once() -> Result<(), Box<dyn Error>> {
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    lost_and_found(DOCUMENTS, (&letter("M-1"), &letter("M-2"))).await
}

#[tokio::test]
async fn a_vaccination_whose_answer_was_lost_is_stored_once() -> Result<(), Box<dyn Error>> {
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    lost_and_found(VACCINATIONS, (&list("M-1"), &list("M-2"))).await
}

/// Asserts that `first` and `second`, sent at one moment to two replicas, are
/// both taken and stored as one.
async fn stored_by_two(set: Set, (first, second): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let running = start(set).await?;
    let lane = lane();
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    let other = running.replica(wiring, Path::new(set.mappings)).await?;
    let (one, two) = tokio::join!(send(&running, first), other.send(second.as_bytes()));
    for answer in [one?, told(&two?)?] {
        assert_eq!((String::from("AA"), Vec::new()), answer, "both are taken");
    }
    assert_eq!(vec![1], stored(&running).await?, "stored once");
    running.stop().await
}

#[tokio::test]
async fn two_replicas_store_one_letter_once() -> Result<(), Box<dyn Error>> {
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    stored_by_two(DOCUMENTS, (&letter("M-1"), &letter("M-2"))).await
}

#[tokio::test]
async fn two_replicas_store_one_vaccination_once() -> Result<(), Box<dyn Error>> {
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    stored_by_two(VACCINATIONS, (&list("M-1"), &list("M-2"))).await
}
