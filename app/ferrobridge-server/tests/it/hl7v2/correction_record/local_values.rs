// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `X^Name` and `X^Name^L` are one value (OBX-5) and one specimen type (SPM-4), so a
//! laboratory that begins to name its codes local ones changes no result, and nothing is
//! called stored that is held back (#3659). HL7 table 0396 names a local code `L`; the rest is
//! our own design.

use std::error::Error;

use super::partly::{FINAL, of};
use super::pending::{listed_as, listing};
use super::{Laboratory, POTASSIUM, SODIUM};
use crate::hl7v2::segments;

/// What the sender is told of a code without a coding system.
const WITHOUT_SYSTEM: &str = "this code names no coding system";

/// What the sender is told of a message that is stored in part.
const IN_PART: &str = "only a part of this message is stored";

/// What the sender is told of a message whose other final value is not stored.
const NOT_MADE: &str = "this change was not made; the old value still stands";

/// The message `control` of `minute` with the coded `value` of `status` beside the sodium, on
/// a specimen without a number that has the type `kind`.
fn coded(control: &str, minute: u8, (value, status): (&str, &str), kind: &str) -> String {
    let results = [(POTASSIUM, value, status), (SODIUM, "128", "F")];
    let message = of(control, minute, &results, "");
    let message = message.replacen("OBX|1|NM|", "OBX|1|CWE|", 1);
    let message = message.replacen(&format!("|{value}|mmol/L|"), &format!("|{value}||"), 1);
    if kind.is_empty() {
        message
    } else {
        format!("{message}SPM|1|||{kind}|||||||P\r")
    }
}

/// Returns `message` with each result in a group of its own (OBX-4), so that none can be about the
/// code beside it.
fn apart(message: &str) -> String {
    let mut message = message.to_owned();
    for (place, code) in [(1, POTASSIUM), (2, SODIUM)] {
        let test = format!("|{code}^Synthetic {code}^LN|");
        message = message.replacen(&format!("{test}|"), &format!("{test}{place}|"), 1);
    }
    message
}

/// How a message is sent: with its results in groups, or as it is.
type Way = fn(&str) -> String;

impl Laboratory {
    /// Sends `message`, which is accepted, and returns the answer.
    pub(super) async fn taken(&self, message: &str) -> Result<String, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        Ok(ack)
    }
}

#[tokio::test]
async fn a_code_with_and_without_l_is_one_value() -> Result<(), Box<dyn Error>> {
    // Most laboratories send no OBX-4. The sodium can then belong to the organism beside it, so
    // another organism holds back the whole message and no part of it.
    let ways: [(&str, Way, &str); 2] = [
        ("with OBX-4", apart, IN_PART),
        ("without OBX-4", str::to_owned, NOT_MADE),
    ];
    let pairs = [
        ["SA^S. aureus", "SA^S. aureus^L"],
        ["SA^S. aureus^L", "SA^S. aureus"],
    ];
    for ([first, next], (how, sent, held_back)) in pairs
        .into_iter()
        .flat_map(|pair| ways.map(|way| (pair, way)))
    {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory
            .taken(&sent(&coded("ORU-1", 10, (first, "F"), "")))
            .await?;
        let before = laboratory.report_versions().await?;
        let ack = laboratory
            .taken(&sent(&coded("ORU-2", 20, (next, "F"), "")))
            .await?;
        assert!(!ack.contains(IN_PART), "{how}, {first}, {next}: {ack}");
        assert_eq!(before, laboratory.report_versions().await?, "{how}, {next}");
        assert!(listed_as(&queue, FINAL).await?.is_empty(), "{how}, {next}");

        // Another organism is another value, however its code is named.
        for (control, other) in [("ORU-3", "EC^E. coli^L"), ("ORU-4", "EC^E. coli")] {
            let message = sent(&coded(control, 30, (other, "F"), ""));
            let ack = laboratory.serving.send(message.as_bytes()).await?;
            assert!(ack.contains(held_back), "{how}, {other}: {ack}");
            assert!(
                !listed_as(&queue, FINAL).await?.is_empty(),
                "{how}, {other}"
            );
            let held = laboratory.compositions().await?.concat();
            assert!(held.contains("S. aureus"), "{how}, {other}: {held}");
            assert!(!held.contains("E. coli"), "{how}, {other}: {held}");
        }
        laboratory
            .taken(&sent(&coded("ORU-5", 40, ("EC^E. coli^L", "C"), "")))
            .await?;
        let held = laboratory.compositions().await?.concat();
        assert!(held.contains("E. coli"), "a correction is made: {held}");
    }
    Ok(())
}

// The specimen has no number, so its type is what it is known by.
#[tokio::test]
async fn a_specimen_type_with_and_without_l_is_one_type() -> Result<(), Box<dyn Error>> {
    for kinds in [
        ["WANG^Wangslijmvlies", "WANG^Wangslijmvlies^L"],
        ["WANG^Wangslijmvlies^L", "WANG^Wangslijmvlies"],
        ["LIQ^Liquor", "LIQ^Liquor^L"],
        ["LIQ^Liquor^L", "LIQ^Liquor"],
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let value = ("SA^S. aureus", "F");
        for (control, minute, kind) in [
            ("ORU-1", 10, kinds[0]),
            ("ORU-2", 20, kinds[1]),
            ("ORU-3", 30, kinds[0]),
        ] {
            laboratory
                .taken(&coded(control, minute, value, kind))
                .await?;
            let reports = laboratory.report_versions().await?;
            assert_eq!(1, reports.len(), "{kind}: one report");
        }
    }
    Ok(())
}

