// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A quote of the record that an application read in a note and sends back
//! (#3421): it is no comment of anybody, and what it quotes still stands.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::super::SUBJECT;
use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::caller::Caller;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::shared::Holds;
use super::shared::sent_over;
use super::shared::sent_preferring;
use super::shared::stored;
use super::unshown::end_in_words;
use super::unshown::hold;
use super::unshown::word;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::post_transaction;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;

/// What a person typed that reads as a quote and is none.
const TYPED: &str = "severity in the record: moderate, patient says severe";

/// Returns how many elements `code` below `value` hold the text `words`.
fn standing(value: &Value, code: &str, words: &str) -> usize {
    let own = usize::from(value["archetype_node_id"] == code && value["value"]["value"] == words);
    let below: usize = match value {
        Value::Object(members) => members
            .values()
            .map(|member| standing(member, code, words))
            .sum(),
        Value::Array(items) => items.iter().map(|item| standing(item, code, words)).sum(),
        _ => 0,
    };
    own + below
}

#[tokio::test]
async fn an_update_that_brings_a_quote_back_keeps_what_it_quotes_and_stores_no_comment()
-> Result<(), Box<dyn Error>> {
    for (group, holds, (code, words), (element, name)) in [
        (
            "EHDSAllergyIntolerance",
            Holds::Alone,
            ("at0063", "Refuted"),
            ("verificationStatus", "verificationStatus"),
        ),
        (
            "EHDSAllergyIntolerance",
            Holds::Alone,
            ("at0101", "Severe"),
            ("criticality", "criticality"),
        ),
        (
            "EHDSCondition",
            Holds::Alone,
            ("at0073", "Refuted"),
            ("verificationStatus", "diagnostic certainty"),
        ),
        (
            "EHDSCondition",
            Holds::Shared,
            ("at0073", "Refuted"),
            ("verificationStatus", "diagnostic certainty"),
        ),
    ] {
        let harness = annex_x().await?;
        let group = group_named(group)?;
        let mut stood = stored(&harness, &group, holds)?;
        word(&mut stood, code, words)?;
        let quote = format!("{name} in the record: {words}");
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            if let Some(members) = resource.as_object_mut() {
                members.remove(element);
            }
            resource["note"] = json!([
                { "text": quote },
                { "text": format!("A synthetic remark\n{quote}\n{TYPED}") }
            ]);
        })
        .await?;
        let committed = answered.committed().await?;
        let text = committed.to_string();
        assert_eq!(1, standing(&committed, code, words), "{name}: {text}");
        assert!(!text.contains(&quote), "{name} is no comment: {text}");
        assert!(text.contains("A synthetic remark"), "{name}: {text}");
        assert!(text.contains(TYPED), "{name}: {text}");
    }
    Ok(())
}

/// Returns `verificationStatus` with `code`.
pub(super) fn verification(code: &str) -> Value {
    json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": code
    }] })
}

/// Gives the element `code` below `value` the value `held`, and returns whether there
/// is one.
fn holding(value: &mut Value, code: &str, held: &Value) -> bool {
    if value["archetype_node_id"] == code {
        value["value"] = held.clone();
        return true;
    }
    match value {
        Value::Object(members) => members
            .values_mut()
            .any(|member| holding(member, code, held)),
        Value::Array(items) => items.iter_mut().any(|item| holding(item, code, held)),
        _ => false,
    }
}

/// A value of the record in words.
fn text(words: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": words })
}

/// Returns the composition of a problem with the diagnostic certainty `certainty`
/// (`at0073`) and the diagnostic status `status` (`at0004` of its qualifier).
fn problem(
    harness: &Harness,
    certainty: Option<&Value>,
    status: Option<&Value>,
) -> Result<Value, Box<dyn Error>> {
    let mut group = group_named("EHDSCondition")?;
    if status.is_some() {
        group.resource["verificationStatus"] = verification("refuted");
    }
    let mut stood = stored(harness, &group, Holds::Alone)?;
    if let Some(status) = status {
        assert!(holding(&mut stood, "at0004", status), "a status: {stood}");
    }
    if let Some(certainty) = certainty {
        word(&mut stood, "at0073", "Certain")?;
        assert!(holding(&mut stood, "at0073", certainty), "{stood}");
    }
    Ok(stood)
}

