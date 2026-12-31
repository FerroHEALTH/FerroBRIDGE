// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The last day of a patient number is over and nobody has it yet, over the whole bridge with a
//! CDR and a patient index that hands numbers on by period (#3873).
//!
//! No specification governs this: our own design. Every person, number and value is invented.

use std::error::Error;

use ferrobridge_testkit::containers;

use super::hospital::{self, Hospital};
use super::refused::{answer, message, registration, result};

/// The period of a holder who has the number still, as CX-7 and CX-8.
const OPEN: &str = "^^20100101";

/// The same period with its last day, which is over whenever the case runs.
const OVER: &str = "^^20100101^20251231";

/// The first holder of a number, as PID-5, PID-7 and PID-8.
const FIRST: &str = "Eersteling^Anna||19400101|F";

/// The first holder as the patient index names them.
const ANNA: &str = "Anna Eersteling 1940-01-01 female";

/// Who has the number next.
const NEXT: &str = "Tweedeling^Bram||19850615|M";

/// The next holder as the patient index names them.
const BRAM: &str = "Bram Tweedeling 1985-06-15 male";

/// Sends `message` and fails unless it is answered `AA`.
async fn taken(hospital: &Hospital, message: &str) -> Result<(), Box<dyn Error>> {
    let ack = answer(hospital, message).await?;
    assert!(ack.contains("\rMSA|AA|"), "{ack}");
    Ok(())
}

/// Sends `message` and fails when it is answered `AA` or stores anything.
async fn held(hospital: &Hospital, message: &str) -> Result<(), Box<dyn Error>> {
    let before = hospital.everything().await?;
    let ack = answer(hospital, message).await?;
    assert!(!ack.contains("\rMSA|AA|"), "{ack}");
    assert_eq!(before, hospital.everything().await?, "nothing is stored");
    Ok(())
}

/// Sends the registration `nth` of `who` and waits until the index has `expected` under the number.
async fn registered(
    hospital: &Hospital,
    nth: u32,
    (who, expected): ((&str, &str, &str), &str),
) -> Result<(), Box<dyn Error>> {
    taken(hospital, &registration(nth, who)).await?;
    let asked = format!("PID|1||{}^^^&2.999.1.1&ISO^PI", who.0);
    let found = hospital.person(&asked, expected).await?;
    assert_eq!(expected, found, "{nth}: {}", hospital.queue().await?);
    Ok(())
}

/// Fails when a registration waits for a person.
async fn none_waits(hospital: &Hospital) -> Result<(), Box<dyn Error>> {
    let queue = hospital.operator("failures?lane=inbound").await?;
    let entries = queue["failures"].as_array().ok_or("the failures")?;
    assert!(entries.is_empty(), "{queue}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_holder_of_a_number_is_registered_without_a_person() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            let number = "4850011";
            registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
            taken(hospital, &result(2, (number, FIRST))).await?;
            let before = hospital.everything().await?;

            registered(hospital, 3, ((number, OVER, FIRST), "")).await?;
            held(hospital, &result(4, (number, FIRST))).await?;
            let allergy = "PV1|1|N\rAL1|1|DA|7980^Penicillin^RXNORM|SV|Rash\r";
            let last = message("ADT^A31^ADT_A05", 5, (number, OVER, FIRST), allergy);
            held(hospital, &last).await?;

            registered(hospital, 6, ((number, "^^20260101", NEXT), BRAM)).await?;
            taken(hospital, &result(7, (number, NEXT))).await?;
            let after = hospital.everything().await?;
            assert_eq!(before.len() + 1, after.len(), "a record of their own");
            for (id, lines) in &before {
                assert_eq!(Some(lines), after.get(id), "the first one's record stays");
            }
            held(hospital, &result(8, (number, FIRST))).await?;
            none_waits(hospital).await
        },
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_patient_whose_number_is_over_keeps_their_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            // The same person gets the number back.
            let number = "4850021";
            registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
            taken(hospital, &result(2, (number, FIRST))).await?;
            let records = hospital.everything().await?.len();
            registered(hospital, 3, ((number, OVER, FIRST), "")).await?;
            registered(hospital, 4, ((number, "^^20260301", FIRST), ANNA)).await?;
            taken(hospital, &result(5, (number, FIRST))).await?;
            assert_eq!(records, hospital.everything().await?.len(), "one record");

            // A last day to come ends nothing yet.
            let coming = ("4850022", "^^20100101^29991231", NEXT);
            registered(hospital, 6, (coming, BRAM)).await?;
            taken(hospital, &result(7, ("4850022", NEXT))).await?;
            assert_eq!(records + 1, hospital.everything().await?.len());

            // The number that is over stands before the new one of the same patient.
            let (old, new) = ("4850023", "4850024");
            let both = format!("{old}^^^&2.999.1.1&ISO^PI{OVER}~{new}");
            let who = "Derdeling^Cato||19900302|F";
            taken(hospital, &registration(8, (&both, "", who))).await?;
            let asked = format!("PID|1||{new}^^^&2.999.1.1&ISO^PI");
            let cato = "Cato Derdeling 1990-03-02 female";
            let found = hospital.person(&asked, cato).await?;
            assert_eq!(cato, found, "{}", hospital.queue().await?);
            taken(hospital, &result(9, (new, who))).await?;
            assert_eq!(records + 2, hospital.everything().await?.len());
            none_waits(hospital).await
        },
    ))
    .await
}

