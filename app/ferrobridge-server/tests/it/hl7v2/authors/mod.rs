// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each composition of a message names the clinician of its own order: the ORC,
//! OBR and OBX segments of one group (HL7 v2.5.1 §4.4 and §7.3) say nothing of
//! the next. Every person here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::parse::lex::lex;
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Parsed, grouping, profile};
use ferrobridge_server::hl7v2::author::{Authors, authors};
use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};

use super::reports::{answered, filler, message, started};
use super::segments;
use super::trial::tried;
use crate::operations::hl7v2_laboratory_out::answered as read_back;

mod own_node;
mod versions;

/// Who ordered a test, as an `XCN` names one.
pub(super) const DANA: &str = "DR-1^Doctor^Dana^^^^^^NORTHLAB";
/// The observer of a result.
const OMAR: &str = "OBS-7^Observer^Omar^^^^^^NORTHLAB";
/// The observer of another one.
const EVA: &str = "OBS-8^Observer^Eva^^^^^^NORTHLAB";

/// Who interpreted a report, as the first component of an `NDL` names one.
const INES: &str = "INT-1&Interpreter&Ines&&&&&&NORTHLAB";

/// The operator who keyed the event in.
const OPERATOR: &str = "EVN||20260925143000+0200|||OP-1^Operator^Olive";

/// An ORC whose ordering provider (ORC-12) is `provider`.
fn control(provider: &str) -> String {
    format!("ORC|RE{}{provider}", "|".repeat(11))
}

/// An OBR of the filler number `filler`, whose ordering provider (OBR-16) is
/// `provider`.
pub(super) fn request(filler: &str, provider: &str) -> String {
    format!(
        "OBR|1|PLACED-1|{filler}|PANEL^Synthetic panel^L|||20260925120000+0200|||||||||{provider}|||||||||F"
    )
}

/// The OBR of [`request`] whose principal result interpreter (OBR-32) is `interpreter`.
fn interpreted(filler: &str, provider: &str, interpreter: &str) -> String {
    format!("{}|||||||{interpreter}", request(filler, provider))
}

/// An OBX of the test `code` at the `minute` of one o'clock, whose responsible
/// observer (OBX-16) is `observer`.
pub(super) fn result(code: &str, minute: &str, observer: &str) -> String {
    format!(
        "OBX|1|NM|{code}^Synthetic {code}^LN||5.4|mmol/L|||||F|||202609251{minute}+0200||{observer}"
    )
}

/// Returns `segments` parsed as a message of `kind` in the HL7 `version`.
fn parsed(kind: &str, version: &str, segments: &[String]) -> Result<Parsed, Box<dyn Error>> {
    let mut text = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||{kind}|MSG-1|P|{version}\r"
    );
    for segment in segments {
        text.push_str(segment);
        text.push('\r');
    }
    let lexed = lex(&text, Charset::Ascii)?;
    let structure = structure_for(&lexed.message)?;
    Ok(grouping::group(lexed, structure, &profile::Profile::BASE))
}

