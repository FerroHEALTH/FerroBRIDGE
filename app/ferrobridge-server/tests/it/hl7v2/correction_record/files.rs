// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report that comes as a file (OBX-2 `ED`) or as a text with an OBX for each line,
//! beside results of its order, in a real CDR.
//!
//! Every message, person, number and file here is invented.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::terminology::Translator;
use serde_json::json;

use super::pending::listing;
use super::statuses::told;
use super::{CORRECTED, Laboratory, MAPPING, Oru, PANEL, POTASSIUM, TEMPLATE};
use crate::operations::hl7v2_laboratory::{nodes, text};
use crate::operations::hl7v2_laboratory_out::answered;

/// `%PDF-1.7`, a line feed and `%%EOF`, in base64.
const FIRST: &str = "JVBERi0xLjcKJSVFT0Y=";

/// `%PDF-1.4`, a line feed and `%%EOF`, in base64.
const SECOND: &str = "JVBERi0xLjQKJSVFT0Y=";

/// The archetype a file is stored in.
const FILE: &str = "openEHR-EHR-CLUSTER.media_file.v1";

/// The archetype a result is stored in.
const RESULT: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// What the title of a file begins with that stood before a change of its report.
const EARLIER: &str = "FerroBRIDGE: from before a later change of this report. ";

/// What the sender is told of a result that changes while a file stands.
const STAYS: &str = "a file of an earlier message stands in this report";

/// What the sender is told of a file that is replaced alone.
const ALONE: &str = "this file takes the place of an earlier one";

/// The two results of [`PANEL`] in the message `control` of `minute`, with `more` after them.
fn with(control: &str, minute: u8, more: &[String]) -> String {
    let panel = Oru {
        control,
        minute,
        ..PANEL
    };
    let more = more.iter().map(|segment| format!("{segment}\r"));
    format!("{}{}", panel.message(), more.collect::<String>())
}

/// The third result: a file of the type and the encoding `written` with `data`.
fn file(written: &str, data: &str, status: &str) -> String {
    format!("OBX|3|ED|11502-2^Laboratory report^LN||^{written}^{data}||||||{status}")
}

impl Laboratory {
    /// Sends `message`, which is accepted, and returns the answer.
    async fn taken(&self, message: &str) -> Result<String, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        Ok(ack)
    }

    /// Returns the title of the one file of the one report: in the record, and as a client
    /// reads it in the report and in the result.
    async fn titles(&self) -> Result<[String; 3], Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} compositions, not one", rows.len()).into());
        };
        let mut files = Vec::new();
        nodes(&row[0], FILE, &mut files);
        let [file] = files.as_slice() else {
            return Err(format!("{} files, not one", files.len()).into());
        };
        let read = answered(&row[0])?;
        let title = |found: Option<&serde_json::Value>| {
            let title = found.and_then(|file| file["title"].as_str());
            title.map(str::to_owned).ok_or("a title")
        };
        let form = read.iter().find_map(|one| one.pointer("/presentedForm/0"));
        let mut extensions = read
            .iter()
            .filter(|one| one["resourceType"] == "Observation")
            .flat_map(|one| one["extension"].as_array().into_iter().flatten());
        let value = extensions.find_map(|one| one.get("valueAttachment"));
        Ok([
            text(file, "at0005", "/value/value")?.to_owned(),
            title(form)?,
            title(value)?,
        ])
    }

    /// Returns the version of the one report with the number of its results and the
    /// media type and the data of each of its files.
    async fn with_files(&self) -> Result<(String, usize, Vec<[String; 2]>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} compositions, not one", rows.len()).into());
        };
        let version = row[0].as_str().and_then(|uid| uid.rsplit("::").next());
        let (mut results, mut files) = (Vec::new(), Vec::new());
        nodes(&row[1], RESULT, &mut results);
        nodes(&row[1], FILE, &mut files);
        let mut held = Vec::new();
        for file in files {
            held.push([
                text(file, "at0001", "/value/media_type/code_string")?.to_owned(),
                text(file, "at0001", "/value/data")?.to_owned(),
            ]);
        }
        Ok((version.ok_or("a version")?.to_owned(), results.len(), held))
    }
}

#[tokio::test]
async fn a_file_is_stored_with_the_results_beside_it_and_once() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let message = with("ORU-1", 10, &[file("application^pdf^Base64", FIRST, "F")]);
    laboratory.taken(&message).await?;
    let pdf = |data: &str| vec![["application/pdf".to_owned(), data.to_owned()]];
    let stored = (String::from("1"), 3, pdf(FIRST));
    assert_eq!(stored, laboratory.with_files().await?);

    laboratory.taken(&message).await?;
    assert_eq!(stored, laboratory.with_files().await?, "the same message");

    let corrected = with("ORU-2", 20, &[file("application^pdf^Base64", SECOND, "C")]);
    laboratory.taken(&corrected).await?;
    assert_eq!(
        (String::from("2"), 3, pdf(SECOND)),
        laboratory.with_files().await?,
        "the new file in the place of the old one"
    );
    Ok(())
}

