// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A move that stopped half way, judged again before it goes on.
//!
//! The composition stands in both records then. A release before 0.0.52 also moved what came in
//! under a number that was given to the next patient, and the patient index can say something
//! else since the move began. So nothing is deleted in the first record until the index names
//! the person of the second one again, whom the bridge knows to have been one patient with the
//! first. Otherwise the copy goes, and the composition is where it was before the move. No
//! specification governs this: our own design.

use std::collections::BTreeMap;

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::Misfiled;
use super::carry::{CarryError, DELETE, MOVED_TO, Sent, read};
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
    /// Returns [`CarryError::TakenBack`] when it is not, once the copy is deleted,
    /// [`CarryError::NoLonger`] when the identity source decides nothing now,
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
        let to = read("ehr_id", &underway.to, EhrId::new)?;
        let copy = read(
            "version",
            underway.moved.as_deref().unwrap_or_default(),
            |text| ObjectVersionId::new(text),
        )?;
        let is_theirs = match self.verdict_half_way((from, origin), (&to, &copy)).await? {
            Some(Verdict::Misfiled(person)) => {
                self.map.ehr_of(&person).await?.as_ref() == Some(&to)
            }
            Some(Verdict::Right | Verdict::Mixed | Verdict::PassedOn(_)) => false,
            Some(Verdict::Undecided) | None => return Err(CarryError::NoLonger),
        };
        let stands = self.latest(&to, &copy.versioned_object_id()).await?;
        if is_theirs && stands.is_some() {
            return Ok(underway);
        }
        if let Some((latest, _composition)) = stands {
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
        let mut persons = BTreeMap::new();
        self.ask(held.iter().map(|one| &one.number), &mut persons)
            .await?;
        let mut verdicts = self.verdicts(from.as_str(), &held, &persons).await?;
        Ok(verdicts.remove(origin.value()))
    }

    /// Records in the failures queue what the compositions of `ehr` are now.
    async fn listed_again(&self, ehr: &EhrId) -> Result<(), CarryError> {
        let held = self.map.held_in(&[ehr.as_str().to_owned()]).await?;
        let mut persons = BTreeMap::new();
        self.ask(held.iter().map(|one| &one.number), &mut persons)
            .await?;
        let verdicts = self.verdicts(ehr.as_str(), &held, &persons).await?;
        self.recorded(ehr.as_str(), &verdicts).await?;
        Ok(())
    }
}
