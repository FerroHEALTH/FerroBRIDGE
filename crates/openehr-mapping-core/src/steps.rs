// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What later `ACTION`s say of what an `INSTRUCTION` ordered.
//!
//! An `INSTRUCTION` holds what was asked and never what became of it: that
//! stands in the `ACTION`s recorded after it, each of which may name the
//! instruction it carries out in its `instruction_details` (RM EHR 1.1.0,
//! `INSTRUCTION_DETAILS`). [`Request::later`] matches the two and answers for
//! every `ACTIVITY` apart.
//!
//! It gives each step as the record has it. Which step ends an order is for
//! the mapping that reads the answer, since a step means what its archetype
//! says. No specification governs the matching where a link is loose: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "the steps are read from canonical JSON, the value seam of this crate"
)]

use openehr_its::json::from_canonical_value;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::paths::RmPath;
use openehr_rm::v1_2::paths::items_at_path;
use serde_json::Value;

/// A code and the terminology it is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// The `terminology_id`, `openehr` or `local`.
    pub terminology: String,
    /// The `code_string`.
    pub code: String,
}

/// One step an `ACTION` recorded.
#[derive(Clone, PartialEq)]
pub struct Step {
    /// The state the step led to (`ISM_TRANSITION.current_state`), a code of
    /// the openEHR terminology's group "instruction states".
    pub state: Code,
    /// The step of the archetype's careflow (`careflow_step`), when it names
    /// one.
    pub careflow: Option<Code>,
    /// The words of the careflow step.
    pub words: Option<String>,
    /// When it was done (`ACTION.time`).
    pub time: DvDateTime,
    /// When its composition was committed, when the caller knows.
    pub committed: Option<DvDateTime>,
    /// The version its composition was read from.
    pub version: String,
}

impl core::fmt::Debug for Step {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Step")
            .field("state", &self.state)
            .field("careflow", &self.careflow)
            .finish_non_exhaustive()
    }
}

/// One `ACTION` that names the `INSTRUCTION` it carries out.
#[derive(Clone, PartialEq)]
pub struct Act {
    /// The versioned object that holds the instruction.
    container: String,
    /// Where the instruction stands in it, when the link says so.
    path: Option<String>,
    /// The activity it carries out (`INSTRUCTION_DETAILS.activity_id`).
    activity: String,
    /// What it recorded.
    step: Step,
}

impl core::fmt::Debug for Act {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Act")
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

/// An `ACTION` whose link or transition is not what the reference model asks
/// for, by the attribute at fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an ACTION has no readable {0}")]
pub struct Unreadable(pub &'static str);

/// Where an `ACTION` was read from.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// The version of its composition.
    pub version: &'a str,
    /// When that version was committed, as the record writes it.
    pub committed: Option<&'a str>,
}

impl Act {
    /// Reads an `ACTION` in canonical JSON, `None` for one that names no
    /// instruction.
    ///
    /// # Errors
    ///
    /// Returns [`Unreadable`] when it names one and lacks what the reference
    /// model makes mandatory.
    pub fn of_action(action: &Value, source: Source<'_>) -> Result<Option<Self>, Unreadable> {
        let Some(details) = action
            .get("instruction_details")
            .filter(|details| !details.is_null())
        else {
            return Ok(None);
        };
        let transition = action
            .get("ism_transition")
            .ok_or(Unreadable("ism_transition"))?;
        let time = action.get("time").ok_or(Unreadable("time"))?;
        Self::read(details, transition, time, source).map(Some)
    }

    /// Reads the three attributes of an `ACTION` a query selects: its
    /// `instruction_details`, its `ism_transition` and its `time`.
    ///
    /// # Errors
    ///
    /// Returns [`Unreadable`] when one lacks what the reference model makes
    /// mandatory.
    pub fn read(
        details: &Value,
        transition: &Value,
        time: &Value,
        source: Source<'_>,
    ) -> Result<Self, Unreadable> {
        let link = details
            .get("instruction_id")
            .ok_or(Unreadable("instruction_details/instruction_id"))?;
        let id = text(link.pointer("/id/value"))
            .ok_or(Unreadable("instruction_details/instruction_id/id"))?;
        let activity = text(details.get("activity_id"))
            .ok_or(Unreadable("instruction_details/activity_id"))?;
        let state = transition
            .get("current_state")
            .and_then(code)
            .ok_or(Unreadable("ism_transition/current_state"))?;
        let careflow = transition.get("careflow_step");
        Ok(Self {
            container: container_of(id).to_owned(),
            path: text(link.get("path")).map(str::to_owned),
            activity: activity.to_owned(),
            step: Step {
                state,
                careflow: careflow.and_then(code),
                words: careflow
                    .and_then(|step| text(step.get("value")))
                    .map(str::to_owned),
                time: from_canonical_value(time).map_err(|_undecoded| Unreadable("time"))?,
                committed: source.committed.and_then(moment),
                version: source.version.to_owned(),
            },
        })
    }
}

/// The `ACTION`s a caller read for its requests.
#[derive(Debug, Clone, PartialEq)]
pub enum Acts {
    /// Every one there is.
    All(Vec<Act>),
    /// The newest by `ACTION.time`, and there are more.
    Newest(Vec<Act>),
    /// The record was not asked, or did not answer.
    NotAsked,
}

/// What became of one activity.
#[derive(Debug, Clone, PartialEq)]
pub enum Later {
    /// A step was recorded for the activity: the latest one, whether or not it
    /// ends it. There are several only when neither their times nor their
    /// commits say which is later.
    Latest(Vec<Step>),
    /// The record was asked, and no step names the activity.
    NoneFound,
    /// Nobody knows: the record was not asked, or a step names the
    /// composition and not which of its activities it carries out.
    Unknown,
}

/// One entry of a composition that orders something: an `INSTRUCTION`, or one
/// `ACTIVITY` of it.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    /// The composition, in canonical JSON.
    pub composition: &'a Value,
    /// The composition's version or its versioned object.
    pub uid: &'a str,
    /// The entry, a node of `composition` itself and never a copy of one.
    pub entry: &'a Value,
}

