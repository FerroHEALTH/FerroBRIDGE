// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the correction of a result reads in the Bundle the v2 maps made: the
//! entry of each OBX, the report that lists it, and what that report says of
//! all its results together.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::lines::Lines;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::read::{codes, withdrawn_without_value};
use crate::hl7v2::local_values::{Types, is_named_alike, spelled};
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Measured, ResultRecord};
use crate::identity::store::Store;

/// The R4 type a specimen is mapped as.
const SPECIMEN: &str = "Specimen";

/// What the digest of a thing a report says of all its results is taken for.
const FRAME: &str = "placed.result.frame";

/// One entry of a Bundle: its place, its `fullUrl` and its resource.
pub(in crate::hl7v2) type Entry<'b> = (usize, &'b str, &'b Value);

/// The entries of `bundle` that hold a resource of the type `kind`.
pub(in crate::hl7v2) fn of_kind<'b>(bundle: &'b Value, kind: &str) -> Vec<Entry<'b>> {
    let entries = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    entries
        .iter()
        .enumerate()
        .filter_map(|(place, entry)| {
            let resource = entry.get("resource")?;
            let named = resource.get("resourceType").and_then(Value::as_str) == Some(kind);
            named.then_some((place, entry.get("fullUrl")?.as_str()?, resource))
        })
        .collect()
}

/// Whether `resource`, an `Observation`, is of the test `code`.
pub(in crate::hl7v2) fn is_of(resource: &Value, code: &str) -> bool {
    let Some(concept) = resource.get("code") else {
        return code.is_empty();
    };
    let text = concept.get("text").and_then(Value::as_str);
    let codings = concept.get("coding").and_then(Value::as_array);
    code.is_empty()
        || text == Some(code)
        || codings.unwrap_or_default().iter().any(|coding| {
            ["code", "display"]
                .iter()
                .any(|name| coding.get(name).and_then(Value::as_str) == Some(code))
        })
}

/// The place of the entry of `reports` that lists each of `urls` as a result.
pub(super) fn report_of(reports: &[Entry<'_>], urls: &[String]) -> Option<usize> {
    let lists = |report: &Value, url: &str| listed(report).any(|result| result == url);
    reports
        .iter()
        .find(|(_, _, resource)| urls.iter().all(|url| lists(resource, url)))
        .map(|(place, _, _)| *place)
}

/// The entry of each OBX, whose tests are `codes`, among `results`; `None` for
/// one the maps left out.
///
/// The maps keep the order, and leave out a result with nothing to say, such as
/// one that was not asked for. The entries are lined up from the first and from
/// the last, and only a pairing both agree on is certain.
fn aligned<'b>(codes: &[&str], results: &[Entry<'b>]) -> Option<Vec<Option<Entry<'b>>>> {
    let forward = matched(codes.iter(), results.iter())?;
    let mut backward = matched(codes.iter().rev(), results.iter().rev())?;
    backward.reverse();
    let places = |pairs: &[Option<Entry<'_>>]| -> Vec<Option<usize>> {
        pairs.iter().map(|pair| pair.map(|entry| entry.0)).collect()
    };
    (places(&forward) == places(&backward)).then_some(forward)
}

/// The entry of each OBX of `message` among `results`; `None` for one the maps
/// left out, and for all of them when the pairing is not certain.
///
/// The maps can write nothing for a result that is taken back without its value,
/// so such a one is left out first when the pairing is not certain with it.
pub(in crate::hl7v2) fn paired<'b>(
    message: &Message,
    results: &[Entry<'b>],
) -> Option<Vec<Option<Entry<'b>>>> {
    let codes = codes(message);
    // A further line of a text has no entry: that of the first line holds them all.
    let lines = Lines::of(message).further();
    let further = (1..=codes.len()).map(|sequence| lines.contains_key(&sequence));
    let further: Vec<bool> = further.collect();
    let without = |silent: &[bool]| {
        let told = codes.iter().zip(silent).filter(|(_, silent)| !**silent);
        let told: Vec<&str> = told.map(|(code, _)| *code).collect();
        let mut found = aligned(&told, results)?.into_iter();
        let pairs = silent
            .iter()
            .map(|silent| if *silent { None } else { found.next()? });
        Some(pairs.collect())
    };
    without(&further).or_else(|| {
        let withdrawn = withdrawn_without_value(message).into_iter();
        let silent = withdrawn.zip(&further).map(|(one, other)| one || *other);
        without(&silent.collect::<Vec<bool>>())
    })
}

