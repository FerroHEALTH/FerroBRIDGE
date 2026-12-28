// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results of a patient who was merged into another one. Both pseudonyms
//! are one person while the merge stands, so what changes a report changes it
//! in the record it stands in, whichever number the laboratory sends (`PIXm`
//! 3.1.0 §2:3.83.4.2.2.1). Once the merge is undone they are two again. No
//! specification governs where a result goes: our own design.

use std::error::Error;

use ferrobridge_server::cdr::Prefer;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::ehr::{Policy, status_of};

use super::{Analyte, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};
use crate::support::{PSEUDONYM_DOMAIN, SOURCE_DOMAIN, pseudonym_of};

/// The number that was merged.
pub(super) const OLD: &str = "synthetic-subject-0001";

/// The number of the survivor.
const NOW: &str = "synthetic-subject-0002";

/// An order of the survivor, stored before the merge.
pub(super) const OTHER: Oru<'static> = Oru {
    control: "ORU-OTHER",
    filler: "FILLED-2",
    patient: NOW,
    results: &[(SODIUM, "138", "F")],
    ..PANEL
};

/// [`PANEL`] as a preliminary report of its potassium.
const PRELIMINARY: Oru<'static> = Oru {
    status: "P",
    results: &[(POTASSIUM, "6.8", "P")],
    ..PANEL
};

/// The potassium of [`PANEL`] or [`PRELIMINARY`] sent again as final.
const FINAL: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    results: &[(POTASSIUM, "3.8", "F")],
    ..PANEL
};

/// The pseudonym of `number`.
fn pseudonym(number: &str) -> String {
    pseudonym_of(SOURCE_DOMAIN, number)
}

impl Laboratory {
    /// Merges the patient of [`OLD`] into that of [`NOW`] in the patient index
    /// until what this returns is dropped.
    pub(super) async fn merged(&self) -> crate::support::Merge {
        crate::support::merged(&self.answering.0, (NOW, OLD)).await
    }

    /// Returns each report in the record kept under the pseudonym of `number`,
    /// none when there is no record.
    pub(super) async fn record_of(
        &self,
        number: &str,
    ) -> Result<Vec<(String, Vec<Analyte>)>, Box<dyn Error>> {
        let person = PersonId::new(PSEUDONYM_DOMAIN, &pseudonym(number))?;
        let Some(ehr) = self.facade.store().ehr_of(&person).await? else {
            return Ok(Vec::new());
        };
        self.reports_where(&format!("WHERE e/ehr_id/value = '{}'", ehr.as_str()))
            .await
    }

    /// Makes the record of `number`, as somebody does in the CDR.
    async fn made_for(&self, number: &str) -> Result<(), Box<dyn Error>> {
        let person = PersonId::new(PSEUDONYM_DOMAIN, &pseudonym(number))?;
        let status = status_of(&person);
        self.facade
            .client()
            .create_ehr(Some(&status), Prefer::Minimal)
            .await?;
        Ok(())
    }
}

/// The one report of [`OLD`]'s record that holds the potassium `value` with
/// `status` alone, at `version`.
fn potassium(version: &str, value: f64, status: &str) -> Vec<(String, Vec<Analyte>)> {
    vec![(version.to_owned(), vec![analyte(POTASSIUM, value, status)])]
}

