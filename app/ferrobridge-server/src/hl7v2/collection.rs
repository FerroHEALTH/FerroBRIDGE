// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When each result of a message was obtained, and a report for each time.
//!
//! The time of a result is its own (OBX-14), "the physiologically relevant
//! date-time", which HL7 v2.5.1 §7.4.2.14 requires "when the observations
//! reported beneath one report header (OBR) have different dates/times".
//! Without one it is the order's (OBR-7, §7.4.1.7), and without that the
//! collection of the order's one specimen (SPM-17, §7.4.3.17), the moment
//! OBR-7 stands for in "a specimen-associated study".
//!
//! Each is compared by its own precision ([`stated`]).
//!
//! The analysis (OBX-19) is "the time stamp associated with generation of the
//! analytical result by the instrument" (§7.4.2.19). The specimen was taken
//! before it, so it is the latest the result can be of and never its time. A
//! report whose time nobody states takes it, or else when the message was made
//! (MSH-7), and says that the time is not stated. No specification says what a
//! receiver does without a time: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::absent::DATA_ABSENT_REASON;
use jiff::Timestamp;
use uuid::Uuid;

use crate::hl7v2::correction::bundle::{aligned, of_kind};
use crate::hl7v2::correction::read::codes;
use crate::hl7v2::measured::{Source, stated};

/// The R4 type a report is mapped as.
const REPORT: &str = "DiagnosticReport";

/// The R4 type a result is mapped as.
const RESULT: &str = "Observation";

/// The R4 type a specimen is mapped as.
const SPECIMEN: &str = "Specimen";

/// The element of a time that is a moment.
const MOMENT: &str = "effectiveDateTime";

/// The element of a time that is a period.
const PERIOD: &str = "effectivePeriod";

/// The extension HL7's guide keeps the time of the analysis in.
const ANALYSED: &str = "http://hl7.org/fhir/StructureDefinition/observation-analysis-date-time";

/// The extension that holds the latest time a report without one can be of.
///
/// No specification governs it: our own design, as the extension of a death.
const LATEST: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-time-not-stated";

/// A time of a resource: the element that holds it and its value.
type Time = (String, Value);

/// The results of one time, each as its report refers to it.
struct Group {
    /// The time, `None` when nobody states it.
    time: Option<Time>,
    /// The results.
    results: Vec<Value>,
}

/// Gives each report of `bundle`, which the maps made of `message`, the time
/// its results were obtained at, and makes a report of its own for each further
/// time. Returns whether one has results whose time nobody states.
///
/// `made` is when the message was made (MSH-7), which stands for a time nobody
/// states when no analysis does.
pub(super) fn place(
    bundle: &mut Value,
    (message, zones): (&Message, &Zones<'_>),
    made: Timestamp,
) -> bool {
    drop_analyses(bundle, message);
    let measured = measured(bundle, message, zones);
    let reports: Vec<usize> = of_kind(bundle, REPORT)
        .iter()
        .map(|(place, _, _)| *place)
        .collect();
    let mut unstated = false;
    let mut further = Vec::new();
    for place in reports {
        let Some((url, report)) = entry(bundle, place) else {
            continue;
        };
        let own = time_of(&report).or_else(|| collected(bundle, &report));
        let groups = grouped(&measured, &report, own.as_ref());
        for (index, group) in groups.into_iter().enumerate() {
            unstated |= group.time.is_none();
            let timed = timed(bundle, &report, group, made);
            if index == 0 {
                put(bundle, place, timed);
            } else {
                let name = format!("{url}#{index}");
                let url = Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes());
                further.push((format!("urn:uuid:{}", url.hyphenated()), timed));
            }
        }
    }
    for (url, report) in further {
        append(bundle, url, report);
    }
    unstated
}

/// Whether `bundle` has a report whose time nobody states.
pub(super) fn is_untimed(bundle: &Value) -> bool {
    of_kind(bundle, REPORT)
        .iter()
        .any(|(_, _, report)| latest_of(report).is_some())
}