/// An entry of a Bundle: its `fullUrl`, the segment it was written from, when
/// the maps wrote it, and the results it lists.
type Entry<'a> = (&'a str, Option<(&'a str, usize)>, &'a [&'a str]);

/// Who the message of `kind` with `segments` names for each of `entries`.
fn found(
    kind: &str,
    version: &str,
    segments: &[String],
    entries: &[Entry<'_>],
) -> Result<Authors, Box<dyn Error>> {
    let resources: Vec<Value> = entries
        .iter()
        .map(|(url, _, results)| {
            let results: Vec<Value> = results.iter().map(|of| json!({"reference": of})).collect();
            json!({"fullUrl": url, "resource": {
                "meta": {"profile": ["http://example.org/fhir/StructureDefinition/one"]},
                "result": results
            }})
        })
        .collect();
    let origins: BTreeMap<String, Location> = entries
        .iter()
        .filter_map(|(url, origin, _)| {
            let (id, sequence) = (*origin)?;
            let at = Location::segment(id, sequence).with_field(1);
            Some(((*url).to_owned(), at))
        })
        .collect();
    let bundle = fhir_types::codec::Value::from_serde_json(json!({"entry": resources}));
    Ok(authors(
        &parsed(kind, version, segments)?,
        &bundle,
        &origins,
    ))
}

/// The name of a composer and whether the message states it.
type Named = Option<(&'static str, bool)>;

/// Asserts whom the message of `kind` with `segments` names for each entry.
fn names(
    kind: &str,
    segments: &[String],
    entries: &[(Entry<'_>, Named)],
) -> Result<(), Box<dyn Error>> {
    names_in(kind, "2.5.1", segments, entries)
}

/// Asserts what [`names`] does of a message in the HL7 `version`.
fn names_in(
    kind: &str,
    version: &str,
    segments: &[String],
    entries: &[(Entry<'_>, Named)],
) -> Result<(), Box<dyn Error>> {
    let of: Vec<Entry<'_>> = entries.iter().map(|(entry, _)| *entry).collect();
    let found = found(kind, version, segments, &of)?;
    for ((url, _, _), expected) in entries {
        let named = found.by_entry.get(*url);
        let named = named.map(|composer| (composer.name.as_str(), composer.stated));
        assert_eq!(*expected, named, "{kind} {version} {url}: {segments:?}");
    }
    Ok(())
}

#[test]
fn each_report_and_each_result_names_its_own_observer() -> Result<(), Box<dyn Error>> {
    names(
        "ORU^R01^ORU_R01",
        &[
            request("FILLED-1", DANA),
            result("1111-1", "30000", OMAR),
            request("FILLED-2", DANA),
            result("2222-2", "30000", EVA),
            request("FILLED-3", DANA),
            result("3333-3", "30000", ""),
        ],
        &[
            (
                ("first", Some(("OBR", 1)), &["K"]),
                Some(("Omar Observer", true)),
            ),
            (
                ("second", Some(("OBR", 2)), &["Na"]),
                Some(("Eva Observer", true)),
            ),
            (
                ("third", Some(("OBR", 3)), &["Cl"]),
                Some(("Dana Doctor", false)),
            ),
            (("K", Some(("OBX", 1)), &[]), Some(("Omar Observer", true))),
            (("Na", Some(("OBX", 2)), &[]), Some(("Eva Observer", true))),
            (("Cl", Some(("OBX", 3)), &[]), Some(("Dana Doctor", false))),
        ],
    )
}

#[test]
fn an_order_that_names_nobody_takes_no_name_of_another() -> Result<(), Box<dyn Error>> {
    names(
        "ORU^R01^ORU_R01",
        &[
            request("FILLED-1", DANA),
            result("1111-1", "30000", OMAR),
            request("FILLED-2", ""),
            result("2222-2", "30000", ""),
        ],
        &[
            (
                ("first", Some(("OBR", 1)), &["K"]),
                Some(("Omar Observer", true)),
            ),
            (("second", Some(("OBR", 2)), &["Na"]), None),
            (("K", Some(("OBX", 1)), &[]), Some(("Omar Observer", true))),
            (("Na", Some(("OBX", 2)), &[]), None),
        ],
    )
}

// NOTE: HL7 v2.5.1 §7.3.1: the ORC stands in the group of the OBR that follows it.
#[test]
fn an_orc_is_of_the_first_obr_after_it() -> Result<(), Box<dyn Error>> {
    names(
        "ORU^R01^ORU_R01",
        &[
            control(DANA),
            request("FILLED-1", ""),
            result("1111-1", "30000", ""),
            request("FILLED-2", ""),
            result("2222-2", "30000", ""),
        ],
        &[
            (
                ("first", Some(("ORC", 1)), &["K"]),
                Some(("Dana Doctor", false)),
            ),
            (("second", Some(("OBR", 2)), &["Na"]), None),
            (("K", Some(("OBX", 1)), &[]), Some(("Dana Doctor", false))),
            (("Na", Some(("OBX", 2)), &[]), None),
        ],
    )
}

#[test]
fn each_of_two_orders_names_who_ordered_it() -> Result<(), Box<dyn Error>> {
    names(
        "OML^O21^OML_O21",
        &[
            control(DANA),
            request("", ""),
            control(""),
            request("", EVA),
            control(""),
            request("", ""),
        ],
        &[
            (
                ("first", Some(("ORC", 1)), &[]),
                Some(("Dana Doctor", true)),
            ),
            (
                ("second", Some(("ORC", 2)), &[]),
                Some(("Eva Observer", true)),
            ),
            (
                ("of its OBR", Some(("OBR", 2)), &[]),
                Some(("Eva Observer", true)),
            ),
            (("third", Some(("ORC", 3)), &[]), None),
        ],
    )
}

#[test]
fn each_vaccination_names_who_ordered_it_as_no_author() -> Result<(), Box<dyn Error>> {
    let given = "RXA|0|1|20260925120000+0200||998^Synthetic vaccine^CVX|999";
    names(
        "VXU^V04^VXU_V04",
        &[
            String::from("PID|1||PAT-1||Synthetic^Sam"),
            control(DANA),
            given.to_owned(),
            control(""),
            given.to_owned(),
        ],
        &[
            (
                ("first", Some(("ORC", 1)), &[]),
                Some(("Dana Doctor", false)),
            ),
            (("second", Some(("RXA", 2)), &[]), None),
        ],
    )
}

// A letter is about the one order before it, and of several it is of none.
#[test]
fn a_letter_names_who_ordered_it_when_it_has_one_order() -> Result<(), Box<dyn Error>> {
    let head = [
        OPERATOR.to_owned(),
        String::from("PID|1||PAT-1||Synthetic^Sam"),
        String::from("PV1|1|O"),
        control(DANA),
        request("FILLED-1", ""),
    ];
    let letter = [
        String::from("TXA|1|CN|TX"),
        String::from("OBX|1|TX|1111-1^Letter^LN||Synthetic||||||F"),
    ];
    let one = [head.as_slice(), &letter].concat();
    let several = [
        head.as_slice(),
        &[control(EVA), request("FILLED-2", "")],
        &letter,
    ]
    .concat();
    let entry: Entry<'_> = ("letter", Some(("TXA", 1)), &[]);
    names(
        "MDM^T02^MDM_T02",
        &one,
        &[(entry, Some(("Dana Doctor", false)))],
    )?;
    names(
        "MDM^T02^MDM_T02",
        &several,
        &[
            (entry, Some(("Olive Operator", false))),
            (
                ("second", Some(("ORC", 2)), &[]),
                Some(("Eva Observer", false)),
            ),
        ],
    )
}

// A report of its own for a further time has no segment, only its results.
#[test]
fn a_report_of_a_further_time_names_the_observer_of_its_own_results() -> Result<(), Box<dyn Error>>
{
    let first: Entry<'_> = ("first", Some(("OBR", 1)), &["K"]);
    let results: [Entry<'_>; 2] = [("K", Some(("OBX", 1)), &[]), ("Na", Some(("OBX", 2)), &[])];
    let further: Entry<'_> = ("further", None, &["Na"]);
    for (observer, expected) in [(EVA, ("Eva Observer", true)), ("", ("Dana Doctor", false))] {
        names(
            "ORU^R01^ORU_R01",
            &[
                request("FILLED-1", DANA),
                result("1111-1", "30000", OMAR),
                result("2222-2", "40000", observer),
            ],
            &[
                (first, Some(("Omar Observer", true))),
                (results[0], Some(("Omar Observer", true))),
                (results[1], Some(expected)),
                (further, Some(expected)),
            ],
        )?;
    }
    Ok(())
}

/// Where `found` has each observer who is not taken.
fn places(found: &Authors) -> Vec<Vec<String>> {
    let at = |one: &Vec<Location>| one.iter().map(ToString::to_string).collect();
    found.others.iter().map(at).collect()
}

#[test]
fn every_observer_that_is_not_taken_is_found_in_every_report() -> Result<(), Box<dyn Error>> {
    let both = format!("{OMAR}~{EVA}");
    // Only the first of a repeated field is read as the author.
    let second = format!("~{EVA}");
    let found = found(
        "ORU^R01^ORU_R01",
        "2.5.1",
        &[
            request("FILLED-1", DANA),
            result("1111-1", "30000", &both),
            result("2222-2", "30000", EVA),
            result("3333-3", "30000", OMAR),
            request("FILLED-2", DANA),
            result("4444-4", "30000", EVA),
            result("5555-5", "30000", OMAR),
            request("FILLED-3", DANA),
            result("6666-6", "30000", &second),
        ],
        &[
            ("first", Some(("OBR", 1)), &["K", "Na", "Cl"]),
            ("second", Some(("OBR", 2)), &["Ca", "Mg"]),
            ("third", Some(("OBR", 3)), &["P"]),
            ("K", Some(("OBX", 1)), &[]),
            ("Na", Some(("OBX", 2)), &[]),
            ("Cl", Some(("OBX", 3)), &[]),
            ("Ca", Some(("OBX", 4)), &[]),
            ("Mg", Some(("OBX", 5)), &[]),
            ("P", Some(("OBX", 6)), &[]),
        ],
    )?;
    assert_eq!(
        vec![vec!["OBX[1]-16(2)"], vec!["OBX[6]-16(2)"]],
        places(&found),
        "the first of each result stands with it, so each further one is told"
    );
    let author = |url: &str| found.by_entry.get(url).map(|author| author.name.as_str());
    assert_eq!(
        [
            Some("Omar Observer"),
            Some("Eva Observer"),
            Some("Dana Doctor")
        ],
        ["first", "second", "third"].map(author)
    );
    Ok(())
}

#[test]
fn a_second_observer_of_one_result_is_found_and_the_first_is_the_author()
-> Result<(), Box<dyn Error>> {
    // One number is one person, whatever the name beside it says.
    let again = "OBS-7^Observer^O.^^^^^^NORTHLAB";
    let second = format!("{again}~{EVA}");
    for (last, others) in [
        (second.as_str(), vec![vec!["OBX[4]-16(2)"]]),
        (EVA, vec![]),
        (again, vec![]),
        ("", vec![]),
    ] {
        let found = found(
            "ORU^R01^ORU_R01",
            "2.5.1",
            &[
                request("FILLED-1", DANA),
                result("1111-1", "30000", ""),
                result("2222-2", "30000", OMAR),
                result("3333-3", "30000", again),
                result("4444-4", "30000", last),
            ],
            &[
                ("report", Some(("OBR", 1)), &["K", "Na", "Cl", "Ca"]),
                ("K", Some(("OBX", 1)), &[]),
                ("Na", Some(("OBX", 2)), &[]),
                ("Cl", Some(("OBX", 3)), &[]),
                ("Ca", Some(("OBX", 4)), &[]),
            ],
        )?;
        assert_eq!(others, places(&found), "{last}");
        let author = found.by_entry.get("report").ok_or("an author")?;
        assert_eq!(
            ("Omar Observer", true),
            (author.name.as_str(), author.stated)
        );
    }
    Ok(())
}

/// What the record says of the composer of each report: its number, the name and
/// whether somebody stated it.
fn recorded(reports: &[Value]) -> Vec<(Option<&str>, Option<&str>, bool)> {
    reports
        .iter()
        .map(|report| {
            (
                filler(report),
                report["composer"]["name"].as_str(),
                Stated::of(report).value().get("composer").is_some(),
            )
        })
        .collect()
}

/// Adds to `shown` the name of each `performer` below `read`.
fn performers(read: &Value, shown: &mut Vec<String>) {
    let named = read["performer"].as_array().into_iter().flatten();
    shown.extend(named.filter_map(|one| Some(one["display"].as_str()?.to_owned())));
    match read {
        Value::Object(members) => members.values().for_each(|one| performers(one, shown)),
        Value::Array(items) => items.iter().for_each(|one| performers(one, shown)),
        _ => {}
    }
}

/// Returns who each result of `report` names as its observer, in the order of the results.
fn observers(report: &Value) -> Vec<Value> {
    match report {
        Value::Object(members) => {
            let own = "/feeder_audit/originating_system_audit/provider";
            let is_result = report["_type"] == "CLUSTER";
            let own = report.pointer(own).filter(|_| is_result).cloned();
            let below = members.values().flat_map(observers);
            own.into_iter().chain(below).collect()
        }
        Value::Array(items) => items.iter().flat_map(observers).collect(),
        _ => Vec::new(),
    }
}

#[tokio::test]
async fn two_reports_in_the_record_name_their_own_observers() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        request("FILLED-1", DANA),
        result("1111-1", "30000", OMAR),
        request("FILLED-2", DANA),
        result("2222-2", "30000", EVA),
    ])
    .await?;
    assert_eq!(
        vec![
            (Some("FILLED-1"), Some("Omar Observer"), true),
            (Some("FILLED-2"), Some("Eva Observer"), true),
        ],
        recorded(&reports)
    );
    assert!(
        segments(&ack, "ERR").is_empty(),
        "nothing is left aside: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_that_names_nobody_reads_as_having_no_author() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        request("FILLED-1", ""),
        result("1111-1", "30000", OMAR),
        request("FILLED-2", ""),
        result("2222-2", "30000", ""),
    ])
    .await?;
    assert_eq!(
        vec![
            (Some("FILLED-1"), Some("Omar Observer"), true),
            (Some("FILLED-2"), Some("LAB"), false),
        ],
        recorded(&reports),
        "the system that sent it stands in, and the record says that nobody did"
    );
    let errors = segments(&ack, "ERR");
    let [error] = errors.as_slice() else {
        return Err(format!("one warning: {ack}").into());
    };
    assert!(
        error.contains("|OBR^2^16|") && error.contains("|W|"),
        "the order that names nobody is told: {ack}"
    );
    let mut shown = Vec::new();
    let first = reports.first().ok_or("the first report")?;
    let read = json!(read_back(first)?);
    performers(&read, &mut shown);
    assert_eq!(vec!["Omar Observer"], shown, "the other report has its own");
    for shown in ["Practitioner", "resultsInterpreter"] {
        assert!(
            !read.to_string().contains(shown),
            "a read shows no {shown}: {read}"
        );
    }
    let unnamed = reports.last().ok_or("the second report")?;
    let read = json!(read_back(unnamed)?).to_string();
    for shown in ["Practitioner", "performer", "resultsInterpreter"] {
        assert!(!read.contains(shown), "a read shows no {shown}: {read}");
    }
    Ok(())
}

#[tokio::test]
async fn who_interpreted_a_report_is_its_author() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        interpreted("FILLED-1", "", &format!("{INES}^20260925130000+0200")),
        result("1111-1", "30000", ""),
        interpreted("FILLED-2", DANA, INES),
        result("2222-2", "30000", OMAR),
        interpreted("FILLED-3", DANA, INES),
        result("3333-3", "30000", "INT-1^Interpreter^Ines^^^^^^NORTHLAB"),
    ])
    .await?;
    let ines = |filler| (Some(filler), Some("Ines Interpreter"), true);
    assert_eq!(
        vec![ines("FILLED-1"), ines("FILLED-2"), ines("FILLED-3")],
        recorded(&reports)
    );
    for report in &reports {
        assert_eq!(
            json!([{"_type": "DV_IDENTIFIER", "issuer": "NORTHLAB", "id": "INT-1", "type": "XCN"}]),
            report["composer"]["identifiers"],
            "her number and who gave it"
        );
    }
    assert!(
        segments(&ack, "ERR").is_empty(),
        "each observer stands with the result: {ack}"
    );
    let held: Vec<Vec<Value>> = reports.iter().map(observers).collect();
    let names = |of: &Vec<Value>| of.iter().map(|one| one["name"].clone()).collect();
    assert_eq!(
        vec![
            vec![],
            vec![json!("Omar Observer")],
            vec![json!("Ines Interpreter")]
        ],
        held.iter().map(names).collect::<Vec<Vec<Value>>>()
    );
    Ok(())
}

#[tokio::test]
async fn a_trial_names_the_results_that_name_nobody() -> Result<(), Box<dyn Error>> {
    let (running, source) = started().await?;
    let orders = [request("FILLED-1", ""), result("1111-1", "30000", "")];
    let found = tried(&running, &source, &message("2.5.1", &orders)).await?;
    assert!(found.refused.is_none(), "{:?}", found.refused);
    let mut told = found.losses.iter().filter(|loss| loss.at == "OBR[1]-16");
    assert!(
        told.any(|loss| loss.what.contains("no clinician is named")),
        "{:?}",
        found.losses
    );
    running.stop().await
}

#[tokio::test]
async fn each_result_of_one_report_names_its_own_observer() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        request("FILLED-1", DANA),
        result("1111-1", "30000", OMAR),
        result("2222-2", "30000", EVA),
    ])
    .await?;
    assert_eq!(
        vec![(Some("FILLED-1"), Some("Omar Observer"), true)],
        recorded(&reports)
    );
    assert!(segments(&ack, "ERR").is_empty(), "both are stored: {ack}");
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one", reports.len()).into());
    };
    let person = |number: &str, name: &str| {
        json!({
            "_type": "PARTY_IDENTIFIED",
            "name": name,
            "identifiers": [
                {"_type": "DV_IDENTIFIER", "issuer": "NORTHLAB", "id": number, "type": "XCN"}
            ],
        })
    };
    assert_eq!(
        vec![
            person("OBS-7", "Omar Observer"),
            person("OBS-8", "Eva Observer")
        ],
        observers(report),
        "each stands with their own result: {report}"
    );
    let mut shown = Vec::new();
    performers(&json!(read_back(report)?), &mut shown);
    shown.sort_unstable();
    assert_eq!(
        vec!["Eva Observer", "Omar Observer"],
        shown,
        "over FHIR too"
    );
    Ok(())
}