/// The potassium of [`PANEL`] alone, corrected or taken back by `status`.
fn changed(status: &'static str) -> String {
    let results: &[(&str, &str, &str)] = if status == "C" {
        &[(POTASSIUM, "4.5", "C")]
    } else {
        &[(POTASSIUM, "5.4", "D")]
    };
    Oru {
        results,
        ..CORRECTED
    }
    .message()
}

#[tokio::test]
async fn a_file_that_stays_while_a_result_changes_says_so() -> Result<(), Box<dyn Error>> {
    let pdf = |data: &str, status: &str| file("application^pdf^Base64", data, status);
    let with_the_same_file = format!("{}{}\r", changed("C"), pdf(FIRST, "F"));
    for (message, case) in [
        (changed("C"), "corrected alone"),
        (with_the_same_file, "corrected beside the same file"),
        (changed("D"), "taken back"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = with("ORU-1", 10, &[pdf(FIRST, "F")]);
        let ack = laboratory.taken(&first).await?;
        assert!(told(&ack, STAYS).is_err(), "{case}: {ack}");
        let title = "Laboratory report".to_owned();
        assert_eq!(
            [title.clone(), title.clone(), title.clone()],
            laboratory.titles().await?,
            "{case}"
        );

        let ack = laboratory.taken(&message).await?;
        let warned = told(&ack, STAYS)?;
        assert!(warned.contains("|W|"), "{case}: {warned}");
        assert!(warned.contains("OBX^1^5"), "{case}: {warned}");
        let marked = format!("{EARLIER}{title}");
        assert_eq!(
            [marked.clone(), marked.clone(), marked],
            laboratory.titles().await?,
            "{case}"
        );

        let new = Oru {
            control: "ORU-3",
            minute: 30,
            results: &[],
            ..PANEL
        };
        let new = format!("{}{}\r", new.message(), pdf(SECOND, "C"));
        laboratory.taken(&new).await?;
        assert_eq!(
            [title.clone(), title.clone(), title],
            laboratory.titles().await?,
            "{case}: the mark goes with the old file"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_file_replaced_alone_is_told_of_the_results_beside_it() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let pdf = |data: &str, status: &str| file("application^pdf^Base64", data, status);
    laboratory
        .taken(&with("ORU-1", 10, &[pdf(FIRST, "F")]))
        .await?;
    let alone = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[],
        ..PANEL
    };
    let ack = laboratory
        .taken(&format!("{}{}\r", alone.message(), pdf(SECOND, "C")))
        .await?;
    let warned = told(&ack, ALONE)?;
    assert!(warned.contains("|W|"), "{warned}");
    assert!(warned.contains("OBX^1^5"), "{warned}");
    let [title, _, _] = laboratory.titles().await?;
    assert_eq!("Laboratory report", title);

    // With the results sent again beside it, the sender says that they hold.
    let ack = laboratory
        .taken(&with("ORU-3", 30, &[pdf(FIRST, "C")]))
        .await?;
    assert!(told(&ack, ALONE).is_err(), "{ack}");
    Ok(())
}

#[tokio::test]
async fn two_texts_of_one_test_are_two_results_by_their_sub_id() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let line = |(place, (sub, words)): (usize, (&str, &str))| {
        format!("OBX|{place}|TX|22634-0^Pathology^LN|{sub}|{words}||||||F")
    };
    let lines: Vec<String> = (3..)
        .zip([
            ("1", "Macroscopy: 3 cm."),
            ("1", "Grey."),
            ("2", "Microscopy:"),
            ("2", "No malignancy."),
        ])
        .map(line)
        .collect();
    let ack = laboratory.taken(&with("ORU-1", 10, &lines)).await?;
    assert!(told(&ack, "lines of one text").is_err(), "{ack}");
    assert_eq!(
        (String::from("1"), 4, vec![]),
        laboratory.with_files().await?
    );
    let stored = laboratory.compositions().await?.concat();
    for words in [r"Macroscopy: 3 cm.\nGrey.", r"Microscopy:\nNo malignancy."] {
        assert!(stored.contains(words), "{words}: {stored}");
    }
    Ok(())
}

#[tokio::test]
async fn a_file_that_cannot_be_read_is_named_and_holds_back_no_result() -> Result<(), Box<dyn Error>>
{
    for (written, data, why) in [
        ("AP^PDF^Base64", FIRST, "media_types"),
        ("application^pdf^Zip", FIRST, "ED.4"),
        ("application^pdf^Base64", "not base64!", "ED.5"),
        ("text^html^A", "<p>Potassium&nbsp;5.4</p>", "not escaped"),
    ] {
        let Some((laboratory, _queue, _state)) = listing().await? else {
            return Ok(());
        };
        let message = with("ORU-1", 10, &[file(written, data, "F")]);
        let ack = laboratory.taken(&message).await?;
        let warned = told(&ack, why)?;
        assert!(warned.contains("OBX^3^5"), "{warned}");
        assert!(!ack.contains(data), "the answer holds no part of a file");
        let (_, _, files) = laboratory.with_files().await?;
        assert!(files.is_empty(), "{files:?}");
        let stored = laboratory.compositions().await?.concat();
        for value in [r#""magnitude":5.4"#, r#""magnitude":140"#] {
            assert!(stored.contains(value), "{value}: {stored}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_text_with_an_obx_for_each_line_is_one_result_to_correct_and_to_take_back()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let lines = |words: &[&str], status: &str| -> Vec<String> {
        let line = |(place, words): (usize, &&str)| {
            format!("OBX|{place}|TX|30746-2^Report^LN||{words}||||||{status}")
        };
        (3..).zip(words).map(line).collect()
    };
    let words = ["Heart not enlarged.", "", "No infiltrate."];
    laboratory
        .taken(&with("ORU-1", 10, &lines(&words, "F")))
        .await?;
    assert_eq!(
        (String::from("1"), 3, vec![]),
        laboratory.with_files().await?
    );
    let written = || async {
        let rows = laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        Ok::<_, Box<dyn Error>>(serde_json::to_string(&rows)?)
    };
    let stored = written().await?;
    assert!(
        stored.contains(r"Heart not enlarged.\n\nNo infiltrate."),
        "{stored}"
    );

    let words = ["Heart enlarged.", "No infiltrate."];
    laboratory
        .taken(&with("ORU-2", 20, &lines(&words, "C")))
        .await?;
    assert_eq!(
        (String::from("2"), 3, vec![]),
        laboratory.with_files().await?
    );
    let stored = written().await?;
    assert!(
        stored.contains(r"Heart enlarged.\nNo infiltrate."),
        "{stored}"
    );
    assert!(!stored.contains("not enlarged"), "{stored}");

    laboratory
        .taken(&with("ORU-3", 30, &lines(&words, "D")))
        .await?;
    assert_eq!(
        (String::from("3"), 2, vec![]),
        laboratory.with_files().await?,
        "the whole text is taken back, and the two results beside it stand"
    );
    Ok(())
}

/// The template of the shipped set, and the one releases up to 0.0.47 shipped.
const TEMPLATES: [&str; 2] = [
    "ferrobridge_laboratory_report.v1.1.0",
    "ferrobridge_laboratory_report.v1.0.0",
];

// A record under v1.0.0 is the same under the present text with that id, which only adds a place.
#[tokio::test]
async fn a_file_joins_the_report_an_earlier_release_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let [present, earlier] = TEMPLATES;
    let template = TEMPLATE.replace(present, earlier);
    assert_ne!(TEMPLATE, template, "the template names its id");
    let base = laboratory.cdr.base_url().to_owned();
    crate::facade_e2e::upload_published(&base, &template).await?;
    let mapping = tempfile::tempdir()?;
    for file in std::fs::read_dir(MAPPING)? {
        let file = file?;
        let text = std::fs::read_to_string(file.path())?.replace(present, earlier);
        std::fs::write(mapping.path().join(file.file_name()), text)?;
    }
    let (_names, term) = super::super::terminology_stub().await;
    let old = laboratory.replica_of(mapping.path(), &base).await?;
    let old = Arc::new(old.with_translator(Translator::new(Some(term))));
    let (serving, _source) = Laboratory::serve(old, None).await?;
    let ack = serving.send(PANEL.message().as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let under = || {
        laboratory
            .rows("SELECT c/archetype_details/template_id/value FROM EHR e CONTAINS COMPOSITION c")
    };
    assert_eq!(vec![json!([earlier])], under().await?);

    let message = with("ORU-2", 20, &[file("application^pdf^Base64", FIRST, "F")]);
    laboratory.taken(&message).await?;
    let pdf = vec![["application/pdf".to_owned(), FIRST.to_owned()]];
    assert_eq!(
        (String::from("2"), 3, pdf),
        laboratory.with_files().await?,
        "the next version of the one report, with its two results and the file"
    );
    assert_eq!(vec![json!([present])], under().await?);
    Ok(())
}
