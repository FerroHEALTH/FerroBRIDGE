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
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::misfiled::{MISFILED, Misfiled, Scope};
use ferrobridge_server::store::Store;

use super::merged::{OLD, OTHER};
use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// All that is left of [`PANEL`] after [`CORRECTED`], taken back.
const LAST: Oru<'static> = Oru {
    control: "ORU-3",
    minute: 30,
    status: "C",
    results: &[(POTASSIUM, "4.5", "W"), (SODIUM, "140", "W")],
    ..PANEL
};

impl Laboratory {
    /// Finds the one composition that stands in the record of another person, and
    /// moves it as an operator has the bridge do. Returns the version of the copy.
    async fn carried(&self, store: &Store) -> Result<String, Box<dyn Error>> {
        let misfiled = Misfiled::open(Arc::clone(&self.facade), store).await?;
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

        let copy = laboratory.carried(&store).await?;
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
