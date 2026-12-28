// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! No result is lost under an `AA`: a message that holds a value the maps
//! carry nowhere is refused whole, naming the result. No specification
//! governs this: our own design.

use std::error::Error;
use std::time::Duration;

use super::{CONTROL_ID, Running, oru_r01, segments};

/// Returns the ORU^R01 of [`CONTROL_ID`] with `result` as a second OBX.
fn with_result(result: &str) -> Vec<u8> {
    let mut message = oru_r01(CONTROL_ID);
    message.extend_from_slice(result.as_bytes());
    message.push(b'\r');
    message
}

#[tokio::test]
async fn a_text_result_is_taken() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let text = "OBX|2|ST|600-7^Culture^LN^^^^^^Synthetic culture||No growth & see note||||||F|||20260925130000+0200";
    let ack = running.send(&with_result(text)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_message_that_would_lose_a_result_is_refused_ae_at_its_value()
-> Result<(), Box<dyn Error>> {
    // OBX-11 `N`, "Not asked", has no FHIR status, and the guide writes an ED into an R5 extension alone.
    // A number of two parts would keep its first alone.
    for result in [
        "OBX|2|NM|2345-7^Glucose^LN||5.4&6.1|mmol/L|||||F|||20260925130000+0200",
        "OBX|2|NM|2345-7^Glucose^LN||6.1|mmol/L|||||N|||20260925130000+0200",
        "OBX|2|ED|2345-7^Glucose^LN||^application^pdf^Base64^SGVsbG8=||||||F|||20260925130000+0200",
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        let message = with_result(result);
        let ack = running.send(&message).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("OBX^2^5")),
            "the lost result is named: {ack}"
        );
        assert_eq!(
            0,
            running.contributions().await,
            "nor is the other one stored"
        );
        let transformed = running.serving.face.dry_run(&message).await?;
        assert!(transformed.refused.is_some(), "the dry run refuses it too");
        running.stop().await?;
    }
    Ok(())
}

