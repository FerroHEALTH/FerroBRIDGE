// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an update does to what the entry holds and no read shows (#3262), and to what a read
//! shows and no row writes (#3609).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::Group;
use super::annex_x;
use super::annex_x_stored;
use super::caller::Caller;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::medicines::order_at;
use super::mount_rows;
use super::shared::Answered;
use super::shared::Holds;
use super::shared::sent_preferring;
use super::shared::stored;
use crate::facade::Harness;

/// The items of the one entry of a stored diagnosis or allergy.
const ITEMS: &str = "/content/0/items/0/data/items";

/// The archetype of a reaction.
const EVENT: &str = "openEHR-EHR-CLUSTER.adverse_reaction_event.v1";

/// Returns the element `code` with `value`.
pub(super) fn element(code: &str, value: &Value) -> Value {
    json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": code,
        "value": value
    })
}

/// Returns the text `words`.
fn text(words: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": words })
}

/// Returns the code `code` of the archetype itself with the words `words`.
pub(super) fn local(code: &str, words: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": words,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        }
    })
}

/// Returns the list at `pointer` of `value`.
pub(super) fn list<'v>(
    value: &'v mut Value,
    pointer: &str,
) -> Result<&'v mut Vec<Value>, Box<dyn Error>> {
    let found = value.pointer_mut(pointer).and_then(Value::as_array_mut);
    found.ok_or_else(|| format!("a list at {pointer}").into())
}

/// Returns the concept of SNOMED CT `code`.
fn concept(code: &str) -> Value {
    json!({ "coding": [{ "system": "http://snomed.info/sct", "code": code }] })
}

/// Returns the texts of the warnings of `answered` that say `words`, with their expressions.
pub(super) fn told(answered: &Answered, words: &str) -> Vec<(String, String)> {
    let issues = answered.body()["issue"].as_array();
    issues
        .into_iter()
        .flatten()
        .filter(|issue| issue["severity"] == "warning" && issue.to_string().contains(words))
        .map(|issue| (issue.to_string(), issue["expression"][0].to_string()))
        .collect()
}

/// Holds `answered` to one warning for each of `names` that it is no longer in the record, at
/// the element `at`.
pub(super) fn tells_what_went(answered: &Answered, names: &[&str], at: &str) {
    let gone = told(answered, "no longer in the record");
    assert_eq!(names.len(), gone.len(), "{}", answered.body());
    for name in names {
        assert!(
            gone.iter()
                .any(|(said, element)| said.contains(name) && element.contains(at)),
            "{name} is named at {at}: {gone:?}"
        );
    }
}

/// Has a client send the resource of `group` after `change` over `stood`.
pub(super) async fn sent(
    (harness, stood, group): (Harness, Value, Group),
    change: impl FnOnce(&mut Value),
) -> Result<Answered, Box<dyn Error>> {
    let over = (Caller::Open, harness, stood, group);
    sent_preferring("return=OperationOutcome", over, change).await
}

/// Returns a stored allergy with `reactions`, each with whether another application recorded
/// it as certain (`at0002`), which no read shows.
async fn allergy(reactions: &[(Value, bool)]) -> Result<(Harness, Value, Group), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut group = group_named("EHDSAllergyIntolerance")?;
    group.resource["reaction"] = reactions.iter().map(|(one, _)| one.clone()).collect();
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    let events = list(&mut stood, ITEMS)?
        .iter_mut()
        .filter(|item| is_reaction(item));
    let mut count = 0_usize;
    for (event, (_, is_certain)) in events.zip(reactions) {
        count += 1;
        if *is_certain {
            list(event, "/items")?.push(element("at0002", &local("at0005", "Confirmed")));
        }
    }
    assert_eq!(reactions.len(), count, "each reaction is stored: {stood}");
    Ok((harness, stood, group))
}

/// Whether `item` is a reaction.
fn is_reaction(item: &Value) -> bool {
    let id = item["archetype_node_id"].as_str();
    id.is_some_and(|id| id.starts_with(EVENT))
}

/// Returns the reaction with the manifestation `code` and `severity`.
fn reaction(code: &str, severity: &str) -> Value {
    json!({ "manifestation": [concept(code)], "severity": severity })
}

