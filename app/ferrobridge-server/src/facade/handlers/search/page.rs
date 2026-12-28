// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One page of a search: the matches of each declaration in turn, then what
//! stands below the drafts, with a lead of another lane before both.

use std::collections::BTreeSet;

use fhirconnect::engine::traverse::groups::Standing;
use fhirconnect::resolve::program::target::Target;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::laboratory_group::{Groups, Held};
use crate::facade::handlers::not_given::NotGiven;
use crate::facade::handlers::search::drafts;
use crate::facade::handlers::search::drafts::Drafts;
use crate::facade::handlers::search::drafts::Known;
use crate::facade::handlers::search::drafts::Met;
use crate::facade::handlers::search::entry::{Mapped, render_entry};
use crate::facade::handlers::search::orders_of;
use crate::facade::handlers::search::read_row;
use crate::facade::handlers::search::rows::matched;
use crate::facade::handlers::search::rows_of;
use crate::facade::handlers::search::{Plan, Row};
use crate::facade::reply::Refusal;
use crate::facade::search::aql;
use crate::facade::search::bundle::Match;
use crate::facade::search::cursor::Position;
use crate::facade::status;

/// One page of a search.
#[derive(Debug, Default)]
pub(super) struct Page {
    /// The matches it answers.
    pub(super) matches: Vec<Match>,
    /// Where the next page starts, when there is one.
    pub(super) next: Option<Position>,
    /// The entries its rows hold that match and are not in it.
    pub(super) left_out: LeftOut,
    /// The laboratory results its rows hold that match and say too little by
    /// themselves.
    pub(super) groups: Groups,
    /// The entries that match and are not given, each holding several values where
    /// its resource takes one.
    pub(super) not_given: Vec<NotGiven>,
    /// The drafts of each plan the page read whole, from its first row to its
    /// last.
    seen: Known,
}

/// How many entries that match a page leaves out, by the reason.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct LeftOut {
    /// Those about somebody else than the patient, so no resource of the
    /// patient.
    pub(super) somebody_else: usize,
    /// Those at a step of their activity that is none their context maps.
    pub(super) another_step: usize,
    /// Those that are no resource of the type, by any other condition of their
    /// context.
    pub(super) not_admitted: usize,
}

impl LeftOut {
    /// Counts `entry` when it is no resource of `plan`, and says whether it is
    /// none.
    fn takes(&mut self, plan: &Plan<'_>, entry: &Entry) -> bool {
        let reason = if !entry.is_about_patient() {
            &mut self.somebody_else
        } else if entry.is_admitted() {
            return false;
        } else if matches!(entry.standing(), Some(Standing::Member | Standing::Untold)) {
            // Counted with the report it is in ([`Groups`]).
            return true;
        } else if by_step(plan) {
            &mut self.another_step
        } else {
            &mut self.not_admitted
        };
        *reason = reason.saturating_add(1);
        true
    }

    /// Adds what another page leaves out.
    fn add(&mut self, other: Self) {
        self.somebody_else = self.somebody_else.saturating_add(other.somebody_else);
        self.another_step = self.another_step.saturating_add(other.another_step);
        self.not_admitted = self.not_admitted.saturating_add(other.not_admitted);
    }
}

/// A page with what the search read to answer it.
pub(super) struct Answered<'a> {
    /// The page.
    pub(super) page: Page,
    /// Every plan of the search, those of the versions named below a draft
    /// last.
    pub(super) plans: Vec<Plan<'a>>,
    /// The drafts the search met.
    pub(super) met: Met,
}

