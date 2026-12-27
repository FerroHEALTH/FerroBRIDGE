// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two doses of one lot that a message says alike: one is stored with a warning, and
//! the numbers the sender sends for them make them two.

use std::error::Error;

use super::{INFLUENZA, Running, VACCINATIONS, accepted, send, start, stored, vxu};

/// The message `control` with one dose for each of `numbers`, all of which say the
/// same.
fn alike(control: &str, numbers: &[&str]) -> String {
    let doses: Vec<(&str, &[&str])> = numbers
        .iter()
        .map(|number| (*number, &[INFLUENZA][..]))
        .collect();
    vxu(control, &doses)
}

/// Asserts that `running` answers `message` with `AA` and a warning at `place`, or
/// none without one, and then holds `expected`.
async fn told_at(
    running: &Running,
    message: &str,
    (place, expected): (Option<&str>, &[usize]),
) -> Result<(), Box<dyn Error>> {
    let (code, errors) = send(running, message).await?;
    assert_eq!("AA", code, "{errors:?}");
    match (place, errors.as_slice()) {
        (None, []) => {}
        (Some(place), [warning]) => assert!(
            warning.contains(place) && warning.contains("|W|"),
            "{warning}"
        ),
        _ => return Err(format!("{place:?}: {errors:?}").into()),
    }
    assert_eq!(expected, stored(running).await?, "{message}");
    Ok(())
}

/// A sender that is asked for the numbers of two doses may send each in a message of
/// its own.
#[tokio::test]
async fn two_doses_stored_as_one_are_two_once_each_has_its_number() -> Result<(), Box<dyn Error>> {
    for [first, second] in [["V-1", "V-2"], ["V-2", "V-1"]] {
        let running = start(VACCINATIONS).await?;
        let list = |control| alike(control, &["V-1", "V-2"]);
        for (message, told) in [
            (alike("M-1", &["", ""]), (Some("RXA^2"), &[1][..])),
            (alike("M-2", &[first]), (None, &[1])),
            // It has another number on the same vaccine and day as the one that stands.
            (alike("M-3", &[second]), (Some("RXA^1^15"), &[1, 1])),
            (list("M-4"), (None, &[1, 1])),
            (alike("M-5", &[first]), (None, &[1, 1])),
            (alike("M-6", &[second]), (None, &[1, 1])),
        ] {
            told_at(&running, &message, told).await?;
        }
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_list_after_the_first_number_stores_the_second_dose() -> Result<(), Box<dyn Error>> {
    for first in ["V-1", "V-2"] {
        let messages = [
            alike("M-1", &[""]),
            alike("M-2", &[first]),
            alike("M-3", &["V-1", "V-2"]),
            alike("M-4", &["V-1", "V-2"]),
            alike("M-5", &["V-1"]),
            alike("M-6", &["V-2"]),
        ];
        accepted(VACCINATIONS, &messages, &[1, 1]).await?;
    }
    Ok(())
}

#[tokio::test]
async fn one_said_with_and_without_a_number_is_one_with_a_warning() -> Result<(), Box<dyn Error>> {
    for (list, place) in [(["", "V-1"], "RXA^1"), (["V-1", ""], "RXA^2")] {
        for before in [Some(""), None] {
            let running = start(VACCINATIONS).await?;
            if let Some(number) = before {
                told_at(&running, &alike("M-1", &[number]), (None, &[1])).await?;
            }
            told_at(&running, &alike("M-2", &list), (Some(place), &[1])).await?;
            let second = alike("M-3", &["V-2"]);
            told_at(&running, &second, (Some("RXA^1^15"), &[1, 1])).await?;
            running.stop().await?;
        }
    }
    Ok(())
}

/// The guide of the CDC gives `9999` to what has no number, so it tells no two apart.
#[tokio::test]
async fn two_given_doses_without_a_number_of_their_own_are_told() -> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let both = alike("M-1", &["9999", "9999"]);
    told_at(&running, &both, (Some("RXA^2"), &[1])).await?;
    running.stop().await
}
