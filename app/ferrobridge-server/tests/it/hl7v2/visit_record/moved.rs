// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A visit a person moved to the record of its own patient after an undone merge (#3578).
//! No specification governs that: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::identity::state::StateStore;

use super::super::correction_record::moved::carried;
use super::{ADMITTED, Adt, Hospital, TEMPLATE, accepted};

/// The person whose record the visit stood in.
const OTHER: &str = "synthetic-subject-0002";

/// The message that waited while the visit stood with the other person is taken once it was
/// moved, and so is the cancel after a further change. The visit has one version then, or
/// three.
#[tokio::test]
async fn a_moved_visit_is_ended_and_cancelled_by_its_own_messages() -> Result<(), Box<dyn Error>> {
    let step = |event, control, recorded, place| Adt {
        event,
        control,
        recorded,
        place,
        ..ADMITTED
    };
    let moves = [
        step("A02", "ADT-2", "1000", "WARD-2"),
        step("A02", "ADT-3", "1100", "WARD-3"),
    ];
    for (event, before) in [
        ("A03", &moves[..0]),
        ("A03", &moves[..]),
        ("A11", &moves[..0]),
        ("A11", &moves[..]),
    ] {
        let named = format!("{event} after {} transfers", before.len());
        let Some(state) = crate::store::sealed_store().await? else {
            return Ok(());
        };
        let store = state.1.clone();
        let map = Arc::new(StateStore::open(&store).await?);
        let hospital = Hospital::open_over(TEMPLATE, state, map).await?;
        let merge = crate::support::merged(&hospital.answering.0, (OTHER, ADMITTED.patient)).await;
        accepted(&hospital.send(ADMITTED).await?);
        for one in before {
            accepted(&hospital.send(*one).await?);
        }
        drop(merge);
        let of_other = Adt {
            control: "ADT-B",
            patient: OTHER,
            ..ADMITTED
        };
        let of_other = of_other.written().replace("VISIT-1", "VISIT-2");
        accepted(&hospital.answered(of_other.as_bytes(), "ADT-B").await?);

        let waits = step(event, "ADT-4", "1200", "WARD-3");
        let (code, ack) = hospital.send(waits).await?;
        assert_eq!("AR", code, "{named}: {ack}");
        carried(&hospital.facade, &store).await?;
        let answer = hospital.send(waits).await?;
        assert_eq!("AA", answer.0, "{named}: {}", answer.1);
        if event == "A03" {
            let encounter = hospital.encounter().await?;
            assert_eq!(Some("finished"), encounter["status"].as_str(), "{named}");
            // The bridge wrote every version of the copy, so it is withdrawn too.
            let cancel = step("A11", "ADT-5", "1300", "WARD-3");
            accepted(&hospital.send(cancel).await?);
        }
        let left = hospital.compositions().await?;
        assert_eq!(1, left.len(), "{named}: the visit of the other person");
        hospital.serving.stop().await?;
    }
    Ok(())
}