/// Reads one page, starting at `start`, of at most `size` matches.
///
/// Each entry of the program's archetype is a resource of its own, and a row
/// answers the entries [`matched`] finds in it, each with the resources of
/// the searched type its mapping creates; `skip` and the room count every
/// resource answered. A query that binds a node
/// answers a row per matching node, so the rows of one composition sit
/// together under the composition-level order, and an entry a row of the
/// page already answered is passed over. Each query asks one row more than
/// the page still has room for. A page with no room left ends at the first
/// entry it cannot hold: the next page starts at the first row of that
/// entry's composition and skips the entries of it this page answered, and a
/// declaration that runs out hands over to the next one at its first row. An
/// entry about somebody else than the patient, or one the condition of its
/// context does not admit, takes no room and is counted.
/// One that holds several values where its resource takes one takes no room and
/// is named.
///
/// A draft among the rows takes no room either and is kept apart, but it is a
/// row, so an offset counts it.
async fn page(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    start: Position,
    size: u32,
) -> Result<Page, Refusal> {
    let mut tally = Tally {
        matches: Vec::new(),
        not_given: Vec::new(),
        room: usize::try_from(size).unwrap_or(usize::MAX),
        skip: start.skip,
    };
    let mut left_out = LeftOut::default();
    let mut groups = Groups::default();
    let mut seen = Known::new();
    let mut offset = start.offset;
    for (index, plan) in plans.iter().enumerate().skip(start.declaration) {
        let Some(conditions) = plan.conditions.as_ref() else {
            offset = 0;
            tally.skip = 0;
            continue;
        };
        let mut held: BTreeSet<(String, usize)> = BTreeSet::new();
        let mut current = Reading::default();
        let latest = plan.taking_drafts_in();
        let whole = offset == 0;
        let mut drafts = Vec::new();
        loop {
            let mut fetch = i64::try_from(tally.room.saturating_add(1)).unwrap_or(i64::MAX);
            if !drafts.is_empty() {
                // A record with many drafts is read in the largest pages, not a few rows at a time.
                fetch = fetch.max(i64::from(facade.search_limits().max_count));
            }
            let request = match latest {
                Some(latest) => aql::drafts::latest_request(
                    &latest.scope,
                    &latest.every,
                    &plan.order,
                    offset,
                    fetch,
                ),
                None => aql::rows_request(conditions, &plan.order, offset, fetch),
            };
            let rows = rows_of(client, &request, status::of_query_refusal).await?;
            let fetched = i64::try_from(rows.len()).unwrap_or(i64::MAX);
            let rows: Vec<_> = if latest.is_some() {
                drafts::apart(rows, &mut drafts)?
            } else {
                rows.into_iter().enumerate().collect()
            };
            if latest.is_some() && whole && fetched < fetch {
                seen.insert(index, Drafts::of(std::mem::take(&mut drafts)));
            }
            let orders = orders_of(facade, client, plan, &rows).await;
            for (position, row) in &rows {
                let position = *position;
                let at = offset.saturating_add(i64::try_from(position).unwrap_or(i64::MAX));
                let read = read_row(facade, plan, row, position)?;
                current.follow(read.version.value(), at);
                for entry in matched(plan, &read, row, position)? {
                    if !held.insert((current.version.clone(), entry.ordinal())) {
                        continue;
                    }
                    let standing = standing_of(plan, &entry);
                    if left_out.takes(plan, &entry) {
                        groups
                            .take((facade, client), held_in(&read), (&entry, standing))
                            .await?;
                        continue;
                    }
                    let mapped = render_entry(facade, client, plan, &read, &entry, &orders).await?;
                    let standing = standing.filter(|_| mapped.gives());
                    groups
                        .take((facade, client), held_in(&read), (&entry, standing))
                        .await?;
                    if !tally.hold(mapped, &mut current) {
                        return Ok(Page {
                            matches: tally.matches,
                            next: Some(Position {
                                declaration: index,
                                offset: current.first_row,
                                skip: current.answered,
                            }),
                            left_out,
                            groups,
                            not_given: tally.not_given,
                            seen,
                        });
                    }
                }
            }
            if fetched < fetch {
                break;
            }
            offset = offset.saturating_add(fetched);
        }
        offset = 0;
        tally.skip = 0;
    }
    Ok(Page {
        matches: tally.matches,
        next: None,
        left_out,
        groups,
        not_given: tally.not_given,
        seen,
    })
}

/// Reads one page over `plans`, one for each declaration, and over what
/// stands below the drafts they meet: the finished versions and the drafts
/// that go out as such, read by name after every other match.
///
/// A plan whose rows say which are drafts, read whole, has named them all
/// itself. The CDR is asked for the drafts of any other: beside the page where
/// that is known before it is read, and after it where the page ended first,
/// so a page that ends early still tells of every draft.
pub(super) async fn page_below_drafts<'a>(
    facade: &Facade,
    client: &CdrClient,
    plans: Vec<Plan<'a>>,
    start: Position,
    size: u32,
) -> Result<Answered<'a>, Refusal> {
    let own = plans.len();
    let (mut answered, known, from) = if start.declaration < own {
        let (mut answered, mut known) = tokio::try_join!(
            page(facade, client, &plans, start, size),
            drafts::ahead(client, &plans, start),
        )?;
        known.append(&mut answered.seen);
        (answered, known, Position::START)
    } else {
        let from = Position {
            declaration: start.declaration.saturating_sub(own),
            ..start
        };
        (Page::default(), Known::new(), from)
    };
    let (named, met) = drafts::below(client, &plans, known).await?;
    if answered.next.is_none() {
        let taken = u32::try_from(answered.matches.len()).unwrap_or(u32::MAX);
        let last = page(facade, client, &named, from, size.saturating_sub(taken)).await?;
        answered.matches.extend(last.matches);
        answered.not_given.extend(last.not_given);
        answered.next = last.next.map(|position| Position {
            declaration: position.declaration.saturating_add(own),
            ..position
        });
        answered.left_out.add(last.left_out);
        answered.groups.add(last.groups);
    }
    Ok(Answered {
        page: answered,
        plans: plans.into_iter().chain(named).collect(),
        met,
    })
}

