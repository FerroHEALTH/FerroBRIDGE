// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a withdrawal (OBX-11 `D` and `W`, HL7 table 0085, #3073) leaves for the
//! messages around it: those of the right patient, those that come late, and
//! those about the results that stay.

use std::error::Error;

use super::apart::{POTASSIUM_ALONE, potassium};
use super::withdrawn::DELETED;
use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM};

/// The patient the result is of, after it was sent for another one.
const RIGHT: &str = "synthetic-subject-0002";

/// The potassium that stands is wrong.
const WRONG: Oru<'static> = Oru {
    control: "ORU-WRONG",
    results: &[(POTASSIUM, "5.4", "W")],
    ..DELETED
};

#[tokio::test]
async fn a_result_sent_for_the_wrong_patient_first_stands_once_for_the_right_one()
-> Result<(), Box<dyn Error>> {
    let after = |status, results| Oru {
        control: "ORU-AFTER",
        minute: 30,
        status,
        patient: RIGHT,
        results,
        ..PANEL
    };
    for (first, then, status) in [
        (
            &[(POTASSIUM, "5.4", "F")],
            after("C", &[(POTASSIUM, "4.5", "C")]),
            "Corrected",
        ),
        (
            &[(POTASSIUM, "5.4", "P")],
            after("F", &[(POTASSIUM, "4.5", "F")]),
            "Final",
        ),
    ] {
        for turned in [false, true] {
            let Some(laboratory) = Laboratory::open().await? else {
                return Ok(());
            };
            laboratory.accepted(POTASSIUM_ALONE).await?;
            laboratory
                .accepted(Oru {
                    control: "ORU-RIGHT",
                    minute: 12,
                    patient: RIGHT,
                    results: first,
                    ..PANEL
                })
                .await?;
            let mut both = [WRONG, then];
            if turned {
                both.reverse();
            }
            for oru in both {
                laboratory.accepted(oru).await?;
            }
            assert_eq!(
                potassium("2", 4.5, status),
                laboratory.report().await?,
                "the old value stands for nobody, the withdrawal last: {turned}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_message_that_is_not_newer_than_the_withdrawal_brings_nothing_back()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let stamp = |minute: u8| format!("|2026092514{minute:02}00+0200||ORU");
    let made = |stamp: &str| format!("|{stamp}||ORU");
    for (order, (withdrawn, late)) in (1_u8..).zip([
        ("202609251420+0200", "202609251420+0200"),
        ("202609251420+0200", "20260925142030+0200"),
        ("202609251420+0200", "20260925"),
        ("20260925", "202609251450+0200"),
    ]) {
        let filler = format!("FILLED-{order}");
        let control = |name: &str| format!("ORU-{order}-{name}");
        let (first, wrong, again) = (control("1"), control("2"), control("3"));
        laboratory
            .accepted(Oru {
                control: &first,
                filler: &filler,
                ..POTASSIUM_ALONE
            })
            .await?;
        let wrong = Oru {
            control: &wrong,
            filler: &filler,
            ..WRONG
        };
        laboratory
            .accepted_edited(wrong, &[(&stamp(wrong.minute), &made(withdrawn))])
            .await?;
        assert!(laboratory.reports().await?.is_empty(), "{withdrawn}");
        let original = Oru {
            control: &again,
            filler: &filler,
            ..POTASSIUM_ALONE
        };
        let (code, ack) = laboratory
            .send_edited(original, &[(&stamp(original.minute), &made(late))])
            .await?;
        assert_eq!("AE", code, "{late} after {withdrawn}: {ack}");
        assert!(ack.contains("the laboratory took it back"), "{ack}");
        assert!(laboratory.reports().await?.is_empty(), "{late}");
    }
    laboratory
        .accepted(Oru {
            control: "ORU-NEW",
            minute: 21,
            results: &[(POTASSIUM, "4.5", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        potassium("1", 4.5, "Final"),
        laboratory.report().await?,
        "a result of a minute later is a new one"
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_without_a_value_beside_its_replacement_corrects() -> Result<(), Box<dyn Error>>
{
    let withdrawn = (POTASSIUM, "", "W");
    let right = (POTASSIUM, "4.5", "F");
    for results in [[withdrawn, right], [right, withdrawn]] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(POTASSIUM_ALONE).await?;
        laboratory
            .accepted(Oru {
                results: &results,
                ..WRONG
            })
            .await?;
        let (version, stands) = laboratory.report().await?;
        assert_eq!("2", version);
        let values: Vec<f64> = stands.iter().map(|(_, value, _)| *value).collect();
        assert_eq!(vec![4.5], values, "{results:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_before_its_original_says_that_the_original_will_stand()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .refused(
            WRONG,
            "comes after this message is stored as one that stands",
        )
        .await?;
    laboratory.accepted(POTASSIUM_ALONE).await?;
    assert_eq!(potassium("1", 5.4, "Final"), laboratory.report().await?);
    laboratory
        .accepted(Oru {
            control: "ORU-AGAIN",
            ..WRONG
        })
        .await?;
    assert!(
        laboratory.reports().await?.is_empty(),
        "sent again after the original it takes it back"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_a_result_was_taken_out_of_is_corrected() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    assert!(!laboratory.is_corrected().await?);
    laboratory
        .accepted(Oru {
            status: "F",
            ..DELETED
        })
        .await?;
    assert!(
        laboratory.is_corrected().await?,
        "the message says final, and a result is gone"
    );
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    assert!(laboratory.is_corrected().await?, "and it stays so");
    Ok(())
}
