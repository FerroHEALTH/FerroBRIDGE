// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a later message does to a culture that stands (#3228): an antibiotic goes to its own
//! organism or nowhere.
//!
//! HL7 v2.5.1 §7.5.5.1: the sub-ID of an organism (OBX-4) "never changes" while its name
//! can, and §7.5.5.3 has the organism sent again without its antibiogram.

use std::error::Error;

use super::Laboratory;
use super::culture::{Block, CIPRO, OF_ONE, OPEN, ORGANISM, OXA, REPORT, block, child, culture};
use super::statuses::told;
use crate::operations::hl7v2_laboratory_out::observations_of;

/// A culture of two organisms, one that ciprofloxacin acts on and one that resists it.
const TWO: [(&str, &str, &str, &str); 4] = [
    (ORGANISM, "1", "S. aureus", "F"),
    (CIPRO, "1", "S", "F"),
    (ORGANISM, "2", "E. coli", "F"),
    (CIPRO, "2", "R", "F"),
];

/// One organism and its antibiotic, none with a sub-ID.
const FLAT: [(&str, &str, &str, &str); 2] =
    [(ORGANISM, "", "S. aureus", "F"), (CIPRO, "", "S", "F")];

/// Two organisms and their antibiotics, none with a sub-ID.
const UNTIED: [(&str, &str, &str, &str); 4] = [
    (ORGANISM, "", "S. aureus", "F"),
    (CIPRO, "", "S", "F"),
    (ORGANISM, "", "E. coli", "F"),
    (CIPRO, "", "R", "F"),
];

/// The blocks of [`TWO`] as they stand.
fn two() -> Vec<Block> {
    vec![
        block(OF_ONE, &["600-7 S. aureus #1", "185-9 S"]),
        block(OF_ONE, &["600-7 E. coli #2", "185-9 R"]),
    ]
}

impl Laboratory {
    /// Starts what [`Laboratory::open`] starts and stores the culture `results`.
    async fn with_culture(
        results: &[(&str, &str, &str, &str)],
    ) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(laboratory) = Self::open().await? else {
            return Ok(None);
        };
        laboratory.took(&culture("ORU-1", 10, results)).await?;
        Ok(Some(laboratory))
    }

    /// Returns the blocks of the one standing report.
    async fn one_culture(&self) -> Result<Vec<Block>, Box<dyn Error>> {
        let mut found = self.blocks().await?;
        let report = found.pop().ok_or("a report")?;
        assert!(found.is_empty(), "one report: {found:?}");
        Ok(report)
    }

    /// Sends `message`, which is refused with a text that holds `why` and changes nothing.
    async fn refuses_culture(&self, message: &str, why: &str) -> Result<(), Box<dyn Error>> {
        let before = self.blocks().await?;
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{ack}");
        assert!(ack.contains(why), "the sender is told {why}: {ack}");
        assert_eq!(before, self.blocks().await?, "nothing changed");
        Ok(())
    }
}

#[tokio::test]
async fn a_later_antibiotic_joins_the_organism_of_its_sub_id() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let later = culture("ORU-2", 20, &[(OXA, "2", "R", "F")]);
    laboratory.took(&later).await?;
    let mut expected = two();
    expected[1].1.push(String::from("6932-8 R"));
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

