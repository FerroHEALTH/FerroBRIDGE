// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which node of one version is which node of another.
#![expect(
    clippy::disallowed_types,
    reason = "the merge reads and writes openEHR canonical JSON, the value seam of this crate"
)]

use serde_json::Map;
use serde_json::Value;

use super::OWN;
use super::Unclear;

/// Returns for each node of `standing` the node of `base` a reader was shown of
/// it, `None` for one it was not shown.
///
/// A run may write a value of its own from others, as the whole name from its parts.
/// So a node of `base` whose like nowhere stands is no node a reader was shown.
///
/// # Errors
///
/// Returns the node of `base` that no standing one holds.
pub(super) fn placed<'b>(
    standing: &[Value],
    base: &'b [Value],
) -> Result<Vec<Option<usize>>, &'b Value> {
    let mut stands_as: Vec<Option<usize>> = vec![None; standing.len()];
    let alike =
        |one: &Value, other: &Value| class(one) == class(other) && node_id(one) == node_id(other);
    for (at, shown) in base.iter().enumerate() {
        // The only node of its kind on both sides is that node, whatever a run filled in.
        let only = node_id(shown).is_some()
            && base.iter().filter(|other| alike(other, shown)).count() == 1
            && standing.iter().filter(|other| alike(other, shown)).count() == 1;
        if node_id(shown).is_some() && !standing.iter().any(|stands| alike(stands, shown)) {
            continue;
        }
        let place = |fits: &dyn Fn(&Value) -> bool| {
            standing.iter().zip(&stands_as).position(|(stands, taken)| {
                taken.is_none() && alike(stands, shown) && (only || fits(stands))
            })
        };
        let place = place(&|stands| holds(stands, shown, true))
            .or_else(|| place(&|stands| holds(stands, shown, false)))
            .or_else(|| place(&|stands| fills_in(shown, stands)))
            .ok_or(shown)?;
        if let Some(place) = stands_as.get_mut(place) {
            *place = Some(at);
        }
    }
    Ok(stands_as)
}

/// Returns for each node of `built` the node of `base` it is, `None` for a new
/// one: an equal one first, in any order, then the one left over on both sides
/// when it still says something of what it said.
///
/// # Errors
///
/// Returns [`Unclear::Several`] when it may be either, and a guess would lose or
/// move what a standing node holds beside what was shown of it.
pub(super) fn paired(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    stands_as: &[Option<usize>],
    path: &str,
) -> Result<Vec<Option<usize>>, Unclear> {
    let several = |node: &Value| Unclear::Several {
        path: at_node(path, node),
    };
    let stands = |at: usize| {
        let place = stands_as.iter().position(|shown| *shown == Some(at));
        place.and_then(|place| standing.get(place))
    };
    for (at, shown) in base.iter().enumerate() {
        let alike = |other: &&Value| same(other, shown);
        let differs = base
            .iter()
            .enumerate()
            .any(|(other, one)| same(one, shown) && stands(other) != stands(at));
        if differs && built.iter().filter(alike).count() < base.iter().filter(alike).count() {
            return Err(several(shown));
        }
    }
    let mut pairs: Vec<Option<usize>> = Vec::with_capacity(built.len());
    for sent in built {
        let equal = base
            .iter()
            .enumerate()
            .position(|(at, shown)| !pairs.contains(&Some(at)) && same(shown, sent));
        pairs.push(equal);
    }
    let hides = |at: usize| {
        let pair = stands(at).zip(base.get(at));
        pair.is_some_and(|(stands, shown)| carries_more(stands, shown))
    };
    for (place, sent) in built.iter().enumerate() {
        if pairs.get(place).is_some_and(Option::is_some) {
            continue;
        }
        let shown: Vec<usize> = (0..base.len())
            .filter(|at| !pairs.contains(&Some(*at)))
            .filter(|at| base.get(*at).is_some_and(|shown| kind(shown) == kind(sent)))
            .collect();
        let new: Vec<usize> = built
            .iter()
            .enumerate()
            .zip(&pairs)
            .filter(|((_, new), pair)| pair.is_none() && kind(new) == kind(sent))
            .map(|((at, _), _)| at)
            .collect();
        match (shown.as_slice(), new.as_slice()) {
            ([], _) | (_, []) => {}
            ([at], [new])
                if !hides(*at) || base.get(*at).is_some_and(|shown| shares(shown, sent)) =>
            {
                if let Some(pair) = pairs.get_mut(*new) {
                    *pair = Some(*at);
                }
            }
            (left, _) if left.iter().any(|at| hides(*at)) => return Err(several(sent)),
            _ => {}
        }
    }
    Ok(pairs)
}

/// Whether the node `standing` would hand something to the node that is taken
/// for it, beside what `base` shows. The value of an element is taken whole, so
/// an element hands on its name alone.
fn carries_more(standing: &Value, base: &Value) -> bool {
    if class(standing) == "ELEMENT" {
        return standing.get("name") != base.get("name");
    }
    !holds(base, standing, true)
}