/// Returns the latest time `report` can be of, when nobody states its time.
fn latest_of(report: &Value) -> Option<&Value> {
    let extensions = report.get("extension")?.as_array()?;
    let is_latest = |one: &&Value| one.get("url").and_then(Value::as_str) == Some(LATEST);
    extensions.iter().find(is_latest)?.get("valueDateTime")
}

/// Gives the report of `bundle` at `place`, whose time nobody states, the
/// latest it can be of as its time, for one that changes a part of a report
/// whose time is known: that time stays, and nothing says that there is none.
pub(super) fn stand_in(bundle: &mut Value, place: usize) {
    let Some(report) = resource_at(bundle, place) else {
        return;
    };
    let Some(Value::Array(extensions)) = report.get_mut("extension") else {
        return;
    };
    let is_latest = |one: &Value| one.get("url").and_then(Value::as_str) == Some(LATEST);
    let Some(held) = extensions.iter().position(is_latest) else {
        return;
    };
    let latest = extensions.remove(held).get("valueDateTime").cloned();
    if extensions.is_empty() {
        report.remove("extension");
    }
    report.remove(&format!("_{MOMENT}"));
    if let Some(latest) = latest {
        report.insert(MOMENT.to_owned(), latest);
    }
}

/// Takes the time of the analysis off each result of `bundle` that states no
/// time of its own in `message`.
///
/// The guide writes OBX-19 there when OBX-14 and OBR-7 are empty. A result that
/// cannot be told from the others keeps its time unless it is that of its
/// analysis.
fn drop_analyses(bundle: &mut Value, message: &Message) {
    let stated: Vec<bool> = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .map(|segment| segment.field(14).is_some_and(Field::is_valued))
        .collect();
    let results = of_kind(bundle, RESULT);
    let pairs = aligned(&codes(message), &results);
    let places: Vec<usize> = results
        .iter()
        .filter(|(place, _, resource)| {
            let own = pairs.as_ref().and_then(|pairs| {
                let index = pairs
                    .iter()
                    .position(|pair| pair.is_some_and(|entry| entry.0 == *place))?;
                stated.get(index).copied()
            });
            let analysis = analysed(resource);
            !own.unwrap_or_else(|| analysis.is_none() || resource.get(MOMENT) != analysis)
        })
        .map(|(place, _, _)| *place)
        .collect();
    for place in places {
        if let Some(members) = resource_at(bundle, place) {
            members.remove(MOMENT);
        }
    }
}

/// Returns the time of its own of each result of `bundle` by its `fullUrl`,
/// leaving out one that has the time of its order or none.
///
/// A result that cannot be told from the others has the time the maps wrote.
fn measured(bundle: &Value, message: &Message, zones: &Zones<'_>) -> BTreeMap<String, Time> {
    let results = of_kind(bundle, RESULT);
    let Some(pairs) = aligned(&codes(message), &results) else {
        return results
            .iter()
            .filter_map(|(_, url, result)| Some(((*url).to_owned(), time_of(result)?)))
            .collect();
    };
    pairs
        .iter()
        .zip(stated(message, zones))
        .filter_map(|(pair, stated)| {
            let (_, url, _) = (*pair)?;
            let Source::Result(place) = stated?.source else {
                return None;
            };
            let (_, _, result) = (*pairs.get(place.checked_sub(1)?)?)?;
            Some((url.to_owned(), time_of(result)?))
        })
        .collect()
}

/// Returns when `result` was analysed, when it says.
fn analysed(result: &Value) -> Option<&Value> {
    result
        .get("extension")?
        .as_array()?
        .iter()
        .find(|extension| extension.get("url").and_then(Value::as_str) == Some(ANALYSED))?
        .get("valueDateTime")
}

/// Returns the time `resource` states.
fn time_of(resource: &Value) -> Option<Time> {
    [MOMENT, PERIOD]
        .into_iter()
        .find_map(|name| Some(settled(name, resource.get(name)?)))
}

