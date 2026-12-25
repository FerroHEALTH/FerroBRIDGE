// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The later `ACTION`s of an order: which name it, which of them is the
//! latest, and when nobody can say.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' compositions are canonical JSON"
)]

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
fn composition(content: Vec<Value>) -> Value {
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
        },
    )
    .expect("the action reads")
    .expect("the action names an order")
}

/// Returns what became of the entry at `/content[index]` of `composition`.
fn became(composition: &Value, index: usize, acts: &Acts) -> Vec<Later> {
    Request {
        composition,
        uid: &format!("{ORDERS}::cdr.example.org::2"),
        entry: composition
            .pointer(&format!("/content/{index}"))
            .expect("the entry"),
    }
    .later(acts)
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
    let order = composition(vec![instruction(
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
            states(&became(&order, 0, &Acts::All(vec![step]))),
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
    let order = composition(vec![instruction(
        "openEHR-EHR-INSTRUCTION.x.v1",
        &["at0001"],
    )]);
    let step = |state, time, committed| {
        act(
            &action(ORDERS, None, "activities[at0001]", (state, time)),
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
    let order = composition(vec![
        instruction("openEHR-EHR-INSTRUCTION.x.v1", &["at0001"]),
        instruction("openEHR-EHR-INSTRUCTION.y.v1", &["at0001"]),
        instruction("openEHR-EHR-INSTRUCTION.y.v1", &["at0001"]),
    ]);
    for path in ["/content[openEHR-EHR-INSTRUCTION.x.v1]", "/content[1]"] {
        let acts = Acts::All(vec![act(
            &action(ORDERS, Some(path), "activities[at0001]", ("532", MORNING)),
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
            &action(ORDERS, path, "activities[at0001]", ("532", MORNING)),
            MORNING,
        )]);
        assert_eq!(vec![Later::Unknown], became(&order, 1, &acts), "{path:?}");
    }
}

#[test]
fn each_activity_has_its_own_answer() {
    let order = composition(vec![instruction(
        "openEHR-EHR-INSTRUCTION.x.v1",
        &["at0001", "at0002"],
    )]);
    let acts = Acts::All(vec![act(
        &action(ORDERS, None, "activities[at0002]", ("531", MORNING)),
        MORNING,
    )]);
    let both = became(&order, 0, &acts);
    assert_eq!(vec![None, Some(vec!["531"])], states(&both));
    assert_eq!(Some(&Later::NoneFound), both.first());

    let second = Request {
        composition: &order,
        uid: ORDERS,
        entry: order
            .pointer("/content/0/activities/1")
            .expect("the activity"),
    }
    .later(&acts);
    assert_eq!(vec![Some(vec!["531"])], states(&second));
}

#[test]
fn a_record_not_asked_or_not_read_to_its_end_says_nothing() {
    let order = composition(vec![instruction(
        "openEHR-EHR-INSTRUCTION.x.v1",
        &["at0001"],
    )]);
    for acts in [Acts::NotAsked, Acts::Newest(Vec::new())] {
        assert_eq!(vec![Later::Unknown], became(&order, 0, &acts), "{acts:?}");
    }
    let found = Acts::Newest(vec![act(
        &action(ORDERS, None, "activities[at0001]", ("532", MORNING)),
        MORNING,
    )]);
    assert_eq!(vec![Some(vec!["532"])], states(&became(&order, 0, &found)));
}

#[test]
fn an_action_without_a_link_is_no_step_and_one_without_a_state_does_not_read() {
    let source = Source {
        version: ORDERS,
        committed: None,
    };
    let mut free = action(ORDERS, None, "activities[at0001]", ("532", MORNING));
    free["instruction_details"] = Value::Null;
    assert_eq!(Ok(None), Act::of_action(&free, source));

    let mut stateless = action(ORDERS, None, "activities[at0001]", ("532", MORNING));
    stateless["ism_transition"]["current_state"] = Value::Null;
    assert_eq!(
        Err(Unreadable("ism_transition/current_state")),
        Act::of_action(&stateless, source)
    );
}

#[test]
fn an_entry_that_orders_nothing_has_no_answer() {
    let order = composition(vec![json!({ "_type": "EVALUATION" })]);
    assert_eq!(
        Vec::<Later>::new(),
        became(&order, 0, &Acts::All(Vec::new()))
    );
}
