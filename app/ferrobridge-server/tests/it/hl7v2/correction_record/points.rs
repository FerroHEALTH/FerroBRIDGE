// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that names the time of its order alone (OBR-7) and not that of the
//! result (OBX-14), when results of its test stand at several times (#3073).

use std::error::Error;

use super::times::{CURVE, GLUCOSE, point};
use super::{Laboratory, Oru, PANEL};

/// The points of eight and nine o'clock, each with a time of its own, under the
/// time of the first.
const TWO_POINTS: Oru<'static> = Oru {
    results: &[(GLUCOSE, "5.1", "F"), (GLUCOSE, "9.8", "F")],
    measured: &["08", "09"],
    ..CURVE
};

/// A message about the glucose of nine o'clock that names the time of the order
/// alone, which is eight o'clock.
const UNTIMED: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    measured: &[],
    ..CURVE
};

#[tokio::test]
async fn the_time_of_the_order_names_no_point_of_a_curve() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(TWO_POINTS).await?;
    let before = laboratory.curve().await?;
    for one in [
        (GLUCOSE, "9.8", "W"),
        (GLUCOSE, "", "D"),
        (GLUCOSE, "8.9", "C"),
    ] {
        let results = &[one];
        laboratory
            .refused(Oru { results, ..UNTIMED }, "the time of the result itself")
            .await?;
        assert_eq!(before, laboratory.curve().await?, "{one:?}");
    }
    let both = &[(GLUCOSE, "9.8", "W"), (GLUCOSE, "9.1", "C")];
    laboratory
        .refused(
            Oru {
                results: both,
                measured: &["", "09"],
                ..UNTIMED
            },
            "the time of the result itself",
        )
        .await?;
    assert_eq!(
        before,
        laboratory.curve().await?,
        "the time of the correction beside it does not hide that the value is of nine o'clock"
    );
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            results: &[(GLUCOSE, "9.8", "W")],
            measured: &["09"],
            ..UNTIMED
        })
        .await?;
    assert_eq!(vec![point("08", 5.1, "Final")], laboratory.curve().await?);
    laboratory
        .refused(
            Oru {
                control: "ORU-4",
                minute: 30,
                results: &[(GLUCOSE, "9.8", "W")],
                ..UNTIMED
            },
            "the time of the result itself",
        )
        .await?;
    assert_eq!(
        vec![point("08", 5.1, "Final")],
        laboratory.curve().await?,
        "sent again without its time it takes no other point back"
    );
    Ok(())
}

#[tokio::test]
async fn a_final_point_without_its_time_replaces_no_preliminary_one() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(GLUCOSE, "5.1", "P"), (GLUCOSE, "9.8", "P")],
            ..TWO_POINTS
        })
        .await?;
    let before = laboratory.curve().await?;
    laboratory
        .refused(
            Oru {
                status: "F",
                results: &[(GLUCOSE, "9.8", "F")],
                ..UNTIMED
            },
            "the time of the result itself",
        )
        .await?;
    assert_eq!(before, laboratory.curve().await?);
    Ok(())
}

#[tokio::test]
async fn one_test_twice_a_day_is_told_by_the_time_of_its_order() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let at = |control, minute, hour, results| Oru {
        control,
        minute,
        collected: hour,
        results,
        ..PANEL
    };
    laboratory
        .accepted(at("ORU-1", 10, "08", &[(GLUCOSE, "5.1", "F")]))
        .await?;
    laboratory
        .accepted(at("ORU-2", 11, "13", &[(GLUCOSE, "9.8", "F")]))
        .await?;
    laboratory
        .refused(
            at("ORU-3", 20, "08", &[(GLUCOSE, "9.8", "W")]),
            "the value of another",
        )
        .await?;
    assert_eq!(2, laboratory.curve().await?.len(), "neither goes");
    laboratory
        .accepted(at("ORU-4", 21, "08", &[(GLUCOSE, "5.3", "C")]))
        .await?;
    laboratory
        .accepted(at("ORU-5", 22, "13", &[(GLUCOSE, "9.8", "W")]))
        .await?;
    assert_eq!(
        vec![point("08", 5.3, "Corrected")],
        laboratory.curve().await?
    );
    Ok(())
}
