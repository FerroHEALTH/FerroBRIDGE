// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The tests a message names by a code without a coding system (OBX-3, OBR-4).
//!
//! Many laboratories send their own code and a name, such as `K^Kalium`. The code means
//! something at that sender alone, so it is kept under a coding system of that sender: the
//! one its source names, or else [`LOCAL_CODES`] with the names of the sender. It is never
//! taken for a code of LOINC or of another sender. A concept map of the site on the
//! terminology server translates it, and then the code of the map comes first and the
//! sender's own stays beside it. The bridge holds no list of tests.
//!
//! No specification says what a receiver does with such a code: our own design.
// NOTE: HL7 v2.5.1 §2.A.1.6: a coding system that is absent "will be taken to mean the
// locally-defined system"; HL7 table 0396, `L`: "Locally defined codes for purpose of sender or
// receiver".

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::primitives::{Code, Uri};
use fhirconnect::engine::terminology::{SAME, TerminologyError, accepted, request};

use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::checked::Checked;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::said::component;
use crate::hl7v2::{Face, Routed, origin};
use crate::inbound::resolve::encoded;
use crate::sources::document::Mllp;
use crate::terminology::{Direction, refused_question};

/// The base of the coding systems of the senders' own codes, described at this address on
/// the site. The sending application (MSH-3) follows, and the facility (MSH-4) when the
/// sender names one.
const LOCAL_CODES: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local";

/// The fields that name a test: that of a result and that of an order.
const TESTS: [(&str, usize); 2] = [("OBX", 3), ("OBR", 4)];

/// The resources whose `code` is such a test.
const NAMED: [&str; 3] = ["Observation", "DiagnosticReport", "ServiceRequest"];

/// What the sender is told of a test whose code names no coding system.
const WITHOUT_SYSTEM: &str = "this test has a code and names no coding system, so the code is read as one of this sender's own, beside its name. Name the coding system in the third component, or let the receiving site name it (`test_code_system`)";

/// What the sender is told of a test the concept map of the site does not translate.
const UNTRANSLATED: &str = "the concept map of the receiving site has no single answer for the code of this test, so the test has the code and the name of the sender alone";

impl Face {
    /// Gives each test of the `checked` `message` that names no coding
    /// system the one of the sender `routed`, with the translation of the site's concept
    /// map before it, and notes in `tally` what the sender is told.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::TableMaps`] when the terminology server does not answer, so the
    /// sender sends the message again and no result waits under another code.
    pub(super) async fn own_tests(
        &self,
        message: &Message,
        routed: &Routed,
        checked: &mut Checked,
        tally: &mut Tally,
    ) -> Result<(), Settled> {
        let is_document = message.segments().iter().any(|one| one.id() == "TXA");
        if !origin::carries_results(message) || is_document {
            return Ok(());
        }
        let mllp = routed.mllp();
        let system = system_of(mllp, sender_of(routed));
        let tests = unnamed(message);
        let codes = tests.keys().copied().collect();
        let translated = self.translated(mllp, &system, codes).await?;
        name(&mut checked.bundle, &system, &translated);
        let told = match (&mllp.test_code_system, &mllp.test_concept_map) {
            (None, _) => Some(WITHOUT_SYSTEM),
            (Some(_), Some(_)) => Some(UNTRANSLATED),
            (Some(_), None) => None,
        };
        let left = tests
            .iter()
            .filter(|(code, _)| !translated.contains_key(**code));
        let mut places: Vec<Location> = left.flat_map(|(_, places)| places).cloned().collect();
        places.sort_by(|one, other| {
            (&one.segment, one.sequence).cmp(&(&other.segment, other.sequence))
        });
        if let Some(why) = told.filter(|_| !places.is_empty()) {
            tally.asides.push((places, why));
        }
        Ok(())
    }

