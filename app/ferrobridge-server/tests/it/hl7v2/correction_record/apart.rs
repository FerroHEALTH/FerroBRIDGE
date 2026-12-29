// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What keeps two reports under one order number apart, and what a report that
//! comes again under a new message number changes. No specification governs how
//! a receiver finds a result again: our own design, and HL7 table 0085 lets a
//! correction alone change a final result.

use std::error::Error;

use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// The end of each result of a message, whose own time (OBX-14) is empty.
pub(super) const END: &str = "|||\r";

/// The end of each result with `fields` after OBX-14.
pub(super) fn ending(fields: &str) -> String {
    format!("|||{fields}\r")
}

/// The potassium of the panel alone.
pub(super) const POTASSIUM_ALONE: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "F")],
    ..PANEL
};

/// [`POTASSIUM_ALONE`] under another message number, ten minutes later.
const AGAIN: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    ..POTASSIUM_ALONE
};

impl Laboratory {
    /// Sends `oru` with the first of each pair of `edits` replaced by the
    /// second, and returns the code it is answered with and the answer.
    pub(super) async fn send_edited(
        &self,
        oru: Oru<'_>,
        edits: &[(&str, &str)],
    ) -> Result<(String, String), Box<dyn Error>> {
        let mut text = oru.message();
        for (from, to) in edits {
            assert!(text.contains(from), "the message holds {from}");
            text = text.replace(from, to);
        }
        let ack = self.serving.send(text.as_bytes()).await?;
        let msa = segments(&ack, "MSA");
        let code = msa
            .first()
            .and_then(|msa| msa.split('|').nth(1))
            .ok_or_else(|| format!("no answer: {ack}"))?;
        Ok((code.to_owned(), ack))
    }

    /// Sends `oru` with `edits`, which is accepted, and returns the answer.
    pub(super) async fn accepted_edited(
        &self,
        oru: Oru<'_>,
        edits: &[(&str, &str)],
    ) -> Result<String, Box<dyn Error>> {
        let (code, ack) = self.send_edited(oru, edits).await?;
        assert_eq!("AA", code, "{ack}");
        Ok(ack)
    }

    /// Returns each standing report, the one with the smallest value first.
    pub(super) async fn sorted(
        &self,
    ) -> Result<Vec<(String, Vec<super::Analyte>)>, Box<dyn Error>> {
        let mut found = self.reports().await?;
        found.sort_by(|(_, one), (_, other)| {
            let value = |results: &[super::Analyte]| results.first().map_or(0.0, |one| one.1);
            value(one).total_cmp(&value(other))
        });
        Ok(found)
    }
}

/// The edit that names `device` in OBX-18 of a message.
fn by(device: &str) -> String {
    ending(&format!("||||{device}"))
}

/// The report that holds the potassium `value` with `status` alone, at its
/// `version`.
pub(super) fn potassium(version: &str, value: f64, status: &str) -> (String, Vec<super::Analyte>) {
    (version.to_owned(), vec![analyte(POTASSIUM, value, status)])
}

#[tokio::test]
async fn one_order_number_of_two_senders_is_two_orders() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    let other = [("|LAB|NORTHLAB|", "|ADT|NORTHLAB|"), ("||5.4|", "||6.1|")];
    laboratory.accepted_edited(AGAIN, &other).await?;
    laboratory.accepted(CORRECTED).await?;
    assert_eq!(
        vec![
            potassium("2", 4.5, "Corrected"),
            potassium("1", 6.1, "Final")
        ],
        laboratory.sorted().await?,
        "the correction of one sender leaves the result of the other alone"
    );
    Ok(())
}

#[tokio::test]
async fn one_order_number_of_two_patients_is_corrected_in_the_right_record()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory
        .accepted(Oru {
            patient: "synthetic-subject-0002",
            results: &[(POTASSIUM, "6.1", "F")],
            ..AGAIN
        })
        .await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        vec![
            potassium("2", 4.5, "Corrected"),
            potassium("1", 6.1, "Final")
        ],
        laboratory.sorted().await?,
        "the record of the other patient is not touched"
    );
    Ok(())
}