#[tokio::test]
async fn a_later_antibiotic_of_no_known_organism_is_not_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    for (control, id) in [("ORU-2", ""), ("ORU-3", "3")] {
        let later = culture(control, 20, &[(OXA, id, "R", "F")]);
        let why = "nothing says for certain which organism";
        laboratory.refuses_culture(&later, why).await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_antibiotic_is_corrected_and_taken_back_in_its_own_block() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let corrected = culture("ORU-2", 20, &[(CIPRO, "2", "S", "C")]);
    laboratory.took(&corrected).await?;
    let mut expected = two();
    expected[1] = block(OF_ONE, &["600-7 E. coli #2", "185-9 S"]);
    assert_eq!(expected, laboratory.one_culture().await?);

    let gone = culture("ORU-3", 30, &[(CIPRO, "2", "", "D")]);
    laboratory.took(&gone).await?;
    expected[1] = block(OF_ONE, &["600-7 E. coli #2"]);
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

#[tokio::test]
async fn a_second_organism_that_comes_later_has_a_block_of_its_own() -> Result<(), Box<dyn Error>> {
    let first = [(ORGANISM, "1", "S. aureus", "F"), (CIPRO, "1", "S", "F")];
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let second = [(ORGANISM, "2", "E. coli", "F"), (CIPRO, "2", "R", "F")];
    laboratory.took(&culture("ORU-2", 20, &second)).await?;
    assert_eq!(two(), laboratory.one_culture().await?);

    // One without an antibiogram.
    let yeast = culture("ORU-3", 30, &[(ORGANISM, "3", "C. albicans", "F")]);
    laboratory.took(&yeast).await?;
    let mut expected = two();
    expected.push(block(OF_ONE, &["600-7 C. albicans #3"]));
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

#[tokio::test]
async fn a_second_organism_after_a_report_that_ties_nothing_is_refused()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&FLAT).await? else {
        return Ok(());
    };
    let why = "could read as one of both";
    let second = [(ORGANISM, "2", "E. coli", "F"), (CIPRO, "2", "R", "F")];
    let second = culture("ORU-2", 20, &second);
    laboratory.refuses_culture(&second, why).await?;
    let alone = culture("ORU-3", 30, &[(ORGANISM, "2", "E. coli", "F")]);
    laboratory.refuses_culture(&alone, why).await?;

    // The laboratory takes the old results back and sends the culture anew.
    let mut anew = vec![(ORGANISM, "", "", "D"), (CIPRO, "", "", "D")];
    anew.extend(TWO);
    laboratory.took(&culture("ORU-4", 40, &anew)).await?;
    assert_eq!(two(), laboratory.one_culture().await?);
    Ok(())
}

