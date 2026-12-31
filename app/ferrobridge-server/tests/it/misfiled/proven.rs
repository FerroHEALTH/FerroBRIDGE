// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who proves that the two persons of an undone merge are two, where one never had a result
//! under a number of their own.

use std::error::Error;

use ferrobridge_operator_api::failures::FailureSummary;
use ferrobridge_server::misfiled::{MISFILED, Scope};
use ihe_iti::pixm::identifier::SourceIdentifier;

use super::{A, B, Case, DOMAIN, Index};

#[tokio::test]
async fn a_person_who_never_had_a_result_is_proven_by_their_number() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.stub.world().index = Index::ByNumberAlone;
    case.result(B.0, "B-0").await?;
    case.merge(true);
    case.result(B.0, "B-1").await?;
    case.merge(false);
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!((0, 1), (checked.misfiled, checked.undecided));
    assert_eq!(
        Vec::<FailureSummary>::new(),
        case.open().await?,
        "what is not proven is not listed"
    );
    let first = SourceIdentifier::new(DOMAIN, A.0.into())?;
    let checked = case.misfiled.check(Scope::Reached(&[first])).await?;
    assert_eq!((1, 0), (checked.misfiled, checked.undecided));
    case.entry(MISFILED).await?;
    Ok(())
}

#[tokio::test]
async fn a_person_who_never_had_a_result_is_proven_by_the_pseudonym_of_their_record()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(B.0, "B-0").await?;
    case.merge(true);
    let misfiled = case.result(B.0, "B-1").await?;
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(0, checked.misfiled, "the merge stands");
    case.merge(false);
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!((1, 0), (checked.misfiled, checked.undecided));
    let (_, key) = case.entry(MISFILED).await?;
    assert!(key.contains(&misfiled), "{key}");
    Ok(())
}
