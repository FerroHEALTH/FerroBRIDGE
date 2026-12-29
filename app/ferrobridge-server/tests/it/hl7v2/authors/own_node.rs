// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who observed a result that is no measurement: an organism with its antibiotics, and a text of
//! several lines (#3722).
//!
//! HL7 v2.5.1 §7.4.2.16 gives each OBX a responsible observer, whatever its value is. That the
//! node of the result holds them is our own design.

use std::error::Error;

use super::{DANA, EVA, OMAR, observers, request};
use crate::hl7v2::reports::answered;
use crate::hl7v2::segments;

/// An OBX of `kind` with the test `code`, its sub-ID and its value, observed by `observer`.
fn line(kind: &str, (code, id, value): (&str, &str, &str), observer: &str) -> String {
    format!(
        "OBX|1|{kind}|{code}^Synthetic {code}^LN|{id}|{value}||||||F|||20260925130000+0200||{observer}"
    )
}

/// Sends `results` and returns the answer and the name of each observer in the one report.
async fn named(results: &[String]) -> Result<(String, Vec<String>), Box<dyn Error>> {
    let mut orders = vec![request("FILLED-1", DANA)];
    orders.extend_from_slice(results);
    let (ack, reports) = answered(&orders).await?;
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one", reports.len()).into());
    };
    let names = observers(report)
        .iter()
        .filter_map(|one| Some(one["name"].as_str()?.to_owned()))
        .collect();
    Ok((ack, names))
}

#[tokio::test]
async fn each_organism_and_each_antibiotic_names_its_own_observer() -> Result<(), Box<dyn Error>> {
    let (ack, names) = named(&[
        line("ST", ("600-7", "1", "S. aureus"), OMAR),
        line("ST", ("185-9", "1", "S"), EVA),
        line("ST", ("600-7", "2", "E. coli"), EVA),
        line("ST", ("185-9", "2", "R"), OMAR),
    ])
    .await?;
    assert_eq!(
        vec![
            "Omar Observer",
            "Eva Observer",
            "Eva Observer",
            "Omar Observer"
        ],
        names,
        "{ack}"
    );
    let told = segments(&ack, "ERR");
    assert!(!told.iter().any(|error| error.contains("^16")), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_text_of_two_observers_keeps_both() -> Result<(), Box<dyn Error>> {
    let text = |words, observer| line("TX", ("8251-1", "", words), observer);
    let (ack, names) = named(&[
        text("The first line of one text", OMAR),
        text("The second line of one text", OMAR),
        text("The words of somebody else", EVA),
    ])
    .await?;
    assert!(
        names.contains(&String::from("Omar Observer")),
        "{names:?}: {ack}"
    );
    assert!(
        names.contains(&String::from("Eva Observer")),
        "{names:?}: {ack}"
    );
    Ok(())
}