/// Returns the time `value` of the element `name`; a period that states no end
/// is the moment it starts at.
fn settled(name: &str, value: &Value) -> Time {
    match (value.get("start"), value.get("end")) {
        (Some(start), None) if name == PERIOD => (MOMENT.to_owned(), start.clone()),
        _ => (name.to_owned(), value.clone()),
    }
}

/// Returns when the one specimen of `report` was taken, `None` for a report of
/// several, whose times say nothing of one result.
fn collected(bundle: &Value, report: &Value) -> Option<Time> {
    let [reference] = report.get("specimen")?.as_array()? else {
        return None;
    };
    let url = reference.get("reference")?.as_str()?;
    let specimens = of_kind(bundle, SPECIMEN);
    let (_, _, specimen) = specimens.iter().find(|(_, of, _)| *of == url)?;
    let collection = specimen.get("collection")?;
    [("collectedDateTime", MOMENT), ("collectedPeriod", PERIOD)]
        .into_iter()
        .find_map(|(from, to)| Some(settled(to, collection.get(from)?)))
}

/// Returns the results of `report` by their time, each time once, in the order
/// the report lists them. A result that states none has the report's `own`.
fn grouped(measured: &BTreeMap<String, Time>, report: &Value, own: Option<&Time>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let listed = report.get("result").and_then(Value::as_array);
    for reference in listed.unwrap_or_default() {
        let url = reference.get("reference").and_then(Value::as_str);
        let time = url
            .and_then(|url| measured.get(url))
            .filter(|time| !own.is_some_and(|own| within(own, time)))
            .or(own)
            .cloned();
        match groups
            .iter_mut()
            .find(|group| alike(group.time.as_ref(), time.as_ref()))
        {
            Some(group) => group.results.push(reference.clone()),
            None => groups.push(Group {
                time,
                results: vec![reference.clone()],
            }),
        }
    }
    if groups.is_empty() {
        groups.push(Group {
            time: own.cloned(),
            results: Vec::new(),
        });
    }
    groups
}

/// Whether two times are one.
fn alike(one: Option<&Time>, other: Option<&Time>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => {
            let at = instant(&one.1);
            one == other || at.is_some() && at == instant(&other.1)
        }
        (None, None) => true,
        _ => false,
    }
}

/// Whether the moment `time` is `own`, or an end of it when it is a period: a
/// result of a timed collection is of the whole of it.
fn within(own: &Time, time: &Time) -> bool {
    let moment = instant(&time.1);
    own == time
        || moment.is_some()
            && [Some(&own.1), own.1.get("start"), own.1.get("end")]
                .into_iter()
                .flatten()
                .any(|end| instant(end) == moment)
}

/// Returns the instant `value`, a `dateTime`, names.
fn instant(value: &Value) -> Option<Timestamp> {
    value.as_str()?.parse().ok()
}

/// Returns `report` with the results and the time of `group`. One whose time
/// nobody states has none, and beside it the latest it can be of.
fn timed(bundle: &Value, report: &Value, group: Group, made: Timestamp) -> Value {
    let Value::Object(members) = report else {
        return report.clone();
    };
    let mut members = members.clone();
    for name in [MOMENT, PERIOD] {
        members.remove(name);
    }
    if let Some((name, value)) = group.time {
        members.insert(name, value);
    } else {
        let latest =
            analysis_of(bundle, &group.results).unwrap_or_else(|| Value::String(made.to_string()));
        members.insert(format!("_{MOMENT}"), not_stated());
        add_latest(&mut members, latest);
    }
    if !group.results.is_empty() {
        members.insert(String::from("result"), Value::Array(group.results));
    }
    Value::Object(members)
}

/// Returns the extension `url` whose member `name` is `value`.
fn extension(url: &str, name: &str, value: Value) -> Value {
    Value::Object(BTreeMap::from([
        (String::from("url"), Value::String(url.to_owned())),
        (name.to_owned(), value),
    ]))
}

/// Adds the latest time a report can be of to its `members`.
fn add_latest(members: &mut BTreeMap<String, Value>, latest: Value) {
    let held = members
        .entry(String::from("extension"))
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(held) = held {
        held.push(extension(LATEST, "valueDateTime", latest));
    }
}