/// Gives each of `codes` the next of `results` when it is of that test; `None`
/// when a result is left over.
fn matched<'c, 'b: 'c>(
    codes: impl Iterator<Item = &'c &'c str>,
    results: impl Iterator<Item = &'c Entry<'b>>,
) -> Option<Vec<Option<Entry<'b>>>> {
    let mut results = results.peekable();
    let pairs = codes
        .map(|code| results.next_if(|entry| is_of(entry.2, code)).copied())
        .collect();
    results.peek().is_none().then_some(pairs)
}

/// Returns what `resource`, a report or a result of `bundle`, says of all its
/// results together but their time, digested by `store`.
///
/// A specimen is known by its identifiers, or by all it says when it has none,
/// and is told of element by element, so that one left empty says nothing. Its type is
/// digested as `types` holds it: the system the bridge gives its code
/// says nothing more of the specimen. A code with `L` and one without a system are one type,
/// so of the ways to write it the one is taken that is among those that `stood`: first in the
/// reports of the same time, then in any ([`specimens_in`]).
///
/// The specimen an order names itself (OBR-15) was stored by an earlier release without what
/// that field says of it ([`OF_A_SOURCE`]), and `types` says so by a way that is `null`. When
/// that one `stood` and the whole one did not, it is the same specimen, which now says more.
pub(super) fn frame(
    store: &dyn Store,
    (bundle, types, stood): (&Value, &Types, &[BTreeSet<Digest>]),
    resource: &Value,
) -> Frame {
    let digest = |value: &Value| of_a_part(store, value);
    let specimens = of_kind(bundle, SPECIMEN);
    let referred = match resource.get("specimen") {
        Some(Value::Array(references)) => references.iter().collect(),
        Some(reference) => vec![reference],
        None => Vec::new(),
    };
    let known_by = |reference: &Value| {
        let url = reference.get("reference").and_then(Value::as_str);
        let specimen = specimens
            .iter()
            .find(|(_, full_url, _)| Some(*full_url) == url)
            .map(|(_, _, specimen)| *specimen);
        let Some(specimen) = specimen else {
            return Some((digest(reference)?, BTreeMap::new()));
        };
        let told: BTreeMap<String, Digest> = elements(specimen)
            .filter_map(|(name, value)| {
                let written = url.and_then(|url| types.get(url));
                let is_of_an_order = written.is_some_and(|ways| ways.contains(&Value::Null));
                let of_the_source = is_of_an_order && OF_A_SOURCE.contains(&name.as_str());
                let written = written.filter(|_| name == TYPE).into_iter().flatten();
                let ways = written.filter(|way| **way != Value::Null);
                let ways: Vec<Digest> = ways.filter_map(digest).collect();
                let mut stood = stood.iter();
                let known = stood.find_map(|held| ways.iter().find(|way| held.contains(way)));
                let told = known.or(ways.first()).cloned();
                let told = told.or_else(|| {
                    if of_the_source {
                        digest(&spelled(value))
                    } else {
                        digest(value)
                    }
                });
                told.map(|told| (name, told))
            })
            .collect();
        let named = ["identifier", "accessionIdentifier"]
            .iter()
            .find_map(|name| specimen.get(name));
        let id = if let Some(identifier) = named {
            digest(identifier)?
        } else {
            let by_all_but = |left_out: &[&str]| {
                let told = told
                    .iter()
                    .filter(|(name, _)| !left_out.contains(&name.as_str()));
                let all: Vec<String> = told.map(|(_, one)| one.to_string()).collect();
                Digest::of(&store.digest(FRAME, &all.join(":")))
            };
            let whole = by_all_but(&[]);
            let written = url.and_then(|url| types.get(url));
            let was_bare = written.is_some_and(|ways| ways.contains(&Value::Null));
            let bare = was_bare.then(|| by_all_but(&OF_A_SOURCE));
            let mut stood = stood.iter();
            let held = stood.find(|held| {
                held.contains(&whole) || bare.as_ref().is_some_and(|bare| held.contains(bare))
            });
            let bare = bare.filter(|_| held.is_some_and(|held| !held.contains(&whole)));
            bare.unwrap_or(whole)
        };
        Some((id, told))
    };
    let mut numbers: BTreeMap<Digest, BTreeSet<Digest>> = BTreeMap::new();
    for reference in &referred {
        let url = reference.get("reference").and_then(Value::as_str);
        let specimen = specimens
            .iter()
            .find(|(_, full_url, _)| Some(*full_url) == url);
        let given = specimen.and_then(|(_, _, specimen)| specimen.get("identifier"));
        for identifier in given.and_then(Value::as_array).unwrap_or_default() {
            let by: BTreeMap<&String, &Value> = members(identifier)
                .into_iter()
                .filter(|(name, _)| name.as_str() != "value")
                .collect();
            let by = serde_json::to_string(&by).ok();
            if let (Some(by), Some(number)) = (by, identifier.get("value").and_then(digest)) {
                let by = Digest::of(&store.digest(FRAME, &by));
                numbers.entry(by).or_default().insert(number);
            }
        }
    }
    Frame {
        time: None,
        specimens: referred.into_iter().filter_map(known_by).collect(),
        conclusion: resource.get("conclusion").and_then(digest),
        numbers,
        corrected: corrected(resource),
    }
}