/// Returns the last day of one holder and the first of the next, as CX-8 and CX-7, on which a
/// patient index that knows no time zone of them names both for at least an hour more.
// NOTE: no specification says when a day without a zone ends: FerroPIX v0.0.79 (docs/architecture.md)
// holds both from the first moment that the new day begins anywhere (10:00 UTC on the last day) until
// the old one has ended everywhere (12:00 UTC on the day after).
fn around_the_last_day() -> Result<(String, String), Box<dyn Error>> {
    let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::UTC);
    let today = now.date();
    let last = if now.hour() < 11 {
        today.yesterday()?
    } else {
        today
    };
    let written = |day: jiff::civil::Date| day.strftime("%Y%m%d").to_string();
    Ok((written(last), written(last.tomorrow()?)))
}

/// Around the last day of a number the index names both holders (ITI-78): what comes for either is
/// stored for neither, whatever it states.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_is_stored_for_neither_of_two_who_have_the_number_around_its_last_day()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            let number = "4850031";
            let (last, first) = around_the_last_day()?;
            registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
            taken(hospital, &result(2, (number, FIRST))).await?;
            let ending = format!("{OPEN}^{last}");
            registered(hospital, 3, ((number, &ending, FIRST), ANNA)).await?;
            let beginning = format!("^^{first}");
            taken(hospital, &registration(4, (number, &beginning, NEXT))).await?;
            let asked = format!("PID|1||{number}^^^&2.999.1.1&ISO^PI");
            let both = format!("{ANNA} and {BRAM}");
            let found = hospital.person(&asked, &both).await?;
            assert!(
                found.contains(ANNA) && found.contains(BRAM),
                "two active patients: {found}: {}",
                hospital.queue().await?
            );
            let unnamed = "Eersteling||19400101|F";
            for (nth, who) in [(5, FIRST), (6, NEXT), (7, unnamed)] {
                held(hospital, &result(nth, (number, who))).await?;
            }
            // The index gives no pseudonym for a number of two, so the registration of the next one
            // waits for a person. Nothing is asked there of the results.
            let queue = hospital.queue().await?;
            assert!(queue.contains("pseudonym-refused"), "{queue}");
            let waiting = queue.matches("\"number-of-two-patients\"").count();
            assert_eq!(3, waiting, "{queue}");
            assert!(
                !queue.contains("number-decided-in-the-patient-index"),
                "no question is there: {queue}"
            );
            Ok(())
        },
    ))
    .await
}

/// Hands `number` from the first holder, who has a result under it, to the next one, who has it from
/// 1 January 2026 on. The messages are numbered from 1 to 4.
async fn passed_on(hospital: &Hospital, number: &str) -> Result<(), Box<dyn Error>> {
    registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
    taken(hospital, &result(2, (number, FIRST))).await?;
    registered(hospital, 3, ((number, OVER, FIRST), "")).await?;
    registered(hospital, 4, ((number, "^^20260101", NEXT), BRAM)).await
}

/// A result that was taken before the number was theirs can be of the one before.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_result_without_a_name_is_not_stored_for_the_next_holder()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            let number = "4850041";
            passed_on(hospital, number).await?;
            let taken_in_december = |nth: u32, who: &str| {
                result(nth, (number, who)).replace("20261201094500", "20251220094500")
            };
            // Without a name and a birth date, and with a name alone that differs.
            for (nth, who) in [(5, "Eersteling||"), (6, "Eersteling^Anna||")] {
                held(hospital, &taken_in_december(nth, who)).await?;
            }
            let queue = hospital.queue().await?;
            assert!(queue.contains("number-of-another-person"), "{queue}");
            // Of the one who has it now, whenever it was taken, and one taken since.
            taken(hospital, &taken_in_december(7, NEXT)).await?;
            taken(hospital, &result(8, (number, "Tweedeling||"))).await
        },
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registration_whose_last_day_is_over_is_one_to_look_at() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            let number = "4850051";
            registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
            registered(hospital, 2, ((number, OVER, FIRST), "")).await?;
            // The next registration is applied after this one, so what it left stands by then.
            registered(hospital, 3, (("4850052", OPEN, NEXT), BRAM)).await?;
            let path = "patients-to-look-at?kind=last-day";
            let listed = hospital.operator(path).await?;
            let patients = listed["patients"].as_array().ok_or("the patients")?;
            assert_eq!(1, patients.len(), "{listed}");
            assert_eq!(number, patients[0]["entity"], "{listed}");
            none_waits(hospital).await?;

            // The source corrects the day.
            registered(hospital, 4, ((number, "^^20100101^29991231", FIRST), ANNA)).await?;
            registered(hospital, 5, (("4850053", OPEN, NEXT), BRAM)).await?;
            let listed = hospital.operator(path).await?;
            assert_eq!(
                Some(0),
                listed["patients"].as_array().map(Vec::len),
                "{listed}"
            );
            Ok(())
        },
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_message_of_a_number_that_is_over_says_what_it_holds()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            let number = "4850061";
            registered(hospital, 1, ((number, OPEN, FIRST), ANNA)).await?;
            registered(hospital, 2, ((number, OVER, FIRST), "")).await?;
            let allergy = "PV1|1|N\rAL1|1|DA|7980^Penicillin^RXNORM|SV|Rash\r";
            let last = message("ADT^A31^ADT_A05", 3, (number, OVER, FIRST), allergy);
            held(hospital, &last).await?;
            let queue = hospital.queue().await?;
            assert!(queue.contains("patient-unknown"), "{queue}");
            assert!(queue.contains("1 AllergyIntolerance"), "{queue}");
            assert!(!queue.contains("Penicillin"), "no value: {queue}");
            Ok(())
        },
    ))
    .await
}
