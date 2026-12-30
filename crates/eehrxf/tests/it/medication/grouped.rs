// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a `RequestGroup` says of its medicines in words, as each order holds it (#3765).
//!
//! A reader sees one order at a time, so the words stand behind a lead that names the
//! prescription, its other medicines and whom the words are of: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use serde_json::Value;
use serde_json::json;

use super::several::{
    FIRST, GROUP, changed, comments, orders, received, requests_back, stored_comments,
};

/// The names of the three medicines, in the order of the actions of the group.
const MEDICINES: [&str; 3] = [
    "Thalidomide 50 mg oral capsule",
    "Melphalan 2 mg oral tablet",
    "Prednisone 50 mg oral tablet",
];

/// The sentence that names the prescription, the number of the medicine at `line` and the others.
fn intro(line: usize) -> String {
    let others: Vec<&str> = (MEDICINES.iter().enumerate())
        .filter(|(at, _)| *at != line)
        .map(|(_, name)| *name)
        .collect();
    format!(
        "Prescription 100, medicine {} of 3, with {}.",
        line + 1,
        others.join(" and ")
    )
}

#[test]
fn what_a_group_says_of_one_medicine_in_words_stands_with_that_order() -> Result<(), Box<dyn Error>>
{
    for name in ["title", "description", "textEquivalent"] {
        let words = "Only if the first medicine does not help, days 1 to 4.";
        let sent = changed(GROUP, |group| group["action"][1][name] = json!(words))?;
        let comment = format!("{} The sender says of this medicine: \"{words}\"", intro(1));
        assert_eq!(
            vec![None, Some(comment.clone()), None],
            stored_comments(&sent)?,
            "{name}"
        );
        let requests = requests_back(&received(&sent)?)?;
        let notes: Vec<&Value> = (requests.iter())
            .map(|request| &request["note"][0]["text"])
            .collect();
        assert_eq!(
            vec![&Value::Null, &json!(comment), &Value::Null],
            notes,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn what_a_group_says_of_all_its_medicines_in_words_stands_with_each_order()
-> Result<(), Box<dyn Error>> {
    let note = "Synthetic: take the three together.";
    let alone = "Synthetic: stop the earlier painkiller.";
    let mut sent = changed(GROUP, |group| {
        group["note"] = json!([{"text": note}]);
        if let Some(actions) = group["action"].as_array_mut() {
            actions.push(json!({"title": alone}));
        }
    })?;
    let own = "Synthetic: a note of the line itself.";
    sent["entry"][FIRST]["resource"]["note"] = json!([{"text": own}]);
    let of_all = |line: usize| {
        format!(
            "{} A note with the prescription says of all its medicines: \"{note}\" \
             The sender says of all its medicines: \"{alone}\"",
            intro(line)
        )
    };
    assert_eq!(
        vec![
            Some(format!("{own}\n{}", of_all(0))),
            Some(of_all(1)),
            Some(of_all(2))
        ],
        stored_comments(&sent)?
    );
    Ok(())
}

// NOTE: R4 RequestGroup.action.prefix: "A user-visible prefix for the action."
#[test]
fn the_first_medicine_and_medicine_a_are_those_of_the_group() -> Result<(), Box<dyn Error>> {
    let words = "Synthetic: only if A does not help.";
    let mut sent = changed(GROUP, |group| {
        for (at, prefix) in ["A", "B", "C"].iter().enumerate() {
            group["action"][at]["prefix"] = json!(prefix);
        }
        group["action"][1]["title"] = json!(words);
    })?;
    // A Bundle says nothing by the order of its entries.
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries[FIRST..FIRST + 3].reverse();
    let composition: Value = serde_json::from_str(received(&sent)?.composition())?;
    let orders = orders(&composition)?;
    for (order, name) in orders.iter().zip(MEDICINES) {
        let mut held = order.clone();
        held["description"]["items"] = (held["description"]["items"].as_array())
            .ok_or("the items")?
            .iter()
            .filter(|item| item["archetype_node_id"] != "at0167")
            .cloned()
            .collect();
        assert!(held.to_string().contains(name), "{name}: {held}");
    }
    let [a, b, c] = MEDICINES;
    assert_eq!(
        vec![
            Some(format!(
                "Prescription 100, medicine A, with B: {b} and C: {c}."
            )),
            Some(format!(
                "Prescription 100, medicine B, with A: {a} and C: {c}. The sender says of this \
                 medicine: \"{words}\""
            )),
            Some(format!(
                "Prescription 100, medicine C, with A: {a} and B: {b}."
            )),
        ],
        comments(&orders)
    );
    Ok(())
}

#[test]
fn the_medicines_are_counted_in_the_order_of_the_group() -> Result<(), Box<dyn Error>> {
    let words = "Synthetic: the third medicine only if the second does not help.";
    let mut sent = changed(GROUP, |group| {
        // An action in words alone is no medicine, and an action named twice is one.
        if let Some(actions) = group["action"].as_array_mut() {
            let first = actions.first().cloned();
            actions.insert(0, json!({"title": words}));
            actions.extend(first);
        }
    })?;
    // A Bundle says nothing by the order of its entries.
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries[FIRST..FIRST + 3].reverse();
    let expected: Vec<Option<String>> = (0..3)
        .map(|line| {
            Some(format!(
                "{} The sender says of all its medicines: \"{words}\"",
                intro(line)
            ))
        })
        .collect();
    assert_eq!(expected, stored_comments(&sent)?);
    Ok(())
}

#[test]
fn what_a_group_says_with_something_else_than_a_medicine_is_said_of_all()
-> Result<(), Box<dyn Error>> {
    let words = "Synthetic: blood count before each cycle, no melphalan below 2.0.";
    let mut sent = changed(GROUP, |group| {
        if let Some(actions) = group["action"].as_array_mut() {
            actions.push(json!({
                "description": words,
                "resource": {"reference": "ServiceRequest/synthetic-count"}
            }));
        }
    })?;
    let patient = sent["entry"][FIRST]["resource"]["subject"].clone();
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.push(json!({
        "fullUrl": "https://example.com/ServiceRequest/synthetic-count",
        "resource": {
            "resourceType": "ServiceRequest",
            "id": "synthetic-count",
            "status": "active",
            "intent": "option",
            "code": {"text": "Synthetic blood count"},
            "subject": patient
        }
    }));
    for (line, comment) in stored_comments(&sent)?.into_iter().enumerate() {
        let expected = format!(
            "{} The sender says of all its medicines: \"{words}\"",
            intro(line)
        );
        assert_eq!(Some(expected), comment);
    }
    Ok(())
}

#[test]
fn words_that_a_request_has_itself_are_not_stored_twice() -> Result<(), Box<dyn Error>> {
    let words = "Synthetic: only in the first week.";
    let mut sent = changed(GROUP, |group| group["action"][1]["title"] = json!(words))?;
    let once = stored_comments(&sent)?;
    // A client reads the order, and sends it back with its group.
    let read = once.get(1).cloned().flatten().ok_or("the comment")?;
    sent["entry"][FIRST + 1]["resource"]["note"] = json!([{"text": read}]);
    assert_eq!(once, stored_comments(&sent)?);
    sent["entry"][FIRST + 1]["resource"]["note"] = json!([{"text": words}]);
    assert_eq!(
        vec![None, Some(format!("{words}\n{}", intro(1))), None],
        stored_comments(&sent)?
    );
    // Words that stand in other words are not the same words.
    let other = format!("Not true: {words}");
    sent["entry"][FIRST + 1]["resource"]["note"] = json!([{"text": other}]);
    let comment = stored_comments(&sent)?.get(1).cloned().flatten();
    let comment = comment.ok_or("the comment")?;
    assert!(comment.contains(&format!("\"{words}\"")), "{comment}");
    Ok(())
}

#[test]
fn a_remark_of_somebody_else_does_not_read_as_the_prescriber_s() -> Result<(), Box<dyn Error>> {
    let words = "Synthetic: check the kidneys first.";
    for (author, by) in [
        (
            json!({"authorString": "Synthetic Pharmacist"}),
            "by Synthetic Pharmacist",
        ),
        (
            json!({"authorReference": {"display": "Synthetic Pharmacist"}}),
            "by Synthetic Pharmacist",
        ),
        (
            json!({"authorReference": {"reference": "Practitioner/synthetic-not-sent"}}),
            "by an author who is not named here",
        ),
    ] {
        let sent = changed(GROUP, |group| {
            let mut note = author.clone();
            note["text"] = json!(words);
            note["time"] = json!("2024-10-05");
            group["note"] = json!([note]);
        })?;
        let received = received(&sent)?;
        let composition: Value = serde_json::from_str(received.composition())?;
        for comment in comments(&orders(&composition)?) {
            let comment = comment.ok_or("each order has the note")?;
            let said = format!(
                "A note with the prescription {by} of 2024-10-05 says of all its medicines: \
                 \"{words}\""
            );
            assert!(comment.contains(&said), "{comment}");
        }
        let path = "RequestGroup.note[0].authorReference";
        let told = (received.outcome().into_iter())
            .flat_map(|outcome| &outcome.issue)
            .flat_map(|issue| &issue.expression)
            .filter(|named| named.value.as_deref() == Some(path))
            .count();
        assert_eq!(usize::from(by.contains("not named")), told, "{by}");
    }
    Ok(())
}

#[test]
fn the_sender_is_told_that_a_choice_in_words_stands_in_a_comment_alone()
-> Result<(), Box<dyn Error>> {
    let sent = changed(GROUP, |group| {
        group["note"] = json!([{"text": "Synthetic: one of the three."}]);
        group["action"][1]["title"] = json!("Synthetic: or the first.");
    })?;
    let received = received(&sent)?;
    let outcome = received.outcome().ok_or("the answer tells")?;
    for path in ["RequestGroup.note[0].text", "RequestGroup.action[1].title"] {
        let told: Vec<String> = (outcome.issue.iter())
            .map(|issue| format!("{issue:?}"))
            .filter(|issue| issue.contains(path))
            .collect();
        let [one] = told.as_slice() else {
            return Err(format!("{path} is told once: {told:?}").into());
        };
        assert!(one.contains("in the comment of the order alone"), "{one}");
        assert!(one.contains("as separate prescriptions"), "{one}");
    }
    Ok(())
}
