// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the reference CDR holds after a document or a vaccination came again,
//! for patients who each have a record of their own. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{FailureSummary, Lane, State};
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs};
use ferrobridge_server::failures;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_server::sources::Source;
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use ihe_atna::user::OnBehalfOf;
use serde_json::{Value, json};

use super::{
    DOCUMENTS, INFLUENZA, LETTER, PATIENT, PNEUMOCOCCAL, Set, VACCINATIONS, mdm, told, vxu,
};
use crate::hl7v2::Serving;

/// The patient the second record is of.
const OTHER: &str = "synthetic-subject-0002";

/// The face over a CDR of its own.
struct Record {
    /// The CDR, held so it keeps running.
    cdr: containers::Cdr,
    /// The identity source and the terminology server, held so they keep
    /// answering.
    _answering: (wiremock::MockServer, wiremock::MockServer),
    /// The face.
    serving: Serving,
    /// The source its messages are tried as.
    source: Arc<Source>,
}

impl Record {
    /// Starts the CDR with the template of `set` and the face over it, `None`
    /// without the harness.
    async fn open(set: Set) -> Result<Option<Self>, Box<dyn Error>> {
        Self::listing(set, None).await
    }

    /// Starts the same with the failures `queue`.
    async fn listing(set: Set, queue: Option<Arc<Queue>>) -> Result<Option<Self>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let cdr = containers::cdr().await?;
        crate::facade_e2e::upload_published(cdr.base_url(), set.template).await?;
        let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
        let mappings = programs::read_set(std::path::Path::new(set.mappings))?;
        let sets = std::slice::from_ref(&mappings);
        let templates = programs::fetch_templates(sets, &client, None).await?;
        let compiled = programs::compile_sets(sets, &templates)?;
        let (pix, subject) = crate::support::per_identifier(&[]).await;
        let (names, term) = crate::hl7v2::terminology_stub().await;
        let settings = Settings {
            base_url: String::from("http://ferrobridge.invalid/fhir"),
            ehr_policy: Policy::CreateOnFirstWrite,
            subject,
            system_id: String::from("ferrobridge.e2e"),
            language: String::from("en"),
            territory: String::from("GB"),
            ehr_status_system: None,
            custodian: crate::facade::custodian(),
        };
        let store = Arc::new(MemoryStore::default());
        let facade = Facade::new(compiled, store, client, settings);
        let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
        let mut lane = super::lane();
        lane.failures = queue;
        let source = crate::hl7v2::trial::source(&lane, true)?;
        let routes = lane.routes()?;
        let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
        let serving = Serving::start_routed(facade, wiring, None).await?;
        Ok(Some(Self {
            cdr,
            _answering: (pix, names),
            serving,
            source,
        }))
    }

    /// Sends `message`, once a trial said the same, and returns its code.
    async fn send(&self, message: &str) -> Result<String, Box<dyn Error>> {
        Ok(self.answered(message).await?.0)
    }

    /// Sends `message`, once a trial said the same, and returns its code and its
    /// `ERR` segments.
    async fn answered(&self, message: &str) -> Result<(String, Vec<String>), Box<dyn Error>> {
        let tried = self
            .serving
            .face
            .try_message(&self.source, message.as_bytes(), &OnBehalfOf::System)
            .await?;
        let (code, errors) = told(&self.serving.send(message.as_bytes()).await?)?;
        assert_eq!(
            code != "AA",
            tried.refused.is_some(),
            "{tried:?}: {errors:?}"
        );
        Ok((code, errors))
    }

    /// Returns the rows the CDR answers `query` with.
    async fn rows(&self, query: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let answered = reqwest::Client::new()
            .post(format!("{}/query/aql", self.cdr.base_url()))
            .json(&json!({ "q": query }))
            .send()
            .await?
            .error_for_status()?;
        let body: Value = answered.json().await?;
        Ok(body["rows"].as_array().ok_or("rows")?.clone())
    }

    /// Returns the one letter the CDR holds: its version, its status and its
    /// whole content.
    async fn letter(&self) -> Result<(String, Vec<String>, String), Box<dyn Error>> {
        let query = "SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c";
        let rows = self.rows(query).await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} letters, not one", rows.len()).into());
        };
        let items = &row[1]["context"]["other_context"]["items"];
        let statuses = items
            .as_array()
            .ok_or("the context has items")?
            .iter()
            .filter(|item| item["archetype_node_id"] == "at0005")
            .filter_map(|item| item["value"]["defining_code"]["code_string"].as_str())
            .map(str::to_owned)
            .collect();
        let version = row[0].as_str().ok_or("a version")?.to_owned();
        Ok((version, statuses, row[1].to_string()))
    }

    /// Corrects the vaccination that holds `from` by hand, so that it says `to`.
    async fn correct(&self, from: &str, to: &str) -> Result<(), Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c";
        let rows = self.rows(query).await?;
        let row = rows
            .iter()
            .find(|row| row[2].to_string().contains(from))
            .ok_or("the vaccination stands")?;
        let ehr = row[0].as_str().ok_or("an EHR")?;
        let version = row[1].as_str().ok_or("a version")?;
        let container = version.split("::").next().ok_or("a container")?;
        let mut composition: Value = serde_json::from_str(&row[2].to_string().replace(from, to))?;
        composition
            .as_object_mut()
            .ok_or("a composition")?
            .remove("uid");
        reqwest::Client::new()
            .put(format!(
                "{}/ehr/{ehr}/composition/{container}",
                self.cdr.base_url()
            ))
            .header("If-Match", format!("\"{version}\""))
            .json(&composition)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Returns how many compositions the CDR holds in each EHR, the most first.
    async fn held(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
        let mut held = std::collections::BTreeMap::<String, u64>::new();
        for row in self.rows(query).await? {
            let ehr = row[0].as_str().ok_or("an EHR")?;
            *held.entry(ehr.to_owned()).or_default() += 1;
        }
        let mut held: Vec<u64> = held.into_values().collect();
        held.sort_unstable_by(|one, other| other.cmp(one));
        Ok(held)
    }
}

