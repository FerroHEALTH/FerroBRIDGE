// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the reference CDR holds after a document or a vaccination came again,
//! for patients who each have a record of their own. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs};
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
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
        let lane = super::lane();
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
        Ok(code)
    }

    /// Returns how many compositions the CDR holds in each EHR, the most first.
    async fn held(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
        let answered = reqwest::Client::new()
            .post(format!("{}/query/aql", self.cdr.base_url()))
            .json(&json!({ "q": query }))
            .send()
            .await?
            .error_for_status()?;
        let body: Value = answered.json().await?;
        let mut held = std::collections::BTreeMap::<String, u64>::new();
        for row in body["rows"].as_array().ok_or("rows")? {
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