/// Returns the words of each element `code` below `value`.
fn words_of(value: &Value, code: &str) -> Vec<String> {
    let own = (value["archetype_node_id"] == code)
        .then(|| value["value"]["value"].as_str().map(str::to_owned));
    let below: Vec<String> = match value {
        Value::Object(members) => members
            .values()
            .flat_map(|member| words_of(member, code))
            .collect(),
        Value::Array(items) => items.iter().flat_map(|item| words_of(item, code)).collect(),
        _ => Vec::new(),
    };
    own.flatten().into_iter().chain(below).collect()
}

/// The two quotes of a problem in the notes of a resource.
fn notes(certainty: Option<&str>, status: Option<&str>) -> Value {
    let quote = |name: &str, words: Option<&str>| {
        words.map(|words| json!({ "text": format!("{name} in the record: {words}") }))
    };
    let certainty = quote("diagnostic certainty", certainty);
    let quotes = certainty
        .into_iter()
        .chain(quote("diagnostic status", status));
    Value::Array(quotes.collect())
}

#[tokio::test]
async fn another_verification_status_replaces_the_certainty_and_the_status_of_a_problem()
-> Result<(), Box<dyn Error>> {
    for ((certainty, status), sent, (now_certain, now_status)) in [
        (
            (None, Some("Ruled out")),
            "confirmed",
            (vec!["Confirmed"], vec![]),
        ),
        (
            (Some("Certain"), None),
            "refuted",
            (vec![], vec!["Refuted"]),
        ),
        (
            (Some("Certain"), Some("Ruled out")),
            "refuted",
            (vec![], vec!["Refuted"]),
        ),
    ] {
        let harness = annex_x().await?;
        let (held, stands) = (certainty.map(text), status.map(text));
        let stood = problem(&harness, held.as_ref(), stands.as_ref())?;
        let group = group_named("EHDSCondition")?;
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            resource["verificationStatus"] = verification(sent);
            resource["note"] = notes(certainty, status);
        })
        .await?;
        let content = &answered.committed().await?["content"];
        assert_eq!(
            now_certain,
            words_of(content, "at0073"),
            "{sent}: {content}"
        );
        assert_eq!(now_status, words_of(content, "at0004"), "{sent}: {content}");
        assert!(!content.to_string().contains("in the record"), "{content}");
    }
    Ok(())
}

#[tokio::test]
async fn a_problem_that_is_sent_back_as_it_was_read_keeps_its_certainty_and_its_status()
-> Result<(), Box<dyn Error>> {
    let coded = |code: &str, words: &str| {
        json!({
            "_type": "DV_CODED_TEXT",
            "value": words,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": code
            }
        })
    };
    for (certainty, status, given) in [
        (text("Certain"), coded("at0088", "Refuted"), "refuted"),
        (
            coded("at0074", "Suspected"),
            text("Under review"),
            "provisional",
        ),
    ] {
        let harness = annex_x().await?;
        let stood = problem(&harness, Some(&certainty), Some(&status))?;
        let words = |held: &Value| held["value"].as_str().map(str::to_owned);
        let (certain, stands) = (words(&certainty), words(&status));
        let group = group_named("EHDSCondition")?;
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            resource["verificationStatus"] = verification(given);
            resource["note"] = notes(certain.as_deref(), stands.as_deref());
        })
        .await?;
        let content = &answered.committed().await?["content"];
        assert_eq!(
            Vec::from_iter(certain),
            words_of(content, "at0073"),
            "{given}"
        );
        assert_eq!(
            Vec::from_iter(stands),
            words_of(content, "at0004"),
            "{given}"
        );
        assert!(!content.to_string().contains("in the record"), "{content}");
    }
    Ok(())
}