#[tokio::test]
async fn one_document_number_of_two_patients_is_a_letter_of_each() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    let of_other = |control| letter(control).replace(PATIENT, OTHER);
    for message in [
        letter("M-1"),
        of_other("M-2"),
        letter("M-3"),
        of_other("M-4"),
    ] {
        assert_eq!("AA", record.send(&message).await?);
    }
    assert_eq!(vec![1, 1], record.held().await?);
    let changed = letter("M-5").replace("Seen today.", "Seen yesterday.");
    assert_eq!("AE", record.send(&changed).await?);
    assert_eq!(vec![1, 1], record.held().await?);
    record.serving.stop().await
}

#[tokio::test]
async fn one_order_number_of_two_patients_is_a_vaccination_of_each() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(VACCINATIONS).await? else {
        return Ok(());
    };
    for number in ["V-1", ""] {
        let list =
            |control: &str, doses: &[(&str, &[&str])]| vxu(&format!("{control}{number}"), doses);
        let one = (number, &[INFLUENZA][..]);
        let new = ("V-2", &[PNEUMOCOCCAL][..]);
        for message in [
            list("M-1", &[one]),
            list("M-2", &[one]).replace(PATIENT, OTHER),
            list("M-3", &[one]),
            list("M-4", &[one, new]),
            list("M-5", &[one]).replace(PATIENT, OTHER),
        ] {
            assert_eq!("AA", record.send(&message).await?);
        }
        assert_eq!(vec![2, 1], record.held().await?);
    }
    record.serving.stop().await
}

/// A letter that is sent when it is dictated and again when it is signed is one
/// letter with two versions.
#[tokio::test]
async fn a_signed_letter_is_the_next_version_of_the_dictated_one() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let signed_text = "OBX|1|TX|1^Findings^L||Seen today, no fever.||||||F";
    let draft = |control| mdm(control, ("DOC-0087", "", "DI"), &[LETTER]);
    let signed = |control| mdm(control, ("DOC-0087", "", "AU"), &[signed_text]);
    assert_eq!("AA", record.send(&draft("M-1")).await?);
    let (first, status, text) = record.letter().await?;
    assert_eq!(vec!["DI"], status);
    assert_eq!("AA", record.send(&signed("M-2")).await?);
    let (second, status, signed_as) = record.letter().await?;
    assert_eq!(vec!["AU"], status);
    assert_ne!(text, signed_as);
    let container = |version: &str| version.split("::").next().map(str::to_owned);
    assert_eq!(container(&first), container(&second), "one composition");
    assert!(first.ends_with("::1") && second.ends_with("::2"));
    // The draft arrives late, both come again, and other text needs a step forward.
    for (message, code) in [
        (draft("M-3"), "AA"),
        (signed("M-4"), "AA"),
        (mdm("M-5", ("DOC-0087", "", "AU"), &[LETTER]), "AE"),
        (signed("M-2"), "AA"),
    ] {
        assert_eq!(code, record.send(&message).await?, "{message}");
        assert_eq!(second, record.letter().await?.0, "{message}");
    }
    assert_eq!(
        "AA",
        record
            .send(&mdm("M-6", ("DOC-0087", "", "LA"), &[signed_text]))
            .await?
    );
    let (third, status, _) = record.letter().await?;
    assert_eq!(vec!["LA"], status);
    assert!(third.ends_with("::3"), "{third}");
    record.serving.stop().await
}

