// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a record says, a line for each result, visit, letter and vaccination,
//! read from the compositions the CDR gives back.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use base64::Engine as _;
use serde_json::Value;

use crate::operations::hl7v2_laboratory::nodes;

/// The archetype a file is stored in, that of a letter and that of a result.
const MEDIA_FILE: &str = "openEHR-EHR-CLUSTER.media_file.v1";

/// Returns the lines of `composition`.
pub(super) fn lines(composition: &Value) -> Vec<String> {
    let found = |id: &str| {
        let mut found = Vec::new();
        nodes(composition, id, &mut found);
        found
    };
    let results = found("openEHR-EHR-OBSERVATION.laboratory_test_result.v1");
    let given = found("openEHR-EHR-ACTION.medication.v1");
    let files = found(MEDIA_FILE);
    if !results.is_empty() {
        results.into_iter().flat_map(tested).collect()
    } else if !given.is_empty() {
        given.into_iter().map(vaccinated).collect()
    } else if !files.is_empty() {
        vec![letter(composition, &files)]
    } else if composition["archetype_node_id"] == "openEHR-EHR-COMPOSITION.encounter.v1" {
        vec![visit(composition)]
    } else {
        vec![format!("another entry: {}", composition["name"]["value"])]
    }
}

/// Returns the lines of one laboratory test.
fn tested(test: &Value) -> Vec<String> {
    let events = test["data"]["events"].as_array().into_iter().flatten();
    events
        .flat_map(|event| {
            let time = if event["name"]["value"] == "Time of measurement not stated" {
                String::from("time not stated")
            } else {
                moment(&event["time"]["value"])
            };
            let mut results = Vec::new();
            nodes(
                event,
                "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                &mut results,
            );
            results
                .into_iter()
                .map(move |result| format!("{time} {}", analyte(result)))
        })
        .collect()
}

/// Returns one result: its name, value, file, range, flag, status and comment.
fn analyte(result: &Value) -> String {
    let named = |id: &str, name: &str| -> Vec<String> {
        items(result)
            .filter(|item| item["archetype_node_id"] == id && item["name"]["value"] == name)
            .map(worded)
            .collect()
    };
    let mut line = vec![held(result, "at0024").join(", ")];
    line.extend(held(result, "at0001"));
    let files = items(result).filter(|item| item["archetype_node_id"] == MEDIA_FILE);
    line.extend(files.flat_map(|file| held(file, "at0001")));
    let ranges = named("at0003", "Reference range");
    line.extend(ranges.iter().map(|range| format!("({range})")));
    line.extend(
        items(result)
            .filter(|item| item["archetype_node_id"] == "at0004")
            .map(coded),
    );
    line.extend(held(result, "at0005"));
    let comments = named("at0003", "Comment");
    line.extend(comments.iter().map(|comment| format!("# {comment}")));
    line.join(" ")
}

/// Returns one visit: its times, place, kind, reason, death and people.
fn visit(composition: &Value) -> String {
    let context = &composition["context"];
    let end = &context["end_time"]["value"];
    let end = if end.is_null() {
        String::from("open")
    } else {
        moment(end)
    };
    let mut line = vec![format!(
        "{} to {end}",
        moment(&context["start_time"]["value"])
    )];
    line.extend(context["location"].as_str().map(str::to_owned));
    let mut kinds = Vec::new();
    nodes(composition, "at0002", &mut kinds);
    line.extend(kinds.into_iter().map(coded));
    let mut reasons = Vec::new();
    nodes(composition, "at0004", &mut reasons);
    line.extend(reasons.into_iter().map(worded));
    let mut deaths = Vec::new();
    nodes(composition, "at0092", &mut deaths);
    line.extend(deaths.into_iter().map(|at| format!("died {}", worded(at))));
    let people = context["participations"].as_array().into_iter().flatten();
    line.extend(people.map(|who| format!("by {}", person(&who["performer"]))));
    line.join(", ")
}