impl core::fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Request")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

impl Request<'_> {
    /// Returns what became of each activity of the entry, in its order; none
    /// for an entry that orders nothing.
    ///
    /// A step belongs to the request when it names its versioned object,
    /// whichever version, and the instruction and the activity by any path
    /// that reaches them.
    #[must_use]
    pub fn later(&self, acts: &Acts) -> Vec<Later> {
        let mut instructions = Vec::new();
        collect(self.composition, &mut instructions);
        let holding = instructions.iter().find_map(|instruction| {
            let held = activities(instruction);
            if core::ptr::eq(*instruction, self.entry) {
                return Some((*instruction, held));
            }
            let own = held
                .into_iter()
                .find(|activity| core::ptr::eq(*activity, self.entry))?;
            Some((*instruction, vec![own]))
        });
        let Some((instruction, asked)) = holding else {
            return Vec::new();
        };
        let alone = instructions.len() == 1;
        asked
            .into_iter()
            .map(|activity| self.became((instruction, alone), activity, acts))
            .collect()
    }

    /// Returns what became of `activity` of `instruction`, which stands
    /// `alone` when the composition has no other.
    fn became(&self, (instruction, alone): (&Value, bool), activity: &Value, acts: &Acts) -> Later {
        let (read, whole) = match acts {
            Acts::All(read) => (read, true),
            Acts::Newest(read) => (read, false),
            Acts::NotAsked => return Later::Unknown,
        };
        let one = activities(instruction).len() == 1;
        let mut steps = Vec::new();
        for act in read
            .iter()
            .filter(|act| act.container == container_of(self.uid))
        {
            let mut reach = reaches(self.composition, act.path.as_deref(), instruction, alone);
            if reach == Reach::It {
                reach = reaches(instruction, Some(&act.activity), activity, one);
            }
            match reach {
                Reach::It => steps.push(&act.step),
                Reach::Another => {}
                Reach::Unclear => return Later::Unknown,
            }
        }
        if steps.is_empty() {
            return if whole {
                Later::NoneFound
            } else {
                Later::Unknown
            };
        }
        let latest = steps
            .iter()
            .filter(|step| !steps.iter().any(|other| follows(other, step)));
        Later::Latest(latest.map(|step| Step::clone(step)).collect())
    }
}

/// Whether a path names a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// It names it.
    It,
    /// It names another.
    Another,
    /// It names no node, or more than one.
    Unclear,
}

/// Returns whether `path` from `root` names `node`, which is `alone` when
/// `root` holds no other of its kind.
#[expect(
    clippy::disallowed_methods,
    reason = "the path is the record's own, in the terms of the data; one that names no node of it is unclear, never another order"
)]
fn reaches(root: &Value, path: Option<&str>, node: &Value, alone: bool) -> Reach {
    // NOTE: our own design; a link that names no node of this version, as one to an earlier version
    // may, can only mean the one there is.
    if alone {
        return Reach::It;
    }
    let parsed = path.and_then(|path| path.parse::<RmPath>().ok());
    let found = parsed.map_or_else(Vec::new, |path| items_at_path(root, &path));
    let named = found.iter().any(|one| core::ptr::eq(*one, node));
    match (found.len(), named) {
        (1, true) => Reach::It,
        (0, _) | (_, true) => Reach::Unclear,
        (_, false) => Reach::Another,
    }
}

/// Whether `step` came after `other`: by its time, and by its commit when the
/// two times are one.
fn follows(step: &Step, other: &Step) -> bool {
    match (
        other.time.less_than(&step.time),
        step.time.less_than(&other.time),
    ) {
        (Some(true), _) => true,
        (Some(false), Some(false)) => other
            .committed
            .as_ref()
            .zip(step.committed.as_ref())
            .is_some_and(|(other, step)| other.less_than(step) == Some(true)),
        _ => false,
    }
}

/// Collects every `INSTRUCTION` of `value`, in document order.
fn collect<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(members) => {
            if text(members.get("_type")) == Some("INSTRUCTION") {
                found.push(value);
                return;
            }
            for member in members.values() {
                collect(member, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect(item, found);
            }
        }
        _ => {}
    }
}

/// Returns the activities of `instruction`.
fn activities(instruction: &Value) -> Vec<&Value> {
    instruction
        .get("activities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect()
}

/// Returns the versioned object a version uid or an object id names: a version
/// is `object_id::creating_system_id::version_tree_id` (BASE
/// `OBJECT_VERSION_ID`).
fn container_of(uid: &str) -> &str {
    uid.split_once("::").map_or(uid, |(container, _)| container)
}

/// Returns the text `value` holds.
fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// Returns the `defining_code` of `coded`.
fn code(coded: &Value) -> Option<Code> {
    Some(Code {
        terminology: text(coded.pointer("/defining_code/terminology_id/value"))?.to_owned(),
        code: text(coded.pointer("/defining_code/code_string"))?.to_owned(),
    })
}

/// Returns the instant `written` is.
fn moment(written: &str) -> Option<DvDateTime> {
    // NOTE: a commit time only orders two steps of one time, so one that does not read is absent.
    from_canonical_value(&serde_json::json!({ "_type": "DV_DATE_TIME", "value": written })).ok()
}
