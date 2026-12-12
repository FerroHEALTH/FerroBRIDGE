// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The placement of one segment in the segment-group tree: the open group
//! instances and the node that can hold the segment next.

use hl7v2_types::model::{Group, GroupKind, Max, Node};

use crate::parse::profile::Profile;
use crate::parse::{Frame, Instance, Item, Placed};

impl Frame {
    /// The frame of the top level of a structure of `version`, its members'
    /// minimums read through `profile`.
    pub(super) fn root(
        nodes: &'static [Node],
        profile: &'static Profile,
        version: &'static str,
    ) -> Self {
        Self {
            profile,
            version,
            nodes,
            group: None,
            occurrence: 0,
            at: 0,
            counts: vec![0; nodes.len()],
            items: Vec::new(),
        }
    }

    /// The frame of a new instance of `group`, inside this frame.
    fn instance(&self, group: &'static Group, occurrence: usize) -> Self {
        Self {
            profile: self.profile,
            version: self.version,
            nodes: group.children,
            group: Some(group),
            occurrence,
            at: 0,
            counts: vec![0; group.children.len()],
            items: Vec::new(),
        }
    }

    /// A copy of the frame's cursor without its items, for a trial walk.
    fn shadow(&self) -> Self {
        Self {
            profile: self.profile,
            version: self.version,
            nodes: self.nodes,
            group: self.group,
            occurrence: self.occurrence,
            at: self.at,
            counts: self.counts.clone(),
            items: Vec::new(),
        }
    }

    /// Whether this frame is a choice group whose alternative is already
    /// taken, so only that alternative can take more segments.
    fn locked(&self) -> bool {
        self.is_choice() && self.counts.iter().any(|count| *count > 0)
    }

    /// Whether this frame is an instance of a choice group.
    fn is_choice(&self) -> bool {
        self.group
            .is_some_and(|group| group.kind == GroupKind::Choice)
    }

    /// Whether `node` must occur at least once, by the profile's minimum.
    fn required(&self, node: &Node) -> bool {
        let min = match node {
            Node::Segment(reference) => {
                self.profile
                    .min(self.version, reference.id, reference.cardinality)
            }
            Node::Group(group) => self.profile.min(self.version, group.id, group.cardinality),
            Node::Placeholder(_) => 0,
        };
        min > 0
    }