#[tokio::test]
async fn the_stage_of_a_problem_in_words_stays_until_another_clinical_status_is_stated()
-> Result<(), Box<dyn Error>> {
    for (sent, phase, active) in [
        (None, vec!["Settling"], false),
        (Some("inactive"), vec![], true),
    ] {
        let harness = annex_x().await?;
        let mut group = group_named("EHDSCondition")?;
        group.resource["clinicalStatus"] = clinical("resolved");
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        assert!(holding(&mut stood, "at0083", &text("Settling")), "{stood}");
        let group = group_named("EHDSCondition")?;
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            if let Some(code) = sent {
                resource["clinicalStatus"] = clinical(code);
            }
            resource["note"] = json!([{ "text": "resolution phase in the record: Settling" }]);
        })
        .await?;
        let content = &answered.committed().await?["content"];
        assert_eq!(phase, words_of(content, "at0083"), "{sent:?}: {content}");
        let states = words_of(content, "at0003").contains(&String::from("Inactive"));
        assert_eq!(active, states, "{sent:?}: {content}");
        assert!(!content.to_string().contains("in the record"), "{content}");
    }
    Ok(())
}

/// Sends the resource of `group` after `change` over `stood` in a transaction, and
/// returns the composition it commits.
async fn in_a_transaction(
    harness: Harness,
    stood: &Value,
    group: Group,
    change: impl FnOnce(&mut Value),
) -> Result<Value, Box<dyn Error>> {
    let (_, committed) = answered_in_a_transaction(harness, stood, group, change).await?;
    Ok(committed)
}

/// Sends the same, and returns the answer with the composition.
async fn answered_in_a_transaction(
    harness: Harness,
    stood: &Value,
    group: Group,
    change: impl FnOnce(&mut Value),
) -> Result<(Value, Value), Box<dyn Error>> {
    mount_ehr(&harness.cdr).await;
    mount_rows(&harness.cdr, &[entry_row(stood, group.archetype)?]).await;
    // The first stub that matches answers, and the echo knows nothing of what stood.
    mount_read(&harness.cdr, VERSION_ONE, stood).await;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let kind = group.resource_type;
    let search = group.searches.first().ok_or("a search")?;
    let (_, found) = get(&harness, &format!("{kind}?{search}")).await?;
    let first = matches(&found)
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str().map(str::to_owned));
    let id = first.ok_or("the search gives the resource")?;
    let mut resource = group.resource;
    if resource.get("meta").is_none() {
        resource["meta"] = json!({ "profile": [group.profile] });
    }
    change(&mut resource);
    resource["id"] = json!(id);
    let url = format!("{kind}/{id}");
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": format!("https://example.org/fhir/{url}"),
            "resource": resource,
            "request": { "method": "PUT", "url": url }
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the contribution was sent")?;
    Ok((body, sent["versions"][0]["data"].clone()))
}

#[tokio::test]
async fn an_update_in_a_transaction_that_brings_a_quote_back_is_as_one_alone()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSAllergyIntolerance")?;
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    word(&mut stood, "at0063", "Refuted")?;
    let quote = "verificationStatus in the record: Refuted";
    let committed = in_a_transaction(harness, &stood, group, |resource| {
        if let Some(members) = resource.as_object_mut() {
            members.remove("verificationStatus");
        }
        resource["note"] = json!([{ "text": format!("A synthetic remark\n{quote}") }]);
    })
    .await?;
    let held = committed.to_string();
    assert_eq!(1, standing(&committed, "at0063", "Refuted"), "{held}");
    assert!(!held.contains(quote), "it is no comment: {held}");
    assert!(held.contains("A synthetic remark"), "{held}");

    let harness = annex_x().await?;
    let stood = problem(&harness, Some(&text("Certain")), None)?;
    let group = group_named("EHDSCondition")?;
    let committed = in_a_transaction(harness, &stood, group, |resource| {
        resource["verificationStatus"] = verification("refuted");
        resource["note"] = notes(Some("Certain"), None);
    })
    .await?;
    let content = &committed["content"];
    assert!(words_of(content, "at0073").is_empty(), "{content}");
    assert_eq!(vec!["Refuted"], words_of(content, "at0004"), "{content}");
    Ok(())
}

