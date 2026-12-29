// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report that an earlier release stored under the earlier version of the shipped template,
//! read and corrected by the present one in a real CDR (#3788).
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

use super::{CORRECTED, Laboratory, MAPPING, PANEL, TEMPLATE};

/// The template of the shipped set, and the one releases up to 0.0.47 shipped.
const TEMPLATES: [&str; 2] = [
    "ferrobridge_laboratory_report.v1.1.0",
    "ferrobridge_laboratory_report.v1.0.0",
];

/// The template each composition of the CDR stands under.
const UNDER: &str =
    "SELECT c/archetype_details/template_id/value FROM EHR e CONTAINS COMPOSITION c";

impl Laboratory {
    /// Stores [`PANEL`] as an earlier release did and returns the facade of that release, over
    /// the same CDR and the same identity map, with the terminology server it asks.
    ///
    /// A record under v1.0.0 is the same under the present text with that id, which only adds a
    /// place.
    pub(super) async fn of_an_earlier_release(
        &self,
    ) -> Result<(Arc<Facade>, wiremock::MockServer), Box<dyn Error>> {
        let [present, earlier] = TEMPLATES;
        let template = TEMPLATE.replace(present, earlier);
        assert_ne!(TEMPLATE, template, "the template names its id");
        let base = self.cdr.base_url().to_owned();
        crate::facade_e2e::upload_published(&base, &template).await?;
        let mapping = tempfile::tempdir()?;
        for file in std::fs::read_dir(MAPPING)? {
            let file = file?;
            let text = std::fs::read_to_string(file.path())?.replace(present, earlier);
            std::fs::write(mapping.path().join(file.file_name()), text)?;
        }
        let (names, term) = super::super::terminology_stub().await;
        let old = self.replica_of(mapping.path(), &base).await?;
        let catalog = search::load(Path::new(mapping.path()), &old.programs())?;
        let old = old
            .with_translator(Translator::new(Some(term)))
            .with_search(catalog, search::Limits::default());
        let old = Arc::new(old);
        let (serving, _source) = Self::serve(Arc::clone(&old), None).await?;
        let ack = serving.send(PANEL.message().as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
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
            if status != StatusCode::OK || read != before {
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