/// Returns the first analysis of `results`: the specimen was taken before it.
fn analysis_of(bundle: &Value, results: &[Value]) -> Option<Value> {
    let observed = of_kind(bundle, RESULT);
    results
        .iter()
        .filter_map(|reference| {
            let url = reference.get("reference")?.as_str()?;
            let (_, _, result) = observed.iter().find(|(_, of, _)| *of == url)?;
            let analysis = analysed(result)?;
            Some((instant(analysis)?, analysis.clone()))
        })
        .min_by_key(|(at, _)| *at)
        .map(|(_, analysis)| analysis)
}

/// Returns the members of a primitive that say that its value is not known.
fn not_stated() -> Value {
    let unknown = Value::String(String::from("unknown"));
    let reason = extension(DATA_ABSENT_REASON, "valueCode", unknown);
    Value::Object(BTreeMap::from([(
        String::from("extension"),
        Value::Array(vec![reason]),
    )]))
}

/// Returns the `fullUrl` and the resource of the entry of `bundle` at `place`.
fn entry(bundle: &Value, place: usize) -> Option<(String, Value)> {
    let entry = bundle.get("entry")?.as_array()?.get(place)?;
    let url = entry.get("fullUrl")?.as_str()?;
    Some((url.to_owned(), entry.get("resource")?.clone()))
}

/// Returns the members of the resource of `bundle` at `place`.
fn resource_at(bundle: &mut Value, place: usize) -> Option<&mut BTreeMap<String, Value>> {
    let Value::Object(document) = bundle else {
        return None;
    };
    let Some(Value::Array(entries)) = document.get_mut("entry") else {
        return None;
    };
    let Some(Value::Object(entry)) = entries.get_mut(place) else {
        return None;
    };
    match entry.get_mut("resource") {
        Some(Value::Object(members)) => Some(members),
        _ => None,
    }
}

/// Puts `resource` in the entry of `bundle` at `place`.
fn put(bundle: &mut Value, place: usize, resource: Value) {
    if let (Some(members), Value::Object(new)) = (resource_at(bundle, place), resource) {
        *members = new;
    }
}

