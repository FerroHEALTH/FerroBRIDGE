// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The tests a message names by a code of its sender alone (OBX-3, OBR-4): one without a
//! coding system, or with `L`, the name HL7 has for a local one.
//!
//! Many laboratories send their own code and a name, such as `K^Kalium`. The code means
//! something at that sender alone, so it is kept under a coding system of that sender: the
//! one its source names, or else [`LOCAL_CODES`] with the names of the sender. It is never
//! taken for a code of LOINC or of another sender, as `L` alone would be. A concept map of
//! the site on the terminology server translates it, and then the code of the map comes
//! first and the sender's own stays beside it. The bridge holds no list of tests.
//!
//! No specification says what a receiver does with such a code: our own design.
// NOTE: HL7 v2.5.1 §2.A.1.6: a coding system that is absent "will be taken to mean the
// locally-defined system"; HL7 table 0396, `L`: "Locally defined codes for purpose of sender or
// receiver".

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::primitives::{Code, Uri};
use fhirconnect::engine::terminology::{SAME, TerminologyError, accepted, request};

use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::checked::Checked;
use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::said::component;
use crate::hl7v2::{Face, Routed, local_values, origin};
use crate::inbound::resolve::encoded;
use crate::sources::document::Mllp;
use crate::terminology::{Direction, refused_question};

/// The base of the coding systems of the senders' own codes, described at this address on
/// the site. The sending application (MSH-3) follows, and the facility (MSH-4) when the
/// sender names one.
pub(super) const LOCAL_CODES: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local";

/// The coding system that names a local code (HL7 table 0396).
pub(super) const LOCAL: &str = "L";

/// The fields that name a test: that of a result and that of an order.
const TESTS: [(&str, usize); 2] = [("OBX", 3), ("OBR", 4)];

/// The resources whose `code` is such a test.
const NAMED: [&str; 3] = ["Observation", "DiagnosticReport", "ServiceRequest"];

/// What the sender is told of a test whose code names no coding system.
const WITHOUT_SYSTEM: &str = "this test has a code and names no coding system, so the code is read as one of this sender's own, beside its name. Name the coding system in the third component, or let the receiving site name it (`test_code_system`)";

/// What the sender is told of a test the concept map of the site does not translate.
const UNTRANSLATED: &str = "the concept map of the receiving site has no single answer for the code of this test, so the test has the code and the name of the sender alone";

/// What the sender is told of a test the terminology server was asked about in vain.
const UNANSWERED: &str = "the terminology server did not take the question for the concept map of the receiving site, so the test has the code and the name of the sender alone. The receiving site has to look at it";

/// What the failures queue says of a source whose tests are not translated.
const LOOK_AT_THE_MAP: &str = "OBX-3, OBR-4: the terminology server did not take the question for the concept map of this source (`test_concept_map`), or the bridge has no terminology server, so tests are stored with the code of the sender alone: look whether the map is on the server under that URL and translates from the system of the source (`test_code_system`). A test that is stored meanwhile gets the code of the map only with a correction (OBX-11 `C`)";

/// What the concept map of a site says of the codes of a message.
#[derive(Debug, Default)]
struct Translated {
    /// What each code is translated to.
    found: BTreeMap<String, Coding>,
    /// The codes whose question the terminology server refused.
    refused: BTreeSet<String>,
}

/// The places of a message that have one code of its sender.
#[derive(Debug, Default, PartialEq, Eq)]
struct Own {
    /// Those that name no coding system.
    unnamed: Vec<Location>,
    /// Those that name [`LOCAL`].
    local: Vec<Location>,
}

