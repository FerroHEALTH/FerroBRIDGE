// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number that was given to the next patient (#3895): what came in under it for the first one is
//! never said to be the next one's, and never moved.

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::ingest::Cause;
use ferrobridge_server::misfiled::carry::CarryError;
use ferrobridge_server::misfiled::{MISFILED, PASSED_ON, Scope};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::{A, Case, DECIDED, Index};

/// Asserts that the check lists `container` for a person to look at, and that nothing moves it.
async fn is_looked_at(case: &Case, container: &str) -> Result<(), Box<dyn Error>> {
    let (id, key) = case.entry(PASSED_ON).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(Some(container), entry.composition.as_deref(), "it is named");
    let open = case.open().await?;
    assert_eq!(1, open.len(), "one entry, not one beside it: {open:?}");
    let moved = case.misfiled.carry(&key, DECIDED).await;
    assert!(matches!(moved, Err(CarryError::NotMovable)), "{moved:?}");
    let standing = case.stub.standing(A.1);
    assert!(
        standing.iter().any(|one| one == container),
        "it stays: {standing:?}"
    );
    Ok(())
}

#[tokio::test]
async fn what_came_in_before_a_number_was_given_away_is_not_the_next_ones()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.stub.world().index = Index::WithoutMerges;
    let of_the_first = case.undone().await?;
    is_looked_at(&case, &of_the_first).await?;
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!((0, 1), (checked.misfiled, checked.passed_on));

    let ingest = case.facade.ingest(case.facade.client().clone());
    let container = [HierObjectId::new(&of_the_first)?];
    let refused = ingest.withdraw(&EhrId::new(A.1)?, &container).await;
    assert_eq!(
        Some(Some(Cause::NumberPassedOn)),
        refused.err().map(|refused| refused.cause())
    );
    Ok(())
}

/// An earlier release kept nothing of who was one patient.
#[tokio::test]
async fn what_an_earlier_release_stored_is_looked_at_and_never_moved() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let stored = case.undone().await?;
    let (id, _) = case.entry(MISFILED).await?;
    sqlx::query("UPDATE composition_number SET joined = NULL")
        .execute(case.queue.pool())
        .await?;
    case.misfiled.check(Scope::Reached(&[])).await?;
    is_looked_at(&case, &stored).await?;
    let (same, _) = case.entry(PASSED_ON).await?;
    assert_eq!(
        id, same,
        "the entry of the earlier release has the new words"
    );
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert!(
        entry.summary.reason.contains("look whose this is"),
        "{entry:?}"
    );
    Ok(())
}