/// Adds an entry with `resource` at `url` to `bundle`, after every other, so
/// each entry keeps its place.
fn append(bundle: &mut Value, url: String, resource: Value) {
    if let Value::Object(document) = bundle
        && let Some(Value::Array(entries)) = document.get_mut("entry")
    {
        entries.push(Value::Object(BTreeMap::from([
            (String::from("fullUrl"), Value::String(url)),
            (String::from("resource"), resource),
        ])));
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::{Path, Value};
    use serde_json::{Value as Json, json};

    use super::{ANALYSED, LATEST, place};

    /// When every message is made.
    const MADE: &str = "2026-09-25T15:00:00Z";

    /// A result of the test `code`, at `time` when there is one, analysed at
    /// `analysis` when there is one.
    fn result(code: &str, time: Option<&str>, analysis: Option<&str>) -> Json {
        let mut result = json!({
            "resourceType": "Observation",
            "code": {"coding": [{"code": code}]}
        });
        // The guide writes the analysis there for a result without a time.
        if let Some(time) = time.or(analysis) {
            result["effectiveDateTime"] = json!(time);
        }
        if let Some(analysis) = analysis {
            result["extension"] = json!([{"url": ANALYSED, "valueDateTime": analysis}]);
        }
        result
    }

    /// Places the results in reports, with `more` on the one report the maps
    /// wrote and one specimen that says `collection` of itself. A result of the
    /// message has the OBX-14 `written` gives it, after the OBR-7 that comes first.
    fn placed(
        results: &[Json],
        (ordered, written): (&str, &[&str]),
        more: &Json,
        collection: &Json,
    ) -> (bool, Vec<Json>) {
        let mut report = json!({
            "resourceType": "DiagnosticReport",
            "identifier": [{"value": "FILLED-1"}],
            "conclusion": "synthetic",
            "specimen": [{"reference": "urn:uuid:s"}],
            "result": (0..results.len())
                .map(|index| json!({"reference": format!("urn:uuid:r{index}")}))
                .collect::<Vec<_>>()
        });
        if let (Json::Object(report), Json::Object(more)) = (&mut report, more) {
            report.extend(more.clone());
        }
        let mut entries = vec![
            json!({"fullUrl": "urn:uuid:d", "resource": report}),
            json!({"fullUrl": "urn:uuid:s",
                "resource": {"resourceType": "Specimen", "collection": collection}}),
        ];
        let mut message =
            format!("MSH|^~\\&|LAB|NORTHLAB|||20260925150000+0000\rOBR|1||||||{ordered}\r");
        for (index, (result, time)) in results.iter().zip(written).enumerate() {
            entries.push(json!({"fullUrl": format!("urn:uuid:r{index}"), "resource": result}));
            let code = result["code"]["coding"][0]["code"].as_str().unwrap_or("");
            message.extend([format!("OBX|{index}|NM|{code}||1||||||F|||{time}\r")]);
        }
        let bundle = json!({"resourceType": "Bundle", "entry": entries});
        let mut bundle = Value::from_serde_json(bundle);
        let message = lex(&message, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let unstated = place(
            &mut bundle,
            (&message, &Zones::of(&message, None)),
            MADE.parse().expect("a time"),
        );
        let bundle = bundle
            .to_serde_json(&mut Path::root("Bundle"))
            .expect("the bundle is JSON");
        let reports = bundle["entry"]
            .as_array()
            .expect("the entries")
            .iter()
            .map(|entry| entry["resource"].clone())
            .filter(|resource| resource["resourceType"] == "DiagnosticReport")
            .collect();
        (unstated, reports)
    }

    /// The references to the results at `places`.
    fn at(places: &[usize]) -> Json {
        places
            .iter()
            .map(|place| json!({"reference": format!("urn:uuid:r{place}")}))
            .collect()
    }

    #[test]
    fn each_time_of_an_order_has_a_report_of_its_own() {
        let (nine, ten) = ("2026-09-25T09:00:00Z", "2026-09-25T10:00:00Z");
        let (unstated, reports) = placed(
            &[
                result("GLU", None, None),
                result("GLU", Some(nine), None),
                result("GLU", Some(ten), None),
                result("INS", Some(nine), None),
            ],
            (
                "202609250800+0000",
                &[
                    "",
                    "202609250900+0000",
                    "202609251000+0000",
                    "202609250900+0000",
                ],
            ),
            &json!({"effectiveDateTime": "2026-09-25T08:00:00Z"}),
            &json!({}),
        );
        assert!(!unstated);
        let read: Vec<_> = reports
            .iter()
            .map(|report| {
                (
                    report["effectiveDateTime"].clone(),
                    report["result"].clone(),
                )
            })
            .collect();
        assert_eq!(
            vec![
                (json!("2026-09-25T08:00:00Z"), at(&[0])),
                (json!(nine), at(&[1, 3])),
                (json!(ten), at(&[2])),
            ],
            read
        );
        for report in &reports {
            assert_eq!("synthetic", report["conclusion"], "{report}");
            assert_eq!("FILLED-1", report["identifier"][0]["value"], "{report}");
        }
    }

    #[test]
    fn two_precisions_of_one_moment_are_one_report() {
        let (exact, minute) = ("2026-09-25T08:15:30Z", "2026-09-25T08:15:00Z");
        for (ordered, order, written, own) in [
            ("20260925081530+0000", exact, "202609250815+0000", minute),
            ("20260925081530+0000", exact, "20260925", "2026-09-25"),
            ("202609250815+0000", minute, "20260925081530+0000", exact),
        ] {
            let (_, reports) = placed(
                &[result("NA", None, None), result("K", Some(own), None)],
                (ordered, &["", written]),
                &json!({"effectiveDateTime": order}),
                &json!({}),
            );
            let [report] = reports.as_slice() else {
                panic!("one report for {ordered} and {written}: {reports:?}");
            };
            assert_eq!(
                exact, report["effectiveDateTime"],
                "the finer one: {report}"
            );
        }
    }

    #[test]
    fn a_day_does_not_take_the_hour_of_another_result() {
        let (day, ten) = ("2026-09-25", "2026-09-25T10:00:00Z");
        for (ordered, order, written, fasting) in [
            ("20260925", json!({"effectiveDateTime": day}), "", None),
            ("", json!({}), "20260925", Some(day)),
        ] {
            let (_, reports) = placed(
                &[
                    result("GLU", fasting, None),
                    result("GLU2H", Some(ten), None),
                ],
                (ordered, &[written, "20260925100000+0000"]),
                &order,
                &json!({}),
            );
            let read: Vec<_> = reports
                .iter()
                .map(|report| {
                    (
                        report["effectiveDateTime"].clone(),
                        report["result"].clone(),
                    )
                })
                .collect();
            assert_eq!(
                vec![(json!(day), at(&[0])), (json!(ten), at(&[1]))],
                read,
                "nobody said that the fasting value is of ten o'clock"
            );
        }
    }

    #[test]
    fn the_day_of_a_curve_does_not_make_its_points_one() {
        let hours = [
            "2026-09-25T08:00:00Z",
            "2026-09-25T09:00:00Z",
            "2026-09-25T10:00:00Z",
        ];
        let (_, reports) = placed(
            &hours.map(|hour| result("GLU", Some(hour), None)),
            (
                "20260925",
                &[
                    "202609250800+0000",
                    "202609250900+0000",
                    "202609251000+0000",
                ],
            ),
            &json!({"effectiveDateTime": "2026-09-25"}),
            &json!({}),
        );
        let times: Vec<_> = reports
            .iter()
            .map(|report| report["effectiveDateTime"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(hours.to_vec(), times);
    }

    #[test]
    fn a_result_of_a_timed_collection_is_of_the_whole_of_it() {
        let (start, end) = ("2026-09-24T08:00:00Z", "2026-09-25T08:00:00Z");
        let period = json!({"start": start, "end": end});
        let (_, reports) = placed(
            &[
                result("PROT", Some(end), None),
                result("CREA", Some(start), None),
            ],
            (
                "20260924080000+0000|20260925080000+0000",
                &["20260925080000+0000", "20260924080000+0000"],
            ),
            &json!({"effectivePeriod": period}),
            &json!({}),
        );
        let [report] = reports.as_slice() else {
            panic!("one report: {reports:?}");
        };
        assert_eq!(period, report["effectivePeriod"], "{report}");
    }

    #[test]
    fn an_order_without_a_time_has_that_of_its_specimen() {
        let taken = "2026-09-25T07:30:00Z";
        for collection in [
            json!({"collectedDateTime": taken}),
            json!({"collectedPeriod": {"start": taken}}),
        ] {
            let (unstated, reports) = placed(
                &[result("GLU", None, Some("2026-09-25T11:00:00Z"))],
                ("", &[""]),
                &json!({}),
                &collection,
            );
            assert!(!unstated);
            assert_eq!(1, reports.len());
            assert_eq!(taken, reports[0]["effectiveDateTime"], "{reports:?}");
        }
    }

    #[test]
    fn the_analysis_is_the_latest_a_result_can_be_of_and_never_its_time() {
        for (analysis, latest) in [
            (Some("2026-09-25T11:00:00Z"), "2026-09-25T11:00:00Z"),
            (None, MADE),
        ] {
            let (unstated, reports) = placed(
                &[result("GLU", None, analysis)],
                ("", &[""]),
                &json!({}),
                &json!({}),
            );
            assert!(unstated, "the sender is told");
            let report = &reports[0];
            assert_eq!(None, report.get("effectiveDateTime"), "{report}");
            assert_eq!(
                "unknown", report["_effectiveDateTime"]["extension"][0]["valueCode"],
                "{report}"
            );
            assert_eq!(
                json!([{"url": LATEST, "valueDateTime": latest}]),
                report["extension"],
                "{report}"
            );
        }
    }
}
