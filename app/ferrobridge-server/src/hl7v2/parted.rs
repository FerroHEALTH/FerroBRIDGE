// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One result the mapping cannot convert, while the others of its message are stored.
//!
//! The maps can write a value the record has no form for, such as a number whose unit names
//! a code system and no code. The mapping says so when the composition is built, after the
//! results are settled, and it refuses the whole report. The refusal names the resource, so
//! that result is held back as one whose value cannot be stored
//! ([`crate::hl7v2::correction::held`]) and the message is settled again. No specification
//! governs this: our own design.

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;

use crate::facade::ingest::Refused;
use crate::facade::outcome::IssueType;
use crate::hl7v2::correction::bundle::{of_kind, paired};
use crate::hl7v2::correction::held::Fault;
use crate::hl7v2::correction::stored::RESULT;
use crate::hl7v2::exchange::{Ready, local};
use crate::hl7v2::{Face, Routed, origin};

/// Returns the value (OBX-5) of each result of `message`, whose maps wrote `bundle`, that
/// `refused` is about, by each reason it has; `None` when something of it is about anything
/// else.
fn unconverted(
    message: &Message,
    bundle: &Value,
    refused: &Refused,
) -> Option<Vec<(Vec<Location>, Option<String>)>> {
    let results = of_kind(bundle, RESULT);
    let pairs = paired(message, &results)?;
    let mut found = Vec::new();
    for issue in refused.issues() {
        let is_mapping = [IssueType::Processing, IssueType::NotSupported].contains(&issue.code());
        let named = |url: &&str| issue.locations().iter().any(|at| at == url);
        let urls = results.iter().map(|(_, url, _)| *url);
        let url = urls.into_iter().find(named).filter(|_| is_mapping)?;
        let of_it = (1_usize..).zip(&pairs).filter_map(|(sequence, pair)| {
            let is_it = pair.is_some_and(|(_, own, _)| own == url);
            is_it.then(|| Location::segment("OBX", sequence).with_field(5))
        });
        let places: Vec<Location> = of_it.collect();
        if places.is_empty() {
            return None;
        }
        found.push((places, issue.why().map(String::from)));
    }
    (!found.is_empty()).then_some(found)
}

impl Face {
    /// Returns `ready`, the `message` on its route, without the results `refused` says the
    /// mapping cannot convert. `None` when it is refused for anything else, when it cannot be
    /// stored without them, and when they are held back already.
    pub(super) fn parted(
        &self,
        (message, routed): (&Message, &Routed),
        ready: &Ready,
        refused: &Refused,
    ) -> Option<Ready> {
        let is_document = message.segments().iter().any(|one| one.id() == "TXA");
        if is_document || !origin::carries_results(message) {
            return None;
        }
        let found = unconverted(message, &ready.bundle, refused)?;
        let is_held = |at: &Location| {
            let mut held = ready.faults.iter().flat_map(Fault::places);
            held.any(|one| one.sequence == at.sequence)
        };
        let new = found.into_iter().filter_map(|(mut places, why)| {
            places.retain(|at| !is_held(at));
            (!places.is_empty()).then_some(Fault::Unconverted(places, why))
        });
        let mut faults = ready.faults.clone();
        faults.extend(new);
        if faults.len() == ready.faults.len() || !self.takes_part(message, &faults) {
            return None;
        }
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        Some(ready.without((message, &zones), faults))
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;
    use http::StatusCode;

    use super::unconverted;
    use crate::facade::ingest::Refused;
    use crate::facade::outcome::{Issue, IssueType};

    /// The places a refusal of `issues` is about, each its type and the entries it names, in a
    /// message with a potassium and a sodium.
    fn blamed(issues: &[(IssueType, &[&str])]) -> Option<Vec<String>> {
        let text = "MSH|^~\\&|LAB|NORTHLAB|||20260925143000||ORU^R01|1|P|2.5.1\rOBR|1||F\rOBX|1|NM|K||5.4\rOBX|2|NM|NA||140\r";
        let message = lex(text, Charset::Ascii).expect("it lexes").message;
        let bundle: Value = serde_json::from_str(
            r#"{"entry":[{"fullUrl":"urn:report","resource":{"resourceType":"DiagnosticReport"}},{"fullUrl":"urn:k","resource":{"resourceType":"Observation","code":{"text":"K"}}},{"fullUrl":"urn:na","resource":{"resourceType":"Observation","code":{"text":"NA"}}}]}"#,
        )
        .expect("JSON");
        let issues = issues.iter().map(|(code, places)| {
            let issue = Issue::error(*code);
            let issue = issue.because(Some(String::from("why")));
            places.iter().fold(issue, |issue, place| issue.at(*place))
        });
        let refused = Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues.collect());
        let found = unconverted(&message, &bundle, &refused)?;
        let named = found.iter().flat_map(|(places, why)| {
            let why = why.as_deref().unwrap_or_default();
            places.iter().map(move |at| format!("{at}: {why}"))
        });
        Some(named.collect())
    }

    #[test]
    fn a_refusal_of_one_result_names_its_value_and_any_other_none() {
        let sodium = (IssueType::Processing, &["urn:report", "urn:na"][..]);
        assert_eq!(Some(vec![String::from("OBX[2]-5: why")]), blamed(&[sodium]));
        let report = (IssueType::Processing, &["urn:report"][..]);
        assert_eq!(None, blamed(&[report]), "the report itself");
        assert_eq!(None, blamed(&[sodium, report]), "the report as well");
        let upstream = (IssueType::Transient, &["urn:report", "urn:na"][..]);
        assert_eq!(None, blamed(&[upstream]), "a server that did not answer");
    }
}