/// Returns the digest by `store` of `value`, a part of what a message says.
fn of_a_part(store: &dyn Store, value: &Value) -> Option<Digest> {
    let text = serde_json::to_string(value).ok()?;
    Some(Digest::of(&store.digest(FRAME, &text)))
}

/// Whether a message with the specimen `types` says more of one, its name or that its code is
/// of a table, than the report it was found by, which `said` has as [`frame`] took it.
pub(super) fn adds_to_a_type(store: &dyn Store, types: &Types, said: &Frame) -> bool {
    let types = types.values().map(|ways| {
        let ways = ways.iter().filter(|way| **way != Value::Null);
        ways.collect::<Vec<_>>()
    });
    let types: Vec<Vec<&Value>> = types.collect();
    let whole: BTreeSet<Digest> = types
        .iter()
        .filter_map(|ways| of_a_part(store, ways.first()?))
        .collect();
    let mut told = said.specimens.values().filter_map(|told| told.get(TYPE));
    told.any(|told| {
        let is_less = |way: &&Value, first: &Value| {
            let is_whole = spelled(way) == *first || is_named_alike(way, first);
            !is_whole && of_a_part(store, way).as_ref() == Some(told)
        };
        let mut of_it = types.iter().filter_map(|ways| Some((ways.first()?, ways)));
        !whole.contains(told)
            && of_it.any(|(first, ways)| ways.iter().any(|way| is_less(way, first)))
    })
}

/// The element of a specimen that is its type.
const TYPE: &str = "type";

/// The elements of a specimen that the maps write from the specimen source of an order
/// (OBR-15), as [`elements`] names them.
const OF_A_SOURCE: [&str; 3] = [TYPE, "collection.method", "collection.bodySite"];

/// Returns the digest of each specimen the reports of `record` hold and of its type, as
/// [`frame`] took them: of those that were `measured` at that time, and of all.
pub(super) fn specimens_in(
    record: &ResultRecord,
    measured: Option<&Measured>,
) -> [BTreeSet<Digest>; 2] {
    let mut found = [BTreeSet::new(), BTreeSet::new()];
    let [of_the_time, of_any] = &mut found;
    let reports = [&record.reports, &record.withdrawn, &record.unfound];
    for report in reports.into_iter().flatten() {
        let is_of_the_time = match (measured, &report.frame.time) {
            (Some(time), Some(own)) => own.is(time),
            (time, own) => time.is_none() && own.is_none(),
        };
        let specimens = report.frame.specimens.iter();
        let digests = specimens.flat_map(|(id, told)| [Some(id), told.get(TYPE)]);
        for digest in digests.flatten() {
            if is_of_the_time {
                of_the_time.insert(digest.clone());
            }
            of_any.insert(digest.clone());
        }
    }
    found
}

