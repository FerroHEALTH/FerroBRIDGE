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
//! A step that ended an order ends it for good: "`CANCELLED`, `ABORTED`,
//! `COMPLETED` are all terminal states" (RM EHR 1.1.0, §The Standard Instruction
//! State Machine). So once there is one, no other step counts, whatever its
//! time says: a booking for next month does not outlive its cancellation today.
//!
//! A link is read in the version it names, and what it reaches there is
//! followed to the version that is asked about: the same place or the same
//! path may hold another order by then. That a step is of an order is certain
//! or a guess. It is certain in the version the link names, by an equal `uid`
//! and by the same content; two orders with different `uid`s are never one. It
//! is a guess when the order is the only one that changed, and when the link
//! names no version. A guess may say that an order is under way and never that
//! it ended or was put off, which nobody then knows. No specification governs
//! the following: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the steps are read from canonical JSON, the value seam of this crate"
)]

use std::collections::BTreeMap;

use openehr_its::json::from_canonical_value;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::paths::RmPath;
use openehr_rm::v1_2::paths::select_children;
use serde_json::Value;

use crate::index::matching::node_id_matches;

/// The terminology the instruction states are codes of.
const OPENEHR: &str = "openehr";

/// The instruction states no transition leaves: cancelled, aborted and
/// completed.
const TERMINAL: [&str; 3] = ["528", "531", "532"];

/// The instruction states of an order that goes on: active, initial, planned
/// and scheduled.
const UNDER_WAY: [&str; 4] = ["245", "524", "526", "529"];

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

impl Step {
    /// Whether the step ended its order for good.
    fn ends(&self) -> bool {
        self.state.terminology == OPENEHR && TERMINAL.contains(&self.state.code.as_str())
    }

    /// Whether the step says that its order goes on.
    fn goes_on(&self) -> bool {
        self.state.terminology == OPENEHR && UNDER_WAY.contains(&self.state.code.as_str())
    }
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
    /// The version that holds the instruction, or its versioned object alone.
    named: String,
    /// Where the instruction stands in it, when the link says so.
    path: Option<String>,
    /// The activity it carries out (`INSTRUCTION_DETAILS.activity_id`).
    activity: String,
    /// Whether the version it stands in is a draft.
    draft: bool,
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
    /// Whether that version is a draft, `incomplete` or `abandoned` (RM Common
    /// 1.1.0, §Version Lifecycle).
    pub draft: bool,
}

impl Act {
    /// Returns the version its link names, or the versioned object alone when
    /// it names no version.
    #[must_use]
    pub fn named(&self) -> &str {
        &self.named
    }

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
            named: id.to_owned(),
            path: text(link.get("path")).map(str::to_owned),
            activity: activity.to_owned(),
            draft: source.draft,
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
    /// A step was recorded for the activity: the latest of those that ended it,
    /// or the latest of all when none did. There are several only when neither
    /// their times nor their commits say which is later.
    Latest(Vec<Step>),
    /// The record was asked, and no step names the activity.
    NoneFound,
    /// Nobody knows: the record was not asked, a step does not say which of the
    /// activities it carries out, a step that may be of the activity ended it or
    /// put it off, or a draft stands over a finished step.
    Unknown,
}

