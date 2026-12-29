// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A visit that somebody else changes while a message about it is being stored (#3772).
//!
//! No specification says what a message does then: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_testkit::containers;
use serde_json::Value;

use super::{ADMITTED, Adt, Hospital, TEMPLATE, accepted};
use crate::hl7v2::meanwhile::{At, Way};

/// More requests than one message about a stored visit makes.
const REQUESTS: u8 = 45;

/// What stands in the record for an admission at `minute` past eight.
fn admitted(minute: u8) -> String {
    format!("T08:{minute:02}:")
}

/// A transfer says nothing of the admission, so the one that another application writes stays,
/// whenever they write it.
#[tokio::test]
async fn a_transfer_leaves_an_admission_that_was_changed_at_any_moment()
-> Result<(), Box<dyn Error>> {
    let Some(state) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let cdr = containers::cdr().await?;
    let way = Way::open(cdr.base_url()).await?;
    let map = Arc::new(MemoryStore::default());
    let hospital = Hospital::open_at((cdr, way.base_url()), TEMPLATE, state, map).await?;
    accepted(&hospital.send(ADMITTED).await?);
    let mut stands = 45;
    let mut before_commit = 0;
    for step in 1..=REQUESTS {
        let (control, recorded, place) = (
            format!("ADT-M{step}"),
            format!("10{step:02}"),
            format!("WARD-M{step}"),
        );
        let transfer = Adt {
            event: "A02",
            control: &control,
            recorded: &recorded,
            place: &place,
            admitted: "",
            ..ADMITTED
        };
        let next = if stands == 45 { 30 } else { 45 };
        let sending = hospital.send(transfer);
        let changing = async |_: usize| {
            let (_, visit) = hospital.visit().await?;
            let text = visit.to_string();
            assert!(text.contains(&admitted(stands)), "{text}");
            let changed = text.replace(&admitted(stands), &admitted(next));
            let changed: Value = serde_json::from_str(&changed)?;
            hospital.rewrite(&changed).await
        };
        let at = At::Request(usize::from(step));
        let ((code, ack), written) = way.during(at, sending, changing).await?;
        let (_, visit) = hospital.visit().await?;
        let visit = visit.to_string();
        let Some(is_committed) = written.first() else {
            assert_eq!("AA", code, "{ack}");
            assert!(
                before_commit > 1,
                "a change falls between two: {before_commit}"
            );
            return hospital.serving.stop().await;
        };
        before_commit += usize::from(!is_committed);
        stands = next;
        assert!(
            visit.contains(&admitted(stands)) && ["AA", "AE"].contains(&code.as_str()),
            "the change at request {step} is gone: {ack}"
        );
        assert_eq!(
            code == "AA",
            visit.contains(&place),
            "the transfer is stored or refused: {ack}"
        );
    }
    Err(format!("a message makes more than {REQUESTS} requests").into())
}