/// Returns the status of `resource` when it says that it was corrected.
// NOTE: FHIR R4, ObservationStatus and DiagnosticReportStatus: `corrected` is a kind of `amended`.
pub(super) fn corrected(resource: &Value) -> Option<String> {
    let status = resource.get("status")?.as_str()?;
    ["corrected", "amended"]
        .contains(&status)
        .then(|| status.to_owned())
}

/// The status of a report not all of whose results are final.
// NOTE: FHIR R4, DiagnosticReportStatus: `partial` is a report whose data "may be incomplete or
// unverified", and `final` one that is "complete and verified by an authorized person".
const PARTIAL: &str = "partial";

/// Whether `report` says that it is final.
pub(super) fn is_called_final(report: &Value) -> bool {
    report.get("status").and_then(Value::as_str) == Some("final")
}

/// Returns the results of `bundle` that are not verified, partial or still to
/// come, by their `fullUrl`.
pub(super) fn open_results(bundle: &Value) -> BTreeSet<&str> {
    of_kind(bundle, "Observation")
        .into_iter()
        .filter(|(_, _, result)| is_open(result))
        .map(|(_, url, _)| url)
        .collect()
}

/// Whether `result` is not verified, partial or still to come.
pub(super) fn is_open(result: &Value) -> bool {
    let status = result.get("status").and_then(Value::as_str);
    matches!(status, Some("preliminary" | "registered"))
}

/// Returns the `fullUrl` of each result `report` lists.
pub(super) fn listed(report: &Value) -> impl Iterator<Item = &str> {
    let results = report.get("result").and_then(Value::as_array);
    results
        .unwrap_or_default()
        .iter()
        .filter_map(|result| result.get("reference")?.as_str())
}

/// Returns the place of each report of `bundle` that says it is final or
/// corrected and lists a result that is not final.
pub(super) fn unfinished(bundle: &Value) -> BTreeSet<usize> {
    let open = open_results(bundle);
    of_kind(bundle, "DiagnosticReport")
        .into_iter()
        .filter(|(_, _, report)| {
            (is_called_final(report) || corrected(report).is_some())
                && listed(report).any(|url| open.contains(url))
        })
        .map(|(place, _, _)| place)
        .collect()
}

/// Returns `kept`, the status each entry keeps, with that of each report of
/// `bundle` at `unfinished` that calls itself final and keeps none.
pub(super) fn with_partial(
    bundle: &Value,
    kept: &BTreeMap<usize, String>,
    unfinished: &BTreeSet<usize>,
) -> BTreeMap<usize, String> {
    let partial = of_kind(bundle, "DiagnosticReport")
        .into_iter()
        .filter(|(place, _, report)| unfinished.contains(place) && is_called_final(report))
        .map(|(place, _, _)| (place, PARTIAL.to_owned()));
    // What is kept stands over what is partial.
    partial.chain(kept.clone()).collect()
}

/// Returns the status `resource`, a result a message corrects, stands with.
pub(super) fn status_of_correction(resource: &Value) -> String {
    corrected(resource).unwrap_or_else(|| String::from("corrected"))
}

/// Returns `bundle` with its entries as `edit` leaves them.
fn edited(bundle: &Value, edit: impl FnOnce(&mut Vec<Value>)) -> Value {
    let mut bundle = bundle.clone();
    if let Value::Object(document) = &mut bundle
        && let Some(Value::Array(entries)) = document.get_mut("entry")
    {
        edit(entries);
    }
    bundle
}

/// Returns `bundle` with the status of the resource of each entry `statuses`
/// names replaced by the one it holds there.
pub(super) fn restated(bundle: &Value, statuses: &BTreeMap<usize, String>) -> Value {
    edited(bundle, |entries| {
        for (place, status) in statuses {
            if let Some(Value::Object(entry)) = entries.get_mut(*place)
                && let Some(Value::Object(resource)) = entry.get_mut("resource")
            {
                resource.insert(String::from("status"), Value::String(status.clone()));
            }
        }
    })
}