/// Returns what the failures `queue` lists.
async fn listed(queue: &Queue) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    Ok(queue.page(&filter).await?.failures)
}

/// A corrected vaccination stands in the queue once, however often the list
/// comes, until a person closes it or corrects the record.
#[tokio::test]
async fn a_corrected_vaccination_is_listed_until_a_person_settles_it() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(VACCINATIONS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let of_lot = |lot: &str| INFLUENZA.replace("LOT-1", lot);
    let list = |control: &str, lot: &str| {
        vxu(
            control,
            &[("V-1", &[&of_lot(lot)]), ("V-2", &[PNEUMOCOCCAL])],
        )
    };
    let quiet = (String::from("AA"), Vec::new());
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    assert_eq!(quiet, record.answered(&first).await?);
    for (tries, control) in [(1, "M-2"), (2, "M-3"), (3, "M-4")] {
        let (code, warnings) = record.answered(&list(control, "LOT-9")).await?;
        assert_eq!(("AA", 1), (code.as_str(), warnings.len()), "{warnings:?}");
        assert_eq!(vec![2], record.held().await?);
        let open = listed(&queue).await?;
        let [one] = open.as_slice() else {
            return Err(format!("{} failures, not one", open.len()).into());
        };
        assert_eq!(
            ("vaccination-number-reused", State::NeedsDecision, tries),
            (one.reason_code.as_str(), one.state, one.tries)
        );
    }
    // The person corrects the record.
    record.correct("LOT-1", "LOT-9").await?;
    assert_eq!(quiet, record.answered(&list("M-5", "LOT-9")).await?);
    assert_eq!(State::Resolved, listed(&queue).await?[0].state);
    // The next correction is one the person leaves as it is, and says so.
    let next = list("M-6", "LOT-7");
    assert_eq!(1, record.answered(&next).await?.1.len());
    let open = listed(&queue).await?;
    let open = open
        .iter()
        .find(|one| one.state == State::NeedsDecision)
        .ok_or("the next one is listed")?;
    let targets = queue.targets(&[open.id]).await?;
    let mut tx = queue.begin().await?;
    let decided = Decided {
        decision: Decision::Discard,
        by: String::from("operator-1"),
        reason: String::from("the record is right"),
    };
    failures::decided(&mut tx, (Lane::Hl7v2, &targets[0].record_key), &decided).await?;
    tx.commit().await?;
    assert_eq!(quiet, record.answered(&list("M-7", "LOT-7")).await?);
    assert_eq!(vec![2], record.held().await?);
    record.serving.stop().await
}

/// The queue names no patient but the one the message is about.
#[tokio::test]
async fn a_letter_under_the_number_of_another_patient_is_listed() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    assert_eq!("AA", record.send(&letter("M-1")).await?);
    let (code, warnings) = record
        .answered(&letter("M-2").replace(PATIENT, OTHER))
        .await?;
    assert_eq!("AA", code, "{warnings:?}");
    let [warning] = warnings.as_slice() else {
        return Err(format!("{} warnings, not one: {warnings:?}", warnings.len()).into());
    };
    assert!(warning.contains("TXA^1^12") && !warning.contains(PATIENT));
    assert_eq!(vec![1, 1], record.held().await?);
    let open = listed(&queue).await?;
    let reasons: Vec<&str> = open.iter().map(|one| one.reason_code.as_str()).collect();
    assert_eq!(vec!["document-number-of-another-patient"], reasons);
    assert!(!open[0].reason.contains(PATIENT));
    record.serving.stop().await
}