/// Reads one page of a search opened with `lead`, starting at `start`, of
/// at most `size` matches: the lead from the index a cursor's declaration
/// `0` names, then the declarations' matches.
pub(super) async fn page_led<'a>(
    facade: &Facade,
    client: &CdrClient,
    plans: Vec<Plan<'a>>,
    lead: &[Match],
    start: Position,
    size: u32,
) -> Result<Answered<'a>, Refusal> {
    let (mut matches, room, from) = if start.declaration == 0 {
        let first = usize::try_from(start.offset).unwrap_or(usize::MAX);
        let room = usize::try_from(size).unwrap_or(usize::MAX);
        let taken: Vec<Match> = lead.iter().skip(first).take(room).cloned().collect();
        let next = first.saturating_add(taken.len());
        if next < lead.len() {
            let (named, met) = drafts::below(client, &plans, Known::new()).await?;
            let page = Page {
                matches: taken,
                next: Some(Position {
                    declaration: 0,
                    offset: i64::try_from(next).unwrap_or(i64::MAX),
                    skip: 0,
                }),
                ..Page::default()
            };
            return Ok(Answered {
                page,
                plans: plans.into_iter().chain(named).collect(),
                met,
            });
        }
        let left = room.saturating_sub(taken.len());
        (
            taken,
            u32::try_from(left).unwrap_or(u32::MAX),
            Position::START,
        )
    } else {
        (
            Vec::new(),
            size,
            Position {
                declaration: start.declaration.saturating_sub(1),
                ..start
            },
        )
    };
    let mut answered = page_below_drafts(facade, client, plans, from, room).await?;
    matches.append(&mut answered.page.matches);
    answered.page.matches = matches;
    answered.page.next = answered.page.next.map(|position| Position {
        declaration: position.declaration.saturating_add(1),
        ..position
    });
    Ok(answered)
}

/// What a page holds and has still to pass over.
#[derive(Debug)]
struct Tally {
    /// The resources the page answers.
    matches: Vec<Match>,
    /// The entries it names in place of their resources.
    not_given: Vec<NotGiven>,
    /// How many more the page holds.
    room: usize,
    /// How many resources still to pass over, already answered by an
    /// earlier page.
    skip: usize,
}

impl Tally {
    /// Holds what one entry of the composition `current` reads comes to, or
    /// returns `false` at the first resource the page has no room left for.
    fn hold(&mut self, mapped: Mapped, current: &mut Reading) -> bool {
        match mapped {
            Mapped::Given(units) => units.into_iter().all(|unit| self.take(unit, current)),
            Mapped::NotGiven(entry) => {
                self.name(entry, current);
                true
            }
        }
    }

    /// Names an `entry` of the composition `current` reads that is not given,
    /// unless an earlier page did. It takes no room, and the next page passes over
    /// it as over an answered resource.
    fn name(&mut self, entry: NotGiven, current: &mut Reading) {
        current.answered = current.answered.saturating_add(1);
        if self.skip > 0 {
            self.skip = self.skip.saturating_sub(1);
        } else {
            self.not_given.push(entry);
        }
    }

    /// Counts one resource of the composition `current` reads: passes over
    /// it, or answers it, or returns `false` when the page has no room left.
    fn take(&mut self, unit: Match, current: &mut Reading) -> bool {
        if self.skip > 0 {
            self.skip = self.skip.saturating_sub(1);
            current.answered = current.answered.saturating_add(1);
            return true;
        }
        if self.room == 0 {
            return false;
        }
        self.matches.push(unit);
        current.answered = current.answered.saturating_add(1);
        self.room = self.room.saturating_sub(1);
        true
    }
}

/// The composition a page is reading the rows of.
#[derive(Debug, Default)]
struct Reading {
    /// Its version uid.
    version: String,
    /// The offset of its first row.
    first_row: i64,
    /// How many of its entries this page answered, named or skipped.
    answered: usize,
}

impl Reading {
    /// Starts on the composition of `version` at the row `at`, unless it is
    /// the one being read.
    fn follow(&mut self, version: &str, at: i64) {
        if self.version != version {
            *self = Self {
                version: version.to_owned(),
                first_row: at,
                answered: 0,
            };
        }
    }
}

/// Whether the context of `plan` takes the entries of its archetype by the step
/// of their activity, so one it leaves out is at another step or at none.
fn by_step(plan: &Plan<'_>) -> bool {
    let condition = plan.program.program().openehr_condition();
    condition.is_some_and(|condition| {
        condition
            .attributes()
            .iter()
            .any(|attribute| match attribute {
                Target::Openehr(target) => target.path().to_string().contains("ism_transition"),
                Target::Fhir(_) => false,
            })
    })
}

/// Returns how `entry` stands to the results beside it where that makes a
/// difference to the answer: `plan` leaves out the results that belong to another
/// one, and `entry` is not the one they belong to.
fn standing_of(plan: &Plan<'_>, entry: &Entry) -> Option<Standing> {
    entry
        .standing()
        .filter(|standing| *standing != Standing::Own)
        .filter(|_| plan.program.program().openehr_condition().is_some())
        .filter(|_| entry.is_about_patient())
}

/// Returns the composition of the row `read`.
fn held_in(read: &Row) -> Held<'_> {
    Held {
        ehr_id: &read.ehr_id,
        version: &read.version,
        composition: &read.composition,
    }
}
