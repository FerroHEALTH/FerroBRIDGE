// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The later `ACTION`s of an order: which name it, which of them is the
//! latest, and when nobody can say.

#![expect(
    clippy::disallowed_types,
    clippy::expect_used,
    reason = "the tests' compositions are canonical JSON, read by test plumbing"
)]

use std::collections::BTreeMap;

use openehr_mapping_core::steps::Act;
use openehr_mapping_core::steps::Acts;
use openehr_mapping_core::steps::Later;
use openehr_mapping_core::steps::Request;
use openehr_mapping_core::steps::Source;
use openehr_mapping_core::steps::Unreadable;
use serde_json::Value;
use serde_json::json;

/// The versioned object of the orders.
const ORDERS: &str = "0a1b2c3d-0000-4000-8000-000000000001";

/// The version of the orders that is asked about.
const CURRENT: &str = "0a1b2c3d-0000-4000-8000-000000000001::cdr.example.org::2";

/// The version before it.
const EARLIER: &str = "0a1b2c3d-0000-4000-8000-000000000001::cdr.example.org::1";

/// Returns an `INSTRUCTION` of `activities`, each an archetype node id.
fn instruction(archetype: &str, activities: &[&str]) -> Value {
    json!({
        "_type": "INSTRUCTION",
        "archetype_node_id": archetype,
        "activities": activities
            .iter()
            .map(|id| json!({ "_type": "ACTIVITY", "archetype_node_id": id }))
            .collect::<Vec<Value>>()
    })
}

/// Returns a composition of `content`.
fn composition(content: &[Value]) -> Value {
    json!({ "_type": "COMPOSITION", "content": content })
}

/// Returns an `ACTION` that led to `state` at `time` and names `path` and
/// `activity` in `order`.
fn action(order: &str, path: Option<&str>, activity: &str, (state, time): (&str, &str)) -> Value {
    json!({
        "_type": "ACTION",
        "time": { "_type": "DV_DATE_TIME", "value": time },
        "ism_transition": {
            "_type": "ISM_TRANSITION",
            "current_state": coded("openehr", state, "a state"),
            "careflow_step": coded("local", "at0016", "Plan ended")
        },
        "instruction_details": {
            "_type": "INSTRUCTION_DETAILS",
            "instruction_id": {
                "_type": "LOCATABLE_REF",
                "id": { "_type": "OBJECT_VERSION_ID", "value": order },
                "namespace": "local",
                "type": "INSTRUCTION",
                "path": path
            },
            "activity_id": activity
        }
    })
}

/// Returns the `DV_CODED_TEXT` of `code`.
fn coded(terminology: &str, code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code
        }
    })
}

/// Reads `action`, committed at `committed`.
fn act(action: &Value, committed: &str) -> Act {
    Act::of_action(
        action,
        Source {
            version: "0a1b2c3d-0000-4000-8000-0000000000aa::cdr.example.org::1",
            committed: Some(committed),
            draft: false,
        },
    )
    .expect("the action reads")
    .expect("the action names an order")
}

/// Returns what became of the entry at `/content[index]` of `composition`.
fn became(composition: &Value, index: usize, acts: &Acts) -> Vec<Later> {
    became_after(composition, index, acts, None)
}

/// Returns what [`became`] does, where [`EARLIER`] held `earlier`.
fn became_after(
    composition: &Value,
    index: usize,
    acts: &Acts,
    earlier: Option<&Value>,
) -> Vec<Later> {
    let others = earlier
        .map(|earlier| (EARLIER.to_owned(), earlier.clone()))
        .into_iter()
        .collect();
    Request {
        composition,
        uid: CURRENT,
        entry: composition
            .pointer(&format!("/content/{index}"))
            .expect("the entry"),
    }
    .later(acts, &others)
}

/// Returns the states of the latest steps of each of `later`; `None` where
/// there is none.
fn states(later: &[Later]) -> Vec<Option<Vec<&str>>> {
    later
        .iter()
        .map(|later| match later {
            Later::Latest(steps) => {
                Some(steps.iter().map(|step| step.state.code.as_str()).collect())
            }
            Later::NoneFound | Later::Unknown => None,
        })
        .collect()
}