// A laboratory that numbers the organisms once a second one grows (#3716).
#[tokio::test]
async fn a_culture_without_sub_ids_is_written_anew_when_all_of_it_comes_with_them()
-> Result<(), Box<dyn Error>> {
    for status in ["P", "F"] {
        let first = FLAT.map(|(test, id, value, _)| (test, id, value, status));
        let Some(laboratory) = Laboratory::with_culture(&first).await? else {
            return Ok(());
        };
        laboratory.took(&culture("ORU-2", 20, &TWO)).await?;
        assert_eq!(two(), laboratory.one_culture().await?, "none stands twice");
        // The antibiotic is found by the sub-ID it has now.
        let corrected = culture("ORU-3", 30, &[(CIPRO, "1", "R", "C")]);
        laboratory.took(&corrected).await?;
        assert_eq!(
            vec![
                block(OF_ONE, &["600-7 S. aureus #1", "185-9 R"]),
                block(OF_ONE, &["600-7 E. coli #2", "185-9 R"]),
            ],
            laboratory.one_culture().await?
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_culture_without_sub_ids_stands_when_the_new_one_leaves_a_doubt()
-> Result<(), Box<dyn Error>> {
    let first = FLAT.map(|(test, id, value, _)| (test, id, value, "P"));
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let why = "could read as one of both";
    let one = |value| [(ORGANISM, "1", "S. aureus", "F"), (CIPRO, "1", value, "F")];
    let two = |name, value| [(ORGANISM, "2", name, "F"), (CIPRO, "2", value, "F")];
    let another = [(ORGANISM, "1", "S. aureus", "F"), (OXA, "1", "S", "F")];
    for (control, culture_sent) in [
        ("ORU-2", [one("R"), two("E. coli", "R")].concat()),
        ("ORU-3", [another, two("E. coli", "S")].concat()),
        ("ORU-4", [one("S"), two("S. aureus", "S")].concat()),
        ("ORU-5", two("S. aureus", "S").to_vec()),
    ] {
        let message = culture(control, 20, &culture_sent);
        laboratory.refuses_culture(&message, why).await?;
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("OBR^1"), "{control} names its order: {ack}");
    }
    Ok(())
}

// A culture on the wrong patient.
#[tokio::test]
async fn a_culture_of_two_organisms_is_taken_back_whole() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let all = TWO.map(|(test, id, _, _)| (test, id, "", "D"));
    laboratory.took(&culture("ORU-2", 20, &all)).await?;
    assert_eq!(Vec::<Vec<Block>>::new(), laboratory.blocks().await?);
    Ok(())
}

#[tokio::test]
async fn an_organism_that_stood_alone_moves_to_its_antibiotics() -> Result<(), Box<dyn Error>> {
    let first = [
        ("664-3", "", "rods", "F"),
        (ORGANISM, "1", "Gram-negative rods", "P"),
    ];
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let later = [(ORGANISM, "1", "E. coli", "F"), (CIPRO, "1", "R", "F")];
    let ack = laboratory.took(&culture("ORU-2", 20, &later)).await?;
    assert!(
        !ack.contains("name of this organism"),
        "the normal course: {ack}"
    );
    assert_eq!(
        vec![
            block(REPORT, &["664-3 rods"]),
            block(OF_ONE, &["600-7 E. coli #1", "185-9 R"]),
        ],
        laboratory.one_culture().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_corrected_name_says_that_the_antibiotics_were_not_sent_again()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let named = culture("ORU-2", 20, &[(ORGANISM, "2", "K. pneumoniae", "C")]);
    let ack = laboratory.took(&named).await?;
    assert!(told(&ack, "the name of this organism is corrected")?.contains("|W|"));
    let mut expected = two();
    expected[1] = block(OF_ONE, &["600-7 K. pneumoniae #2", "185-9 R"]);
    assert_eq!(expected, laboratory.one_culture().await?);
    let record = laboratory.compositions().await?.concat();
    let said = "changed the name of this organism after these results";
    assert_eq!(1, record.matches(said).count(), "in its block: {record}");
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let read = observations_of(&rows[0][0])?;
    let told: Vec<_> = (read.iter())
        .filter(|one| one["note"].to_string().contains(said))
        .collect();
    let [organism] = told.as_slice() else {
        return Err(format!("the organism says it to a FHIR client: {read:?}").into());
    };
    assert_eq!("K. pneumoniae", organism["valueString"]);
    Ok(())
}

#[tokio::test]
async fn the_antibiotics_of_an_organism_taken_back_are_of_no_later_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let gone = culture("ORU-2", 20, &[(ORGANISM, "2", "", "D")]);
    let ack = laboratory.took(&gone).await?;
    assert!(told(&ack, "took back this organism")?.contains("|W|"));
    let mut expected = two();
    expected[1] = block(OPEN, &["185-9 R ?"]);
    assert_eq!(expected, laboratory.one_culture().await?);

    let again = [(ORGANISM, "2", "K. oxytoca", "F"), (CIPRO, "2", "S", "F")];
    laboratory.took(&culture("ORU-3", 30, &again)).await?;
    expected.push(block(OF_ONE, &["600-7 K. oxytoca #2", "185-9 S"]));
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

// HL7 v2.5.1 §7.4.1.26: some laboratories give the order of each antibiogram one number.
#[tokio::test]
async fn two_antibiograms_under_one_number_stay_apart() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let antibiogram = |control: &str, minute: u8, isolate: &str, answer: &str, status: &str| {
        culture(control, minute, &[(ORGANISM, isolate, "Synthetic", "F")])
            .replace("FILLED-1", &format!("FILLED-1-{control}"))
            + &child(2, "FILLED-2", &format!("600-7^{isolate}|||^FILLED-0"))
            + &format!("OBX|1|ST|{CIPRO}^Synthetic {CIPRO}^LN||{answer}||||||{status}\r")
    };
    laboratory
        .took(&antibiogram("ORU-1", 10, "1", "S", "F"))
        .await?;
    laboratory
        .took(&antibiogram("ORU-2", 20, "2", "R", "F"))
        .await?;
    let answers = |blocks: Vec<Vec<Block>>| {
        let results = blocks
            .into_iter()
            .flatten()
            .flat_map(|(_, results)| results);
        results
            .filter(|one| one.starts_with(CIPRO))
            .collect::<Vec<_>>()
    };
    let stored = answers(laboratory.blocks().await?);
    assert_eq!(vec!["185-9 R ?", "185-9 S ?"], stored);

    laboratory
        .took(&antibiogram("ORU-3", 30, "2", "I", "C"))
        .await?;
    let stored = answers(laboratory.blocks().await?);
    assert_eq!(vec!["185-9 I ?", "185-9 S ?"], stored);
    Ok(())
}

#[tokio::test]
async fn a_correction_of_one_of_two_untied_answers_waits_and_the_whole_does_not()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&UNTIED).await? else {
        return Ok(());
    };
    let one = culture("ORU-2", 20, &[(CIPRO, "", "I", "C")]);
    let why = "more than one result of this test";
    laboratory.refuses_culture(&one, why).await?;
    let gone = culture("ORU-3", 25, &[(CIPRO, "", "", "D")]);
    let why = "can hold results of more than one organism";
    laboratory.refuses_culture(&gone, why).await?;

    let both = [(CIPRO, "", "S", "C"), (CIPRO, "", "I", "C")];
    laboratory.took(&culture("ORU-4", 30, &both)).await?;
    let mut stored = laboratory.one_culture().await?;
    let (kind, mut results) = stored.pop().ok_or("a block")?;
    results.sort();
    assert_eq!(OPEN, kind);
    assert_eq!(
        vec![
            "185-9 I ?",
            "185-9 S ?",
            "600-7 E. coli ?",
            "600-7 S. aureus ?"
        ],
        results
    );

    // A culture on the wrong patient.
    let all = UNTIED.map(|(test, id, _, _)| (test, id, "", "D"));
    laboratory.took(&culture("ORU-5", 40, &all)).await?;
    assert_eq!(Vec::<Vec<Block>>::new(), laboratory.blocks().await?);
    Ok(())
}