    /// Returns what the concept map of `mllp` makes of each of `codes` of `system`, without
    /// those it has no answer for, or more than one.
    async fn translated(
        &self,
        mllp: &Mllp,
        system: &str,
        codes: Vec<&str>,
    ) -> Result<BTreeMap<String, Coding>, Settled> {
        let Some(map) = mllp.test_concept_map.as_deref() else {
            return Ok(BTreeMap::new());
        };
        let coding = |code: &str| Coding {
            system: Some(Uri::from(system)),
            code: Some(Code::from(code)),
            ..Coding::default()
        };
        // Every code is asked for in one round.
        let run = self.facade.translator().run(Direction::ToFhir, |terms| {
            let answers = codes.iter().map(|code| {
                let answer = request(map, &coding(code)).and_then(|asked| terms.translate(&asked));
                answer.and_then(|answer| accepted(&answer, SAME))
            });
            Ok::<_, TerminologyError>(answers.collect::<Vec<_>>())
        });
        let answers = run.await.map_err(|_unanswered| Settled::TableMaps)?;
        let mut translated = BTreeMap::new();
        for (code, answer) in codes.iter().zip(answers) {
            match answer {
                Ok(Some(found)) if found.system.is_some() && found.code.is_some() => {
                    translated.insert((*code).to_owned(), found);
                }
                Ok(_) | Err(TerminologyError::Ambiguous { .. }) => {}
                Err(error)
                    if matches!(error, TerminologyError::NotConfigured)
                        || refused_question(&error) =>
                {
                    tracing::warn!(error = %crate::indicators::reason(&error), "the terminology server does not translate the codes of a sender's tests, so they stay as sent");
                }
                Err(error) => {
                    tracing::warn!(error = %crate::indicators::reason(&error), "the terminology server did not say what the code of a test is");
                    return Err(Settled::TableMaps);
                }
            }
        }
        Ok(translated)
    }
}

/// Returns the coding system of the codes that the sender `application` at `facility` uses
/// without naming one.
fn system_of(mllp: &Mllp, (application, facility): (&str, &str)) -> String {
    if let Some(system) = &mllp.test_code_system {
        return system.clone();
    }
    let mut system = format!("{LOCAL_CODES}/{}", encoded(application));
    if !facility.trim_matches('^').is_empty() {
        system.push('/');
        system.push_str(&encoded(facility));
    }
    system
}

/// Returns the code `segment` has in `field` when none of its codes names a coding system.
fn unnamed_in(segment: &Segment, field: usize) -> Option<&str> {
    let part = |position| component(segment, field, position);
    let code = part(1).or_else(|| part(4))?;
    let is_named =
        (part(1).is_some() && part(3).is_some()) || (part(4).is_some() && part(6).is_some());
    (!is_named).then_some(code)
}

/// Returns the code of each test of `message` that names no coding system, with the places
/// that have it.
fn unnamed(message: &Message) -> BTreeMap<&str, Vec<Location>> {
    let mut found: BTreeMap<&str, Vec<Location>> = BTreeMap::new();
    for (id, field) in TESTS {
        let segments = message.segments().iter().filter(|one| one.id() == id);
        for (sequence, segment) in (1_usize..).zip(segments) {
            if let Some(code) = unnamed_in(segment, field) {
                let at = Location::segment(id, sequence).with_field(field);
                found.entry(code).or_default().push(at);
            }
        }
    }
    found
}

/// Gives each code of a test of `bundle` that has no system `system`, and puts what it is
/// `translated` to before it when the test has no other code.
fn name(bundle: &mut Value, system: &str, translated: &BTreeMap<String, Coding>) {
    for entry in entries_of(bundle).into_iter().flatten() {
        let Some(resource) = resource_of(entry) else {
            continue;
        };
        let kind = resource.get("resourceType").and_then(Value::as_str);
        if !kind.is_some_and(|kind| NAMED.contains(&kind)) {
            continue;
        }
        if let Some(Value::Object(test)) = resource.get_mut("code") {
            complete(test, system, translated);
        }
        if let Some(Value::Array(components)) = resource.get_mut("component") {
            for component in components {
                if let Value::Object(component) = component
                    && let Some(Value::Object(test)) = component.get_mut("code")
                {
                    complete(test, system, translated);
                }
            }
        }
    }
}

/// Does what [`name`] says to `test`, the `CodeableConcept` of one test.
fn complete(
    test: &mut BTreeMap<String, Value>,
    system: &str,
    translated: &BTreeMap<String, Coding>,
) {
    let Some(Value::Array(codings)) = test.get_mut("coding") else {
        return;
    };
    let is_named = codings.iter().any(|coding| coding.get("system").is_some());
    let mut first: Option<(String, String)> = None;
    for coding in codings.iter_mut() {
        let Value::Object(coding) = coding else {
            continue;
        };
        let member = |name: &str| coding.get(name).and_then(Value::as_str).map(str::to_owned);
        let Some(code) = member("code").filter(|_| !coding.contains_key("system")) else {
            continue;
        };
        let name = member("display").unwrap_or_else(|| code.clone());
        coding.insert(String::from("system"), Value::String(system.to_owned()));
        first.get_or_insert((code, name));
    }
    let Some((code, name)) = first.filter(|_| !is_named) else {
        return;
    };
    if let Some(found) = translated.get(&code) {
        codings.insert(0, written(found));
    }
    // The name of the sender is what a reader sees, whatever the code of the map is called.
    test.entry(String::from("text"))
        .or_insert(Value::String(name));
}