/// A morning, as `ACTION.time` writes it.
const MORNING: &str = "2026-12-01T09:00:00Z";

/// The evening of the same day.
const EVENING: &str = "2026-12-01T21:00:00Z";

#[test]
fn a_step_that_names_any_version_of_the_order_belongs_to_it() {
    let order = composition(&[instruction(
        "openEHR-EHR-INSTRUCTION.care_plan_request.v0",
        &["at0001"],
    )]);
    let path = Some("/content[openEHR-EHR-INSTRUCTION.care_plan_request.v0]");
    for named in [
        String::from(ORDERS),
        format!("{ORDERS}::cdr.example.org::1"),
        format!("{ORDERS}::cdr.example.org::2"),
    ] {
        let step = act(
            &action(&named, path, "activities[at0001]", ("532", MORNING)),
            MORNING,
        );
        assert_eq!(
            vec![Some(vec!["532"])],
            states(&became_after(
                &order,
                0,
                &Acts::All(vec![step]),
                Some(&order)
            )),
            "{named}"
        );
    }
    let another = act(
        &action(
            "0a1b2c3d-0000-4000-8000-000000000009",
            path,
            "activities[at0001]",
            ("532", MORNING),
        ),
        MORNING,
    );
    assert_eq!(
        vec![Later::NoneFound],
        became(&order, 0, &Acts::All(vec![another]))
    );
}

#[test]
fn the_latest_step_counts_and_its_commit_when_the_times_are_one() {
    let order = composition(&[instruction("openEHR-EHR-INSTRUCTION.x.v1", &["at0001"])]);
    let step = |state, time, committed| {
        act(
            &action(CURRENT, None, "activities[at0001]", (state, time)),
            committed,
        )
    };
    for (acts, latest) in [
        (
            vec![step("245", EVENING, MORNING), step("530", MORNING, EVENING)],
            vec!["245"],
        ),
        (
            vec![step("245", MORNING, MORNING), step("530", MORNING, EVENING)],
            vec!["530"],
        ),
        (
            vec![step("245", MORNING, MORNING), step("530", MORNING, MORNING)],
            vec!["245", "530"],
        ),
        // One moment, written in two zones.
        (
            vec![
                step("245", "2026-12-01T10:00:00+01:00", MORNING),
                step("530", "2026-12-01T09:00:01Z", MORNING),
            ],
            vec!["530"],
        ),
    ] {
        assert_eq!(
            vec![Some(latest)],
            states(&became(&order, 0, &Acts::All(acts)))
        );
    }
}

#[test]
fn a_step_belongs_to_the_one_of_two_orders_its_path_names() {
    let order = composition(&[
        instruction("openEHR-EHR-INSTRUCTION.x.v1", &["at0001"]),
        instruction("openEHR-EHR-INSTRUCTION.y.v1", &["at0001"]),
        instruction("openEHR-EHR-INSTRUCTION.y.v1", &["at0001"]),
    ]);
    for path in ["/content[openEHR-EHR-INSTRUCTION.x.v1]", "/content[1]"] {
        let acts = Acts::All(vec![act(
            &action(CURRENT, Some(path), "activities[at0001]", ("532", MORNING)),
            MORNING,
        )]);
        assert_eq!(
            vec![Some(vec!["532"])],
            states(&became(&order, 0, &acts)),
            "{path}"
        );
        assert_eq!(vec![Later::NoneFound], became(&order, 1, &acts), "{path}");
    }
    // A path two orders answer to, and none at all: of the two nobody knows.
    for path in [Some("/content[openEHR-EHR-INSTRUCTION.y.v1]"), None] {
        let acts = Acts::All(vec![act(
            &action(CURRENT, path, "activities[at0001]", ("532", MORNING)),
            MORNING,
        )]);
        assert_eq!(vec![Later::Unknown], became(&order, 1, &acts), "{path:?}");
    }
}

