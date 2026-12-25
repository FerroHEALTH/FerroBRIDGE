// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Records under other versions of a shipped template, against the reference
//! CDR behind the `FERROBRIDGE_E2E` gate: a mapping over `v1.1.0` finds and
//! reads the ones under every `v1` (openEHR AM Identification §4.4.3).

use std::collections::BTreeSet;
use std::error::Error;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::cdr::template::TemplateForm;
use ferrobridge_server::cdr::template::UploadOutcome;
use ferrobridge_server::mappings::shipped;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::group_named;
use super::matches;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// The template the mapping is over, and the versions beside it.
const MAPPED: &str = "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0";
const OTHERS: [&str; 2] = [
    "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.0.0",
    "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.2.0",
];

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_record_under_another_minor_version_is_found_and_read() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
    let library = shipped::library(&[Shipped::named("annex-x").ok_or("the set is shipped")?])?;
    let TemplateForm::Adl2(text) = library.get(MAPPED).ok_or("it is shipped")?.form() else {
        return Err("the template is an ADL 2 one".into());
    };
    for version in OTHERS {
        let stored = client
            .upload_template(TemplateForm::Adl2(&text.replace(MAPPED, version)))
            .await?;
        assert!(
            matches!(stored, UploadOutcome::Stored),
            "{version}: {stored:?}"
        );
    }

    let group = group_named("EHDSCondition")?;
    let number = "SYN-VERSIONS";
    let mut resource = about(group.resource.clone(), number);
    resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    let (status, created) = call(
        app_over(&facade),
        Request::post("/fhir/Condition")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");

    // The same record as a site stored it under the other versions.
    let person = crate::support::pseudonym_of(PATIENT_SYSTEM, number);
    let http = reqwest::Client::new();
    let base = cdr.base_url().trim_end_matches('/').to_owned();
    let ehr: serde_json::Value = http
        .get(format!(
            "{base}/ehr?subject_id={person}&subject_namespace={}",
            crate::support::PSEUDONYM_DOMAIN
        ))
        .header("Accept", "application/json")
        .send()
        .await?
        .json()
        .await?;
    let ehr = EhrId::new(ehr["ehr_id"]["value"].as_str().ok_or("the EHR's id")?)?;
    let source = created["meta"]["source"].as_str().ok_or("the source")?;
    let version = source
        .rsplit_once("/composition/")
        .map(|(_, version)| version.to_owned())
        .ok_or("the composition's version")?;
    let mut composition: serde_json::Value = http
        .get(format!("{base}/ehr/{}/composition/{version}", ehr.as_str()))
        .header("Accept", "application/json")
        .send()
        .await?
        .json()
        .await?;
    for other in OTHERS {
        composition
            .as_object_mut()
            .ok_or("the composition is an object")?
            .remove("uid");
        composition["archetype_details"]["template_id"]["value"] = other.into();
        let stored = http
            .post(format!("{base}/ehr/{}/composition", ehr.as_str()))
            .header("Content-Type", "application/json")
            .body(composition.to_string())
            .send()
            .await?;
        let status = stored.status();
        assert!(
            status.is_success(),
            "{other}: {status} {}",
            stored.text().await?
        );
    }

    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Condition?patient=Patient/{person}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let ids: BTreeSet<String> = matches(&body)
        .into_iter()
        .filter_map(|found| found["resource"]["id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(3, ids.len(), "one record under each version: {body}");
    for id in ids {
        let (status, read) = call(
            app_over(&facade),
            Request::get(format!("/fhir/Condition/{id}")).body(Body::empty())?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(
            resource["code"]["coding"][0]["code"], read["code"]["coding"][0]["code"],
            "{read}"
        );
    }
    Ok(())
}