/// `message` with the hour of 25 September 2026 each of its OBX was measured at (OBX-14).
fn timed(message: &str, hours: &[&str]) -> String {
    let mut hours = hours.iter();
    let lines = message.split_terminator('\r').map(|line| {
        let is_result = line.starts_with("OBX|");
        match is_result.then(|| hours.next()).flatten() {
            Some(hour) => format!("{line}|||20260925{hour}0000+0200\r"),
            None => format!("{line}\r"),
        }
    });
    lines.collect()
}

/// One organism, and its antibiotic that is not final and was measured an hour later.
async fn with_two_times() -> Result<Option<Laboratory>, Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(None);
    };
    let first = [(ORGANISM, "1", "E. coli", "F"), (CIPRO, "1", "S", "P")];
    let first = timed(&culture("ORU-1", 10, &first), &["12", "13"]);
    let ack = laboratory.took(&first).await?;
    let warned = told(&ack, "the time of this result (OBX-14) is not stored")?;
    assert!(warned.contains("OBX^2^14"), "{warned}");
    Ok(Some(laboratory))
}

// HL7 v2.5.1 §7.4.2.14: a result can have a time of its own.
#[tokio::test]
async fn an_antibiotic_with_a_time_of_its_own_finds_its_organism_again()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = with_two_times().await? else {
        return Ok(());
    };
    let steps = [
        ((CIPRO, "1", "R", "F"), vec!["185-9 R"]),
        ((CIPRO, "1", "I", "C"), vec!["185-9 I"]),
        ((OXA, "1", "R", "F"), vec!["185-9 I", "6932-8 R"]),
        ((CIPRO, "1", "", "D"), vec!["6932-8 R"]),
    ];
    for (place, (result, stands)) in (2_u8..).zip(steps) {
        let (_, _, _, status) = result;
        let control = format!("ORU-{place}");
        let later = culture(&control, place * 10, &[result]);
        let ack = laboratory.took(&timed(&later, &["13"])).await?;
        if status != "D" {
            told(&ack, "the time of this result (OBX-14) is not stored")?;
        }
        let results = [vec!["600-7 E. coli #1"], stands].concat();
        let expected = vec![block(OF_ONE, &results)];
        assert_eq!(expected, laboratory.one_culture().await?, "{control}");
    }
    Ok(())
}

/// `message` of a specimen that was taken four hours before the other ones (OBR-7).
fn of_the_morning(message: &str) -> String {
    let (noon, morning) = ("|20260925120000+0200|", "|20260925080000+0200|");
    assert_eq!(1, message.matches(noon).count(), "{message}");
    message.replace(noon, morning)
}