/// Returns `bundle` whose reports list none of the results at `dropped`, by their
/// `fullUrl`. One that lists nothing else names no result.
pub(super) fn without(bundle: &Value, dropped: &BTreeSet<String>) -> Value {
    edited(bundle, |entries| {
        for entry in entries {
            let Value::Object(entry) = entry else {
                continue;
            };
            let resource = entry.get_mut("resource");
            let Some(resource) = resource.filter(|resource| {
                resource.get("resourceType").and_then(Value::as_str) == Some("DiagnosticReport")
            }) else {
                continue;
            };
            if let Value::Object(report) = resource
                && let Some(Value::Array(results)) = report.get_mut("result")
            {
                results.retain(|result| {
                    let url = result.get("reference").and_then(Value::as_str);
                    url.is_none_or(|url| !dropped.contains(url))
                });
                if results.is_empty() {
                    report.remove("result");
                }
            }
        }
    })
}

/// The members of a specimen that say which it is and whose, and nothing of the
/// specimen itself.
const WHICH: [&str; 6] = [
    "resourceType",
    "id",
    "meta",
    "subject",
    "identifier",
    "accessionIdentifier",
];

/// Returns the members of the object `value`, none for any other value.
fn members(value: &Value) -> Vec<(&String, &Value)> {
    match value {
        Value::Object(members) => members.iter().collect(),
        _ => Vec::new(),
    }
}