/// Returns `coding` as the Bundle holds it.
fn written(coding: &Coding) -> Value {
    let system = coding.system.as_ref().and_then(|one| one.value.clone());
    let version = coding.version.as_ref().and_then(|one| one.value.clone());
    let code = coding.code.as_ref().and_then(|one| one.value.clone());
    let display = coding.display.as_ref().and_then(|one| one.value.clone());
    let members = [
        ("system", system),
        ("version", version),
        ("code", code),
        ("display", display),
    ];
    let members = members.into_iter();
    let members = members.filter_map(|(name, text)| Some((name.to_owned(), Value::String(text?))));
    Value::Object(members.collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;
    use fhir_types::r4::coding::Coding;
    use fhir_types::r4::primitives::{Code, Uri};

    use super::{name, system_of, unnamed};
    use crate::sources::document::Mllp;

    /// The Bundle of one result whose code is `code`.
    fn bundle(code: &str) -> Value {
        let text = format!(
            r#"{{"entry":[{{"fullUrl":"urn:1","resource":{{"resourceType":"Observation","code":{code}}}}}]}}"#
        );
        serde_json::from_str(&text).expect("a JSON document")
    }

    #[test]
    fn a_code_is_of_its_sender_and_of_no_other() {
        let mllp = Mllp::default();
        let base = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/";
        for (sender, system) in [
            (("LAB", "NORTH"), "LAB/NORTH"),
            (("LAB", "SOUTH"), "LAB/SOUTH"),
            (("LAB", "^^"), "LAB"),
            (("LAB (1)", "A/B"), "LAB%20%281%29/A%2FB"),
        ] {
            assert_eq!(format!("{base}{system}"), system_of(&mllp, sender));
        }
        let named = Mllp {
            test_code_system: Some(String::from("https://example.org/fhir/lab-tests")),
            ..Mllp::default()
        };
        assert_eq!(
            "https://example.org/fhir/lab-tests",
            system_of(&named, ("LAB", "NORTH"))
        );
    }

    #[test]
    fn a_test_without_a_coding_system_is_found_by_its_code() {
        let text = "MSH|^~\\&|LAB|NORTHLAB\rOBR|1|||CHEM^Chemie\rOBX|1|NM|K^Kalium\r\
                    OBX|2|NM|K^Kalium^L\rOBX|3|NM|KREA\rOBX|4|NM|^Natrium\r\
                    OBX|5|NM|K^Kalium^^2823-3^Kalium^LN\rOBX|6|NM|^^^CL^Chloride\r\
                    OBX|7|NM|K^Kalium\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let found: Vec<(&str, Vec<String>)> = unnamed(&message)
            .into_iter()
            .map(|(code, at)| (code, at.iter().map(ToString::to_string).collect()))
            .collect();
        let of = |code, at: &[&str]| (code, at.iter().map(|at| String::from(*at)).collect());
        assert_eq!(
            vec![
                of("CHEM", &["OBR[1]-4"]),
                of("CL", &["OBX[6]-3"]),
                of("K", &["OBX[1]-3", "OBX[7]-3"]),
                of("KREA", &["OBX[3]-3"]),
            ],
            found
        );
    }

    #[test]
    fn a_translated_test_keeps_the_code_and_the_name_of_the_sender() {
        let potassium = Coding {
            system: Some(Uri::from("http://loinc.org")),
            code: Some(Code::from("2823-3")),
            ..Coding::default()
        };
        let translated = BTreeMap::from([(String::from("K"), potassium)]);
        let loinc = r#"{"system":"http://loinc.org","code":"2823-3"}"#;
        for (sent, named) in [
            (
                r#"{"coding":[{"code":"K","display":"Kalium"}]}"#,
                format!(
                    r#"{{"coding":[{loinc},{{"system":"urn:s","code":"K","display":"Kalium"}}],"text":"Kalium"}}"#
                ),
            ),
            (
                r#"{"coding":[{"code":"KREA"}]}"#,
                String::from(r#"{"coding":[{"system":"urn:s","code":"KREA"}],"text":"KREA"}"#),
            ),
            (
                r#"{"coding":[{"code":"K","system":"L"}]}"#,
                String::from(r#"{"coding":[{"code":"K","system":"L"}]}"#),
            ),
            (
                r#"{"coding":[{"code":"K"},{"code":"2823-3","system":"http://loinc.org"}]}"#,
                format!(r#"{{"coding":[{{"code":"K","system":"urn:s"}},{loinc}]}}"#),
            ),
            (
                r#"{"coding":[{"display":"Kalium"}]}"#,
                String::from(r#"{"coding":[{"display":"Kalium"}]}"#),
            ),
        ] {
            let mut stated = bundle(sent);
            name(&mut stated, "urn:s", &translated);
            assert_eq!(bundle(&named), stated, "{sent}");
        }
    }
}