#[tokio::test]
async fn a_result_of_another_specimen_joins_no_organism() -> Result<(), Box<dyn Error>> {
    let first = [(ORGANISM, "1", "E. coli", "F"), (CIPRO, "1", "S", "P")];
    let first = culture("ORU-1", 10, &first);
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.took(&timed(&first, &["13", "13"])).await?;
    for (control, result) in [
        ("ORU-2", (OXA, "1", "R", "F")),
        ("ORU-3", (CIPRO, "1", "R", "F")),
    ] {
        let other = of_the_morning(&culture(control, 20, &[result]));
        let why = "nothing says for certain which organism";
        laboratory
            .refuses_culture(&timed(&other, &["13"]), why)
            .await?;
    }
    let same = timed(&culture("ORU-4", 30, &[(OXA, "1", "R", "F")]), &["13"]);
    laboratory.took(&same).await?;
    let expected = ["600-7 E. coli #1", "185-9 S", "6932-8 R"];
    assert_eq!(
        vec![block(OF_ONE, &expected)],
        laboratory.one_culture().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_specimen_without_times_of_its_results_has_a_report_of_its_own()
-> Result<(), Box<dyn Error>> {
    let first = [(ORGANISM, "1", "E. coli", "F"), (CIPRO, "1", "S", "F")];
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let other = culture("ORU-2", 20, &[(OXA, "1", "R", "F")]);
    laboratory.took(&of_the_morning(&other)).await?;
    assert_eq!(
        vec![
            vec![block(OF_ONE, &["600-7 E. coli #1", "185-9 S"])],
            vec![block(REPORT, &["6932-8 R"])],
        ],
        laboratory.blocks().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_remark_and_an_antibiotic_join_the_organism_in_either_order() -> Result<(), Box<dyn Error>>
{
    let remark = ("ESBL", "2", "positive", "F");
    let answer = (OXA, "2", "R", "F");
    for (later, stands) in [
        ([remark, answer], ["ESBL positive", "6932-8 R"]),
        ([answer, remark], ["6932-8 R", "ESBL positive"]),
    ] {
        let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
            return Ok(());
        };
        laboratory.took(&culture("ORU-2", 20, &later)).await?;
        let mut expected = two();
        expected[1].1.extend(stands.map(str::to_owned));
        assert_eq!(expected, laboratory.one_culture().await?);
    }
    Ok(())
}

#[tokio::test]
async fn a_remark_under_an_unknown_sub_id_is_no_organism() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let later = [("ESBL", "3", "positive", "F"), (OXA, "3", "R", "F")];
    let why = "nothing says for certain which organism";
    let later = culture("ORU-2", 20, &later);
    laboratory.refuses_culture(&later, why).await
}

#[tokio::test]
async fn an_antibiotic_the_organism_has_already_is_not_stored_beside_it()
-> Result<(), Box<dyn Error>> {
    for [organism, its, other] in [["1a", "1a", "1b"], ["1.1", "1.2", "1.3"]] {
        let first = [(ORGANISM, organism, "E. coli", "F"), (CIPRO, its, "S", "F")];
        let Some(laboratory) = Laboratory::with_culture(&first).await? else {
            return Ok(());
        };
        let later = culture("ORU-2", 20, &[(CIPRO, other, "R", "F")]);
        let why = "has another result of this test";
        laboratory.refuses_culture(&later, why).await?;
    }
    Ok(())
}

#[tokio::test]
async fn antibiotics_of_two_known_organisms_are_no_untied_ones() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
        return Ok(());
    };
    let both = [(CIPRO, "1", "R", "C"), (CIPRO, "2", "S", "C")];
    let ack = laboratory.took(&culture("ORU-2", 20, &both)).await?;
    assert!(!ack.contains("more than one organism"), "{ack}");
    let mut expected = two();
    expected[0].1[1] = String::from("185-9 R");
    expected[1].1[1] = String::from("185-9 S");
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

#[tokio::test]
async fn late_antibiotics_with_several_times_all_join_their_organisms() -> Result<(), Box<dyn Error>>
{
    let steps = [
        (
            ["2", "2"],
            ["12", "13"],
            [vec![], vec!["6932-8 R", "18998-5 S"]],
        ),
        (
            ["1", "2"],
            ["12", "13"],
            [vec!["6932-8 R"], vec!["18998-5 S"]],
        ),
        (
            ["1", "2"],
            ["13", ""],
            [vec!["6932-8 R"], vec!["18998-5 S"]],
        ),
    ];
    for (ids, hours, joined) in steps {
        let Some(laboratory) = Laboratory::with_culture(&TWO).await? else {
            return Ok(());
        };
        let [one, other] = ids;
        let later = [(OXA, one, "R", "F"), ("18998-5", other, "S", "F")];
        let later = timed(&culture("ORU-2", 20, &later), &hours);
        let later = later.replace("|||202609250000+0200", "");
        let ack = laboratory.took(&later).await?;
        told(&ack, "the time of this result (OBX-14) is not stored")?;
        let mut expected = two();
        for (block, results) in expected.iter_mut().zip(joined) {
            block.1.extend(results.into_iter().map(str::to_owned));
        }
        assert_eq!(expected, laboratory.one_culture().await?, "{ids:?}");
    }
    Ok(())
}

#[tokio::test]
async fn late_antibiotics_of_organisms_in_two_reports_are_told_to_come_apart()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = timed(&culture("ORU-1", 10, &TWO), &["12", "12", "13", "13"]);
    laboratory.took(&first).await?;
    assert_eq!(
        2,
        laboratory.blocks().await?.len(),
        "a report for each time"
    );
    let late = [(OXA, "1", "R", "F"), ("18998-5", "2", "S", "F")];
    let both = timed(&culture("ORU-2", 20, &late), &["13", "13"]);
    let why = "send the results of each organism in a message of its own";
    laboratory.refuses_culture(&both, why).await?;

    for (control, minute, one) in [("ORU-3", 30, late[0]), ("ORU-4", 40, late[1])] {
        let alone = timed(&culture(control, minute, &[one]), &["13"]);
        laboratory.took(&alone).await?;
    }
    let mut stored = laboratory.blocks().await?.concat();
    stored.sort();
    assert_eq!(
        vec![
            block(OF_ONE, &["600-7 E. coli #2", "185-9 R", "18998-5 S"]),
            block(OF_ONE, &["600-7 S. aureus #1", "185-9 S", "6932-8 R"]),
        ],
        stored
    );
    Ok(())
}