impl Face {
    /// Gives each test of the `checked` `message` that has a code of the sender alone the
    /// coding system of the sender `routed`, with the translation of the site's concept
    /// map before it, and notes in `tally` what the sender and the site are told.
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
        let of_the_sender = sender_system(sender_of(routed));
        let system = mllp.test_code_system.as_deref().unwrap_or(&of_the_sender);
        let tests = own(message);
        let codes = tests.keys().copied().collect();
        let translated = self.translated(mllp, system, codes).await?;
        name(&mut checked.bundle, system, &translated.found);
        let named = local_values::name(
            &mut checked.bundle,
            (message, &*tally),
            (of_the_sender.as_str(), mllp.test_code_system.is_some()),
        );
        checked.types = named.types;
        tally.asides.extend(told(tests, mllp, &translated));
        tally.asides.extend(named.told);
        if !translated.refused.is_empty() {
            tally.open.push(Open {
                key: format!("test-concept-map/{}", routed.source.id),
                code: "test-map-unanswered",
                reason: Cow::Borrowed(LOOK_AT_THE_MAP),
                composition: None,
                asks: Vec::new(),
            });
        }
        Ok(())
    }

    /// Returns what the concept map of `mllp` makes of each of `codes` of `system`. A code
    /// it has no answer for, or more than one, is in neither part.
    async fn translated(
        &self,
        mllp: &Mllp,
        system: &str,
        codes: Vec<&str>,
    ) -> Result<Translated, Settled> {
        let Some(map) = mllp.test_concept_map.as_deref() else {
            return Ok(Translated::default());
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
        let mut translated = Translated::default();
        for (code, answer) in codes.iter().zip(answers) {
            match answer {
                Ok(Some(found)) if found.system.is_some() && found.code.is_some() => {
                    translated.found.insert((*code).to_owned(), found);
                }
                Ok(_) | Err(TerminologyError::Ambiguous { .. }) => {}
                Err(error)
                    if matches!(error, TerminologyError::NotConfigured)
                        || refused_question(&error) =>
                {
                    tracing::warn!(error = %crate::indicators::reason(&error), "the terminology server does not translate the codes of a sender's tests, so they stay as sent");
                    translated.refused.insert((*code).to_owned());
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

/// Returns what the sender is told of its `tests`, by code, that its source `mllp` gives no
/// other one: each reason with the places it is about.
fn told(tests: BTreeMap<&str, Own>, mllp: &Mllp, translated: &Translated) -> Vec<Aside> {
    let mut told: BTreeMap<&'static str, Vec<Location>> = BTreeMap::new();
    for (code, own) in tests {
        let (why, local) = if mllp.test_code_system.is_none() {
            // A sender that writes `L` names the system it means.
            (WITHOUT_SYSTEM, Vec::new())
        } else if translated.refused.contains(code) {
            (UNANSWERED, own.local)
        } else if mllp.test_concept_map.is_some() && !translated.found.contains_key(code) {
            (UNTRANSLATED, own.local)
        } else {
            continue;
        };
        told.entry(why)
            .or_default()
            .extend(own.unnamed.into_iter().chain(local));
    }
    let mut told: Vec<Aside> = told
        .into_iter()
        .map(|(why, places)| (places, why))
        .collect();
    told.retain(|(places, _)| !places.is_empty());
    for (places, _) in &mut told {
        places.sort_by(|one, other| {
            (&one.segment, one.sequence).cmp(&(&other.segment, other.sequence))
        });
    }
    told
}

/// Returns the coding system of the own codes of the sender `application` at `facility`.
fn sender_system((application, facility): (&str, &str)) -> String {
    let mut system = format!("{LOCAL_CODES}/{}", encoded(application));
    if !facility.trim_matches('^').is_empty() {
        system.push('/');
        system.push_str(&encoded(facility));
    }
    system
}

/// Returns the code of a coded value when none of its codes names a coding system but
/// [`LOCAL`], and whether one names that. `part` gives each component of the value.
pub(super) fn own_code<'m>(part: impl Fn(usize) -> Option<&'m str>) -> Option<(&'m str, bool)> {
    let system_of = |code, system| part(code).and_then(|_| part(system));
    let code = part(1).or_else(|| part(4))?;
    let systems = [system_of(1, 3), system_of(4, 6)];
    let mut named = systems.into_iter().flatten();
    let is_local = systems.contains(&Some(LOCAL));
    named
        .all(|system| system == LOCAL)
        .then_some((code, is_local))
}

/// Returns the code of each test of `message` that is one of its sender, with the places
/// that have it.
fn own(message: &Message) -> BTreeMap<&str, Own> {
    let mut found: BTreeMap<&str, Own> = BTreeMap::new();
    for (id, field) in TESTS {
        let segments = message.segments().iter().filter(|one| one.id() == id);
        for (sequence, segment) in (1_usize..).zip(segments) {
            if let Some((code, is_local)) = own_code(|part| component(segment, field, part)) {
                let own = found.entry(code).or_default();
                let places = if is_local {
                    &mut own.local
                } else {
                    &mut own.unnamed
                };
                places.push(Location::segment(id, sequence).with_field(field));
            }
        }
    }
    found
}

/// Gives each code of a test of `bundle` that has no system, or [`LOCAL`], `system`, and puts what it is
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
///
/// Its text is the first name its codes have, when the first code has none or all are of the
/// sender: a reader sees the text, and a code alone says nothing.
// NOTE: HL7 v2.5.1 chapter 2A, `CWE`: the codes of components 1 and 4 "should be exact
// synonyms", so the name of the second one is the name of both.
pub(super) fn complete(
    test: &mut BTreeMap<String, Value>,
    system: &str,
    translated: &BTreeMap<String, Coding>,
) {
    let Some(Value::Array(codings)) = test.get_mut("coding") else {
        return;
    };
    let is_own = |coding: &Value| {
        let system = coding.get("system");
        system.is_none_or(|system| system.as_str() == Some(LOCAL))
    };
    let name_of = |coding: &Value| {
        let name = coding.get("display").and_then(Value::as_str);
        name.map(str::to_owned)
    };
    let is_named = !codings.iter().all(is_own);
    let is_first_named = codings.first().and_then(name_of).is_some();
    let name = codings.iter().find_map(name_of);
    let mut first: Option<String> = None;
    for coding in codings.iter_mut().filter(|coding| is_own(coding)) {
        let Value::Object(coding) = coding else {
            continue;
        };
        let Some(code) = coding.get("code").and_then(Value::as_str) else {
            continue;
        };
        first.get_or_insert_with(|| code.to_owned());
        coding.insert(String::from("system"), Value::String(system.to_owned()));
    }
    let shown = if is_named {
        name.filter(|_| !is_first_named)
    } else {
        if let Some(found) = first.as_ref().and_then(|code| translated.get(code)) {
            codings.insert(0, written(found));
        }
        // The name of the sender is what a reader sees, whatever the code of the map is called.
        first.map(|code| name.unwrap_or(code))
    };
    if let Some(shown) = shown {
        test.entry(String::from("text"))
            .or_insert(Value::String(shown));
    }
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
    use ferrobridge_hl7v2::parse::Location;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;
    use fhir_types::r4::coding::Coding;
    use fhir_types::r4::primitives::{Code, Uri};

    use super::{Own, name, own, sender_system};

    /// The Bundle of one result whose code is `code`.
    fn bundle(code: &str) -> Value {
        let text = format!(
            r#"{{"entry":[{{"fullUrl":"urn:1","resource":{{"resourceType":"Observation","code":{code}}}}}]}}"#
        );
        serde_json::from_str(&text).expect("a JSON document")
    }

    #[test]
    fn a_code_is_of_its_sender_and_of_no_other() {
        let base = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/";
        for (sender, system) in [
            (("LAB", "NORTH"), "LAB/NORTH"),
            (("LAB", "SOUTH"), "LAB/SOUTH"),
            (("LAB", "^^"), "LAB"),
            (("LAB (1)", "A/B"), "LAB%20%281%29/A%2FB"),
        ] {
            assert_eq!(format!("{base}{system}"), sender_system(sender));
        }
    }

    #[test]
    fn a_test_of_the_sender_alone_is_found_by_its_code() {
        let text = "MSH|^~\\&|LAB|NORTHLAB\rOBR|1|||CHEM^Chemie\rOBX|1|NM|K^Kalium\r\
                    OBX|2|NM|K^Kalium^L\rOBX|3|NM|KREA\rOBX|4|NM|^Natrium\r\
                    OBX|5|NM|K^Kalium^^2823-3^Kalium^LN\rOBX|6|NM|^^^CL^Chloride\r\
                    OBX|7|NM|K^Kalium\r\
                    OBX|8|NM|NA^Natrium^L^2951-2^Sodium^LN\rOBX|9|NM|NA^Natrium^99LAB\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let at = |segment: &'static str, sequence, field| {
            Location::segment(segment, sequence).with_field(field)
        };
        let of = |code, unnamed, local| (code, Own { unnamed, local });
        assert_eq!(
            BTreeMap::from([
                of("CHEM", vec![at("OBR", 1, 4)], Vec::new()),
                of("CL", vec![at("OBX", 6, 3)], Vec::new()),
                of(
                    "K",
                    vec![at("OBX", 1, 3), at("OBX", 7, 3)],
                    vec![at("OBX", 2, 3)]
                ),
                of("KREA", vec![at("OBX", 3, 3)], Vec::new()),
            ]),
            own(&message)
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
                r#"{"coding":[{"code":"K","system":"99LAB"}]}"#,
                String::from(r#"{"coding":[{"code":"K","system":"99LAB"}]}"#),
            ),
            (
                r#"{"coding":[{"code":"K","system":"L"}]}"#,
                format!(r#"{{"coding":[{loinc},{{"system":"urn:s","code":"K"}}],"text":"K"}}"#),
            ),
            (
                r#"{"coding":[{"code":"K"},{"code":"2823-3","system":"http://loinc.org"}]}"#,
                format!(r#"{{"coding":[{{"code":"K","system":"urn:s"}},{loinc}]}}"#),
            ),
            (
                r#"{"coding":[{"code":"K"},{"code":"2823-3","system":"http://loinc.org","display":"Potassium"}]}"#,
                String::from(
                    r#"{"coding":[{"code":"K","system":"urn:s"},{"code":"2823-3","system":"http://loinc.org","display":"Potassium"}],"text":"Potassium"}"#,
                ),
            ),
            (
                r#"{"coding":[{"code":"1"},{"code":"N","display":"Negatief"}]}"#,
                String::from(
                    r#"{"coding":[{"code":"1","system":"urn:s"},{"code":"N","display":"Negatief","system":"urn:s"}],"text":"Negatief"}"#,
                ),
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
