// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number that was given to the next patient (#3895): what came in under it for the first one is
//! never said to be the next one's, and never moved.

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::ingest::Cause;
use ferrobridge_server::misfiled::carry::CarryError;
use ferrobridge_server::misfiled::{MISFILED, PASSED_ON, Scope, is_half_way};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::{A, B, Case, DECIDED, Index};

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

/// Leaves the move of the composition of [`Case::undone`] half way, and returns that composition,
/// its copy, and the entry with its key.
async fn half_way(case: &Case) -> Result<(String, String, u64, String), Box<dyn Error>> {
    let stored = case.undone().await?;
    let (id, key) = case.entry(MISFILED).await?;
    case.stub.world().refuses_deletions = 1;
    assert!(
        case.misfiled.carry(&key, DECIDED).await.is_err(),
        "the CDR refuses the deletion"
    );
    let copies = case.stub.standing(B.1);
    assert_eq!(1, copies.len(), "it stands in both");
    let copy = copies.first().ok_or("the copy")?.clone();
    Ok((stored, copy, id, key))
}

/// Forgets who was one patient, as every release up to 0.0.51 left it.
async fn from_an_earlier_release(case: &Case) -> Result<(), Box<dyn Error>> {
    sqlx::query("UPDATE composition_number SET joined = NULL")
        .execute(case.queue.pool())
        .await?;
    Ok(())
}

/// Deletes the composition `container` as a person does in the CDR.
fn deleted_by_a_person(case: &Case, container: &str) -> Result<(), Box<dyn Error>> {
    let mut world = case.stub.world();
    let (_, versions) = world
        .compositions
        .get_mut(container)
        .ok_or("the composition")?;
    let next = versions.len() + 1;
    versions.push((format!("{container}::cdr.test::{next}"), None));
    Ok(())
}

/// Asserts that a move of the entry deletes nothing and says what a person does.
async fn is_held(
    case: &Case,
    (stored, copy): (&str, &str),
    (id, key): (u64, &str),
) -> Result<(), Box<dyn Error>> {
    let ended = case.misfiled.carry(key, DECIDED).await;
    assert!(
        case.stub.standing(B.1).contains(copy),
        "the copy stays: {ended:?}"
    );
    assert!(
        case.stub.standing(A.1).contains(stored),
        "so does the first"
    );
    assert!(matches!(ended, Err(CarryError::InBoth { .. })), "{ended:?}");
    let (same, _) = case.entry(MISFILED).await?;
    assert_eq!(id, same, "the entry still offers the move");
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    let told = &entry.summary.reason;
    assert!(
        told.contains("delete the wrong one in the CDR, then press Move again"),
        "{told}"
    );
    let named = entry.history.last().and_then(|step| step.detail.as_deref());
    let both = format!(
        "composition {stored} in EHR {} and composition {copy} in EHR {}",
        A.1, B.1
    );
    assert_eq!(Some(both.as_str()), named, "the history names both");
    let mut connection = case.queue.pool().acquire().await?;
    assert!(
        is_half_way(&mut connection, key).await?,
        "the move can still be ended"
    );
    Ok(())
}

/// An earlier release began it, and the merge really was undone: the copy is in the right record.
#[tokio::test]
async fn a_half_way_move_of_an_earlier_release_ends_where_a_person_left_the_copy()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let (stored, copy, id, key) = half_way(&case).await?;
    from_an_earlier_release(&case).await?;
    is_held(&case, (&stored, &copy), (id, &key)).await?;

    deleted_by_a_person(&case, &stored)?;
    case.misfiled.carry(&key, DECIDED).await?;
    assert!(case.stub.standing(B.1).contains(&copy), "the copy stays");
    let mut connection = case.queue.pool().acquire().await?;
    assert!(!is_half_way(&mut connection, &key).await?);
    assert!(case.open().await?.is_empty(), "nothing is asked again");
    Ok(())
}

/// An earlier release began it, and the number was given to the next patient.
#[tokio::test]
async fn a_half_way_move_of_an_earlier_release_ends_where_a_person_left_the_first()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let (stored, copy, id, key) = half_way(&case).await?;
    from_an_earlier_release(&case).await?;
    is_held(&case, (&stored, &copy), (id, &key)).await?;

    deleted_by_a_person(&case, &copy)?;
    let ended = case.misfiled.carry(&key, DECIDED).await;
    assert!(matches!(ended, Err(CarryError::TakenBack)), "{ended:?}");
    let mut connection = case.queue.pool().acquire().await?;
    assert!(!is_half_way(&mut connection, &key).await?);
    let (same, _) = case.entry(PASSED_ON).await?;
    assert_eq!(id, same, "the entry asks whose it is");
    is_looked_at(&case, &stored).await
}

#[tokio::test]
async fn a_half_way_move_of_what_came_in_under_both_numbers_is_held() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let (stored, copy, id, key) = half_way(&case).await?;
    let first = case.stub.standing(A.1);
    let first = first.iter().find(|one| **one != stored);
    let added = sqlx::query(
        "INSERT INTO composition_number (versioned_object_uid, system, number_hmac, ehr_id) \
         SELECT $1, system, number_hmac, $2 FROM composition_number \
         WHERE versioned_object_uid = $3",
    )
    .bind(&copy)
    .bind(B.1)
    .bind(first.ok_or("the first patient's own result")?)
    .execute(case.queue.pool())
    .await?;
    assert_eq!(1, added.rows_affected());
    is_held(&case, (&stored, &copy), (id, &key)).await
}

/// The two are one patient again, so the index itself names the first one.
#[tokio::test]
async fn a_half_way_move_of_the_first_patients_own_is_taken_back() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let (stored, _, _, key) = half_way(&case).await?;
    case.merge(true);

    let ended = case.misfiled.carry(&key, DECIDED).await;
    assert!(matches!(ended, Err(CarryError::TakenBack)), "{ended:?}");
    assert_eq!(0, case.stub.standing(B.1).len(), "the copy is gone");
    assert!(case.stub.standing(A.1).contains(&stored));
    let mut connection = case.queue.pool().acquire().await?;
    assert!(!is_half_way(&mut connection, &key).await?);
    Ok(())
}

/// The bridge did not end the move, so it deletes no copy that somebody changed.
#[tokio::test]
async fn a_half_way_copy_that_somebody_changed_is_left_to_a_person() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let (stored, copy, _, key) = half_way(&case).await?;
    let data = case.stub.world().compositions[&copy].1[0].1.clone();
    case.stub
        .written_by_another(B.1, Some(&copy), data.ok_or("its data")?);
    case.merge(true);

    let ended = case.misfiled.carry(&key, DECIDED).await;
    assert!(matches!(ended, Err(CarryError::Diverged)), "{ended:?}");
    assert!(case.stub.standing(B.1).contains(&copy));
    assert!(case.stub.standing(A.1).contains(&stored));
    Ok(())
}
