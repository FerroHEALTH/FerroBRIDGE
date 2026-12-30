// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report the bridge moved to the record of its own patient after an undone
//! merge is still corrected and taken back by its laboratory, and what a person
//! wrote in it before the move is never deleted. The merge, the check and the
//! move are the bridge's own, over the reference CDR and a real PostgreSQL. No
//! specification governs that: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::facade::Facade;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::misfiled::{MISFILED, Misfiled, Scope};
use ferrobridge_server::store::Store;

use super::merged::{OLD, OTHER};
use super::untraced::{UNTRACED, change};
use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// A test [`PANEL`] does not have.
const CHLORIDE: &str = "2075-0";

/// All that is left of [`PANEL`] after [`CORRECTED`], taken back.
const LAST: Oru<'static> = Oru {
    control: "ORU-3",
    minute: 30,
    status: "C",
    results: &[(POTASSIUM, "4.5", "W"), (SODIUM, "140", "W")],
    ..PANEL
};

impl Laboratory {
    /// Sends what [`OTHER`]'s laboratory order would change of [`PANEL`], which stands in
    /// their record and is not theirs. Each message waits, and nothing changes.
    async fn changes_nothing_as_other(&self) -> Result<(), Box<dyn Error>> {
        let stands = self.sorted().await?;
        for (control, status, results) in [
            ("ORU-B1", "C", &[(POTASSIUM, "4.5", "C")][..]),
            ("ORU-B2", "F", &[(POTASSIUM, "4.9", "F")]),
            ("ORU-B3", "F", &[(CHLORIDE, "101", "F")]),
            ("ORU-B4", "C", &[(POTASSIUM, "5.4", "D")]),
            (
                "ORU-B5",
                "C",
                &[(POTASSIUM, "5.4", "D"), (SODIUM, "140", "D")],
            ),
        ] {
            let of_other = Oru {
                control,
                minute: 25,
                status,
                patient: OTHER.patient,
                results,
                ..PANEL
            };
            let (answered, ack) = self.send(of_other).await?;
            assert_eq!("AR", answered, "{control}: {ack}");
            assert!(ack.contains("separated again"), "{control}: {ack}");
            assert_eq!(stands, self.sorted().await?, "{control}");
        }
        Ok(())
    }
}