#[tokio::test]
async fn a_correction_under_either_number_changes_the_report_where_it_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(OTHER).await?;
    let own = laboratory.record_of(NOW).await?;
    let _merge = laboratory.merged().await;
    for (version, control, minute, patient, value) in [
        ("2", "ORU-2", 20, NOW, "3.8"),
        ("3", "ORU-3", 30, OLD, "3.9"),
    ] {
        laboratory
            .accepted(Oru {
                control,
                minute,
                patient,
                results: &[(POTASSIUM, value, "C")],
                ..CORRECTED
            })
            .await?;
        let whole = vec![
            analyte(POTASSIUM, value.parse()?, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ];
        assert_eq!(
            vec![(version.to_owned(), whole)],
            laboratory.record_of(OLD).await?,
            "{patient}"
        );
    }
    assert_eq!(own, laboratory.record_of(NOW).await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_takes_the_place_of_the_preliminary_one_in_the_old_record()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PRELIMINARY).await?;
    laboratory.accepted(OTHER).await?;
    let own = laboratory.record_of(NOW).await?;
    let _merge = laboratory.merged().await;
    let ended = Oru {
        patient: NOW,
        ..FINAL
    };
    laboratory.accepted(ended).await?;
    let stands = potassium("2", 3.8, "Final");
    assert_eq!(stands, laboratory.record_of(OLD).await?);

    // It is remembered: sent again under either number it changes nothing.
    for (control, patient) in [("ORU-3", OLD), ("ORU-4", NOW)] {
        laboratory
            .accepted(Oru {
                control,
                minute: 30,
                patient,
                ..FINAL
            })
            .await?;
        assert_eq!(stands, laboratory.record_of(OLD).await?, "{patient}");
    }
    assert_eq!(own, laboratory.record_of(NOW).await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_with_another_value_is_refused_after_a_merge_too()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(OTHER).await?;
    let before = laboratory.sorted().await?;
    let _merge = laboratory.merged().await;
    for (control, patient) in [("ORU-2", OLD), ("ORU-3", NOW)] {
        let changed = Oru {
            control,
            patient,
            ..FINAL
        };
        laboratory
            .refused(changed, "the old value still stands")
            .await?;
    }
    assert_eq!(before, laboratory.sorted().await?);
    Ok(())
}

#[tokio::test]
async fn a_new_result_after_a_merge_is_the_survivors_and_is_remembered()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OTHER).await?;
    laboratory.made_for(OLD).await?;
    let _merge = laboratory.merged().await;
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            patient: NOW,
            ..CORRECTED
        })
        .await?;
    let whole = vec![
        analyte(POTASSIUM, 4.5, "Corrected"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    let reports = laboratory.record_of(NOW).await?;
    assert_eq!(2, reports.len(), "{reports:?}");
    assert!(reports.contains(&(String::from("2"), whole)), "{reports:?}");
    assert_eq!(0, laboratory.record_of(OLD).await?.len());
    Ok(())
}

#[tokio::test]
async fn an_undone_merge_leaves_each_number_its_own_report() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PRELIMINARY).await?;
    laboratory.accepted(OTHER).await?;
    let own = laboratory.record_of(NOW).await?;
    let merge = laboratory.merged().await;
    laboratory
        .accepted(Oru {
            patient: NOW,
            ..FINAL
        })
        .await?;
    drop(merge);

    let corrected = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(POTASSIUM, "3.9", "C")],
        ..CORRECTED
    };
    // The report holds what came under both numbers, so its sender keeps the message (#3391).
    let stands = laboratory.record_of(OLD).await?;
    let of_other = Oru {
        patient: NOW,
        ..corrected
    };
    let tried = Box::pin(laboratory.tried(of_other)).await?;
    let refused = tried.refused.ok_or("the trial refuses it")?;
    let is_told = |text: &str| text.contains("separated again");
    assert!(
        refused.errors.iter().any(|error| is_told(&error.text)),
        "a trial says so too: {refused:?}"
    );
    let (code, ack) = laboratory.send(of_other).await?;
    assert_eq!("AR", code, "{ack}");
    assert!(is_told(&ack), "{ack}");
    assert_eq!(stands, laboratory.record_of(OLD).await?);
    laboratory
        .accepted(Oru {
            control: "ORU-4",
            ..corrected
        })
        .await?;
    assert_eq!(
        potassium("3", 3.9, "Corrected"),
        laboratory.record_of(OLD).await?
    );
    assert_eq!(own, laboratory.record_of(NOW).await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_third_patient_is_refused_while_a_merge_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    let _merge = laboratory.merged().await;
    let third = Oru {
        patient: "synthetic-subject-0003",
        ..CORRECTED
    };
    laboratory.refused(third, "another patient").await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_survivor_without_a_record_gets_one_with_the_first_new_result()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.record_of(OLD).await?;
    let _merge = laboratory.merged().await;
    laboratory
        .accepted(Oru {
            patient: OLD,
            ..OTHER
        })
        .await?;
    let new = vec![(String::from("1"), vec![analyte(SODIUM, 138.0, "Final")])];
    assert_eq!(new, laboratory.record_of(NOW).await?);
    assert_eq!(before, laboratory.record_of(OLD).await?);
    Ok(())
}

#[tokio::test]
async fn a_survivor_without_a_record_is_told_so_where_none_is_made() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_under(Policy::Existing).await? else {
        return Ok(());
    };
    laboratory.made_for(OLD).await?;
    laboratory.accepted(PANEL).await?;
    let _merge = laboratory.merged().await;
    let tried = laboratory.tried(OTHER).await?;
    assert!(tried.refused.is_some(), "a trial refuses it: {tried:?}");
    let (code, ack) = laboratory.send(OTHER).await?;
    assert_eq!("AR", code, "{ack}");
    assert!(
        ack.contains("was merged") && ack.contains("send the message again"),
        "{ack}"
    );
    assert!(!ack.contains("pseudonym-"), "{ack}");

    // What stands in the old record is still corrected there.
    laboratory
        .accepted(Oru {
            patient: NOW,
            ..CORRECTED
        })
        .await?;
    assert_eq!("2", laboratory.report().await?.0);

    laboratory.made_for(NOW).await?;
    laboratory.accepted(OTHER).await?;
    assert_eq!(1, laboratory.record_of(NOW).await?.len());
    Ok(())
}

#[tokio::test]
async fn one_message_that_changes_both_records_is_refused_and_a_repeat_is_not()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PRELIMINARY).await?;
    laboratory.accepted(OTHER).await?;
    let before = laboratory.sorted().await?;
    let _merge = laboratory.merged().await;
    // The second order of the message, that of the survivor's own report.
    let beside = |value: &str, status: &str| {
        format!(
            "|F\rOBR|2|PLACED-1|FILLED-2|PANEL^Synthetic panel^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||{status}\rOBX|1|NM|{SODIUM}^Synthetic {SODIUM}^LN||{value}|mmol/L|||||{status}|||\r"
        )
    };
    let end = "|F|||\r";
    let (code, ack) = laboratory
        .send_edited(FINAL, &[(end, &beside("139", "C"))])
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("two records"), "{ack}");
    assert_eq!(before, laboratory.sorted().await?);

    let again = Oru {
        control: "ORU-3",
        ..FINAL
    };
    let edit = [(end, &*beside("138", "F"))];
    laboratory.accepted_edited(again, &edit).await?;
    assert_eq!(
        potassium("2", 3.8, "Final"),
        laboratory.record_of(OLD).await?
    );
    assert_eq!(
        vec![(String::from("1"), vec![analyte(SODIUM, 138.0, "Final")])],
        laboratory.record_of(NOW).await?
    );
    Ok(())
}