/// The note is left out, or the line of it changed, and no status is stated: the record
/// goes on doubting the allergy (#3497). The changed line is what a person wrote. Words with
/// a line break come back as one quote.
#[tokio::test]
async fn a_status_in_words_stays_whatever_became_of_the_note_that_quotes_it()
-> Result<(), Box<dyn Error>> {
    let typed = "verificationStatus in the record: Unsure";
    let broken = "Refuted\nby a synthetic test";
    let quote = format!("verificationStatus in the record: {broken}");
    for (words, note, comment) in [
        ("Refuted", None, None),
        ("Refuted", Some(typed), Some(typed)),
        (broken, None, None),
        (broken, Some(quote.as_str()), None),
    ] {
        let harness = annex_x().await?;
        let group = group_named("EHDSAllergyIntolerance")?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        word(&mut stood, "at0063", words)?;
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            if let Some(members) = resource.as_object_mut() {
                members.remove("verificationStatus");
                members.remove("note");
            }
            if let Some(note) = note {
                resource["note"] = json!([{ "text": note }]);
            }
        })
        .await?;
        let content = &answered.committed().await?["content"];
        assert_eq!(1, standing(content, "at0063", words), "{note:?}: {content}");
        let said = content.to_string();
        assert_eq!(comment.is_some(), said.contains(typed), "{note:?}: {said}");
        let quotes = said.matches("in the record").count();
        assert_eq!(usize::from(comment.is_some()), quotes, "{note:?}: {said}");
    }
    Ok(())
}

#[tokio::test]
async fn a_create_keeps_every_line_of_its_notes() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let group = group_named("EHDSAllergyIntolerance")?;
    let line = "verificationStatus in the record: Refuted";
    let mut resource = group.resource;
    resource["meta"] = json!({ "profile": [group.profile] });
    resource["note"] = json!([{ "text": line }, { "text": TYPED }]);
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3421",
            "resource": resource,
            "request": { "method": "POST", "url": group.resource_type }
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the contribution was sent")?;
    for kept in [line, TYPED] {
        assert!(sent.to_string().contains(kept), "{kept}: {sent}");
    }
    Ok(())
}

/// The onset the record holds as `P5Y`, as a reader is given it (#3519).
const FIVE_YEARS: &str = "5 years in the record, which does not say whether this is the age at \
                          the onset or the time since the onset";

/// Returns the first element `code` below `value`.
fn held<'v>(value: &'v Value, code: &str) -> Option<&'v Value> {
    if value["archetype_node_id"] == code {
        return Some(value);
    }
    match value {
        Value::Object(members) => members.values().find_map(|member| held(member, code)),
        Value::Array(items) => items.iter().find_map(|item| held(item, code)),
        _ => None,
    }
}

/// Gives `resource` the onset `value` in `element`, and no other one.
fn with_onset(resource: &mut Value, element: &str, value: &str) {
    if let Some(members) = resource.as_object_mut() {
        members.retain(|name, _| !name.starts_with("onset"));
        members.insert(element.to_owned(), json!(value));
    }
}

#[tokio::test]
async fn an_onset_held_as_a_duration_stays_one_until_another_onset_is_stated()
-> Result<(), Box<dyn Error>> {
    for (element, sent, class, begins) in [
        ("onsetString", FIVE_YEARS, "DV_DURATION", "P5Y"),
        ("onsetString", "As a child", "DV_TEXT", "As a child"),
        (
            "onsetDateTime",
            "2019-03-01T08:00:00Z",
            "DV_DATE_TIME",
            "2019-03-01",
        ),
    ] {
        for is_transaction in [false, true] {
            let harness = annex_x().await?;
            let group = group_named("EHDSAllergyIntolerance")?;
            let mut stood = stored(&harness, &group, Holds::Alone)?;
            hold(
                &mut stood,
                "at0133",
                &json!({ "_type": "DV_DURATION", "value": "P5Y" }),
            )?;
            let change = |resource: &mut Value| {
                with_onset(resource, element, sent);
                resource["note"] = json!([{ "text": "A synthetic remark" }]);
            };
            let committed = if is_transaction {
                in_a_transaction(harness, &stood, group, change).await?
            } else {
                let answered = sent_over(Caller::Open, harness, stood, group, change).await?;
                answered.committed().await?
            };
            let content = &committed["content"];
            let onset = &held(content, "at0133").ok_or("the onset")?["value"];
            assert_eq!(class, onset["_type"], "{sent}, {is_transaction}: {onset}");
            assert!(
                (onset["value"].as_str()).is_some_and(|held| held.starts_with(begins)),
                "{sent}, {is_transaction}: {onset}"
            );
            assert!(
                content.to_string().contains("A synthetic remark"),
                "the update is made: {content}"
            );
        }
    }
    Ok(())
}

