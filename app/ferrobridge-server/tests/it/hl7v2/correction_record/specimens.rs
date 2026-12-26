// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a part of a report leaves as it stands: the specimens, the time and the
//! conclusion that hold for its other results too.

use std::error::Error;

use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, analytes};

/// The panel on the specimen `SPC-A`.
const ON_A: Oru<'static> = Oru {
    specimens: &["SPC-A"],
    ..PANEL
};

/// The correction of the potassium of [`ON_A`].
const CORRECTED_ON_A: Oru<'static> = Oru {
    specimens: &["SPC-A"],
    ..CORRECTED
};

/// A chloride that comes later under the number of the panel.
const LATE: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    results: &[(CHLORIDE, "101", "F")],
    ..ON_A
};

#[tokio::test]
async fn a_late_result_on_another_specimen_is_a_report_of_its_own() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let before = laboratory.frames().await?;
    let [(tests, time, _)] = before.as_slice() else {
        return Err(format!("one report: {before:?}").into());
    };
    laboratory
        .accepted(Oru {
            specimens: &["SPC-B"],
            ..LATE
        })
        .await?;
    assert_eq!(
        vec![
            (vec![CHLORIDE.to_owned()], time.clone(), vec!["SPC-B"]),
            (tests.clone(), time.clone(), vec!["SPC-A"]),
        ],
        laboratory.frames().await?,
        "each result on the specimen it was measured on"
    );
    Ok(())
}

#[tokio::test]
async fn a_late_result_of_another_time_leaves_the_time_of_the_others() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let before = laboratory.frames().await?;
    laboratory
        .accepted(Oru {
            collected: "13",
            ..LATE
        })
        .await?;
    let after = laboratory.frames().await?;
    assert_eq!(2, after.len(), "{after:?}");
    assert!(
        after.contains(before.first().ok_or("the panel")?),
        "the panel keeps its time: {after:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_late_result_that_names_no_time_joins_at_the_time_that_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let before = laboratory.frames().await?;
    let (_, time, _) = before.first().ok_or("the panel")?;
    laboratory
        .accepted(Oru {
            collected: "",
            specimens: &[],
            ..LATE
        })
        .await?;
    let tests = [POTASSIUM, SODIUM, CHLORIDE].map(str::to_owned).to_vec();
    assert_eq!(
        vec![(tests, time.clone(), vec!["SPC-A"])],
        laboratory.frames().await?
    );
    Ok(())
}

#[tokio::test]
async fn two_messages_that_state_no_time_are_about_one_report() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            collected: "",
            ..PANEL
        })
        .await?;
    laboratory
        .accepted(Oru {
            collected: "",
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        (
            String::from("2"),
            vec![
                analyte(POTASSIUM, 4.5, "Corrected"),
                analyte(SODIUM, 140.0, "Final"),
            ]
        ),
        laboratory.report().await?,
        "the time they came in makes no difference"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_that_names_one_of_two_specimens_keeps_both() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            specimens: &["SPC-A", "SPC-B"],
            ..PANEL
        })
        .await?;
    let before = laboratory.frames().await?;
    laboratory
        .accepted(Oru {
            specimens: &["SPC-B"],
            ..CORRECTED
        })
        .await?;
    assert_eq!(before, laboratory.frames().await?);
    let (version, results) = laboratory.report().await?;
    assert_eq!("2", version);
    assert!(
        results.contains(&analyte(POTASSIUM, 4.5, "Corrected")),
        "{results:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_full_correction_that_names_one_of_two_specimens_keeps_both() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            specimens: &["SPC-A", "SPC-B"],
            ..PANEL
        })
        .await?;
    let before = laboratory.frames().await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            ..CORRECTED_ON_A
        })
        .await?;
    assert_eq!(before, laboratory.frames().await?);
    let (_, results) = laboratory.report().await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        results
    );
    Ok(())
}

#[tokio::test]
async fn a_full_correction_without_its_specimen_leaves_the_one_that_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let before = laboratory.frames().await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            ..CORRECTED
        })
        .await?;
    assert_eq!(before, laboratory.frames().await?);
    let (_, results) = laboratory.report().await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        results
    );
    Ok(())
}

#[tokio::test]
async fn the_same_specimen_from_another_site_is_another_specimen() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let arm = Oru {
        site: "^Synthetic left arm",
        ..ON_A
    };
    laboratory.accepted(arm).await?;
    let before = (laboratory.report().await?, laboratory.frames().await?);
    laboratory
        .refused(
            Oru {
                site: "^Synthetic wound",
                ..CORRECTED_ON_A
            },
            "the old value still stands",
        )
        .await?;
    assert_eq!(
        before,
        (laboratory.report().await?, laboratory.frames().await?),
        "a correction in part changes nothing"
    );
    laboratory
        .accepted(Oru {
            site: "^Synthetic wound",
            ..LATE
        })
        .await?;
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let mut sites: Vec<(usize, bool, bool)> = rows
        .iter()
        .map(|row| {
            let text = row[0].to_string();
            Ok((
                analytes(&row[0])?.len(),
                text.contains("Synthetic left arm"),
                text.contains("Synthetic wound"),
            ))
        })
        .collect::<Result<_, Box<dyn Error>>>()?;
    sites.sort_unstable();
    assert_eq!(
        vec![(1, false, true), (2, true, false)],
        sites,
        "a late result is a report of its own, each with its own site"
    );
    Ok(())
}

#[tokio::test]
async fn what_a_part_adds_to_a_specimen_is_told_and_not_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let (code, ack) = laboratory
        .send(Oru {
            site: "^Synthetic left arm",
            ..CORRECTED_ON_A
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(
        ack.contains("keeps it as it is"),
        "the sender is told: {ack}"
    );
    let (_, results) = laboratory.report().await?;
    assert!(
        results.contains(&analyte(POTASSIUM, 4.5, "Corrected")),
        "{results:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_two_reports_in_one_is_shown_to_a_person() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    laboratory
        .accepted(Oru {
            specimens: &["SPC-B"],
            ..LATE
        })
        .await?;
    let before = laboratory.frames().await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(POTASSIUM, "4.5", "C"), (CHLORIDE, "102", "C")],
            ..CORRECTED_ON_A
        })
        .await?;
    assert_eq!("AE", code, "one of the two would be lost: {ack}");
    assert_eq!(before, laboratory.frames().await?);
    let values: Vec<f64> = laboratory
        .reports()
        .await?
        .into_iter()
        .flat_map(|(_, results)| results.into_iter().map(|(_, value, _)| value))
        .collect();
    assert!(
        !values.contains(&4.5) && !values.contains(&102.0),
        "{values:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_in_part_on_another_specimen_is_shown_to_a_person()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ON_A).await?;
    let before = (laboratory.report().await?, laboratory.frames().await?);
    laboratory
        .refused(
            Oru {
                specimens: &["SPC-B"],
                ..CORRECTED
            },
            "the old value still stands",
        )
        .await?;
    assert_eq!(
        before,
        (laboratory.report().await?, laboratory.frames().await?)
    );
    Ok(())
}