/// Whether two nodes say one thing alike, beside what makes them of one kind.
///
/// A time a run filled in for both counts, so the one event left on each side is
/// that event with another value. A caller whose resource shows several events
/// under one node cannot tell a corrected one from a new one by it.
///
/// The coded name of an address is something it says: RM Demographic IM, `ADDRESS`, takes the
/// type of the address from its name.
fn shares(one: &Value, other: &Value) -> bool {
    let typed = class(one) == "ADDRESS"
        && one.get("name").is_some_and(|name| {
            class(name) == "DV_CODED_TEXT" && other.get("name").is_some_and(|to| same(name, to))
        });
    typed || says_alike(one, other)
}

/// Whether a value stands alike in the structures `one` and `other`.
fn says_alike(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(a), Value::Object(b)) if is_structure(one) => a
            .iter()
            .filter(|(key, _)| *key != "name" && !OWN.contains(&key.as_str()))
            .any(|(key, a)| b.get(key).is_some_and(|b| says_alike(a, b))),
        (Value::Object(_), Value::Object(_)) => same(one, other),
        (Value::Array(a), Value::Array(b)) => a.iter().any(|a| {
            b.iter()
                .any(|b| node_id(a) == node_id(b) && says_alike(a, b))
        }),
        _ => false,
    }
}

/// Whether `outer` holds all `inner` does, `named` telling whether the names of
/// their nodes count: a run names a node by its template, and an application may
/// name it by what it is used for.
pub(super) fn holds(outer: &Value, inner: &Value, named: bool) -> bool {
    match (outer, inner) {
        (Value::Object(outer), Value::Object(inner)) => inner.iter().all(|(key, inner)| {
            OWN.contains(&key.as_str())
                || (!named && key == "name")
                || outer
                    .get(key)
                    .is_some_and(|outer| holds(outer, inner, named))
        }),
        (Value::Array(outer), Value::Array(inner)) => {
            let mut rest = outer.iter();
            inner
                .iter()
                .all(|inner| rest.any(|outer| holds(outer, inner, named)))
        }
        _ => outer == inner,
    }
}

/// Whether `shown` is the node `standing` with nodes a run wrote of its own beside
/// those that stand: each node that has its like in `standing` is held there, and
/// one at least says the same.
fn fills_in(shown: &Value, standing: &Value) -> bool {
    fn within(standing: &Value, shown: &Value) -> bool {
        match (standing, shown) {
            (Value::Object(stands), Value::Object(shown)) => shown.iter().all(|(key, shown)| {
                key == "name"
                    || OWN.contains(&key.as_str())
                    || stands.get(key).is_some_and(|stands| within(stands, shown))
            }),
            (Value::Array(stands), Value::Array(shown)) if nodes(stands) && nodes(shown) => {
                shown.iter().all(|shown| {
                    let mut alike = stands
                        .iter()
                        .filter(|stands| node_id(stands) == node_id(shown))
                        .peekable();
                    alike.peek().is_none() || alike.any(|stands| within(stands, shown))
                })
            }
            _ => holds(standing, shown, false),
        }
    }
    within(standing, shown) && says_alike(standing, shown)
}

/// Whether `one` and `other` say the same, but for what a run writes by itself.
pub(super) fn same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let within = |a: &Map<String, Value>, b: &Map<String, Value>| {
                a.iter().all(|(key, a)| {
                    OWN.contains(&key.as_str()) || b.get(key).is_some_and(|b| same(a, b))
                })
            };
            within(one, other) && within(other, one)
        }
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(a, b)| same(a, b))
        }
        _ => one == other,
    }
}

/// What makes two nodes of one kind: the class, the node id and the name.
fn kind(node: &Value) -> (&str, Option<&str>, Option<&Value>) {
    (class(node), node_id(node), node.get("name"))
}

/// The class `value` states, empty for one that states none.
pub(super) fn class(value: &Value) -> &str {
    value
        .get("_type")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The archetype node id of `node`.
pub(super) fn node_id(node: &Value) -> Option<&str> {
    node.get("archetype_node_id").and_then(Value::as_str)
}

/// Whether each of `items` is an archetyped node.
pub(super) fn nodes(items: &[Value]) -> bool {
    items.iter().all(|item| node_id(item).is_some())
}

/// Whether `value` is a structure, whose members are merged one by one. Any
/// other object is one value, taken whole: a coded text, a reference, and a
/// person who is named, since what stands of one says nothing of another.
pub(super) fn is_structure(value: &Value) -> bool {
    node_id(value).is_some() || class(value) == "EVENT_CONTEXT"
}

/// The path of `node` in the list at `path`.
pub(super) fn at_node(path: &str, node: &Value) -> String {
    format!("{path}[{}]", node_id(node).unwrap_or_default())
}