/// Returns `clinicalStatus` with `code`.
pub(super) fn clinical(code: &str) -> Value {
    json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
        "code": code
    }] })
}

/// A problem stands as Resolved, with a first episode and an occurrence in words and the
/// day it ended. Another status takes the first two out, and the answer names both. The day
/// and the occurrence are no part of a status, so they stay and are not named (#3520). A
/// program that shows no notes corrects something else, and all four stay (#3497). An illness
/// that is active again has not ended (R4 `con-4`), so `active` takes the day out by name.
#[tokio::test]
async fn the_answer_names_each_quoted_part_that_a_new_status_replaces() -> Result<(), Box<dyn Error>>
{
    let occurrence = json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": "at0071",
        "value": text("Twice before")
    });
    let quotes = [
        "resolution phase in the record: Resolved",
        "episodicity in the record: First episode",
        "occurrence in the record: Twice before",
        "date of resolution in the record: 2004-05-10",
    ];
    let both = || vec!["resolution phase", "episodicity"];
    let active = || vec!["resolution phase", "episodicity", "date of resolution"];
    for (sent, notes, replaced) in [
        (Some("active"), true, active()),
        (Some("active"), false, active()),
        (Some("relapse"), true, both()),
        (Some("relapse"), false, both()),
        (Some("inactive"), true, both()),
        // A program that shows no notes sends none back.
        (Some("inactive"), false, both()),
        (None, true, Vec::new()),
        (None, false, Vec::new()),
    ] {
        let harness = annex_x().await?;
        let group = group_named("EHDSCondition")?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        end_in_words(&mut stood, std::slice::from_ref(&occurrence))?;
        let over = (Caller::Open, harness, stood, group);
        let answered = sent_preferring("return=OperationOutcome", over, |resource| {
            if let Some(code) = sent {
                resource["clinicalStatus"] = clinical(code);
            }
            if notes {
                resource["note"] = json!([{ "text": quotes.join("\n") }]);
            }
        })
        .await?;
        let content = &answered.committed().await?["content"];
        let told: Vec<&Value> = answered.body()["issue"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|issue| issue.to_string().contains("this new value takes its place"))
            .collect();
        assert_eq!(
            replaced.len(),
            told.len(),
            "{sent:?}, {notes}: {}",
            answered.body()
        );
        for (about, issue) in replaced.iter().zip(&told) {
            assert!(
                told.iter().any(|issue| issue.to_string().contains(about)),
                "{about}: {told:?}"
            );
            assert_eq!("warning", issue["severity"], "{issue}");
            assert_eq!(
                "Condition.clinicalStatus", issue["expression"][0],
                "{issue}"
            );
            let said = issue.to_string();
            for value in ["First episode", "2004-05-10"] {
                assert!(!said.contains(value), "no value is told: {said}");
            }
        }
        let episodes = if sent.is_some() {
            Vec::new()
        } else {
            vec!["First episode"]
        };
        assert_eq!(episodes, words_of(content, "at0001"), "{sent:?}: {content}");
        if sent.is_none() {
            assert_eq!(vec!["Resolved"], words_of(content, "at0083"), "{content}");
        }
        assert_eq!(
            vec!["Twice before"],
            words_of(content, "at0071"),
            "{content}"
        );
        let ended = if sent == Some("active") {
            Vec::new()
        } else {
            vec!["2004-05-10"]
        };
        assert_eq!(ended, words_of(content, "at0030"), "{sent:?}: {content}");
    }
    Ok(())
}