#[test]
fn each_activity_has_its_own_answer() {
    let order = composition(&[instruction(
        "openEHR-EHR-INSTRUCTION.x.v1",
        &["at0001", "at0002"],
    )]);
    let acts = Acts::All(vec![act(
        &action(CURRENT, None, "activities[at0002]", ("531", MORNING)),
        MORNING,
    )]);
    let both = became(&order, 0, &acts);
    assert_eq!(vec![None, Some(vec!["531"])], states(&both));
    assert_eq!(Some(&Later::NoneFound), both.first());

    let second = Request {
        composition: &order,
        uid: CURRENT,
        entry: order
            .pointer("/content/0/activities/1")
            .expect("the activity"),
    }
    .later(&acts, &BTreeMap::new());
    assert_eq!(vec![Some(vec!["531"])], states(&second));
}

#[test]
fn a_record_not_asked_or_not_read_to_its_end_says_nothing() {
    let order = composition(&[instruction("openEHR-EHR-INSTRUCTION.x.v1", &["at0001"])]);
    for acts in [Acts::NotAsked, Acts::Newest(Vec::new())] {
        assert_eq!(vec![Later::Unknown], became(&order, 0, &acts), "{acts:?}");
    }
    let found = Acts::Newest(vec![act(
        &action(CURRENT, None, "activities[at0001]", ("532", MORNING)),
        MORNING,
    )]);
    assert_eq!(vec![Some(vec!["532"])], states(&became(&order, 0, &found)));
}

#[test]
fn an_action_without_a_link_is_no_step_and_one_without_a_state_does_not_read() {
    let source = Source {
        version: ORDERS,
        committed: None,
        draft: false,
    };
    let mut free = action(CURRENT, None, "activities[at0001]", ("532", MORNING));
    free["instruction_details"] = Value::Null;
    assert_eq!(Ok(None), Act::of_action(&free, source));

    let mut stateless = action(CURRENT, None, "activities[at0001]", ("532", MORNING));
    stateless["ism_transition"]["current_state"] = Value::Null;
    assert_eq!(
        Err(Unreadable("ism_transition/current_state")),
        Act::of_action(&stateless, source)
    );
}

#[test]
fn an_entry_that_orders_nothing_has_no_answer() {
    let order = composition(&[json!({ "_type": "EVALUATION" })]);
    assert_eq!(
        Vec::<Later>::new(),
        became(&order, 0, &Acts::All(Vec::new()))
    );
}

/// Returns a plan for `aim`, an `INSTRUCTION` of one activity.
fn plan(aim: &str) -> Value {
    let mut plan = instruction(
        "openEHR-EHR-INSTRUCTION.care_plan_request.v0.0.1-alpha",
        &["at0001"],
    );
    if let Some(members) = plan.as_object_mut() {
        members.insert(
            String::from("narrative"),
            json!({ "_type": "DV_TEXT", "value": aim }),
        );
    }
    plan
}

/// Returns the one `ACTION` that completed the order at `path` of `version`.
fn completed(version: &str, path: Option<&str>) -> Acts {
    Acts::All(vec![act(
        &action(version, path, "activities[at0001]", ("532", MORNING)),
        MORNING,
    )])
}

// Plans A and B stand in one composition, and a step completed A by its place.
#[test]
fn a_step_of_one_plan_is_never_of_the_plan_beside_it() {
    let before = composition(&[plan("walk"), plan("swim")]);
    let done = vec![Some(vec!["532"])];
    let acts = completed(EARLIER, Some("/content[1]"));

    // An update of B leaves A as it was, and one of A leaves B.
    for after in [
        composition(&[plan("walk"), plan("swim twice a week")]),
        composition(&[plan("walk every day"), plan("swim")]),
    ] {
        assert_eq!(
            done,
            states(&became_after(&after, 0, &acts, Some(&before))),
            "{after}"
        );
        assert_eq!(
            vec![Later::NoneFound],
            became_after(&after, 1, &acts, Some(&before)),
            "{after}"
        );
    }

    // Another application drops A, so B stands where A stood.
    let alone = composition(&[plan("swim")]);
    assert_eq!(
        vec![Later::NoneFound],
        became_after(&alone, 0, &acts, Some(&before))
    );

    // B changed as well, so nobody can say which of the two is left.
    let changed = composition(&[plan("swim twice a week")]);
    assert_eq!(
        vec![Later::Unknown],
        became_after(&changed, 0, &acts, Some(&before))
    );
}