#[tokio::test]
async fn two_devices_that_agree_are_two_results_and_a_correction_finds_its_own()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (oru, device) in [(POTASSIUM_ALONE, "DEV-1"), (AGAIN, "DEV-2")] {
        laboratory
            .accepted_edited(oru, &[(END, &by(device))])
            .await?;
    }
    let both = vec![potassium("1", 5.4, "Final"), potassium("1", 5.4, "Final")];
    assert_eq!(both, laboratory.sorted().await?);
    laboratory
        .refused(CORRECTED, "the order number names several results")
        .await?;
    assert_eq!(both, laboratory.sorted().await?, "nobody knows which one");
    let correction = Oru {
        control: "ORU-3",
        ..CORRECTED
    };
    laboratory
        .accepted_edited(correction, &[(END, &by("DEV-2"))])
        .await?;
    assert_eq!(
        vec![
            potassium("2", 4.5, "Corrected"),
            potassium("1", 5.4, "Final")
        ],
        laboratory.sorted().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_second_device_with_another_value_is_shown_to_a_person() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted_edited(POTASSIUM_ALONE, &[(END, &by("DEV-1"))])
        .await?;
    let (code, ack) = laboratory
        .send_edited(AGAIN, &[(END, &by("DEV-2")), ("||5.4|", "||9.1|")])
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert!(
        ack.contains("a second device gives another value for this result"),
        "{ack}"
    );
    assert_eq!(
        potassium("1", 5.4, "Final"),
        laboratory.report().await?,
        "two final values that contradict each other never stand side by side"
    );
    Ok(())
}

#[tokio::test]
async fn a_rerun_on_a_second_device_corrects_the_first() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted_edited(POTASSIUM_ALONE, &[(END, &by("DEV-1"))])
        .await?;
    laboratory
        .accepted_edited(CORRECTED, &[(END, &by("DEV-2"))])
        .await?;
    assert_eq!(potassium("2", 4.5, "Corrected"), laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_with_another_reference_range_is_refused() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let ranged = |range: &str| format!("|mmol/L|{range}||||F|");
    laboratory
        .accepted_edited(POTASSIUM_ALONE, &[("|mmol/L|||||F|", &ranged("3.5-5.1"))])
        .await?;
    let before = laboratory.report().await?;
    let (code, ack) = laboratory
        .send_edited(AGAIN, &[("|mmol/L|||||F|", &ranged("3.5-5.5"))])
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("the old result still stands"), "{ack}");
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_with_another_comment_is_refused() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            comment: "Synthetic haemolytic sample",
            ..POTASSIUM_ALONE
        })
        .await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            Oru {
                comment: "Synthetic checked sample",
                ..AGAIN
            },
            "the old result still stands",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn another_time_of_analysis_is_taken_in_as_a_new_version() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let analysed = |minute: &str| ending(&format!("|||||202609251{minute}00+0200"));
    laboratory
        .accepted_edited(PANEL, &[(END, &analysed("310"))])
        .await?;
    let again = Oru {
        control: "ORU-2",
        minute: 20,
        ..PANEL
    };
    laboratory
        .accepted_edited(again, &[(END, &analysed("315"))])
        .await?;
    let results = vec![
        analyte(POTASSIUM, 5.4, "Final"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!(
        (String::from("2"), results),
        laboratory.report().await?,
        "the version before keeps the first time"
    );
    Ok(())
}

#[tokio::test]
async fn what_the_mapping_stores_nowhere_is_told_to_the_sender() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    let before = laboratory.report().await?;
    // HL7 v2.5.1 §7.4.2.15: who produced the result, which the record has no place for.
    let observed = ending("|LAB-2^Synthetic producer^L");
    let ack = laboratory
        .accepted_edited(AGAIN, &[(END, &observed)])
        .await?;
    assert!(
        ack.contains("not stored from this one: OBX 1"),
        "the sender is told what is left out: {ack}"
    );
    assert_eq!(
        before,
        laboratory.report().await?,
        "a new version would say nothing new"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_that_comes_again_under_another_number_changes_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(
        Vec::<String>::new(),
        segments(&ack, "ERR"),
        "the record holds all of it: {ack}"
    );
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}