// An organism that came alone and an antibiotic after it stand in one list and in no block, as
// an earlier release stored a culture with a sub-ID.
#[tokio::test]
async fn a_culture_in_one_list_moves_into_its_groups_when_all_of_it_comes_again()
-> Result<(), Box<dyn Error>> {
    let first = [(ORGANISM, "1", "S. aureus", "F")];
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let its = culture("ORU-2", 20, &[(CIPRO, "1", "S", "F")]);
    laboratory.took(&its).await?;
    let list = ["600-7 S. aureus", "185-9 S"];
    assert_eq!(vec![block(REPORT, &list)], laboratory.one_culture().await?);
    let second = [(ORGANISM, "2", "E. coli", "F"), (CIPRO, "2", "R", "F")];
    let second = culture("ORU-3", 30, &second);
    let why = "could read as one of both";
    laboratory.refuses_culture(&second, why).await?;

    laboratory.took(&culture("ORU-4", 40, &TWO)).await?;
    assert_eq!(two(), laboratory.one_culture().await?);
    Ok(())
}

// HL7 v2.5.1 §7.4.1.26: the order of an antibiogram names its organism by the sub-ID.
#[tokio::test]
async fn a_second_isolate_that_comes_alone_has_the_number_its_antibiogram_names()
-> Result<(), Box<dyn Error>> {
    let first = [(ORGANISM, "1", "E. coli", "F")];
    let Some(laboratory) = Laboratory::with_culture(&first).await? else {
        return Ok(());
    };
    let second = culture("ORU-2", 20, &[(ORGANISM, "2", "S. aureus", "F")]);
    laboratory.took(&second).await?;
    let organisms = ["600-7 E. coli", "600-7 S. aureus #2"];
    assert_eq!(
        vec![block(REPORT, &organisms)],
        laboratory.one_culture().await?
    );
    let head = culture("ORU-3", 30, &[]);
    let head = head.split("OBR|").next().ok_or("a header")?;
    let order = child(2, "FILLED-2", "600-7^2|||^FILLED-1");
    let answer = format!("OBX|1|ST|{CIPRO}^Synthetic {CIPRO}^LN||R||||||F\r");
    laboratory.took(&format!("{head}{order}{answer}")).await?;
    let record = laboratory.compositions().await?.concat();
    assert_eq!(
        2,
        record.matches("sent with the sub-ID 2").count(),
        "{record}"
    );
    Ok(())
}

