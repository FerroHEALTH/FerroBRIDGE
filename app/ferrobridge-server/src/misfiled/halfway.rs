// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A move that stopped half way, judged again before it goes on.
//!
//! The composition stands in both records then. A release before 0.0.52 also moved what came in
//! under a number that was given to the next patient, and the patient index can say something
//! else since the move began. So nothing is deleted in the first record until the index names
//! the person of the second one again, whom the bridge knows to have been one patient with the
//! first. When it names the first patient, the copy goes, and the composition is where it was
//! before the move. When nobody knows whose it is, both stand until a person deleted one. No
//! specification governs this: our own design.

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::Misfiled;
use super::carry::{CarryError, DELETE, MOVED_TO, Sent, copy_of};
use super::judge::Verdict;
use crate::cdr::ids::EhrId;
use crate::facade::commit::Change;
use crate::identity::state::misfiled::{Held, Underway};
use crate::identity::store::Store as _;

impl Misfiled {
    /// Returns `underway`, the half-way move of `origin` out of `from`, when it may go on: the
    /// composition is still the other person's, or it is deleted in `from` already.
    ///
    /// # Errors
    ///
    /// Returns [`CarryError::TakenBack`] when it is the first patient's, once the copy is deleted,
    /// and when a person deleted the copy, [`CarryError::InBoth`] when nobody knows whose it is
    /// and both stand, [`CarryError::NoLonger`] when the identity source decides nothing now,
    /// [`CarryError::Diverged`] when somebody changed the copy that has to go, and the error of
    /// a step that failed.
    pub(super) async fn judged_anew(
        &self,
        (from, origin): (&EhrId, &HierObjectId),
        underway: Underway,
        reason: &str,
    ) -> Result<Underway, CarryError> {
        if self.latest(from, origin).await?.is_none() {
            return Ok(underway);
        }
        let (to, copy) = copy_of(&underway)?;
        let (is_theirs, is_first) =
            match self.verdict_half_way((from, origin), (&to, &copy)).await? {
                Some(Verdict::Misfiled(person)) => {
                    let theirs = self.map.ehr_of(&person).await?;
                    (theirs.as_ref() == Some(&to), false)
                }
                Some(Verdict::Right) => (false, true),
                Some(Verdict::Mixed | Verdict::PassedOn(_)) => (false, false),
                Some(Verdict::Undecided) | None => return Err(CarryError::NoLonger),
            };
        let container = copy.versioned_object_id();
        if let Some((latest, _composition)) = self.latest(&to, &container).await? {
            if is_theirs {
                return Ok(underway);
            }
            if !is_first {
                return Err(CarryError::InBoth {
                    places: format!(
                        "composition {} in EHR {} and composition {} in EHR {}",
                        origin.value(),
                        from.as_str(),
                        container.value(),
                        to.as_str()
                    ),
                });
            }
            if latest.value() != copy.value() {
                return Err(CarryError::Diverged);
            }
            let description = format!("{MOVED_TO}{}. {reason}", underway.copied);
            let sent = self
                .send(
                    &to,
                    None,
                    (DELETE, Change::Deleted, &description),
                    (Some(latest), None),
                )
                .await?;
            if let Sent::Refused(detail) = sent {
                return Err(CarryError::Refused {
                    doing: DELETE,
                    detail,
                });
            }
        }
        self.map.taken_back(&underway, (origin, &copy)).await?;
        self.listed_again(from).await?;
        Err(CarryError::TakenBack)
    }

    /// Returns what the composition `origin` of `from` is by the numbers its `copy` in `to` has
    /// now, since they went along with it.
    async fn verdict_half_way(
        &self,
        (from, origin): (&EhrId, &HierObjectId),
        (to, copy): (&EhrId, &ObjectVersionId),
    ) -> Result<Option<Verdict>, CarryError> {
        let copy = copy.versioned_object_id();
        let both = [from.as_str().to_owned(), to.as_str().to_owned()];
        let held = self.map.held_in(&both).await?;
        let held: Vec<Held> = held
            .into_iter()
            .filter_map(|one| {
                if one.container == copy.value() {
                    Some(Held {
                        container: origin.value().to_owned(),
                        ehr_id: from.as_str().to_owned(),
                        ..one
                    })
                } else {
                    (one.ehr_id == from.as_str()).then_some(one)
                }
            })
            .collect();
        let mut verdicts = self.asked_of(from, &held).await?;
        Ok(verdicts.remove(origin.value()))
    }

    /// Records in the failures queue what the compositions of `ehr` are now.
    async fn listed_again(&self, ehr: &EhrId) -> Result<(), CarryError> {
        let held = self.map.held_in(&[ehr.as_str().to_owned()]).await?;
        let verdicts = self.asked_of(ehr, &held).await?;
        self.recorded(ehr.as_str(), &verdicts).await?;
        Ok(())
    }
}