/// One entry of a composition that orders something: an `INSTRUCTION`, or one
/// `ACTIVITY` of it.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    /// The whole composition, in canonical JSON. One that lacks an order beside
    /// the entry cannot say that a step is of that other order.
    pub composition: &'a Value,
    /// The composition's version.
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
    /// `others` holds the other versions of the composition the steps name
    /// ([`Act::named`]), by their uid. A step whose version is not there leaves
    /// the answer unknown.
    #[must_use]
    pub fn later(&self, acts: &Acts, others: &BTreeMap<String, Value>) -> Vec<Later> {
        let instructions = instructions(self.composition);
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
        asked
            .into_iter()
            .map(|activity| self.became((instruction, activity), acts, others))
            .collect()
    }

    /// Returns what became of `activity` of `instruction`.
    fn became(
        &self,
        (instruction, activity): (&Value, &Value),
        acts: &Acts,
        others: &BTreeMap<String, Value>,
    ) -> Later {
        let (read, whole) = match acts {
            Acts::All(read) => (read, true),
            Acts::Newest(read) => (read, false),
            Acts::NotAsked => return Later::Unknown,
        };
        let mut steps = Steps::default();
        for act in read.iter().filter(|act| {
            container_of(&act.named) == container_of(self.uid)
                && !(act.draft && first_version(&act.step.version))
        }) {
            match self.reached(act, (instruction, activity), others) {
                Reach::Another => {}
                // NOTE: our own design; a draft over a finished version hides what that one says.
                _ if act.draft => return Later::Unknown,
                Reach::It => steps.certain.push(&act.step),
                Reach::Guess => steps.guessed.push(&act.step),
                Reach::Unclear => steps.unclear.push(&act.step),
            }
        }
        steps.say(whole)
    }

    /// Returns whether `act` carries out `activity` of `instruction`.
    fn reached(
        &self,
        act: &Act,
        (instruction, activity): (&Value, &Value),
        others: &BTreeMap<String, Value>,
    ) -> Reach {
        let path = act
            .path
            .as_deref()
            .filter(|path| !path.trim_matches('/').is_empty());
        let versioned = act.named.contains("::");
        let named = if act.named == self.uid {
            self.composition
        } else if versioned {
            let Some(other) = others.get(&act.named) else {
                return Reach::Unclear;
            };
            other
        } else if path.is_some_and(lasts) {
            self.composition
        } else {
            return Reach::Unclear;
        };
        let stood = instructions(named);
        // A version that holds one order leaves no choice, however the link spells it.
        let path = path.filter(|_| !versioned || stood.len() > 1);
        let Some(ordered) = node_named(named, path, &stood) else {
            return Reach::Unclear;
        };
        let now = instructions(self.composition);
        let order = match followed((&stood, ordered), (&now, instruction)) {
            // The order a link without a version meant may be gone, and this one in its place.
            Reach::It if !versioned => Reach::Guess,
            reach => reach,
        };
        if matches!(order, Reach::Another | Reach::Unclear) {
            return order;
        }
        let stood = activities(ordered);
        // An instruction of one activity leaves no choice, however the link spells it.
        let path = (stood.len() > 1).then_some(act.activity.as_str());
        let Some(carried) = node_named(ordered, path, &stood) else {
            return Reach::Unclear;
        };
        let now = activities(instruction);
        match followed((&stood, carried), (&now, activity)) {
            Reach::It => order,
            // The only activity of one order is that of its other versions.
            Reach::Guess if stood.len() == 1 && now.len() == 1 => order,
            reach => reach,
        }
    }
}

/// The steps that are, or may be, of one activity.
#[derive(Default)]
struct Steps<'a> {
    /// Those that are of it.
    certain: Vec<&'a Step>,
    /// Those that are of it by a guess ([`Reach::Guess`]).
    guessed: Vec<&'a Step>,
    /// Those that do not say whether they are.
    unclear: Vec<&'a Step>,
}

impl Steps<'_> {
    /// Returns what the steps say; `whole` is whether they are all there are.
    ///
    /// A certain end stands whatever a step that is not certain says, unless
    /// that one ended the order in another way and may be the later of the two.
    fn say(&self, whole: bool) -> Later {
        let ends: Vec<&Step> = self
            .certain
            .iter()
            .copied()
            .filter(|step| step.ends())
            .collect();
        let doubted = self
            .guessed
            .iter()
            .chain(&self.unclear)
            .filter(|step| step.ends())
            .any(|step| {
                !ends
                    .iter()
                    .any(|end| end.state == step.state || follows(end, step))
            });
        if doubted {
            return Later::Unknown;
        }
        if !ends.is_empty() {
            return Later::Latest(latest(&ends).into_iter().cloned().collect());
        }
        // Without an end, an older step that was not read may have ended it.
        if !whole || !self.unclear.is_empty() {
            return Later::Unknown;
        }
        let known = latest(&self.certain);
        if self.guessed.is_empty() {
            return if known.is_empty() {
                Later::NoneFound
            } else {
                Later::Latest(known.into_iter().cloned().collect())
            };
        }
        let every: Vec<&Step> = self.certain.iter().chain(&self.guessed).copied().collect();
        let all = latest(&every);
        // The answer has to hold with the guessed steps and without them.
        let told = all == known || all.iter().chain(&known).all(|step| step.goes_on());
        if told {
            Later::Latest(all.into_iter().cloned().collect())
        } else {
            Later::Unknown
        }
    }
}

/// Returns the steps of `steps` that none of them follows.
fn latest<'a>(steps: &[&'a Step]) -> Vec<&'a Step> {
    steps
        .iter()
        .copied()
        .filter(|step| !steps.iter().any(|other| follows(other, step)))
        .collect()
}

/// Whether a link names an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// It names it.
    It,
    /// It names it as far as anyone can tell: the order is the only one that
    /// changed, or the link names no version.
    Guess,
    /// It names another.
    Another,
    /// It does not say which.
    Unclear,
}