/// `LIQ` is a code of HL7 table 0487, and `WND` and `THR` have one name.
#[tokio::test]
async fn another_name_or_another_code_is_another_specimen_type() -> Result<(), Box<dyn Error>> {
    for (first, next) in [
        ("LIQ^Liquor", "LIQ^Ascites"),
        ("WND^Swab", "THR^Swab"),
        ("WANG^Wangslijmvlies", "WANG^Tong"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let value = ("SA^S. aureus", "F");
        laboratory.taken(&coded("ORU-1", 10, value, first)).await?;
        laboratory.taken(&coded("ORU-2", 20, value, next)).await?;
        let reports = laboratory.compositions().await?;
        assert_eq!(2, reports.len(), "{first}, {next}: {reports:?}");
        for sent in [first, next] {
            let (code, name) = sent.split_once('^').ok_or("a code and a name")?;
            let holds = |report: &&String| {
                report.contains(&format!("\"{code}\"")) && report.contains(&format!("\"{name}\""))
            };
            assert_eq!(
                1,
                reports.iter().filter(holds).count(),
                "{sent}: {reports:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn another_spelling_of_a_specimen_type_is_one_type_and_another_word_is_not()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let value = ("SA^S. aureus", "F");
    for (control, minute, kind, reports) in [
        ("ORU-1", 10, "LIQ^Liquor", 1),
        ("ORU-2", 20, "LIQ^ liquor", 1),
        ("ORU-3", 30, "LIQ^Liquor ^L", 1),
        ("ORU-4", 40, "LIQ^Ascites", 2),
    ] {
        laboratory
            .taken(&coded(control, minute, value, kind))
            .await?;
        let versions = laboratory.report_versions().await?;
        assert_eq!(reports, versions.len(), "{kind}");
    }
    Ok(())
}

/// A sender that says more of a specimen type, as the warning asks, names the same specimen, and
/// one that says something else of it another one.
#[tokio::test]
async fn a_specimen_type_that_says_more_is_the_same_type() -> Result<(), Box<dyn Error>> {
    let mut wrong = Vec::new();
    for (stands, comes, expected) in [
        ("BLD", "BLD^Bloed^L", 1),
        ("BLD", "BLD^Bloed^HL70487", 1),
        ("BLD^Bloed", "BLD^Bloed^HL70487", 1),
        ("BLD^Bloed^HL70487", "BLD^Bloed", 1),
        ("BLD^Bloed^HL70487", "BLD^Bloed^L", 1),
        ("BLD^^HL70487", "BLD^Bloed", 1),
        // The terminology server of these cases knows `LIQ` in the table, and not `BLD`.
        ("LIQ^Liquor^HL70487", "LIQ^Liquor", 1),
        ("LIQ^Liquor^HL70487", "LIQ^Liquor^L", 1),
        ("BLD^Bloed^HL70487", "UR^Urine", 2),
        ("WANG^^99LAB", "WANG^Wangslijmvlies^99LAB", 1),
        ("WANG ^Wangslijmvlies", "WANG^Wangslijmvlies", 1),
        ("WANG ^Wangslijmvlies^99LAB", "WANG^Wangslijmvlies^99LAB", 1),
        ("WND ^Swab^99LAB", "THR ^Swab^99LAB", 2),
        ("LIQ^Liquor", "LIQ^Ascites^HL70487", 2),
        ("X^Liquor^99LAB", "X^Ascites^99OTHER", 2),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let value = ("SA^S. aureus", "F");
        laboratory.taken(&coded("ORU-1", 10, value, stands)).await?;
        for (control, minute) in [("ORU-2", 20), ("ORU-3", 30)] {
            laboratory
                .taken(&coded(control, minute, value, comes))
                .await?;
            let reports = laboratory.report_versions().await?.len();
            let listed = listed_as(&queue, FINAL).await?.len();
            if (reports, listed) != (expected, 0) {
                wrong.push((stands, comes, control, reports, listed));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

#[tokio::test]
async fn a_coded_value_that_is_held_back_is_never_called_stored() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let kind = "WANG^Wangslijmvlies";
    laboratory
        .taken(&apart(&coded("ORU-1", 10, ("NEG", "F"), kind)))
        .await?;
    let ack = laboratory
        .taken(&apart(&coded("ORU-2", 20, ("POS", "F"), kind)))
        .await?;
    assert!(ack.contains(IN_PART), "{ack}");
    let errors = segments(&ack, "ERR");
    let of_it = errors.iter().filter(|error| error.contains("OBX^1^"));
    assert_eq!(1, of_it.count(), "one thing is said of it: {ack}");
    let of_values = errors.iter().filter(|error| error.contains(WITHOUT_SYSTEM));
    let of_values: Vec<_> = of_values.collect();
    let [one] = of_values.as_slice() else {
        return Err(format!("the specimen type is told: {ack}").into());
    };
    assert!(one.contains("SPM^1^4") && !one.contains("OBX^"), "{one}");
    Ok(())
}

/// Without a sub-ID (OBX-4) the other results of the order can be about the code, as an
/// antibiogram is about its organism, so they are held back with it and nothing is left to store.
#[tokio::test]
async fn another_code_in_an_order_without_groups_holds_back_the_whole_order()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory
        .taken(&coded("ORU-1", 10, ("NEG", "F"), ""))
        .await?;
    let message = coded("ORU-2", 20, ("POS", "F"), "");
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AE|"), "{ack}");
    assert!(ack.contains("OBX^1^11"), "the value is named: {ack}");
    assert!(!ack.contains(IN_PART), "{ack}");
    let held = laboratory.compositions().await?.concat();
    assert!(
        held.contains("\"NEG\"") && !held.contains("\"POS\""),
        "{held}"
    );
    Ok(())
}