/// Returns which of `codes` each reaction of `committed` shows, and whether it is certain.
fn reactions(committed: &mut Value, codes: &[&str]) -> Result<Vec<(String, bool)>, Box<dyn Error>> {
    let items = list(committed, ITEMS)?;
    let events = items.iter().filter(|item| is_reaction(item));
    Ok(events
        .map(|event| {
            let said = event.to_string();
            let shown = codes.iter().filter(|code| said.contains(**code));
            (shown.copied().collect(), said.contains("at0002"))
        })
        .collect())
}

/// Urticaria, anaphylaxis and angioedema.
const CODES: [&str; 3] = ["126485001", "39579001", "41291007"];

#[tokio::test]
async fn a_reaction_that_is_taken_out_goes_whole_and_what_it_held_is_named()
-> Result<(), Box<dyn Error>> {
    let [urticaria, anaphylaxis, _] = CODES;
    let held = [(reaction(urticaria, "mild"), true)];
    let answered = sent(allergy(&held).await?, |allergy| {
        allergy
            .as_object_mut()
            .map(|allergy| allergy.remove("reaction"));
    })
    .await?;
    let mut committed = answered.committed().await?;
    assert!(reactions(&mut committed, &CODES)?.is_empty(), "{committed}");
    tells_what_went(&answered, &["certainty"], "AllergyIntolerance.reaction");

    let held = [
        (reaction(anaphylaxis, "severe"), false),
        (reaction(urticaria, "mild"), true),
    ];
    let answered = sent(allergy(&held).await?, |allergy| {
        allergy["reaction"] = json!([reaction(anaphylaxis, "severe")]);
    })
    .await?;
    let mut committed = answered.committed().await?;
    assert_eq!(
        vec![(anaphylaxis.to_owned(), false)],
        reactions(&mut committed, &CODES)?,
        "{committed}"
    );
    tells_what_went(&answered, &["certainty"], "AllergyIntolerance.reaction");
    Ok(())
}