    /// The segment ids a new instance of `group` can open with.
    fn group_first(&self, group: &'static Group) -> Vec<&'static str> {
        let mut first = Vec::new();
        for child in group.children {
            let ids = match child {
                Node::Segment(reference) => vec![reference.segment.id],
                Node::Group(inner) => self.group_first(inner),
                Node::Placeholder(_) => Vec::new(),
            };
            first.extend(ids);
            if self.required(child) && group.kind == GroupKind::Sequence {
                break;
            }
        }
        first
    }

    /// Records a required node left empty, naming the group that lacks it.
    pub(super) fn check(&self, missing: &mut Vec<Missing>) {
        if self.is_choice() {
            return;
        }
        for (node, count) in self.nodes.iter().zip(&self.counts) {
            if *count > 0 {
                continue;
            }
            let member = match node {
                Node::Segment(reference) if self.required(node) => {
                    format!("segment {}", reference.id)
                }
                Node::Group(group) if self.required(node) => format!("group {}", group.id),
                Node::Segment(_) | Node::Group(_) | Node::Placeholder(_) => continue,
            };
            let detail = match self.group {
                Some(group) => format!("{member} of group {}", group.name),
                None => member,
            };
            missing.push(Missing {
                detail,
                at: first_index(&self.items),
            });
        }
    }
}

/// A required member no segment filled.
#[derive(Debug)]
pub(super) struct Missing {
    /// The member, and the group lacking it when that is not the
    /// structure's top level.
    pub(super) detail: String,
    /// The index of the first segment of the group instance lacking it,
    /// `None` when the instance holds no segment.
    pub(super) at: Option<usize>,
}

/// The index of the first segment in `items`.
fn first_index(items: &[Item]) -> Option<usize> {
    items.first().and_then(|item| match item {
        Item::Segment(placed) => Some(placed.index),
        Item::Group(instance) => first_index(&instance.items),
    })
}

/// Whether one more occurrence fits under `max` after `count`.
fn fits(count: usize, max: Max) -> bool {
    match max {
        Max::Unbounded => true,
        Max::Bounded(bound) => usize::try_from(bound).map_or(true, |bound| count < bound),
    }
}

/// How many segments the trial walks behind one placement may place.
///
/// No specification governs this: our own design; the trial walks nest, so
/// a bound keeps a message built to be ambiguous from costing more than
/// linear work per segment, and once it is spent each trial segment takes
/// the first node that accepts it.
const TRIAL_BUDGET: usize = 4096;

/// Places the segment `id` at `index`, returning whether a node took it.
///
/// `rest` holds the ids of the segments that follow, in message order. The
/// first node that accepts the segment, searching the innermost open group
/// first, takes it, unless it opens a group the following segments leave
/// with a required member empty: then the first later node whose taking
/// leaves no required member empty takes it, and the first node does when
/// no such node exists. The trial walk that judges a group places each
/// following segment by the same rule.
// NOTE: the HL7/v2ig message structures (`message_structures/*.json`) give each group member its
// `min`; choosing among the nodes that accept a segment by those cardinalities is our own design.
pub(super) fn place(
    stack: &mut Vec<Frame>,
    id: &str,
    index: usize,
    rest: &[&str],
    missing: &mut Vec<Missing>,
) -> bool {
    let mut budget = TRIAL_BUDGET;
    let Some(chosen) = choose(stack, id, index, rest, &mut budget) else {
        return false;
    };
    take(stack, chosen, id, index, missing)
}

/// The node that takes the segment `id` by the rule [`place`] states.
fn choose(
    stack: &[Frame],
    id: &str,
    index: usize,
    rest: &[&str],
    budget: &mut usize,
) -> Option<(usize, usize)> {
    let first = accepting(stack, id)?;
    if completes(stack, first, id, index, rest, budget) {
        return Some(first);
    }
    Some(
        alternatives(stack, id)
            .into_iter()
            .filter(|found| *found != first)
            .find(|found| clean(stack, *found, id, index, rest, budget))
            .unwrap_or(first),
    )
}

/// Closes the frames above `depth` and takes node `position` of the frame
/// at `depth`.
fn take(
    stack: &mut Vec<Frame>,
    (depth, position): (usize, usize),
    id: &str,
    index: usize,
    missing: &mut Vec<Missing>,
) -> bool {
    while stack.len() > depth.saturating_add(1) {
        close(stack, missing);
    }
    enter(stack, position, id, index)
}

/// The depth and node of the first node that accepts `id`, innermost open
/// group first.
fn accepting(stack: &[Frame], id: &str) -> Option<(usize, usize)> {
    stack
        .iter()
        .enumerate()
        .rev()
        .find_map(|(depth, frame)| candidate(frame, id, frame.at).map(|position| (depth, position)))
}

/// Every node that accepts `id`, innermost open group first and in
/// definition order within a group.
fn alternatives(stack: &[Frame], id: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (depth, frame) in stack.iter().enumerate().rev() {
        let mut from = frame.at;
        while let Some(position) = candidate(frame, id, from) {
            out.push((depth, position));
            from = position.saturating_add(1);
        }
    }
    out
}

/// Whether taking `found` for `id` leaves no required member empty: none
/// in the groups it closes, none among the nodes it passes over, and none
/// in the group it opens.
fn clean(
    stack: &[Frame],
    found: (usize, usize),
    id: &str,
    index: usize,
    rest: &[&str],
    budget: &mut usize,
) -> bool {
    let (depth, position) = found;
    let mut missing = Vec::new();
    for frame in stack.iter().skip(depth.saturating_add(1)) {
        frame.check(&mut missing);
    }
    let Some(frame) = stack.get(depth) else {
        return false;
    };
    let passes = !frame.is_choice()
        && (frame.at..position).any(|skipped| {
            frame.counts.get(skipped).copied().unwrap_or_default() == 0
                && frame
                    .nodes
                    .get(skipped)
                    .is_some_and(|node| frame.required(node))
        });
    missing.is_empty() && !passes && completes(stack, found, id, index, rest, budget)
}

/// Whether the group `found` opens, when it is a group, has every required
/// member filled by the time it closes: a trial walk of the segments in
/// `rest` over a copy of the open groups, each placed by the rule of
/// [`place`], until one falls outside the group.
fn completes(
    stack: &[Frame],
    found: (usize, usize),
    id: &str,
    index: usize,
    rest: &[&str],
    budget: &mut usize,
) -> bool {
    let (depth, position) = found;
    let opens = stack
        .get(depth)
        .and_then(|frame| frame.nodes.get(position))
        .is_some_and(|node| matches!(node, Node::Group(_)));
    if !opens {
        return true;
    }
    let mut trial: Vec<Frame> = stack
        .iter()
        .take(depth.saturating_add(1))
        .map(Frame::shadow)
        .collect();
    if !enter(&mut trial, position, id, index) {
        return false;
    }
    let opened = depth.saturating_add(1);
    let mut missing = Vec::new();
    for (offset, next) in rest.iter().enumerate() {
        match accepting(&trial, next) {
            Some((at, _)) if at < opened => break,
            Some(first) => {
                let chosen = if *budget == 0 {
                    first
                } else {
                    *budget = budget.saturating_sub(1);
                    let after = rest.get(offset.saturating_add(1)..).unwrap_or_default();
                    choose(&trial, next, index, after, budget).unwrap_or(first)
                };
                if chosen.0 < opened {
                    break;
                }
                take(&mut trial, chosen, next, index, &mut missing);
            }
            None => {}
        }
    }
    while trial.len() > opened {
        close(&mut trial, &mut missing);
    }
    missing.is_empty()
}

/// The node of `frame` from node `from` on that can take `id`.
fn candidate(frame: &Frame, id: &str, from: usize) -> Option<usize> {
    let last = if frame.locked() {
        frame.at
    } else {
        frame.nodes.len().saturating_sub(1)
    };
    (from..=last).find(|position| {
        let count = frame.counts.get(*position).copied().unwrap_or_default();
        match frame.nodes.get(*position) {
            Some(Node::Segment(reference)) => {
                reference.segment.id == id && fits(count, reference.cardinality.max)
            }
            Some(Node::Group(group)) => {
                fits(count, group.cardinality.max) && starts(&frame.group_first(group), id)
            }
            Some(Node::Placeholder(_)) | None => false,
        }
    })
}

/// Takes node `position` of the top frame for the segment, entering groups
/// down to the segment node.
fn enter(stack: &mut Vec<Frame>, position: usize, id: &str, index: usize) -> bool {
    let Some(frame) = stack.last_mut() else {
        return false;
    };
    frame.at = position;
    let occurrence = frame.counts.get(position).copied().unwrap_or_default();
    if let Some(count) = frame.counts.get_mut(position) {
        *count = count.saturating_add(1);
    }
    match frame.nodes.get(position) {
        Some(Node::Segment(reference)) => {
            frame.items.push(Item::Segment(Placed {
                index,
                node: reference,
                occurrence,
            }));
            true
        }
        Some(Node::Group(group)) => {
            let opened = frame.instance(group, occurrence);
            stack.push(opened);
            let Some(inner) = stack
                .last()
                .and_then(|frame| candidate(frame, id, frame.at))
            else {
                return false;
            };
            enter(stack, inner, id, index)
        }
        Some(Node::Placeholder(_)) | None => false,
    }
}

/// Closes the top frame into its parent.
pub(super) fn close(stack: &mut Vec<Frame>, missing: &mut Vec<Missing>) {
    let Some(frame) = stack.pop() else {
        return;
    };
    frame.check(missing);
    let Some(group) = frame.group else {
        return;
    };
    if let Some(parent) = stack.last_mut() {
        parent.items.push(Item::Group(Instance {
            group,
            occurrence: frame.occurrence,
            items: frame.items,
        }));
    }
}

/// Whether `first` holds `id`.
fn starts(first: &[&'static str], id: &str) -> bool {
    first.contains(&id)
}