// The mapping of these cases stores the name (OBX-3.9) and the time of a result and no status of it.
#[tokio::test]
async fn a_result_that_is_not_final_is_refused_where_it_would_read_as_final()
-> Result<(), Box<dyn Error>> {
    for status in ["R", "S", "P"] {
        let running = Running::start(true, Duration::ZERO).await?;
        let result = format!(
            "OBX|2|NM|2345-7^Glucose^LN^^^^^^Synthetic glucose||6.1|mmol/L|||||{status}|||20260925130000+0200"
        );
        let ack = running.send(&with_result(&result)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{status}: {ack}"
        );
        assert!(ack.contains("it would read as final"), "{status}: {ack}");
        assert!(ack.contains("map `Observation.status`"), "{status}: {ack}");
        assert_eq!(0, running.contributions().await, "{status}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_value_without_a_status_of_its_own_is_refused_at_its_status() -> Result<(), Box<dyn Error>>
{
    for (status, why) in [("", "no status"), ("I", "still to come")] {
        let running = Running::start(true, Duration::ZERO).await?;
        let result =
            format!("OBX|2|NM|2345-7^Glucose^LN||6.1|mmol/L|||||{status}|||20260925130000+0200");
        let ack = running.send(&with_result(&result)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("OBX^2^11") && error.contains(why)),
            "{status}: {ack}"
        );
        assert_eq!(0, running.contributions().await);
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_withdrawn_result_is_never_stored_as_a_result() -> Result<(), Box<dyn Error>> {
    for (status, value) in [("D", "6.1"), ("W", "6.1"), ("D", ""), ("W", "\"\"")] {
        let running = Running::start(true, Duration::ZERO).await?;
        let result =
            format!("OBX|2|NM|2951-2^Sodium^LN||{value}|mmol/L|||||{status}|||20260925130000+0200");
        let ack = running.send(&with_result(&result)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{status}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("OBX^2^11") && error.contains("correct the record")),
            "{status}: {ack}"
        );
        assert_eq!(0, running.contributions().await, "{status}");
        running.stop().await?;
    }
    Ok(())
}

// The first OBX of the message is the same test at the same time, final and with its value.
#[tokio::test]
async fn a_withdrawn_result_beside_its_replacement_is_not_stored() -> Result<(), Box<dyn Error>> {
    for status in ["D", "W"] {
        let running = Running::start(true, Duration::ZERO).await?;
        let result = format!(
            "OBX|2|NM|2345-7^Glucose^LN^^^^^^Synthetic glucose||6.1|mmol/L|||||{status}|||20260925130000+0200"
        );
        let ack = running.send(&with_result(&result)).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{status}: {ack}"
        );
        assert_eq!(
            1,
            running.contributions().await,
            "the replacement alone: {status}"
        );
        running.stop().await?;
    }
    Ok(())
}

// HL7 v2.5.1 §7.4.2.4: two organisms, each with its own susceptibilities under one sub-id.
// The mapping of these cases stores the name of OBX-3.9.
#[tokio::test]
async fn a_culture_whose_groups_say_which_result_is_of_which_is_stored_without_a_warning()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let when = "||||||F|||20260925130000+0200";
    let mut message = oru_r01(CONTROL_ID);
    for (number, test, group, value) in [
        (
            2,
            "600-7^Organism^LN^^^^^^Synthetic organism",
            1,
            "Synthetic organism A",
        ),
        (
            3,
            "185-9^Ciprofloxacin^LN^^^^^^Synthetic ciprofloxacin",
            1,
            "S",
        ),
        (
            4,
            "600-7^Organism^LN^^^^^^Synthetic organism",
            2,
            "Synthetic organism B",
        ),
        (
            5,
            "185-9^Ciprofloxacin^LN^^^^^^Synthetic ciprofloxacin",
            2,
            "R",
        ),
    ] {
        let result = format!("OBX|{number}|ST|{test}|{group}|{value}{when}\r");
        message.extend_from_slice(result.as_bytes());
    }
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(!ack.contains("organism"), "each result has its own: {ack}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

// HL7 v2.5.1 §7.4.2.4 and §7.5.5.1: nothing but the sub-ID ties a result to its organism (#3228).
// The mapping of these cases stores the name of OBX-3.9.
#[tokio::test]
async fn a_culture_that_does_not_tie_its_results_to_an_organism_is_stored_with_a_warning()
-> Result<(), Box<dyn Error>> {
    const UNSAID: &str = "nothing in the message ties a result to its organism";
    for (second, is_told) in [
        (
            "600-7^Organism^LN^^^^^^Synthetic organism||Synthetic organism B",
            true,
        ),
        ("6932-8^Oxacillin^LN^^^^^^Synthetic oxacillin||R", false),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        let mut message = oru_r01(CONTROL_ID);
        let mut results = vec![
            "600-7^Organism^LN^^^^^^Synthetic organism||Synthetic organism A",
            "185-9^Ciprofloxacin^LN^^^^^^Synthetic ciprofloxacin||S",
            second,
        ];
        results.extend(is_told.then_some("185-9^Ciprofloxacin^LN^^^^^^Synthetic ciprofloxacin||R"));
        for (number, result) in (2..).zip(results) {
            let line = format!("OBX|{number}|ST|{result}||||||F|||20260925130000+0200\r");
            message.extend_from_slice(line.as_bytes());
        }
        let ack = running.send(&message).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        let warned: Vec<_> = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.contains(UNSAID))
            .collect();
        assert_eq!(usize::from(is_told), warned.len(), "{ack}");
        for error in warned {
            assert!(error.contains("|W|"), "{error}");
            assert!(error.contains("OBR^1"), "{error}");
        }
        assert_eq!(1, running.contributions().await, "it is stored");
        running.stop().await?;
    }
    Ok(())
}

// A result without a value is stored as one whether its unit stands beside it or not, and its
// sender is told, since a reader of the record cannot tell whether the laboratory left it out.
// It is another test than the first line, which would else be the same result with a value.
#[tokio::test]
async fn a_final_result_without_a_value_is_stored_and_its_sender_is_told()
-> Result<(), Box<dyn Error>> {
    for (value, why, other) in [
        ("", "has no value (OBX-5 is empty)", "deletes its value"),
        ("\"\"", "deletes its value", "OBX-5 is empty"),
    ] {
        for (kind, unit) in [("NM", "mmol/L"), ("NM", ""), ("ST", "")] {
            let running = Running::start(true, Duration::ZERO).await?;
            let result = format!(
                "OBX|2|{kind}|2951-2^Sodium^LN^^^^^^Synthetic sodium||{value}|{unit}|||||F|||20260925130000+0200"
            );
            let ack = running.send(&with_result(&result)).await?;
            let case = format!("{value}, {kind}, {unit}: {ack}");
            assert_eq!(
                vec![format!("MSA|AA|{CONTROL_ID}")],
                segments(&ack, "MSA"),
                "{case}"
            );
            let errors = segments(&ack, "ERR");
            let told: Vec<_> = errors
                .iter()
                .filter(|error| error.contains("|OBX^2^5|"))
                .collect();
            assert!(
                matches!(told.as_slice(), [one] if one.contains("|W|") && one.contains(why)),
                "{case}"
            );
            assert!(!ack.contains(other), "{case}");
            assert_eq!(1, running.contributions().await, "{case}");
            running.stop().await?;
        }
    }
    Ok(())
}