/// The status a problem was read with says nothing new, so the words beside it stay.
#[tokio::test]
async fn a_status_sent_back_as_it_was_read_keeps_the_words_beside_it() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    let mut group = group_named("EHDSCondition")?;
    group.resource["clinicalStatus"] = clinical("active");
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    let qualifier = stood
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(Value::as_array_mut)
        .and_then(|items| items.iter_mut().find(|item| item["_type"] == "CLUSTER"))
        .and_then(|qualifier| qualifier["items"].as_array_mut())
        .ok_or("the status stands in the qualifier")?;
    qualifier.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": "at0001",
        "value": text("First episode")
    }));
    let group = group_named("EHDSCondition")?;
    let over = (Caller::Open, harness, stood, group);
    let answered = sent_preferring("return=OperationOutcome", over, |resource| {
        resource["clinicalStatus"] = clinical("active");
        resource["note"] = json!([{ "text": "episodicity in the record: First episode" }]);
    })
    .await?;
    let content = &answered.committed().await?["content"];
    assert_eq!(
        vec!["First episode"],
        words_of(content, "at0001"),
        "{content}"
    );
    let said = answered.body().to_string();
    assert!(!said.contains("takes its place"), "{said}");
    Ok(())
}

/// Returns the problem `stood` as a search gives it.
pub(super) async fn searched(stood: &Value) -> Result<Value, Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    mount_rows(&harness.cdr, &[entry_row(stood, group.archetype)?]).await;
    let search = format!("{}?patient={SUBJECT}", group.resource_type);
    let (_, found) = get(&harness, &search).await?;
    let first = matches(&found).first().ok_or("the problem")?["resource"].clone();
    Ok(first)
}

/// A cancer relapsed after a remission in 2004. No `abatementDateTime` goes beside a relapse
/// (R4 `con-4`), so a note quotes the day, and an update that leaves the note out keeps it
/// (#3554). The same holds beside an active problem, a recurrence (#3559) and a refuted
/// diagnosis. When the illness that is there now ends, the day of the earlier end goes, and the
/// answer names it. What is read afterwards says how the illness stands, and no past one.
#[tokio::test]
async fn a_day_that_no_status_goes_with_is_quoted_and_stays() -> Result<(), Box<dyn Error>> {
    let quotes = |read: &Value| {
        let notes = read["note"].to_string();
        let quote = "date of resolution in the record: 2004-05-10";
        notes.matches(quote).count()
    };
    for (stands, sent, stays) in [
        (Some("relapse"), Some("relapse"), true),
        (Some("active"), Some("active"), true),
        (Some("active"), Some("relapse"), true),
        (Some("relapse"), Some("active"), false),
        (Some("active"), Some("recurrence"), true),
        (Some("relapse"), Some("recurrence"), true),
        (Some("recurrence"), Some("recurrence"), true),
        (Some("recurrence"), Some("relapse"), true),
        (Some("recurrence"), Some("active"), false),
        (Some("recurrence"), Some("resolved"), false),
        (Some("relapse"), Some("resolved"), false),
        (None, None, true),
    ] {
        let stated = |resource: &mut Value, status: Option<&str>| {
            if let Some(code) = status {
                resource["clinicalStatus"] = clinical(code);
            } else {
                if let Some(members) = resource.as_object_mut() {
                    members.remove("clinicalStatus");
                }
                resource["verificationStatus"] = verification("refuted");
            }
        };
        let status = |code: Option<&str>| code.map_or_default(clinical);
        let harness = annex_x().await?;
        let mut group = group_named("EHDSCondition")?;
        stated(&mut group.resource, stands);
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        let day = json!({ "_type": "DV_DATE_TIME", "value": "2004-05-10" });
        hold(&mut stood, "at0030", &day)?;
        let read = searched(&stood).await?;
        assert_eq!(status(stands), read["clinicalStatus"], "{read}");
        assert!(read["abatementDateTime"].is_null(), "{stands:?}: {read}");
        assert_eq!(1, quotes(&read), "{stands:?}: {read}");

        let group = group_named("EHDSCondition")?;
        let over = (Caller::Open, harness, stood, group);
        let answered = sent_preferring("return=OperationOutcome", over, |resource| {
            stated(resource, sent);
            resource["note"] = json!([{ "text": "A synthetic remark" }]);
        })
        .await?;
        let committed = answered.committed().await?;
        let content = &committed["content"];
        let days = if stays { vec!["2004-05-10"] } else { vec![] };
        assert_eq!(
            days,
            words_of(content, "at0030"),
            "{stands:?}, {sent:?}: {content}"
        );
        let said = answered.body().to_string();
        let is_named = said.contains("date of resolution") && said.contains("takes its place");
        assert_eq!(!stays, is_named, "{stands:?}, {sent:?}: {said}");
        assert!(!said.contains("2004-05-10"), "no value is told: {said}");

        let read = searched(&committed).await?;
        assert_eq!(status(sent), read["clinicalStatus"], "{stands:?}: {read}");
        assert!(read["abatementDateTime"].is_null(), "{sent:?}: {read}");
        assert_eq!(usize::from(stays), quotes(&read), "{sent:?}: {read}");
    }
    Ok(())
}

