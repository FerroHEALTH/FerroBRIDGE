// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report that v0.0.47 stored under the earlier version of the shipped template, read and
//! corrected by the present set in a real CDR (#3788). The set and the template of that release
//! are the ones its tag holds.
//!
//! Every message, person and number here is invented.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::{Facade, search};
use ferrobridge_server::terminology::Translator;
use http::{Request, StatusCode};
use serde_json::{Value, json};

use super::disputed::{disputed, open};
use super::files::{FIRST, file};
use super::pending::listing;
use super::{CHLORIDE, CORRECTED, Laboratory, PANEL, POTASSIUM};

/// The template of the shipped set, and the one releases up to 0.0.47 shipped.
const TEMPLATES: [&str; 2] = [
    "ferrobridge_laboratory_report.v1.1.0",
    "ferrobridge_laboratory_report.v1.0.0",
];

/// The mapping set v0.0.47 shipped.
const RELEASED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/fhirconnect/tests/fixtures/released/hl7v2-laboratory-v0.0.47"
);

/// The template v0.0.47 shipped.
const RELEASED_TEMPLATE: &str = include_str!(
    "../../../../../../crates/fhirconnect/tests/fixtures/released/hl7v2-laboratory-v0.0.47/ferrobridge_laboratory_report.opt"
);

/// The template each composition of the CDR stands under.
const UNDER: &str =
    "SELECT c/archetype_details/template_id/value FROM EHR e CONTAINS COMPOSITION c";

impl Laboratory {
    /// Stores [`PANEL`] with the mapping set and the template of v0.0.47, and returns a facade
    /// over them, the same CDR and the same identity map, with the terminology server it asks.
    pub(super) async fn of_an_earlier_release(
        &self,
    ) -> Result<(Arc<Facade>, wiremock::MockServer), Box<dyn Error>> {
        let base = self.cdr.base_url().to_owned();
        crate::facade_e2e::upload_published(&base, RELEASED_TEMPLATE).await?;
        let released = Path::new(RELEASED);
        let (names, term) = super::super::terminology_stub().await;
        let old = self.replica_of(released, &base).await?;
        let catalog = search::load(released, &old.programs())?;
        let old = old
            .with_translator(Translator::new(Some(term)))
            .with_search(catalog, search::Limits::default());
        let old = Arc::new(old);
        let (serving, _source) = Self::serve(Arc::clone(&old), None).await?;
        let ack = serving.send(PANEL.message().as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let [_, earlier] = TEMPLATES;
        let under = self.rows(UNDER).await?;
        assert_eq!(
            vec![json!([earlier])],
            under,
            "the report of the earlier release"
        );
        Ok((old, names))
    }
}

/// What `facade` answers to a GET of `path`.
async fn got(facade: &Arc<Facade>, path: &str) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::get(format!("/fhir/{path}")).body(Body::empty())?;
    crate::facade_e2e::call(crate::facade_e2e::app(facade), request).await
}

/// The `[type]/[id]` of every report and result a search of `facade` finds for the patient of
/// [`PANEL`], in order.
async fn found(facade: &Arc<Facade>) -> Result<Vec<String>, Box<dyn Error>> {
    let person = crate::support::pseudonym_of(crate::support::SOURCE_DOMAIN, PANEL.patient);
    let mut all = Vec::new();
    for kind in ["DiagnosticReport", "Observation"] {
        let (status, body) = got(facade, &format!("{kind}?patient=Patient/{person}")).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        for entry in body["entry"].as_array().into_iter().flatten() {
            let id = entry["resource"]["id"].as_str().ok_or("an id")?;
            all.push(format!("{kind}/{id}"));
        }
    }
    all.sort();
    Ok(all)
}

/// What `resource` says of the patient, and which version it is.
fn said(resource: &Value) -> [&Value; 6] {
    let [code, value] = ["code", "valueQuantity"].map(|name| &resource[name]);
    let [status, subject, taken] =
        ["status", "subject", "effectiveDateTime"].map(|name| &resource[name]);
    [
        code,
        value,
        status,
        subject,
        taken,
        &resource["meta"]["versionId"],
    ]
}

#[tokio::test]
async fn a_report_of_an_earlier_release_is_read_by_its_id() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (old, _names) = laboratory.of_an_earlier_release().await?;
    let stored = found(&old).await?;
    assert_eq!(
        3,
        stored.len(),
        "the report and its two results: {stored:?}"
    );

    let mut failed = Vec::new();
    for path in &stored {
        let (status, before) = got(&old, path).await?;
        assert_eq!(StatusCode::OK, status, "{before}");
        for path in [path.clone(), format!("{path}/_history/1")] {
            let (status, read) = got(&laboratory.facade, &path).await?;
            if status != StatusCode::OK || said(&read) != said(&before) {
                failed.push(format!("{path}: {status} {read}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(stored, found(&laboratory.facade).await?, "the same ids");
    Ok(())
}

#[tokio::test]
async fn a_report_of_an_earlier_release_is_read_after_its_correction() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (old, _names) = laboratory.of_an_earlier_release().await?;
    let stored = found(&old).await?;
    laboratory.accepted(CORRECTED).await?;
    let [present, _] = TEMPLATES;
    assert_eq!(vec![json!([present])], laboratory.rows(UNDER).await?);

    let mut failed = Vec::new();
    for path in &stored {
        for (path, version) in [
            (path.clone(), "2"),
            (format!("{path}/_history/1"), "1"),
            (format!("{path}/_history/2"), "2"),
        ] {
            let (status, read) = got(&laboratory.facade, &path).await?;
            if status != StatusCode::OK || read["meta"]["versionId"] != version {
                failed.push(format!("{path}: {status} {read}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(stored, found(&laboratory.facade).await?, "the same ids");
    Ok(())
}

#[tokio::test]
async fn a_correction_with_a_file_joins_a_report_of_an_earlier_release()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (_old, _names) = laboratory.of_an_earlier_release().await?;
    let message = format!(
        "{}{}\r",
        CORRECTED.message(),
        file("application^pdf^Base64", FIRST, "F")
    );
    laboratory.taken(&message).await?;
    let [present, _] = TEMPLATES;
    assert_eq!(vec![json!([present])], laboratory.rows(UNDER).await?);
    let pdf = vec![["application/pdf".to_owned(), FIRST.to_owned()]];
    assert_eq!(
        (String::from("2"), 3, pdf),
        laboratory.with_files().await?,
        "the corrected result, the one beside it and the file"
    );
    let stored = laboratory.compositions().await?.concat();
    for value in [r#""magnitude":4.5"#, r#""magnitude":140"#] {
        assert!(stored.contains(value), "{value}: {stored}");
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_report_of_an_earlier_release_shows_a_dispute() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let (_old, _names) = laboratory.of_an_earlier_release().await?;
    laboratory.accepted(CORRECTED).await?;
    let next = [(POTASSIUM, "3.9", "F"), (CHLORIDE, "101", "F")];
    laboratory.takes(("ORU-3", 30), &next).await?;
    assert_eq!(1, open(&queue).await?.len(), "a person decides");
    assert_eq!(disputed(1), laboratory.shows().await?);
    let [present, _] = TEMPLATES;
    let under = laboratory.rows(UNDER).await?;
    assert!(under.contains(&json!([present])), "{under:?}");
    Ok(())
}