#[tokio::test]
async fn what_a_reaction_holds_stays_with_that_reaction() -> Result<(), Box<dyn Error>> {
    let [urticaria, anaphylaxis, angioedema] = CODES;
    let one = |code: &str, is_certain: bool| (code.to_owned(), is_certain);
    let alone = vec![(reaction(urticaria, "mild"), true)];
    let two = vec![
        (reaction(anaphylaxis, "severe"), false),
        (reaction(urticaria, "mild"), true),
    ];
    for (held, sends, is_changed, expected) in [
        // The severity of the only reaction is corrected.
        (
            alone.clone(),
            json!([reaction(urticaria, "severe")]),
            true,
            vec![one(urticaria, true)],
        ),
        // A new reaction beside it.
        (
            alone,
            json!([reaction(urticaria, "mild"), reaction(anaphylaxis, "severe")]),
            true,
            vec![one(urticaria, true), one(anaphylaxis, false)],
        ),
        // The two are sent in the other order.
        (
            two.clone(),
            json!([reaction(urticaria, "mild"), reaction(anaphylaxis, "severe")]),
            false,
            vec![one(urticaria, true), one(anaphylaxis, false)],
        ),
        // The other one is changed.
        (
            two.clone(),
            json!([
                reaction(anaphylaxis, "moderate"),
                reaction(urticaria, "mild")
            ]),
            true,
            vec![one(anaphylaxis, false), one(urticaria, true)],
        ),
        // Both are changed, and each still names itself.
        (
            two.clone(),
            json!([
                reaction(anaphylaxis, "moderate"),
                reaction(urticaria, "severe")
            ]),
            true,
            vec![one(anaphylaxis, false), one(urticaria, true)],
        ),
        // One is changed and a third is added.
        (
            two,
            json!([
                reaction(anaphylaxis, "severe"),
                reaction(angioedema, "mild"),
                reaction(urticaria, "severe")
            ]),
            true,
            vec![
                one(anaphylaxis, false),
                one(angioedema, false),
                one(urticaria, true),
            ],
        ),
    ] {
        let sends = &sends;
        let answered = sent(allergy(&held).await?, |allergy| {
            allergy["reaction"] = sends.clone();
        })
        .await?;
        let mut committed = answered.committed().await?;
        assert_eq!(
            expected,
            reactions(&mut committed, &CODES)?,
            "{sends}: {committed}"
        );
        tells_what_went(&answered, &[], "");
        assert_eq!(
            usize::from(is_changed),
            told(&answered, "still holds certainty").len(),
            "{sends}: {}",
            answered.body()
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_reaction_in_another_language_that_comes_back_as_it_was_read_is_the_same()
-> Result<(), Box<dyn Error>> {
    // The Norwegian words of at0011; the mapping writes "Mild" beside the same code.
    let [urticaria, anaphylaxis, _] = CODES;
    let (harness, mut stood, group) = allergy(&[(reaction(urticaria, "mild"), true)]).await?;
    for event in list(&mut stood, ITEMS)?
        .iter_mut()
        .filter(|item| is_reaction(item))
    {
        let items = list(event, "/items")?;
        items.retain(|item| item["archetype_node_id"] != "at0010");
        items.push(element("at0010", &local("at0011", "Lett")));
    }
    let answered = sent((harness, stood, group), |allergy| {
        allergy["reaction"] = json!([reaction(urticaria, "mild"), reaction(anaphylaxis, "severe")]);
    })
    .await?;
    let mut committed = answered.committed().await?;
    assert_eq!(
        vec![
            (urticaria.to_owned(), true),
            (anaphylaxis.to_owned(), false)
        ],
        reactions(&mut committed, &CODES)?,
        "{committed}"
    );
    Ok(())
}

#[tokio::test]
async fn a_reaction_that_becomes_another_one_loses_what_was_said_of_the_first()
-> Result<(), Box<dyn Error>> {
    let [urticaria, anaphylaxis, _] = CODES;
    let held = [(reaction(urticaria, "mild"), true)];
    let answered = sent(allergy(&held).await?, |allergy| {
        allergy["reaction"] = json!([reaction(anaphylaxis, "mild")]);
    })
    .await?;
    let mut committed = answered.committed().await?;
    assert_eq!(
        vec![(anaphylaxis.to_owned(), false)],
        reactions(&mut committed, &CODES)?,
        "{committed}"
    );
    tells_what_went(&answered, &["certainty"], "AllergyIntolerance.reaction");
    Ok(())
}

/// What two reactions can share: the intravenous route, and the specific substance.
const SHARED: [(&str, &str); 2] = [("exposureRoute", "47625008"), ("substance", "764146007")];

#[tokio::test]
async fn what_two_reactions_share_makes_them_no_one_reaction() -> Result<(), Box<dyn Error>> {
    let [urticaria, anaphylaxis, _] = CODES;
    for (member, code) in SHARED {
        let by = |manifestation: &str, severity: &str| {
            let mut one = reaction(manifestation, severity);
            one[member] = concept(code);
            one
        };
        // The one reaction is replaced by another one.
        let answered = sent(
            allergy(&[(by(urticaria, "mild"), true)]).await?,
            |allergy| allergy["reaction"] = json!([by(anaphylaxis, "mild")]),
        )
        .await?;
        let mut committed = answered.committed().await?;
        assert_eq!(
            vec![(anaphylaxis.to_owned(), false)],
            reactions(&mut committed, &CODES)?,
            "{member}: {committed}"
        );
        tells_what_went(&answered, &["certainty"], "AllergyIntolerance.reaction");

        // Two of them are changed at once, and each keeps its own.
        let held = [
            (by(urticaria, "mild"), true),
            (by(anaphylaxis, "severe"), false),
        ];
        let answered = sent(allergy(&held).await?, |allergy| {
            allergy["reaction"] = json!([by(anaphylaxis, "moderate"), by(urticaria, "severe")]);
        })
        .await?;
        let mut committed = answered.committed().await?;
        assert_eq!(
            vec![
                (anaphylaxis.to_owned(), false),
                (urticaria.to_owned(), true)
            ],
            reactions(&mut committed, &CODES)?,
            "{member}: {committed}"
        );
        tells_what_went(&answered, &[], "");
    }
    Ok(())
}

#[tokio::test]
async fn a_reaction_by_another_route_is_another_one() -> Result<(), Box<dyn Error>> {
    let by = |route: &str| {
        let mut one = reaction(CODES[0], "mild");
        one["exposureRoute"] = concept(route);
        one
    };
    let answered = sent(allergy(&[(by("47625008"), true)]).await?, |allergy| {
        allergy["reaction"] = json!([by("26643006")]);
    })
    .await?;
    let mut committed = answered.committed().await?;
    assert_eq!(
        vec![(CODES[0].to_owned(), false)],
        reactions(&mut committed, &CODES)?,
        "{committed}"
    );
    tells_what_went(&answered, &["certainty"], "AllergyIntolerance.reaction");
    Ok(())
}

#[tokio::test]
async fn two_reactions_that_may_each_be_the_changed_one_are_refused() -> Result<(), Box<dyn Error>>
{
    let [urticaria, ..] = CODES;
    let held = [
        (reaction(urticaria, "mild"), true),
        (reaction(urticaria, "severe"), false),
    ];
    let answered = sent(allergy(&held).await?, |allergy| {
        allergy["reaction"] = json!([reaction(urticaria, "moderate")]);
    })
    .await?;
    let issue = &answered.body()["issue"][0];
    assert_eq!("error", issue["severity"], "{issue}");
    assert_eq!(
        "AllergyIntolerance.reaction", issue["expression"][0],
        "{issue}"
    );
    let said = issue["diagnostics"].as_str().ok_or("the reason")?;
    for words in ["certainty", "not clear which", "nothing is saved"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    assert!(!said.contains("Confirmed"), "no value is told: {said}");
    Ok(())
}

/// Returns a stored diagnosis that holds `items` beside its own, and `Last updated` when
/// `is_dated`.
pub(super) async fn diagnosis(
    items: &[Value],
    is_dated: bool,
) -> Result<(Harness, Value, Group), Box<dyn Error>> {
    diagnosis_of(group_named("EHDSCondition")?, items, is_dated).await
}

/// Returns the diagnosis of `group` as [`diagnosis`] does.
pub(super) async fn diagnosis_of(
    group: Group,
    items: &[Value],
    is_dated: bool,
) -> Result<(Harness, Value, Group), Box<dyn Error>> {
    // What names a diagnosis is what its template requires.
    let harness = annex_x_stored().await?;
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    list(&mut stood, ITEMS)?.extend_from_slice(items);
    if is_dated {
        let day = json!({ "_type": "DV_DATE_TIME", "value": "2026-01-11T10:00:00Z" });
        stood["content"][0]["items"][0]["protocol"] = json!({
            "_type": "ITEM_TREE",
            "name": text("Tree"),
            "archetype_node_id": "at0032",
            "items": [element("at0070", &day)]
        });
    }
    Ok((harness, stood, group))
}

#[tokio::test]
async fn a_corrected_diagnosis_is_taken_and_what_was_said_of_the_wrong_one_is_named()
-> Result<(), Box<dyn Error>> {
    // CKM problem_diagnosis.v1 at0078 is "Cause", at0070 "Last updated".
    let cause = element("at0078", &text("Invented cause"));
    for (items, is_dated, names) in [
        (vec![cause.clone()], false, vec!["cause"]),
        (Vec::new(), true, vec!["last updated"]),
        (vec![cause], true, vec!["cause", "last updated"]),
    ] {
        let answered = sent(diagnosis(&items, is_dated).await?, |condition| {
            condition["code"] = concept("73211009");
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        assert!(committed.contains("73211009"), "{committed}");
        for gone in ["Invented cause", "at0070"] {
            assert!(!committed.contains(gone), "{gone}: {committed}");
        }
        tells_what_went(&answered, &names, "Condition.code");
        assert!(!answered.body().to_string().contains("Invented cause"));
    }
    Ok(())
}

#[tokio::test]
async fn a_diagnosis_with_a_code_more_or_another_onset_is_the_same_one()
-> Result<(), Box<dyn Error>> {
    let causes = ["One invented cause", "Another invented cause"];
    let items = causes.map(|cause| element("at0078", &text(cause)));
    let coded = |condition: &mut Value| {
        let first = condition["code"]["coding"][0].take();
        let icd = json!({ "system": "http://hl7.org/fhir/sid/icd-10", "code": "I10" });
        condition["code"]["coding"] = json!([icd, first]);
    };
    let dated = |condition: &mut Value| condition["onsetDateTime"] = json!("2026-01-12");
    let changes: [&dyn Fn(&mut Value); 2] = [&coded, &dated];
    for change in changes {
        let answered = sent(diagnosis(&items, true).await?, change).await?;
        let committed = answered.committed().await?.to_string();
        for cause in causes {
            assert!(committed.contains(cause), "{cause}: {committed}");
        }
        assert!(!committed.contains("at0070"), "{committed}");
        tells_what_went(&answered, &["last updated"], "Condition");
        // One line names what stays, however many there are of it.
        assert_eq!(
            1,
            told(&answered, "still holds cause,").len(),
            "{}",
            answered.body()
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_diagnosis_in_words_is_the_same_one_in_other_capitals_and_punctuation()
-> Result<(), Box<dyn Error>> {
    let cause = [element("at0078", &text("Invented cause"))];
    for (words, is_same) in [("asthma  Mild.", true), ("Asthma, severe", false)] {
        let mut group = group_named("EHDSCondition")?;
        group.resource["code"] = json!({ "text": "Asthma, mild" });
        let answered = sent(diagnosis_of(group, &cause, false).await?, |condition| {
            condition["code"] = json!({ "text": words });
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        assert!(committed.contains(words), "{committed}");
        assert_eq!(is_same, committed.contains("Invented cause"), "{committed}");
        let gone: &[&str] = if is_same { &[] } else { &["cause"] };
        tells_what_went(&answered, gone, "Condition.code");
    }
    Ok(())
}

/// A code that is corrected beside one that stands, or another spelling of the name, makes no other
/// diagnosis: that two of one class are two is a rule for medicines (#3728).
#[tokio::test]
async fn a_diagnosis_of_which_the_name_or_one_code_is_corrected_is_the_same_one()
-> Result<(), Box<dyn Error>> {
    let cause = [element("at0078", &text("Invented cause"))];
    let coded = |icd: &str, words: &str| {
        let icd = json!({ "system": "http://hl7.org/fhir/sid/icd-10", "code": icd });
        let mut code = concept("44054006");
        code["coding"] = json!([code["coding"][0], icd]);
        code["text"] = json!(words);
        code
    };
    let stood = coded("E10", "Diabetes type 2");
    for now in [
        coded("E10", "Diabetes type II"),
        coded("E10", "Diabetes mellitus"),
        coded("E11", "Diabetes type 2"),
    ] {
        let mut group = group_named("EHDSCondition")?;
        group.resource["code"] = stood.clone();
        let answered = sent(diagnosis_of(group, &cause, false).await?, |condition| {
            condition["code"] = now.clone();
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        assert!(committed.contains("Invented cause"), "{now}: {committed}");
        tells_what_went(&answered, &[], "Condition.code");
    }
    Ok(())
}

/// A reaction is the same one while one of its symptoms stands, so what was said of it stays
/// (#3728).
#[tokio::test]
async fn a_reaction_of_which_one_symptom_is_corrected_stays_certain() -> Result<(), Box<dyn Error>>
{
    let [urticaria, anaphylaxis, angioedema] = CODES;
    let of = |codes: &[&str]| {
        let symptoms: Vec<Value> = codes.iter().map(|code| concept(code)).collect();
        json!({ "manifestation": symptoms, "severity": "mild" })
    };
    for (now, shown, is_certain) in [
        (
            vec![urticaria, anaphylaxis],
            [urticaria, anaphylaxis].concat(),
            true,
        ),
        (vec![urticaria], urticaria.to_owned(), true),
        (vec![anaphylaxis], anaphylaxis.to_owned(), false),
    ] {
        let stood = allergy(&[(of(&[urticaria, angioedema]), true)]).await?;
        let answered = sent(stood, |allergy| allergy["reaction"] = json!([of(&now)])).await?;
        let mut committed = answered.committed().await?;
        assert_eq!(
            vec![(shown, is_certain)],
            reactions(&mut committed, &CODES)?,
            "{now:?}: {}",
            answered.body()
        );
    }
    Ok(())
}

/// Returns the resource a search gives of `stood`, with what it was found by.
pub(super) async fn as_read(
    (harness, stood, group): (Harness, Value, Group),
) -> Result<((Harness, Value, Group), Value), Box<dyn Error>> {
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    let search = group.searches.first().ok_or("a search")?;
    let (status, body) = get(&harness, &format!("{}?{search}", group.resource_type)).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let read = matches(&body).first().ok_or("the resource")?["resource"].clone();
    Ok(((harness, stood, group), read))
}

#[tokio::test]
async fn a_resource_that_is_sent_back_as_it_was_read_changes_nothing_and_says_nothing()
-> Result<(), Box<dyn Error>> {
    // CKM problem_diagnosis.v1 at0073 is "Diagnostic certainty", which goes out in a note.
    let in_words = [
        element("at0073", &text("Certain")),
        element("at0078", &text("Invented cause")),
    ];
    let problem = ["Certain", "Invented cause", "at0070"];
    let order = ["at0150", "at0047", "Invented guidance", "SYN-ORDER"];
    for (stood, stays) in [
        (diagnosis(&in_words, true).await?, problem.as_slice()),
        (medicine().await?, order.as_slice()),
    ] {
        let (stood, read) = as_read(stood).await?;
        let answered = sent(stood, |resource| *resource = read).await?;
        let committed = answered.committed().await?.to_string();
        for stays in stays {
            assert!(committed.contains(stays), "{stays}: {committed}");
        }
        assert!(!committed.contains("in the record"), "{committed}");
        for words in ["still holds", "no longer in the record"] {
            let told = told(&answered, words);
            assert!(told.is_empty(), "{words}: {told:?}");
        }
    }
    Ok(())
}

/// A group with the days its record holds, the one that stays with the names of those that go,
/// and a change of the resource.
type Reviewed<'a> = (
    (&'a str, &'a [&'a str]),
    (&'a str, &'a [&'a str]),
    &'a dyn Fn(&mut Value),
);

#[tokio::test]
async fn the_day_of_the_next_review_stays_beside_a_change() -> Result<(), Box<dyn Error>> {
    // CKM precaution.v1 at0009 is "Review date" and at0004 "Last updated";
    // advance_care_directive.v2 at0056 is "Review due date".
    let ends = |flag: &mut Value| flag["period"]["end"] = json!("2027-06-01T00:00:00Z");
    let noted = |consent: &mut Value| {
        consent["extension"][2]["valueAnnotation"]["text"] = json!("Another invented comment");
    };
    let cases: [Reviewed<'_>; 2] = [
        (
            ("EHDSAlert", &["at0009", "at0004"]),
            ("review date", &["last updated"]),
            &ends,
        ),
        (
            ("EHDSAdvanceDirective", &["at0056"]),
            ("review due date", &[]),
            &noted,
        ),
    ];
    for ((name, codes), (review, gone), change) in cases {
        let harness = annex_x().await?;
        let group = group_named(name)?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        for code in codes {
            let day = json!({ "_type": "DV_DATE_TIME", "value": "2026-12-01T00:00:00Z" });
            list(&mut stood, "/content/0/protocol/items")?.push(element(code, &day));
        }
        let answered = sent((harness, stood, group), change).await?;
        let committed = answered.committed().await?.to_string();
        let stays: Vec<&str> = (codes.iter().copied())
            .filter(|code| committed.contains(&format!("\"{code}\"")))
            .collect();
        assert_eq!(codes[..1], stays[..], "{name}: {committed}");
        tells_what_went(&answered, gone, "Flag");
        let held = told(&answered, &format!("still holds {review},"));
        assert_eq!(1, held.len(), "{name}: {}", answered.body());
    }
    Ok(())
}

#[tokio::test]
async fn a_severity_that_comes_back_as_it_was_read_stays() -> Result<(), Box<dyn Error>> {
    // CKM problem_diagnosis.v1 at0005 is "Severity" and at0049 "Severe" (#3609).
    let severity = element("at0005", &local("at0049", "Severe"));
    for (is_back, code) in [(true, "38341003"), (true, "73211009"), (false, "38341003")] {
        let stood = diagnosis(std::slice::from_ref(&severity), false).await?;
        let (stood, read) = as_read(stood).await?;
        let read = &read["severity"];
        assert!(read.is_object(), "the severity is read: {read}");
        let answered = sent(stood, |condition| {
            condition["code"] = concept(code);
            condition["onsetDateTime"] = json!("2026-01-12");
            if is_back {
                condition["severity"] = read.clone();
            }
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        assert_eq!(is_back, committed.contains("at0049"), "{committed}");
        assert!(
            !answered.body().to_string().contains("Condition.severity"),
            "{}",
            answered.body()
        );
    }
    Ok(())
}

/// Returns a stored medicine that another application gave directions for a machine, the
/// amount of a day, a guidance, a number of its own and more.
pub(super) async fn medicine() -> Result<(Harness, Value, Group), Box<dyn Error>> {
    let harness = annex_x_stored().await?;
    let group = group_named("EHDSMedicationUse")?;
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    let at = order_at(&stood).ok_or("the order")?;
    let day = json!({ "_type": "DV_QUANTITY", "magnitude": 40.0, "units": "mg" });
    let cluster = |code: &str, item: &Value| {
        json!({
            "_type": "CLUSTER",
            "name": text("A synthetic name"),
            "archetype_node_id": code,
            "items": [item]
        })
    };
    let directions = json!({
        "_type": "DV_PARSABLE",
        "value": "Invented directions for a machine",
        "formalism": "text/plain"
    });
    let number = json!({ "_type": "DV_IDENTIFIER", "id": "SYN-ORDER" });
    let total = cluster("at0150", &element("at0151", &day));
    list(&mut stood, &format!("{at}/activities/0/description/items"))?.extend([
        element("at0047", &directions),
        element("at0173", &text("Invented directions for a fever")),
        element("at0174", &text("Halved for the kidneys")),
        element("at0179", &text("Invented guidance")),
        cluster("at0062", &total),
    ]);
    let order = stood.pointer_mut(&at).ok_or("the order")?;
    order["protocol"] = json!({
        "_type": "ITEM_TREE",
        "name": text("Tree"),
        "archetype_node_id": "at0005",
        "items": [element("at0004", &number)]
    });
    Ok((harness, stood, group))
}

#[tokio::test]
async fn a_new_dosage_takes_the_old_amount_of_a_day_with_it() -> Result<(), Box<dyn Error>> {
    // CKM medication_order.v3 at0151 is "Total daily amount", at0047 "Parsable directions",
    // at0173 "Specific directions description", at0174 "Dosage justification" and at0179
    // "Clinician guidance".
    let (stood, read) = as_read(medicine().await?).await?;
    let order = &read["basedOn"];
    assert!(order.is_array(), "a read shows the order: {read}");
    let answered = sent(stood, |statement| {
        statement["dosage"][0]["text"] = json!("Half a tablet twice a day");
        statement["basedOn"] = order.clone();
    })
    .await?;
    let committed = answered.committed().await?.to_string();
    for gone in ["at0150", "at0047", "at0173", "at0174"] {
        assert!(!committed.contains(gone), "{gone}: {committed}");
    }
    for stays in ["Invented guidance", "SYN-ORDER"] {
        assert!(committed.contains(stays), "{stays}: {committed}");
    }
    let names = [
        "total daily amount",
        "parsable directions",
        "specific directions description",
        "dosage justification",
    ];
    tells_what_went(&answered, &names, "MedicationStatement.dosage");
    let held = told(&answered, "still holds clinician guidance");
    assert_eq!(1, held.len(), "{}", answered.body());
    Ok(())
}

#[tokio::test]
async fn another_medicine_keeps_nothing_that_was_said_of_the_first() -> Result<(), Box<dyn Error>> {
    let answered = sent(medicine().await?, |statement| {
        statement["contained"][0]["code"] = concept("387207008");
    })
    .await?;
    let committed = answered.committed().await?.to_string();
    assert!(committed.contains("387207008"), "{committed}");
    for gone in [
        "at0150",
        "at0047",
        "at0173",
        "at0174",
        "Invented guidance",
        "SYN-ORDER",
    ] {
        assert!(!committed.contains(gone), "{gone}: {committed}");
    }
    let names = [
        "total daily amount",
        "parsable directions",
        "specific directions description",
        "dosage justification",
        "clinician guidance",
        "number of the order",
    ];
    tells_what_went(&answered, &names, "MedicationStatement");
    Ok(())
}