/// FHIR R4 makes `recurrence` a child of `active`, so the record says both (#3559), also when a
/// program sends the two codes. A `relapse` is stored as the phase Relapsed alone.
#[tokio::test]
async fn a_recurrence_is_stored_as_active_beside_its_occurrence() -> Result<(), Box<dyn Error>> {
    for (sent, active, occurrence, phase, given) in [
        (
            vec!["recurrence"],
            vec!["Active"],
            vec!["Recurrence"],
            vec![],
            "recurrence",
        ),
        (
            vec!["active", "recurrence"],
            vec!["Active"],
            vec!["Recurrence"],
            vec![],
            "recurrence",
        ),
        (vec!["relapse"], vec![], vec![], vec!["Relapsed"], "relapse"),
    ] {
        let harness = annex_x().await?;
        let mut group = group_named("EHDSCondition")?;
        let codings: Vec<Value> = (sent.iter())
            .map(|code| clinical(code)["coding"][0].clone())
            .collect();
        group.resource["clinicalStatus"] = json!({ "coding": codings });
        let stood = stored(&harness, &group, Holds::Alone)?;
        let content = &stood["content"];
        assert_eq!(active, words_of(content, "at0003"), "{sent:?}: {content}");
        assert_eq!(
            occurrence,
            words_of(content, "at0071"),
            "{sent:?}: {content}"
        );
        assert_eq!(phase, words_of(content, "at0083"), "{sent:?}: {content}");
        let read = searched(&stood).await?;
        assert_eq!(clinical(given), read["clinicalStatus"], "{sent:?}: {read}");
    }
    Ok(())
}

/// The words "Relapsed" can say that the illness came back, and nobody reads them here. So when
/// it gets a status that ends it, the day of 2004 stays, and the answer says so and where
/// another day goes.
#[tokio::test]
async fn a_day_that_stays_beside_a_new_end_is_told() -> Result<(), Box<dyn Error>> {
    for (ended, day) in [(None, "2004-05-10"), (Some("2019-03-01"), "2019-03-01")] {
        let harness = annex_x().await?;
        let mut group = group_named("EHDSCondition")?;
        group.resource["clinicalStatus"] = clinical("resolved");
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        assert!(holding(&mut stood, "at0083", &text("Relapsed")), "{stood}");
        let earlier = json!({ "_type": "DV_DATE_TIME", "value": "2004-05-10" });
        hold(&mut stood, "at0030", &earlier)?;
        let group = group_named("EHDSCondition")?;
        let over = (Caller::Open, harness, stood, group);
        let answered = sent_preferring("return=OperationOutcome", over, |resource| {
            resource["clinicalStatus"] = clinical("resolved");
            if let Some(ended) = ended {
                resource["abatementDateTime"] = json!(ended);
            }
        })
        .await?;
        let committed = answered.committed().await?;
        let said = answered.body().to_string();
        let words = "send that day in abatementDateTime";
        assert_eq!(ended.is_none(), said.contains(words), "{ended:?}: {said}");
        assert!(!said.contains("2004-05-10"), "no value is told: {said}");
        let read = searched(&committed).await?;
        assert_eq!(clinical("resolved"), read["clinicalStatus"], "{read}");
        let abated = read["abatementDateTime"].as_str().unwrap_or_default();
        assert!(abated.starts_with(day), "{ended:?}: {read}");
    }
    Ok(())
}