/// Returns the one of `among` that `path` names from `root`; with no path the
/// only one there is.
fn node_named<'v>(root: &'v Value, path: Option<&str>, among: &[&'v Value]) -> Option<&'v Value> {
    let found = match path {
        // NOTE: a path that does not read names nothing, which leaves the order unclear.
        Some(path) => nodes_at(root, &path.parse::<RmPath>().ok()?),
        None => among.to_vec(),
    };
    let [one] = found.as_slice() else {
        return None;
    };
    among
        .iter()
        .copied()
        .find(|node| core::ptr::eq(*node, *one))
}

/// Returns the nodes at `path` from `root`, an archetype by its interface
/// form: a link may say `care_plan_request.v0` where the data says
/// `care_plan_request.v0.0.1-alpha`.
fn nodes_at<'v>(root: &'v Value, path: &RmPath) -> Vec<&'v Value> {
    let mut found = vec![root];
    for segment in &path.segments {
        let mut any = segment.clone();
        let wanted = any.predicate.archetype_node_id.take();
        found = found
            .into_iter()
            .flat_map(|node| select_children(node, &any))
            .filter(|node| {
                wanted.as_deref().is_none_or(|wanted| {
                    text(node.get("archetype_node_id"))
                        .is_some_and(|carried| node_id_matches(wanted, carried))
                })
            })
            .collect();
    }
    found
}

/// Whether `path` names its node by what it is and never by its place, so
/// that it may be read in another version than the one it was written for.
fn lasts(path: &str) -> bool {
    path.parse::<RmPath>().is_ok_and(|path| {
        path.segments
            .iter()
            .all(|segment| segment.predicate.position.is_none())
    })
}

/// Returns whether `one`, which stood among `stood`, is `asked`, which stands
/// among `now` in this or another version.
///
/// A node with the same `uid` or the same content is the same one, and one with
/// another `uid` never is. One that changed is guessed to be `asked` when it is
/// the only one that is gone and `asked` the only one that is new.
fn followed((stood, one): (&[&Value], &Value), (now, asked): (&[&Value], &Value)) -> Reach {
    if now.iter().any(|node| core::ptr::eq(*node, one)) {
        return if core::ptr::eq(one, asked) {
            Reach::It
        } else {
            Reach::Another
        };
    }
    let is_asked = same(one, asked);
    let twins = |among: &[&Value]| among.iter().filter(|node| same(node, one)).count();
    if is_asked {
        return if twins(stood) == 1 && twins(now) == 1 {
            Reach::It
        } else {
            Reach::Unclear
        };
    }
    let renamed = uid_of(one)
        .zip(uid_of(asked))
        .is_some_and(|(one, asked)| one != asked);
    if renamed || twins(now) > 0 || stood.iter().any(|node| same(node, asked)) {
        return Reach::Another;
    }
    let missing = |from: &[&Value], other: &[&Value]| {
        from.iter()
            .filter(|node| !other.iter().any(|kept| same(node, kept)))
            .count()
    };
    let kind = |node: &Value| text(node.get("archetype_node_id")).map(str::to_owned);
    if missing(stood, now) == 1 && missing(now, stood) == 1 && kind(one) == kind(asked) {
        Reach::Guess
    } else {
        Reach::Unclear
    }
}

/// Whether two nodes of two versions are one: by their `uid` when both have one,
/// and otherwise by all else they hold.
fn same(one: &Value, other: &Value) -> bool {
    match (uid_of(one), uid_of(other)) {
        (Some(one), Some(other)) => one == other,
        _ => content(one) == content(other),
    }
}

/// Returns what `node` holds beside its `uid`, which it may have been given
/// since.
fn content(node: &Value) -> BTreeMap<&str, &Value> {
    let members = node.as_object().into_iter().flatten();
    members
        .filter(|(name, _)| *name != "uid")
        .map(|(name, value)| (name.as_str(), value))
        .collect()
}

/// Returns the `uid` of `node` (RM Common 1.1.0, `LOCATABLE.uid`).
fn uid_of(node: &Value) -> Option<&str> {
    text(node.pointer("/uid/value"))
}

/// Whether `version` is the first of its versioned object, with none below it.
fn first_version(version: &str) -> bool {
    version.rsplit("::").next() == Some("1")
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

/// Returns every `INSTRUCTION` of `composition`, in document order.
fn instructions(composition: &Value) -> Vec<&Value> {
    let mut found = Vec::new();
    collect(composition, &mut found);
    found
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