#[tokio::test]
async fn two_times_of_one_order_name_the_observer_of_each() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        request("FILLED-1", DANA),
        result("1111-1", "20000", OMAR),
        result("1111-1", "30000", EVA),
    ])
    .await?;
    assert_eq!(
        vec![
            (Some("FILLED-1"), Some("Omar Observer"), true),
            (Some("FILLED-1"), Some("Eva Observer"), true),
        ],
        recorded(&reports)
    );
    assert!(
        segments(&ack, "ERR").is_empty(),
        "each has its report: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn the_sender_is_told_of_every_further_observer_of_one_result() -> Result<(), Box<dyn Error>>
{
    let (ack, _) = answered(&[
        request("FILLED-1", DANA),
        result("1111-1", "30000", &format!("{OMAR}~{EVA}")),
        result("2222-2", "30000", EVA),
        request("FILLED-2", DANA),
        result("3333-3", "30000", EVA),
        result("4444-4", "30000", &format!("{EVA}~{OMAR}")),
    ])
    .await?;
    let errors = segments(&ack, "ERR");
    let told: Vec<Option<&str>> = errors.iter().map(|error| error.split('|').nth(2)).collect();
    assert_eq!(
        vec![Some("OBX^1^16^2"), Some("OBX^4^16^2")],
        told,
        "the first one of each result is stored with it: {ack}"
    );
    for name in ["Omar", "Eva", "OBS-"] {
        assert!(!ack.contains(name), "no person is named: {ack}");
    }
    Ok(())
}

#[tokio::test]
async fn a_trial_names_the_second_observer_of_one_result_as_a_loss() -> Result<(), Box<dyn Error>> {
    let (running, source) = started().await?;
    let message = message(
        "2.5.1",
        &[
            request("FILLED-1", DANA),
            result("1111-1", "30000", &format!("{OMAR}~{EVA}")),
        ],
    );
    let found = tried(&running, &source, &message).await?;
    assert!(found.refused.is_none(), "{:?}", found.refused);
    let of_the_observer = found.losses.iter().filter(|loss| loss.at == "OBX[1]-16(2)");
    assert!(
        of_the_observer
            .map(|loss| loss.what.as_str())
            .any(|what| what.contains("this name is not stored")),
        "{:?}",
        found.losses
    );
    assert_eq!(0, running.contributions().await, "a trial stores nothing");
    running.stop().await
}