#[test]
fn a_plan_alone_keeps_its_end_when_it_is_changed() {
    let before = composition(&[plan("walk")]);
    let after = composition(&[plan("walk every day")]);
    for path in [
        None,
        Some("/content[1]"),
        Some("/content[openEHR-EHR-INSTRUCTION.care_plan_request.v0]"),
        Some("/content[openEHR-EHR-INSTRUCTION.care_plan_request.v0.0.1-alpha]"),
    ] {
        assert_eq!(
            vec![Some(vec!["532"])],
            states(&became_after(
                &after,
                0,
                &completed(EARLIER, path),
                Some(&before)
            )),
            "{path:?}"
        );
    }
}

#[test]
fn a_link_that_reaches_no_order_leaves_its_status_unknown() {
    let order = composition(&[plan("walk")]);
    for (version, path) in [
        // Another place, another archetype, a node that is no order, no path at all.
        (CURRENT, Some("/content[2]")),
        (CURRENT, Some("/content[openEHR-EHR-INSTRUCTION.x.v1]")),
        (CURRENT, Some("/content[1]/activities[at0001]")),
        (CURRENT, Some("/content[")),
        // The version it names is not to be had.
        (EARLIER, Some("/content[1]")),
        // It names no version, so its place may be that of another order by now.
        (ORDERS, Some("/content[1]")),
        (ORDERS, None),
    ] {
        assert_eq!(
            vec![Later::Unknown],
            became(&order, 0, &completed(version, path)),
            "{version} {path:?}"
        );
    }
}

// RM EHR 1.1.0, §The Standard Instruction State Machine: cancelled, aborted and
// completed "are all terminal states", and expired is none.
#[test]
fn a_step_that_ends_an_order_is_its_end_whatever_follows() {
    let order = composition(&[plan("walk")]);
    let step = |state, time| {
        act(
            &action(CURRENT, None, "activities[at0001]", (state, time)),
            time,
        )
    };
    for (first, then, stands) in [
        // Cancelled today, while the booking is for January.
        (("528", MORNING), ("529", "2027-01-10T09:00:00Z"), "528"),
        // Completed, and reviewed an hour later.
        (("532", MORNING), ("245", "2026-12-01T10:00:00Z"), "532"),
        (("531", MORNING), ("530", EVENING), "531"),
        (("532", MORNING), ("533", EVENING), "532"),
        // An expired order may still go on, or be found completed.
        (("533", MORNING), ("245", EVENING), "245"),
        (("533", MORNING), ("532", EVENING), "532"),
    ] {
        let acts = Acts::All(vec![step(then.0, then.1), step(first.0, first.1)]);
        assert_eq!(
            vec![Some(vec![stands])],
            states(&became(&order, 0, &acts)),
            "{first:?}, then {then:?}"
        );
    }
    let latest = Acts::Newest(vec![step("245", EVENING)]);
    assert_eq!(
        vec![Later::Unknown],
        became(&order, 0, &latest),
        "an older step that was not read may have ended it"
    );
}

#[test]
fn a_draft_ends_no_order_and_one_over_a_finished_step_hides_it() {
    let order = composition(&[plan("walk")]);
    let draft = |version| {
        let read = Act::of_action(
            &action(CURRENT, None, "activities[at0001]", ("532", MORNING)),
            Source {
                version,
                committed: Some(MORNING),
                draft: true,
            },
        );
        read.expect("the action reads")
            .expect("the action names an order")
    };
    let first = draft("0a1b2c3d-0000-4000-8000-0000000000aa::cdr.example.org::1");
    assert_eq!(
        vec![Later::NoneFound],
        became(&order, 0, &Acts::All(vec![first]))
    );
    let over = draft("0a1b2c3d-0000-4000-8000-0000000000aa::cdr.example.org::2");
    assert_eq!(
        vec![Later::Unknown],
        became(&order, 0, &Acts::All(vec![over]))
    );
}