// Each result of a culture without sub-IDs has the report of its own time (OBX-14).
#[tokio::test]
async fn an_antibiotic_of_another_time_never_stays_beside_the_organism_it_is_of()
-> Result<(), Box<dyn Error>> {
    let preliminary = |(test, value): (&'static str, &'static str)| (test, "", value, "P");
    let organism = (ORGANISM, "S. aureus");
    let whole = [TWO[0], TWO[1], (OXA, "1", "R", "F"), TWO[2], TWO[3]];
    let changed = [TWO[0], (CIPRO, "1", "R", "F"), TWO[2], TWO[3]];
    for (first, hours, later) in [
        (
            vec![organism, (CIPRO, "S"), (OXA, "R")],
            vec!["12", "12", "13"],
            whole.to_vec(),
        ),
        (
            vec![organism, (CIPRO, "S")],
            vec!["12", "13"],
            changed.to_vec(),
        ),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first: Vec<_> = first.into_iter().map(preliminary).collect();
        let first = timed(&culture("ORU-1", 10, &first), &hours);
        laboratory.took(&first).await?;
        assert_eq!(2, laboratory.blocks().await?.len(), "a report of each time");
        let noon = vec!["12"; later.len()];
        let later = timed(&culture("ORU-2", 20, &later), &noon);
        let why = "stand beside this one";
        laboratory.refuses_culture(&later, why).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_culture_that_takes_the_result_of_another_time_back_is_written_anew()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = [
        (ORGANISM, "", "S. aureus", "P"),
        (CIPRO, "", "S", "P"),
        (OXA, "", "R", "P"),
    ];
    let first = timed(&culture("ORU-1", 10, &first), &["12", "12", "13"]);
    laboratory.took(&first).await?;
    let mut later = vec![(OXA, "", "", "D")];
    later.extend([TWO[0], TWO[1], (OXA, "1", "R", "F"), TWO[2], TWO[3]]);
    let later = timed(
        &culture("ORU-2", 20, &later),
        &["13", "12", "12", "12", "12", "12"],
    );
    laboratory.took(&later).await?;
    let mut expected = two();
    expected[0].1.push(String::from("6932-8 R"));
    assert_eq!(expected, laboratory.one_culture().await?);
    Ok(())
}

#[tokio::test]
async fn a_culture_that_comes_again_at_the_time_of_reading_says_that_it_stands_twice()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = FLAT.map(|(test, id, value, _)| (test, id, value, "P"));
    let first = timed(&culture("ORU-1", 10, &first), &["12", "12"]);
    laboratory.took(&first).await?;
    let later = timed(&culture("ORU-2", 20, &TWO), &["14"; 4]);
    let ack = laboratory.took(&later).await?;
    let warned = told(&ack, "in another report of this order")?;
    assert!(warned.contains("|W|"), "{warned}");
    assert_eq!(2, laboratory.blocks().await?.len(), "both stand");
    let ack = laboratory
        .took(&timed(&culture("ORU-3", 30, &[TWO[3]]), &["14"]))
        .await?;
    assert!(!ack.contains("in another report of this order"), "{ack}");
    Ok(())
}

#[tokio::test]
async fn an_earlier_antibiotic_that_is_not_brought_again_is_told() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = [
        (ORGANISM, "", "S. aureus", "P"),
        (CIPRO, "", "S", "P"),
        (OXA, "", "R", "P"),
    ];
    let first = timed(&culture("ORU-1", 10, &first), &["12", "12", "13"]);
    laboratory.took(&first).await?;
    let later = timed(&culture("ORU-2", 20, &TWO), &["12"; 4]);
    let ack = laboratory.took(&later).await?;
    let warned = told(&ack, "that this message does not bring")?;
    assert!(warned.contains("|W|"), "{warned}");
    let stored = laboratory.blocks().await?;
    assert_eq!(2, stored.len(), "the old one still stands: {stored:?}");
    assert!(stored.contains(&two()), "{stored:?}");
    Ok(())
}