/// Returns each thing `specimen` says of itself by its name, those of its
/// collection one by one.
fn elements(specimen: &Value) -> impl Iterator<Item = (String, &Value)> {
    let own = members(specimen)
        .into_iter()
        .filter(|(name, _)| name.as_str() != "collection" && !WHICH.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value));
    let collection = specimen.get("collection").map_or_default(members);
    own.chain(
        collection
            .into_iter()
            .map(|(name, value)| (format!("collection.{name}"), value)),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
    use ferrobridge_hl7v2::map::map;
    use ferrobridge_hl7v2::map::maps::Maps;
    use ferrobridge_hl7v2::map::terminology::Terminology;
    use ferrobridge_hl7v2::parse::grouping::group;
    use ferrobridge_hl7v2::parse::lex::lex;
    use ferrobridge_hl7v2::parse::profile::Profile;
    use ferrobridge_hl7v2::parse::structure::structure_for;
    use ferrobridge_term::config::{Config, WireVersion};
    use ferrobridge_testkit::stubs::terminology;
    use fhir_types::codec::Value;
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

    use super::{adds_to_a_type, aligned, frame, of_kind, specimens_in};
    use crate::hl7v2::answer::tally::Tally;
    use crate::hl7v2::local_values::{Types, name};
    use crate::identity::placed::Digest;
    use crate::identity::result::{Frame, Report, ResultRecord};
    use crate::identity::store::MemoryStore;

    /// Returns the place among `kept` of the entry each of `codes` is given,
    /// when `kept` are the tests the maps kept.
    fn pairs(codes: &[&str], kept: &[&str]) -> Option<Vec<Option<usize>>> {
        let entries: Vec<String> = kept
            .iter()
            .map(|code| {
                format!(
                    r#"{{"fullUrl":"urn:{code}","resource":{{"resourceType":"Observation","code":{{"coding":[{{"code":"{code}"}}]}}}}}}"#
                )
            })
            .collect();
        let bundle: Value =
            serde_json::from_str(&format!(r#"{{"entry":[{}]}}"#, entries.join(",")))
                .expect("the Bundle is JSON");
        let results = of_kind(&bundle, "Observation");
        let found = aligned(codes, &results)?;
        Some(found.iter().map(|pair| pair.map(|entry| entry.0)).collect())
    }

    #[test]
    fn a_result_the_maps_left_out_leaves_the_others_with_their_own() {
        assert_eq!(
            Some(vec![Some(0), None, Some(1)]),
            pairs(&["K", "Na", "Cl"], &["K", "Cl"])
        );
        assert_eq!(
            Some(vec![Some(0), Some(1)]),
            pairs(&["K", "K"], &["K", "K"]),
            "a test with two results"
        );
    }

    #[test]
    fn two_ways_to_line_them_up_are_none() {
        assert_eq!(None, pairs(&["K", "K"], &["K"]), "which one was left out?");
        assert_eq!(None, pairs(&["K"], &["Na"]), "a result of no segment");
    }

    /// A terminology server that knows these codes in HL7 table 0487, by a name of its own, reads
    /// each status of an order or a result as final, and translates nothing else.
    struct Knows(&'static [&'static str]);

    impl Respond for Knows {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            terminology::each_parameters(request, |asked| {
                let asked = asked.to_string();
                if !asked.contains("ConceptMap/") {
                    let absent = terminology::outcome_body("not-found", None, "no such code");
                    return (404, absent);
                }
                let is_asked = |code: &&&str| asked.contains(&format!("\"{code}\""));
                let known = if asked.contains("table-hl70487-to-v2-0487") {
                    let system = "http://terminology.hl7.org/CodeSystem/v2-0487";
                    let code = self.0.iter().find(is_asked);
                    code.map(|code| (system, *code, "Name of the table"))
                } else if asked.contains("table-hl70123-queries-to-diagnostic-report-status") {
                    let system = "http://hl7.org/fhir/diagnostic-report-status";
                    Some((system, "final", "Final"))
                } else if asked.contains("table-hl70085-result-to-observation-status") {
                    let system = "http://hl7.org/fhir/observation-status";
                    Some((system, "final", "Final"))
                } else {
                    None
                };
                let answer = if let Some((system, code, display)) = known {
                    terminology::translate_body(&[("equivalent", system, code, display)])
                } else {
                    let mut none = terminology::translate_body(&[]);
                    none[0]["valueBoolean"] = false.into();
                    none
                };
                (200, terminology::parameters_resource(&answer))
            })
        }
    }

    /// Starts a terminology server that [`Knows`] `codes` and no name of a code system.
    async fn knowing(codes: &'static [&'static str]) -> (MockServer, Terminology) {
        let server = MockServer::start().await;
        let answers = Mock::given(matchers::method("POST")).respond_with(Knows(codes));
        answers.mount(&server).await;
        for (path, answer) in [
            ("/r4/ConceptMap", terminology::search_count(1)),
            ("/r4/NamingSystem", terminology::code_system_names(&[])),
        ] {
            let asked = Mock::given(matchers::path(path));
            asked.respond_with(answer).mount(&server).await;
        }
        let base = format!("{}/r4", server.uri()).parse().expect("a base URL");
        let config = Config::new(base, WireVersion::R4).with_timeout(Duration::from_secs(5));
        let client = ferrobridge_term::client::Client::new(config).expect("a client");
        (server, Terminology::new(client))
    }

    /// What the maps make of a report on the specimen `source` in OBR-15, or on `kind` in
    /// SPM-4, and the ways its type is known by.
    async fn read(terminology: &Terminology, (source, kind): (&str, &str)) -> (Value, Types) {
        let specimen = if kind.is_empty() {
            String::new()
        } else {
            format!("SPM|1|||{kind}|||||||P\r")
        };
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|M-1|P|2.5.1\r\
             PID|1||PAT-1^^^NORTHLAB^MR||Synthetic^Sam\r\
             OBR|1|PLACED-1|FILLED-1|PANEL^Synthetic panel^L|||20260925120000+0200||||||||{source}||||||||||F\r\
             OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F\r{specimen}"
        );
        let lexed = lex(&text, Charset::Ascii).expect("it lexes");
        let structure = structure_for(&lexed.message).expect("a structure");
        let parsed = group(lexed, structure, &Profile::BASE);
        let files = MediaTypes::default();
        let mapped = map(&parsed, Maps::corrected(), Some(terminology), &files);
        let mapped = mapped.await.expect("it maps");
        let mut tally = Tally::default();
        tally.about.carried = mapped.carried().to_vec();
        let mut bundle = mapped.into_bundle();
        let message = (parsed.message(), &tally);
        let named = name(&mut bundle, message, ("urn:of:the:sender", false));
        (bundle, named.types)
    }

    /// What the report of `read` says of its specimen, where the reports of `record` stand.
    fn said(store: &MemoryStore, (bundle, types): &(Value, Types), record: &ResultRecord) -> Frame {
        let stood = specimens_in(record, None);
        let reports = of_kind(bundle, "DiagnosticReport");
        let (_, _, report) = reports.first().expect("a report");
        let said = frame(store, (bundle, types, stood.as_slice()), report);
        assert!(!said.specimens.is_empty(), "it names its specimen");
        said
    }

    /// The record of an order whose one report is known by `frame`.
    fn holding(frame: Frame) -> ResultRecord {
        let report = Report {
            test: Digest::of(b"panel"),
            kind: String::from("DiagnosticReport"),
            id: String::from("one"),
            frame,
            version: None,
            sign: None,
            results: Vec::new(),
            withdrawn_by: BTreeSet::new(),
        };
        ResultRecord {
            reports: vec![report],
            ..ResultRecord::default()
        }
    }

    /// Whether the report of `comes` is the one that stands by `stood`, and whether its sender is
    /// told that what it adds is not stored.
    fn is_one(store: &MemoryStore, stood: &Frame, comes: &(Value, Types)) -> (bool, bool) {
        let record = holding(stood.clone());
        let said = said(store, comes, &record);
        let is_one = stood.takes(&said);
        (is_one, is_one && adds_to_a_type(store, &comes.1, &said))
    }

    // The maps write another type of one message where the terminology server knows the code in
    // HL7 table 0487 and where it does not, so each row runs over both, and over both fields.
    #[tokio::test]
    async fn a_specimen_that_says_more_or_less_is_the_same_one_through_the_maps() {
        let store = MemoryStore::default();
        let mut wrong = Vec::new();
        for codes in [&["BLD", "LIQ"][..], &[]] {
            let (_server, terms) = knowing(codes).await;
            for (stands, comes, same, is_told) in [
                ("BLD", "BLD&Whole blood", true, true),
                ("BLD", "BLD&Whole blood&L", true, true),
                ("BLD", "BLD&Whole blood&HL70487", true, true),
                (
                    "BLD^Whole blood^HL70070",
                    "BLD&Whole blood&HL70487",
                    true,
                    true,
                ),
                ("BLD&Whole blood", "BLD&Whole blood&HL70487", true, true),
                ("BLD&Whole blood&L", "BLD&Whole blood&HL70487", true, true),
                ("BLD&Whole blood", "BLD&Whole blood&L", true, false),
                ("BLD&Whole blood&HL70487", "BLD&Whole blood", true, true),
                ("BLD&Whole blood&HL70487", "BLD&Whole blood&L", true, true),
                ("BLD&&HL70487", "BLD&Whole blood", true, true),
                (
                    "BLD&Whole blood&HL70487",
                    "BLD&Whole blood&HL70487",
                    true,
                    false,
                ),
                ("WANG &Wangslijmvlies", "WANG&Wangslijmvlies", true, false),
                ("LIQ&Liquor", "LIQ&Ascites", false, false),
                ("LIQ&Liquor", "LIQ&Ascites&HL70487", false, false),
                ("WND&Swab", "THR&Swab", false, false),
                ("WND&Swab&HL70487", "THR&Swab", false, false),
                ("BLD&Whole blood", "UR&Urine", false, false),
                ("BLD&Whole blood&HL70487", "UR&Urine", false, false),
            ] {
                for is_of_the_order in [true, false] {
                    if !is_of_the_order && stands.contains('^') {
                        continue;
                    }
                    let (one, other) = (stands.replace('&', "^"), comes.replace('&', "^"));
                    let place = |source, kind| {
                        if is_of_the_order {
                            (source, "")
                        } else {
                            ("", kind)
                        }
                    };
                    let first = read(&terms, place(stands, one.as_str())).await;
                    let next = read(&terms, place(comes, other.as_str())).await;
                    let stood = said(&store, &first, &ResultRecord::default());
                    let found = is_one(&store, &stood, &next);
                    if found != (same, is_told) {
                        wrong.push((codes, stands, comes, is_of_the_order, found));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    // An earlier release knew a type in SPM-4 by what the maps wrote of it.
    #[tokio::test]
    async fn a_type_of_the_table_that_an_earlier_release_stored_is_found_without_a_word() {
        let store = MemoryStore::default();
        for codes in [&["BLD"][..], &[]] {
            let (_server, terms) = knowing(codes).await;
            let sent = read(&terms, ("", "BLD^Whole blood^HL70487")).await;
            let earlier = (sent.0.clone(), Types::new());
            let stood = said(&store, &earlier, &ResultRecord::default());
            assert_eq!((true, false), is_one(&store, &stood, &sent), "{codes:?}");
        }
    }
}
