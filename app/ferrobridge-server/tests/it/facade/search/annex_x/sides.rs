// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The side of a structured body site through a client's hands, against the
//! reference CDR behind the `FERROBRIDGE_E2E` gate: a diagnosis is read,
//! sent back and read again, and its side is there once (#3226). The CDR
//! checks each composition against the template.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::{Value, json};

use super::group_named;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// The archetype of a diagnosis.
const DIAGNOSIS: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// The archetype of a structured body site.
const SITE: &str = "openEHR-EHR-CLUSTER.anatomical_location.v1";

/// The release of it that CKM published and the template is built against.
const SITE_RELEASE: &str = "openEHR-EHR-CLUSTER.anatomical_location.v1.5.1";

/// An element at `node` named `name` holding `value`.
pub(super) fn element(node: &str, name: &str, value: &Value) -> Value {
    json!({
        "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node, "value": value
    })
}

/// The wrist on the side `(code, words)` names, its archetype named as `archetype`.
fn wrist(archetype: &str, (code, words): (&str, &str)) -> Value {
    let side = json!({
        "_type": "DV_CODED_TEXT", "value": words,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        }
    });
    json!({
        "_type": "CLUSTER", "name": { "_type": "DV_TEXT", "value": "Structured body site" },
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        },
        "items": [
            element("at0001", "Body site name", &json!({ "_type": "DV_TEXT", "value": "Wrist" })),
            element("at0002", "Laterality", &side)
        ]
    })
}

/// The first diagnosis in `node`.
fn diagnosis_in(node: &mut Value) -> Option<&mut Value> {
    // NOTE: an ADL 2 template's data names the archetype with its full version,
    // `<id>.v2.0.0`, which the major version `<id>.v2` identifies.
    if node["archetype_node_id"]
        .as_str()
        .and_then(|id| id.strip_prefix(DIAGNOSIS))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    {
        return Some(node);
    }
    match node {
        Value::Array(members) => members.iter_mut().find_map(diagnosis_in),
        Value::Object(members) => members.values_mut().find_map(diagnosis_in),
        _ => None,
    }
}

/// The record of one synthetic patient in the reference CDR.
struct Record {
    /// The facade a client talks to.
    facade: Arc<Facade>,
    /// The CDR's client and the patient's EHR below its base URL.
    http: reqwest::Client,
    ehr: String,
    /// The logical id of the diagnosis.
    id: String,
}

impl Record {
    /// Stores a diagnosis of the patient `number` through the facade.
    async fn of(
        cdr: &containers::Cdr,
        facade: &Arc<Facade>,
        number: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let group = group_named("EHDSCondition")?;
        let mut resource = about(group.resource.clone(), number);
        resource["meta"] = json!({ "profile": [group.profile] });
        let (status, created) = call(
            app_over(facade),
            Request::post("/fhir/Condition")
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::CREATED, status, "{created}");
        let http = reqwest::Client::new();
        let base = cdr.base_url().trim_end_matches('/');
        let person = crate::support::pseudonym_of(PATIENT_SYSTEM, number);
        let ehr: Value = http
            .get(format!(
                "{base}/ehr?subject_id={person}&subject_namespace={}",
                crate::support::PSEUDONYM_DOMAIN
            ))
            .header("Accept", "application/json")
            .send()
            .await?
            .json()
            .await?;
        let ehr = ehr["ehr_id"]["value"].as_str().ok_or("the EHR's id")?;
        Ok(Self {
            facade: Arc::clone(facade),
            http,
            ehr: format!("{base}/ehr/{ehr}"),
            id: created["id"].as_str().ok_or("an id")?.to_owned(),
        })
    }

    /// Reads the diagnosis as a client does.
    async fn read(&self) -> Result<Value, Box<dyn Error>> {
        let (status, read) = call(
            app_over(&self.facade),
            Request::get(format!("/fhir/Condition/{}", self.id)).body(Body::empty())?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        Ok(read)
    }

    /// Sends `condition` back as a client does.
    async fn send(&self, condition: &Value) -> Result<(), Box<dyn Error>> {
        let (status, body) = call(
            app_over(&self.facade),
            Request::put(format!("/fhir/Condition/{}", self.id))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(condition.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        Ok(())
    }

    /// Returns the version and the composition that `condition` was read from.
    async fn composition(&self, condition: &Value) -> Result<(String, Value), Box<dyn Error>> {
        let version = condition["meta"]["source"]
            .as_str()
            .and_then(|source| source.rsplit_once("/composition/"))
            .map(|(_, version)| version.to_owned())
            .ok_or("the composition's version")?;
        let held = self
            .http
            .get(format!("{}/composition/{version}", self.ehr))
            .header("Accept", "application/json")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok((version, held))
    }

    /// Adds the wrist on `side` to the diagnosis in the CDR, as the EHR a
    /// clinician works in does.
    async fn place(&self, side: (&str, &str)) -> Result<(), Box<dyn Error>> {
        let (version, mut held) = self.composition(&self.read().await?).await?;
        let diagnosis = diagnosis_in(&mut held).ok_or("the diagnosis")?;
        // One composition names its archetypes in one form.
        let archetype = if diagnosis["archetype_node_id"] == DIAGNOSIS {
            SITE
        } else {
            SITE_RELEASE
        };
        diagnosis["data"]["items"]
            .as_array_mut()
            .ok_or("the items")?
            .push(wrist(archetype, side));
        let container = version.split("::").next().ok_or("the container")?;
        let stored = self
            .http
            .put(format!("{}/composition/{container}", self.ehr))
            .header("Content-Type", "application/json")
            .header("If-Match", format!("\"{version}\""))
            .body(held.to_string())
            .send()
            .await?;
        let status = stored.status();
        assert!(status.is_success(), "{status}: {}", stored.text().await?);
        Ok(())
    }
}

#[tokio::test]
async fn a_side_that_is_read_and_sent_back_is_there_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    for (number, side) in [
        ("SYN-SIDE-1", ("at0003", "Left")),
        ("SYN-SIDE-2", ("at0004", "Right")),
        ("SYN-SIDE-3", ("at0083", "Right and left")),
    ] {
        let record = Record::of(&cdr, &facade, number).await?;
        record.place(side).await?;
        let told = json!([{ "text": format!("Wrist, {}", side.1) }]);
        let read = record.read().await?;
        assert_eq!(told, read["bodySite"], "{read}");

        record.send(&read).await?;
        let again = record.read().await?;
        assert_eq!(told, again["bodySite"], "once, and not twice: {again}");

        // A side the client corrects leaves nothing of the old one in the record.
        let mut corrected = again;
        corrected["bodySite"] = json!([{ "text": "Ankle, Left" }]);
        record.send(&corrected).await?;
        let last = record.read().await?;
        assert_eq!(
            json!([{ "text": "Ankle, Left" }]),
            last["bodySite"],
            "{last}"
        );
        let (_, held) = record.composition(&last).await?;
        assert!(
            !held.to_string().contains("Wrist"),
            "the record holds the corrected site alone"
        );
    }
    Ok(())
}
