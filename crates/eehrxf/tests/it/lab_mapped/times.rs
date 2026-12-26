// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received report that states no time, with a result that states one and
//! one that does not: the document is refused, since the record would give the
//! second the time of the first (#3336).

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::context::CallContext;

use super::{
    chemistry, committed, lab_document, mapping, reference, report, resource, result, settings,
    specimen,
};

/// The received document of a report without a time, whose two results state a
/// time where `timed` says so.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn text(timed: [bool; 2]) -> Result<String, Box<dyn Error>> {
    let (mut document, _, _) = lab_document("urn:uuid:5b0c3f7e-0000-4000-8000-00000000b036")?;
    let ids = ["synthetic-cholesterol", "synthetic-second"];
    let mut results = Vec::new();
    for (id, timed) in ids.into_iter().zip(timed) {
        let mut one = result();
        one["id"] = id.into();
        if !timed {
            one.as_object_mut()
                .ok_or("the result")?
                .remove("effectiveDateTime");
        }
        results.push(resource("Observation", &one)?);
    }
    results.push(resource("Specimen", &specimen())?);
    let mut urls = document.add(&results)?;
    urls.truncate(ids.len());
    document.with_section(chemistry(urls)?)?;
    let mut sent = report();
    let members = sent.as_object_mut().ok_or("the report")?;
    members.remove("effectiveDateTime");
    members.insert(
        "result".to_owned(),
        ids.iter()
            .map(|id| serde_json::json!({ "reference": format!("Observation/{id}") }))
            .collect(),
    );
    let Resource::DiagnosticReport(sent) = resource("DiagnosticReport", &sent)? else {
        return Err("the synthetic report is no DiagnosticReport".into());
    };
    document.with_report(*sent)?;
    Ok(serde_json::to_string(&document.into_bundle()?)?)
}

#[test]
fn a_result_without_a_time_refuses_the_document_in_either_place() -> Result<(), Box<dyn Error>> {
    for (timed, named) in [
        ([true, false], "DiagnosticReport.result[1]"),
        ([false, true], "DiagnosticReport.result[0]"),
    ] {
        let received = ReceivedDocument::read(&text(timed)?)?;
        let refused = mapping()?
            .to_openehr(&received, &settings())
            .err()
            .ok_or("the document is refused")?;
        let mut told = refused.to_string();
        let mut cause = refused.source();
        while let Some(error) = cause {
            told = format!("{told}: {error}");
            cause = error.source();
        }
        assert!(told.contains(named), "{told}");
    }
    Ok(())
}

/// `Composition.date` is the start of the record, and no time of a result
/// (#3346).
#[test]
fn a_document_without_any_time_reads_back_without_one() -> Result<(), Box<dyn Error>> {
    let received = ReceivedDocument::read(&text([false, false])?)?;
    let mapping = mapping()?;
    let stored = mapping.to_openehr(&received, &settings())?;
    let run = mapping.to_fhir_with(
        &committed(stored.composition())?,
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let written = serde_json::to_string(run.bundle())?;
    assert!(written.contains("2093-3"), "{written}");
    assert!(!written.contains("\"effective"), "{written}");
    Ok(())
}
