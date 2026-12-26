// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the results of a message do to a report that stands.

use super::{REPORT, Settling};
use crate::facade::Facade;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::correction::changes::{
    Addition, Planned, Taken, alters, kept, left_out, planned, restates, taken,
};
use crate::hl7v2::correction::matching::of_another_device;
use crate::hl7v2::correction::plan::Plan;
use crate::hl7v2::correction::refusal::{Unsettled, Why};
use crate::hl7v2::correction::sent::Sent;
use crate::hl7v2::correction::withdrawn::{
    CORRECTED, Emptied, TakenBack, late, standing, stays_gone,
};
use crate::identity::FhirResourceId;
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Frame, Report, Stored};

/// Returns the test of each of `sent`.
fn every(sent: &[Sent<'_>]) -> Vec<Digest> {
    let tests = sent.iter().map(|one| one.unit.said.what.clone());
    tests.collect()
}

impl<'f> Settling<'f> {
    /// Plans what the results `sent` do to `report`, and returns the tests whose
    /// place is to be recorded, and whether the message holds the whole
    /// report. `said` is what it says of all its results.
    pub(super) async fn change(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        (row, report, said): (usize, &Report, &Frame),
        (of_report, sent): (Option<usize>, &[Sent<'_>]),
    ) -> Result<(Vec<Digest>, bool), Unsettled> {
        let Some(first) = sent.first() else {
            return Ok((Vec::new(), false));
        };
        let all = || (every(sent), true);
        let correction = sent.iter().find(|one| one.reaches_back());
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| first.refused(Why::Gone))?;
        let binding = facade.store().binding_of(&report.kind, &id).await?;
        if standing(report).next().is_none() {
            if binding.is_none() {
                return Err(first.refused(Why::Gone));
            }
            let planned = planned((report, said), sent)?;
            if !stays_gone(&planned)? {
                return Ok(all());
            }
            self.left_out.extend(left_out(&planned));
            self.pass(of_report, sent);
            return Ok((Vec::new(), false));
        }
        let Some(binding) = binding else {
            // What is not known to stand is stored anew, and never as a correction of it.
            return correction.map_or_else(|| Ok(all()), |one| Err(one.refused(Why::Gone)));
        };
        let takes = report.frame.takes(said);
        let settled = standing(report).all(|stored| {
            stored.finality != Finality::Open
                || sent.iter().all(|one| one.unit.said.what != stored.what)
        });
        let apart = correction.is_none() && of_another_device(report, (said, sent))?;
        let elsewhere = !takes
            && (settled
                || report.frame.is_of_another_specimen(said)
                || report.frame.is_at_two_times(said));
        if correction.is_none() && (elsewhere || (apart && settled)) {
            // The same test on another specimen, at another time or by another device is a result
            // of its own, unless it was taken back since.
            let late = late((report, said), sent);
            return late.map_or_else(|| Ok(all()), Err);
        }
        let place = if report.kind == REPORT {
            of_report
        } else {
            match first.entries.as_slice() {
                [(place, _, _)] => Some(*place),
                _ => None,
            }
        };
        let Some(place) = place else {
            return Err(correction.unwrap_or(first).refused(Why::Unpaired));
        };
        let update = Update { id, binding };
        self.revise(ingest, (row, report, said), (place, sent), update)
            .await
    }

    /// Takes in what the results `sent` of the entry at `place` change in
    /// `report`, whose composition `update` names, and returns as
    /// `Settling::change` does.
    async fn revise(
        &mut self,
        ingest: &Ingest<'_>,
        (row, report, said): (usize, &Report, &Frame),
        (place, sent): (usize, &[Sent<'_>]),
        update: Update,
    ) -> Result<(Vec<Digest>, bool), Unsettled> {
        let Some(first) = sent.first() else {
            return Ok((Vec::new(), false));
        };
        let takes = report.frame.takes(said);
        let correction = sent.iter().find(|one| one.reaches_back());
        let withdraws = sent.iter().find(|one| one.takes_back());
        if let Some(one) = withdraws.filter(|_| !takes) {
            return Err(one.refused(Why::OtherCollection));
        }
        let mut planned = planned((report, said), sent)?;
        self.left_out.extend(left_out(&planned));
        self.unkept |= takes && report.frame.is_added_to_by(said);
        // What was taken back before needs nothing more.
        planned.retain(|(one, _, plan)| {
            let again = one.withdraws() && matches!(plan, Some(Plan::Same | Plan::Older));
            if again {
                self.passed.extend(one.places());
            }
            !again
        });
        let leaves = planned
            .iter()
            .any(|(_, _, plan)| *plan == Some(Plan::Withdraw));
        let composition = Emptied::of(&update.binding, &update.id, first.sequence())?;
        if planned.is_empty()
            || leaves
                && self
                    .leave(ingest, (row, report, composition), (said, &planned))
                    .await?
        {
            self.pass(Some(place), sent);
            return Ok((Vec::new(), false));
        }
        let entries: Vec<usize> = sent.iter().flat_map(Sent::places).collect();
        let done = taken((report, said), (takes, withdraws.is_some()), &planned)
            .map_err(|why| correction.unwrap_or(first).refused(why))?;
        self.kept
            .extend(kept((place, report), (said, &done), &planned));
        if leaves && said.corrected.is_none() {
            // What is left of the report is not what was sent first.
            let status = self.kept.entry(place);
            status.or_insert_with(|| CORRECTED.to_owned());
        }
        let mut superseded = false;
        let (mut part, recorded) = match done {
            Taken::Nothing(part) => {
                superseded = true;
                (Some(part), (Vec::new(), false))
            }
            Taken::Apart => return Ok((every(sent), true)),
            Taken::Whole => (None, (every(sent), true)),
            Taken::Part(part, recorded) => (Some(part), (recorded, false)),
        };
        if let Some(part) = &mut part {
            part.gone = sent.iter().flat_map(Sent::gone).collect();
        }
        if said.time.is_none() {
            self.untimed.insert(place);
            if part.is_some() && report.frame.time.is_some() {
                self.stands_in.insert(place);
            }
        }
        // A correction of the time or the specimen alone changes no result, and is one.
        let moved = !takes && correction.is_some();
        let corrects = moved
            || leaves
            || planned
                .iter()
                .any(|(_, _, plan)| *plan == Some(Plan::Replace { corrects: true }));
        if !moved && !planned.iter().any(restates) {
            let altered = planned.iter().filter(|one| alters(one));
            let names = altered.map(|(one, _, _)| one.name()).collect();
            let addition = Addition {
                entries,
                names,
                superseded,
            };
            self.additions.insert(place, addition);
        }
        self.corrected
            .insert(place, (update, Correction { corrects, part }));
        Ok(recorded)
    }

    /// Takes the results `planned` withdraws out of `report`, whose `composition` it
    /// is, and returns whether nothing is left, so the composition goes.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a composition that would go and that somebody else
    /// wrote into, and that of the CDR when it cannot be read.
    async fn leave(
        &mut self,
        ingest: &Ingest<'_>,
        (row, report, mut composition): (usize, &Report, Emptied),
        (said, planned): (&Frame, &[Planned<'_, '_>]),
    ) -> Result<bool, Unsettled> {
        let leaving: Vec<&Sent<'_>> = planned
            .iter()
            .filter(|(_, _, plan)| *plan == Some(Plan::Withdraw))
            .map(|(one, _, _)| *one)
            .collect();
        self.taken_back.extend(leaving.iter().map(|one| TakenBack {
            row,
            report: (report.kind.clone(), report.id.clone()),
            said: one.unit.said.clone(),
            corrected: said.corrected.clone(),
        }));
        let goes = |stored: &Stored| leaving.iter().any(|one| one.unit.said.what == stored.what);
        let comes = planned
            .iter()
            .any(|(_, _, plan)| matches!(plan, None | Some(Plan::Anew)));
        if !comes && standing(report).all(goes) {
            if let Some(one) = leaving.first()
                && !composition.is_of(&report.hands, ingest).await?
            {
                return Err(one.refused(Why::Shared));
            }
            self.emptied.push(composition);
            return Ok(true);
        }
        // They leave the report, so the check that every result is kept passes them over.
        for one in &leaving {
            self.passed.extend(one.places());
        }
        Ok(false)
    }

    /// Passes over the entry at `place` and those of `sent`: the record holds
    /// already what they say, or nothing of it is to stand.
    fn pass(&mut self, place: Option<usize>, sent: &[Sent<'_>]) {
        self.passed.extend(place);
        self.passed.extend(sent.iter().flat_map(Sent::places));
    }
}