/// Finds the one composition that stands in the record of another person, and
/// moves it as an operator has the bridge do. Returns the version of the copy.
pub(in crate::hl7v2) async fn carried(
    facade: &Arc<Facade>,
    store: &Store,
) -> Result<String, Box<dyn Error>> {
    let misfiled = Misfiled::open(Arc::clone(facade), store).await?;
    let checked = misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(1, checked.misfiled, "{checked:?}");
    let queue = Queue::new(store.pool().clone());
    let page = queue
        .page(&Filter {
            states: vec![State::NeedsDecision],
            lane: Some(Lane::PatientRecord),
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let mut open = page.failures.iter();
    let found = open.find(|failure| failure.reason_code == MISFILED);
    let found = found.ok_or("the entry of the misfiled composition")?;
    let targets = queue.targets(&[found.id]).await?;
    let target = targets.first().ok_or("the entry is there")?;
    let decided = ("operator-test", "two persons after all");
    Ok(misfiled.carry(&target.record_key, decided).await?.to)
}

#[tokio::test]
async fn what_a_person_wrote_before_the_move_is_never_deleted() -> Result<(), Box<dyn Error>> {
    for (is_edited, code) in [(false, "AA"), (true, "AE")] {
        let Some((_postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(());
        };
        let map = Arc::new(StateStore::open(&store).await?);
        let opened = Laboratory::open_over(Policy::CreateOnFirstWrite, map).await?;
        let laboratory = opened.ok_or("the harness is admitted")?;
        let merge = laboratory.merged().await;
        laboratory.accepted(PANEL).await?;
        if is_edited {
            laboratory.written_by_hand("532").await?;
        }
        drop(merge);
        laboratory.accepted(OTHER).await?;
        assert_eq!(0, laboratory.record_of(OLD).await?.len());
        let before = laboratory.row().await?.1.record;
        // The merge is undone and no check has listed the report yet (#3391).
        let another = Oru {
            control: "ORU-F",
            minute: 20,
            results: &[(POTASSIUM, "4.9", "F"), (SODIUM, "140", "F")],
            ..PANEL
        };
        for early in [CORRECTED, another] {
            let (answered, ack) = laboratory.send(early).await?;
            assert_eq!("AR", answered, "{}: {ack}", early.control);
            assert!(ack.contains("separated again"), "{ack}");
            assert_eq!(
                0,
                laboratory.record_of(OLD).await?.len(),
                "nothing is stored"
            );
        }

        laboratory.changes_nothing_as_other().await?;

        let copy = carried(&laboratory.facade, &store).await?;
        let container = copy.strip_suffix("::1").ok_or("a first version")?;
        assert_eq!(before, laboratory.row().await?.1.record);

        laboratory.accepted(CORRECTED).await?;
        let left = vec![(
            String::from("2"),
            vec![
                analyte(POTASSIUM, 4.5, "Corrected"),
                analyte(SODIUM, 140.0, "Final"),
            ],
        )];
        assert_eq!(left, laboratory.record_of(OLD).await?);
        let after = laboratory.row().await?.1.record;
        let [stood] = before.reports.as_slice() else {
            return Err(format!("one report before the move: {before:?}").into());
        };
        let [stands] = after.reports.as_slice() else {
            return Err(format!("one report after the correction: {after:?}").into());
        };
        assert_eq!(stood.id, stands.id, "it is the report it was");
        let corrected = format!("{container}::2");
        let own = if is_edited {
            stood.version.as_deref()
        } else {
            Some(corrected.as_str())
        };
        assert_eq!(own, stands.version.as_deref(), "edited {is_edited}");

        let (answered, ack) = laboratory.send(LAST).await?;
        assert_eq!(code, answered, "edited by a person {is_edited}: {ack}");
        let left = if is_edited { left } else { Vec::new() };
        assert_eq!(left, laboratory.record_of(OLD).await?, "edited {is_edited}");
    }
    Ok(())
}

/// Nobody can tell in the copy who wrote what stands, so nothing is put over it but a correction,
/// which is never passed over (HL7 table 0085, `C`).
#[tokio::test]
async fn a_value_somebody_else_changed_before_the_move_gives_way_to_a_correction_alone()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let map = Arc::new(StateStore::open(&store).await?);
    let opened = Laboratory::open_over(Policy::CreateOnFirstWrite, map).await?;
    let laboratory = opened.ok_or("the harness is admitted")?;
    let merge = laboratory.merged().await;
    laboratory.accepted(PANEL).await?;
    laboratory
        .stored_as(|report| change(&mut report["content"]))
        .await?;
    drop(merge);
    laboratory.accepted(OTHER).await?;
    carried(&laboratory.facade, &store).await?;
    let own = async || -> Result<_, Box<dyn Error>> {
        let mut reports = laboratory.record_of(OLD).await?;
        let (_, results) = reports.pop().ok_or("the report was moved")?;
        assert!(reports.is_empty(), "one report was moved");
        Ok(results)
    };
    let sodium = || analyte(SODIUM, 140.0, "Final");
    let changed = vec![analyte(POTASSIUM, 4.5, "Final"), sodium()];
    assert_eq!(changed, own().await?);

    let again = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[(POTASSIUM, "5.4", "F")],
        ..PANEL
    };
    let (code, ack) = laboratory.send(again).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(UNTRACED), "the sender is told: {ack}");
    assert_eq!(changed, own().await?, "{ack}");

    let corrected = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(POTASSIUM, "5.4", "C")],
        ..CORRECTED
    };
    let (code, ack) = laboratory.send(corrected).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(UNTRACED), "the sender is told: {ack}");
    assert_eq!(
        vec![analyte(POTASSIUM, 5.4, "Corrected"), sodium()],
        own().await?,
        "{ack}"
    );
    Ok(())
}

/// Its versions came in under the numbers of both, before and after the check lists it.
#[tokio::test]
async fn a_report_of_two_persons_is_corrected_by_its_own_and_not_withdrawn()
-> Result<(), Box<dyn Error>> {
    for is_listed in [false, true] {
        let Some((_postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(());
        };
        let map = Arc::new(StateStore::open(&store).await?);
        let opened = Laboratory::open_over(Policy::CreateOnFirstWrite, map).await?;
        let laboratory = opened.ok_or("the harness is admitted")?;
        let merge = laboratory.merged().await;
        laboratory.accepted(PANEL).await?;
        let of_other = Oru {
            patient: OTHER.patient,
            ..CORRECTED
        };
        laboratory.accepted(of_other).await?;
        drop(merge);
        laboratory.accepted(OTHER).await?;
        if is_listed {
            let misfiled = Misfiled::open(Arc::clone(&laboratory.facade), &store).await?;
            assert_eq!(1, misfiled.check(Scope::Reached(&[])).await?.mixed);
        }
        laboratory
            .accepted(Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "4.6", "C")],
                ..of_other
            })
            .await?;
        let stands = laboratory.sorted().await?;
        let (answered, ack) = laboratory
            .send(Oru {
                control: "ORU-4",
                minute: 40,
                results: &[(POTASSIUM, "4.6", "W"), (SODIUM, "140", "W")],
                ..of_other
            })
            .await?;
        assert_eq!("AR", answered, "listed {is_listed}: {ack}");
        assert_eq!(stands, laboratory.sorted().await?, "listed {is_listed}");
    }
    Ok(())
}
