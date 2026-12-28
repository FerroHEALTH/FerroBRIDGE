// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What becomes of the parts of a `clinicalStatus` that no read shows, when an update changes
//! the status or leaves it out (#3262). One that stays beside a new status can win from it, and
//! an illness that came back then reads as one of the past.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;

use super::Group;
use super::group_named;
use super::parts::diagnosis_of;
use super::parts::element;
use super::parts::list;
use super::parts::local;
use super::parts::sent;
use super::parts::tells_what_went;
use super::parts::told;
use super::quoted::clinical;
use super::quoted::searched;
use super::quoted::verification;

/// An element of the qualifiers of a problem with a code of its own list.
type Part = (&'static str, &'static str, &'static str);

/// CKM `problem_qualifier.v2`: "Current/Past?" says that it is over.
const PAST: Part = ("at0060", "at0061", "Past");

/// The same element says that it is there.
const CURRENT: Part = ("at0060", "at0062", "Current");

/// CKM `problem_qualifier.v2`: the episodicity of an illness that goes on.
const ONGOING: Part = ("at0001", "at0035", "Ongoing");

/// CKM `problem_qualifier.v2`: the resolution phase of an illness that is over.
const RESOLVED: Part = ("at0083", "at0084", "Resolved");

/// Returns the answer, and the composition it committed, to an update that sends the status
/// `next`, or none, and another onset, over a problem with the status `stands` and `part`.
async fn updated(
    (stands, part): (&str, Part),
    next: Option<&str>,
) -> Result<(super::shared::Answered, Value), Box<dyn Error>> {
    let mut group = group_named("EHDSCondition")?;
    group.resource["clinicalStatus"] = clinical(stands);
    updated_over(group, part, |condition| match next {
        Some(code) => condition["clinicalStatus"] = clinical(code),
        None => without_status(condition),
    })
    .await
}

/// Takes the `clinicalStatus` out of `condition`.
fn without_status(condition: &mut Value) {
    if let Some(condition) = condition.as_object_mut() {
        condition.remove("clinicalStatus");
    }
}

/// Returns the answer, and the composition it committed, to an update that makes `change` and
/// sends another onset, over the problem of `group` with `part`.
async fn updated_over(
    group: Group,
    part: Part,
    change: impl FnOnce(&mut Value),
) -> Result<(super::shared::Answered, Value), Box<dyn Error>> {
    let mut stored = diagnosis_of(group, &[], false).await?;
    let (node, code, words) = part;
    let qualifier = list(&mut stored.1, "/content/0/items/0/data/items")?
        .iter_mut()
        .find(|item| item["_type"] == "CLUSTER")
        .ok_or("the status stands in the qualifier")?;
    list(qualifier, "/items")?.push(element(node, &local(code, words)));
    let answered = sent(stored, |condition| {
        condition["onsetDateTime"] = "2026-01-12".into();
        change(condition);
    })
    .await?;
    let committed = answered.committed().await?;
    Ok((answered, committed))
}

#[tokio::test]
async fn no_part_of_an_old_status_wins_from_the_new_one() -> Result<(), Box<dyn Error>> {
    for (stands, part, next, gone) in [
        ("resolved", PAST, Some("relapse"), vec!["past"]),
        ("resolved", PAST, Some("recurrence"), vec!["past"]),
        ("resolved", PAST, Some("active"), vec!["past"]),
        ("resolved", PAST, None, vec!["past"]),
        ("relapse", CURRENT, Some("resolved"), vec!["current"]),
        ("relapse", CURRENT, None, vec!["current"]),
        // A recurrence is written as "Active" (at0003) and "Recurrence".
        (
            "recurrence",
            ONGOING,
            Some("resolved"),
            vec!["active", "episodicity"],
        ),
    ] {
        let case = format!("{stands} with {}, then {next:?}", part.2);
        let (answered, committed) = updated((stands, part), next).await?;
        assert!(
            !committed.to_string().contains(part.1),
            "{case}: {committed}"
        );
        let read = searched(&committed).await?;
        assert_eq!(
            next,
            read["clinicalStatus"]["coding"][0]["code"].as_str(),
            "{case}: {read}"
        );
        tells_what_went(&answered, &gone, "Condition.clinicalStatus");
    }
    Ok(())
}

#[tokio::test]
async fn a_status_that_comes_back_as_it_was_read_keeps_its_parts() -> Result<(), Box<dyn Error>> {
    for (stands, part) in [("resolved", PAST), ("relapse", CURRENT)] {
        let (answered, committed) = updated((stands, part), Some(stands)).await?;
        assert!(
            committed.to_string().contains(part.1),
            "{stands}: {committed}"
        );
        tells_what_went(&answered, &[], "");
        let held = told(&answered, "still holds");
        assert_eq!(1, held.len(), "{stands}: {}", answered.body());
    }
    Ok(())
}

/// Returns the problem that was refuted, which reads with no `clinicalStatus`.
fn refuted() -> Result<Group, Box<dyn Error>> {
    let mut group = group_named("EHDSCondition")?;
    group.resource["verificationStatus"] = verification("refuted");
    without_status(&mut group.resource);
    Ok(group)
}

#[tokio::test]
async fn an_illness_refuted_by_mistake_is_active_once_that_is_said() -> Result<(), Box<dyn Error>> {
    for (part, gone) in [(RESOLVED, "resolution phase"), (PAST, "past")] {
        let (answered, committed) = updated_over(refuted()?, part, |condition| {
            condition["verificationStatus"] = verification("confirmed");
            condition["clinicalStatus"] = clinical("active");
        })
        .await?;
        assert!(
            !committed.to_string().contains(part.1),
            "{}: {committed}",
            part.2
        );
        let read = searched(&committed).await?;
        for (element, code) in [
            ("verificationStatus", "confirmed"),
            ("clinicalStatus", "active"),
        ] {
            assert_eq!(
                read[element]["coding"][0]["code"], code,
                "{}: {read}",
                part.2
            );
        }
        tells_what_went(&answered, &[gone], "Condition.clinicalStatus");
    }
    Ok(())
}

#[tokio::test]
async fn a_refuted_illness_with_another_onset_keeps_its_parts() -> Result<(), Box<dyn Error>> {
    let (answered, committed) = updated_over(refuted()?, PAST, |_| ()).await?;
    assert!(committed.to_string().contains(PAST.1), "{committed}");
    tells_what_went(&answered, &[], "");
    let held = told(&answered, "still holds");
    assert_eq!(1, held.len(), "{}", answered.body());
    Ok(())
}

/// The harness answers one update, so the second one goes to another with what the first left.
#[tokio::test]
async fn a_status_stated_of_a_refuted_illness_is_the_one_once_it_is_confirmed()
-> Result<(), Box<dyn Error>> {
    for (part, gone) in [(RESOLVED, "resolution phase"), (PAST, "past")] {
        let (answered, committed) = updated_over(refuted()?, part, |condition| {
            condition["clinicalStatus"] = clinical("active");
        })
        .await?;
        assert!(
            !committed.to_string().contains(part.1),
            "{}: {committed}",
            part.2
        );
        tells_what_went(&answered, &[gone], "Condition.clinicalStatus");

        let (harness, _, group) = diagnosis_of(refuted()?, &[], false).await?;
        let answered = sent((harness, committed, group), |condition| {
            condition["verificationStatus"] = verification("confirmed");
        })
        .await?;
        let read = searched(&answered.committed().await?).await?;
        let status = &read["clinicalStatus"]["coding"][0]["code"];
        assert!(
            status.is_null() || status == "active",
            "{}: the old status is not back: {read}",
            part.2
        );
    }
    Ok(())
}