/// A person changes the line that quotes the record, to change the record. The line is
/// stored as a comment and the value stays, so the answer says so (#3555). A line that
/// names nothing the record quotes says nothing of it.
#[tokio::test]
async fn a_changed_quote_is_answered_with_what_became_of_it() -> Result<(), Box<dyn Error>> {
    let changed = "verificationStatus in the record: Unsure";
    for (line, warned) in [(changed, true), (TYPED, false)] {
        for is_transaction in [false, true] {
            let harness = annex_x().await?;
            let group = group_named("EHDSAllergyIntolerance")?;
            let mut stood = stored(&harness, &group, Holds::Alone)?;
            word(&mut stood, "at0063", "Refuted")?;
            let change = |resource: &mut Value| {
                if let Some(members) = resource.as_object_mut() {
                    members.remove("verificationStatus");
                }
                resource["note"] = json!([{ "text": line }]);
            };
            let (body, committed) = if is_transaction {
                answered_in_a_transaction(harness, &stood, group, change).await?
            } else {
                let over = (Caller::Open, harness, stood, group);
                let answered = sent_preferring("return=OperationOutcome", over, change).await?;
                (answered.body().clone(), answered.committed().await?)
            };
            let content = &committed["content"];
            assert_eq!(1, standing(content, "at0063", "Refuted"), "{content}");
            assert!(content.to_string().contains(line), "{content}");
            let said = body.to_string();
            let place = "changes what it quotes of the record";
            assert_eq!(warned, said.contains(place), "{is_transaction}: {said}");
            for value in ["Unsure", "in the record: Refuted"] {
                assert!(!said.contains(value), "no words are told: {said}");
            }
        }
    }
    Ok(())
}

/// A program that does not know `clinicalStatus` corrects something else and leaves it out.
/// The relapse goes, as R4 replaces what is sent, so the day of the earlier end goes with it:
/// alone it would read as an illness of the past. The answer names both (#3554).
#[tokio::test]
async fn an_illness_whose_status_is_left_out_does_not_read_as_a_past_one()
-> Result<(), Box<dyn Error>> {
    let quote = "date of resolution in the record: 2004-05-10";
    for stands in ["relapse", "recurrence", "active"] {
        for notes in [false, true] {
            let harness = annex_x().await?;
            let mut group = group_named("EHDSCondition")?;
            group.resource["clinicalStatus"] = clinical(stands);
            let mut stood = stored(&harness, &group, Holds::Alone)?;
            let day = json!({ "_type": "DV_DATE_TIME", "value": "2004-05-10" });
            hold(&mut stood, "at0030", &day)?;
            let group = group_named("EHDSCondition")?;
            let over = (Caller::Open, harness, stood, group);
            let answered = sent_preferring("return=OperationOutcome", over, |resource| {
                if let Some(members) = resource.as_object_mut() {
                    members.remove("clinicalStatus");
                    members.remove("note");
                }
                if notes {
                    resource["note"] = json!([{ "text": quote }]);
                }
            })
            .await?;
            let said = answered.body().to_string();
            for about in ["date of resolution", "clinicalStatus"] {
                let words = format!("so the {about} is no longer in the record");
                assert!(said.contains(&words), "{stands}, {notes}: {said}");
            }
            assert!(!said.contains("2004-05-10"), "no value is told: {said}");

            let committed = answered.committed().await?;
            let read = searched(&committed).await?;
            assert!(
                read["clinicalStatus"].is_null(),
                "{stands}, {notes}: {read}"
            );
            assert!(
                read["abatementDateTime"].is_null(),
                "{stands}, {notes}: {read}"
            );
            assert!(!read.to_string().contains("2004-05-10"), "{read}");
        }
    }
    Ok(())
}