/// Returns one letter: its time, kind, writer, statuses and content.
fn letter(composition: &Value, files: &[&Value]) -> String {
    let of_files = |id: &str| -> Vec<String> {
        let mut found: Vec<String> = files.iter().flat_map(|file| held(file, id)).collect();
        found.dedup();
        found
    };
    let mut line = vec![format!(
        "{} {} by {}",
        moment(&composition["context"]["start_time"]["value"]),
        of_files("at0002").join(", "),
        person(&composition["composer"]),
    )];
    let mut statuses = Vec::new();
    nodes(
        &composition["context"]["other_context"],
        "at0005",
        &mut statuses,
    );
    let mut statuses: Vec<String> = statuses
        .into_iter()
        .filter(|status| status["value"]["defining_code"].is_object())
        .map(coded)
        .collect();
    statuses.sort();
    line.extend(statuses);
    format!("{}: {}", line.join(", "), of_files("at0001").join(" + "))
}

/// Returns one vaccination: its time, step, vaccine, dose, lot, expiry, route,
/// site and comment.
fn vaccinated(action: &Value) -> String {
    let of = |id: &str| -> Vec<String> {
        let mut found = Vec::new();
        nodes(&action["description"], id, &mut found);
        found.into_iter().map(worded).collect()
    };
    let mut vaccine = of("at0020");
    vaccine.extend(of("at0144"));
    vaccine.extend(of("at0178"));
    let mut line = vec![format!(
        "{} {}: {}",
        moment(&action["time"]["value"]),
        action["ism_transition"]["careflow_step"]["value"]
            .as_str()
            .unwrap_or("no step"),
        vaccine.join(" ")
    )];
    line.extend(of("at0150").iter().map(|lot| format!("lot {lot}")));
    line.extend(of("at0003").iter().map(|until| format!("until {until}")));
    line.extend(
        ["at0147", "at0141", "at0021", "at0024"]
            .into_iter()
            .flat_map(of),
    );
    line.join(", ")
}

/// Returns the items of a cluster.
fn items(cluster: &Value) -> impl Iterator<Item = &Value> {
    cluster["items"].as_array().into_iter().flatten()
}

/// Returns the values of the elements `id` that `cluster` itself holds.
fn held(cluster: &Value, id: &str) -> Vec<String> {
    items(cluster)
        .filter(|item| item["archetype_node_id"] == id)
        .map(worded)
        .collect()
}

/// Returns a time to the minute, as the record writes it.
fn moment(time: &Value) -> String {
    let time = time.as_str().unwrap_or("no time");
    time.chars().take(16).collect::<String>().replace('T', " ")
}

/// Returns the name of a person, without the title before it.
fn person(who: &Value) -> String {
    let name = who["name"].as_str().unwrap_or("nobody named");
    name.strip_prefix("dr. ").unwrap_or(name).to_owned()
}

/// Returns the code of a coded element, and the words of any other.
fn coded(element: &Value) -> String {
    element["value"]["defining_code"]["code_string"]
        .as_str()
        .map_or_else(|| worded(element), str::to_owned)
}

/// Returns the value of an element as a reader sees it.
fn worded(element: &Value) -> String {
    let value = &element["value"];
    let text = match value["_type"].as_str().unwrap_or_default() {
        "DV_QUANTITY" => {
            let unit = value["units"].as_str().unwrap_or("no unit");
            let number = format!(
                "{}{}",
                value["magnitude_status"].as_str().unwrap_or_default(),
                number(&value["magnitude"])
            );
            if unit == "1" {
                number
            } else {
                format!("{number} {unit}")
            }
        }
        "DV_COUNT" => number(&value["magnitude"]),
        "DV_PROPORTION" => format!(
            "{}{}:{}",
            value["magnitude_status"].as_str().unwrap_or_default(),
            number(&value["numerator"]),
            number(&value["denominator"])
        ),
        "DV_MULTIMEDIA" => file(value),
        "DV_DATE" | "DV_DATE_TIME" => moment(&value["value"]),
        "" => format!("no value ({})", element["null_flavour"]["value"]),
        _ => value["value"]
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned),
    };
    text.replace("\r\n", " / ").replace(['\r', '\n'], " / ")
}

/// Returns a number without the zeroes JSON adds to it.
fn number(number: &Value) -> String {
    number
        .as_f64()
        .map_or_else(|| number.to_string(), |number| number.to_string())
}

/// Returns the text of a plain text, and the type and the size of another file.
fn file(value: &Value) -> String {
    let kind = value["media_type"]["code_string"]
        .as_str()
        .unwrap_or("no type");
    let bytes = value["data"]
        .as_str()
        .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
        .unwrap_or_default();
    if kind == "text/plain" {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("{kind} of {} bytes", bytes.len())
    }
}
