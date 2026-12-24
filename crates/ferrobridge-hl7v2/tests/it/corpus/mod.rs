// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The HL7 v2 message corpora, each message run from an MLLP frame to an R4
//! Bundle, with the verdicts reported through the testkit's conformance
//! instrument.
//!
//! The three vendored sets under `vendor/` (the Microsoft FHIR-Converter
//! samples, the CDC `ReportStream` data tests and the HL7 v2-to-FHIR benchmark
//! messages) are the `hl7v2` corpus. The NIST test bundles and a part of the
//! AIRA MQE examples, fetched at build time by
//! `scripts/vendor/hl7v2-samples.sh --build-time`, are the `hl7v2-smoke`
//! corpus, which skips with its reason when they are absent.
//!
//! A case passes when the message is framed, decoded, parsed with no refusal,
//! mapped, and the Bundle decodes as R4. An acknowledgment passes when it
//! parses, since the face answers it and maps none. Every outcome the run
//! counts is recorded beside the verdict, and where the set carries an
//! expected Bundle for the message, every difference from it is a counted
//! outcome that never decides the verdict: the expected Bundles come from
//! other converters, so they are a comparison and never the guide's answer.

mod compare;
mod refusals;
mod sets;

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use bytes::BytesMut;
use ferrobridge_hl7v2::batch;
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::map::encapsulated::MediaTypes;

use ferrobridge_hl7v2::map::terminology::Terminology;
use ferrobridge_hl7v2::map::{Mapped, Outcome, map};
use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::parse;
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_testkit::conformance::{Case, Corpus, record};
use fhir_types::codec::{Json, Value};
use tokio_util::codec::{Decoder, Encoder};

use crate::corpus::compare::{Targets, compare, expected_bundle};
use crate::corpus::refusals::Expected;
use crate::corpus::sets::{
    Message, VENDOR, aira, converter, nist, normalised, reportstream, v2_to_fhir,
};
use crate::support;
use crate::tables::PackageTables;

/// The reason a case fails when the Bundle the map wrote does not decode.
const UNDECODABLE: &str = "the Bundle does not decode as R4";

/// The reason a case fails when a `message` Bundle does not open with a
/// `MessageHeader` (<https://hl7.org/fhir/R4/bundle.html#invs>, `bdl-12`).
const HEADERLESS: &str = "the message Bundle breaks bdl-12";

/// The reason a case fails when a resource of the Bundle references a
/// `urn:uuid` no entry carries as its `fullUrl`
/// (<https://hl7.org/fhir/R4/bundle.html#references>).
const DANGLING: &str = "a Bundle reference names no entry";

/// Every `reference` under `value` that is a `urn:uuid` not in `entries`.
fn dangling<'a>(value: &'a Value, entries: &[&str], found: &mut Vec<&'a str>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                match child {
                    Value::String(target)
                        if key == "reference"
                            && target.starts_with("urn:uuid:")
                            && !entries.contains(&target.as_str()) =>
                    {
                        found.push(target);
                    }
                    _ => dangling(child, entries, found),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                dangling(item, entries, found);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Whether every `urn:uuid` reference in `bundle` names one of its entries.
fn resolves(bundle: &Value) -> bool {
    let entries: Vec<&Value> = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .collect();
    let urls: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.get("fullUrl").and_then(Value::as_str))
        .collect();
    let mut found = Vec::new();
    for entry in entries {
        if let Some(resource) = entry.get("resource") {
            dangling(resource, &urls, &mut found);
        }
    }
    found.is_empty()
}

/// Whether `bundle` keeps `bdl-12`: when `Bundle.type` is `message`, the
/// first entry's resource is a `MessageHeader`.
fn keeps_bdl_12(bundle: &Value) -> bool {
    if bundle.get("type").and_then(Value::as_str) != Some("message") {
        return true;
    }
    bundle
        .get("entry")
        .and_then(Value::as_array)
        .and_then(<[Value]>::first)
        .and_then(|entry| entry.get("resource"))
        .and_then(|resource| resource.get("resourceType"))
        .and_then(Value::as_str)
        == Some("MessageHeader")
}

/// The message after one MLLP frame round trip, or why it cannot travel.
fn framed(message: &[u8]) -> Result<Vec<u8>, String> {
    let mut codec = Codec::default();
    let mut buffer = BytesMut::new();
    codec
        .encode(message, &mut buffer)
        .map_err(|error| format!("cannot be framed: {error}"))?;
    match codec.decode(&mut buffer) {
        Ok(Some(message)) => Ok(message),
        Ok(None) => Err(String::from("the frame does not complete")),
        Err(error) => Err(format!("the frame is refused: {error}")),
    }
}

/// The acknowledgment code and the first error text of an answer.
fn answer_reason(code: &str, reply: &[u8]) -> String {
    let text = String::from_utf8_lossy(reply);
    let error = text
        .split('\r')
        .find(|segment| segment.starts_with("ERR|"))
        .map_or_default(|segment| {
            let fields: Vec<&str> = segment.split('|').collect();
            let condition = fields
                .get(3)
                .and_then(|field| field.split('^').nth(1))
                .unwrap_or_default();
            let detail = fields.get(8).copied().unwrap_or_default();
            format!("{condition}: {detail}")
        });
    format!("answered {code}: {error}")
}

/// An error and every cause under it, as one line.
fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        text.push_str(": ");
        text.push_str(&next.to_string());
        cause = next.source();
    }
    text
}

/// The run's counted outcomes, by kind, with one `supplemented:<map>` count
/// per supplement map the run used, so a verdict can be attributed to it.
fn counted(mapped: &Mapped) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = mapped
        .counts()
        .into_iter()
        .map(|(kind, count)| (String::from(kind), count))
        .collect();
    for outcome in mapped.outcomes() {
        if let Outcome::Supplemented { map, .. } = outcome {
            let slot = counts.entry(format!("supplemented:{map}")).or_insert(0);
            *slot = slot.saturating_add(1);
        }
    }
    counts
}

/// The message family and the version a message declares, read from its MSH
/// segment whatever the face answers, so a refused case counts too: MSH-9.1,
/// or the code before `_` in MSH-9.3 when MSH-9.1 is empty, and MSH-12.1.
fn declared(message: &[u8]) -> (Option<String>, Option<String>) {
    // NOTE: no specification governs this: our own design; a message with no
    // MSH segment to lex declares no family or version, and its case says why.
    let Ok(lexed) = parse::lex::lex(&String::from_utf8_lossy(message), Charset::Ascii) else {
        return (None, None);
    };
    let header = &lexed.message;
    let family = header
        .message_type(1)
        .filter(|code| parse::valued(code))
        .or_else(|| header.message_type(3)?.split('_').next())
        .filter(|code| parse::valued(code))
        .map(str::to_owned);
    let version = header
        .version()
        .filter(|version| parse::valued(version))
        .map(str::to_owned);
    (family, version)
}

/// Runs one message through the face and returns its verdict, with the
/// family and the version the message declares.
async fn run(
    message: &Message,
    guide: &ferrobridge_hl7v2::map::maps::Maps,
    targets: &Targets,
    client: &Terminology,
    expected: Option<&Expected>,
) -> Case {
    let normal = normalised(&message.bytes);
    let mut case = match expected {
        Some(expected) => refused(&message.id, &normal, expected),
        None => verdict(message, &normal, guide, targets, client).await,
    };
    // NOTE: no specification governs this: our own design; a batch file counts under the
    // family and the version its first message declares.
    let first = batch::split(&normal)
        .ok()
        .and_then(|file| file.messages().next().map(<[u8]>::to_vec));
    let (family, version) = declared(first.as_deref().unwrap_or(&normal));
    if let Some(family) = family {
        case = case.with_family(family);
    }
    if let Some(version) = version {
        case = case.with_version(version);
    }
    case
}

/// The verdict on a message the expected-refusal list names: it passes when
/// the face answers it with the listed code and an ERR carrying the listed
/// table 0357 code, and fails when the face takes it or answers otherwise.
fn refused(id: &str, normal: &[u8], expected: &Expected) -> Case {
    let bytes = match framed(normal) {
        Ok(bytes) => bytes,
        Err(reason) => return Case::fail(id, reason),
    };
    let listed = format!("{:?} with ERR-3 {}", expected.code, expected.error);
    match inbound::receive(&bytes, Charset::Ascii, structure_for, support::STAMP) {
        Received::Answered { code, reply, .. }
            if code == expected.code && refusals::error_codes(&reply).contains(&expected.error) =>
        {
            let mut outcomes = BTreeMap::new();
            outcomes.insert(String::from(expected.reason.kind()), 1);
            Case::pass(id).with_outcomes(outcomes)
        }
        Received::Answered { code, reply, .. } => Case::fail(
            id,
            format!(
                "listed as refused {listed}, {}",
                answer_reason(&format!("{code:?}"), &reply)
            ),
        ),
        Received::Parsed(_) => Case::fail(id, format!("listed as refused {listed}, and parsed")),
        Received::Unanswerable => {
            Case::fail(id, format!("listed as refused {listed}, unanswerable"))
        }
    }
}

/// Runs one normalised message through the face and returns its verdict.
async fn verdict(
    message: &Message,
    normal: &[u8],
    guide: &ferrobridge_hl7v2::map::maps::Maps,
    targets: &Targets,
    client: &Terminology,
) -> Case {
    let bytes = match framed(normal) {
        Ok(bytes) => bytes,
        Err(reason) => return Case::fail(&message.id, reason),
    };
    if batch::is_batch(&bytes) {
        return batch_verdict(&message.id, &bytes, guide, targets, client).await;
    }
    one(
        &message.id,
        &bytes,
        message.expected.as_deref(),
        guide,
        targets,
        client,
    )
    .await
}

/// Runs each message of a batch file through the face: the case passes when
/// every message passes, and fails with the first failing message's reason,
/// with the outcomes of every message run summed.
async fn batch_verdict(
    id: &str,
    bytes: &[u8],
    guide: &ferrobridge_hl7v2::map::maps::Maps,
    targets: &Targets,
    client: &Terminology,
) -> Case {
    let file = match batch::split(bytes) {
        Ok(file) => file,
        Err(error) => return Case::fail(id, format!("the batch file is refused: {error}")),
    };
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |kind: String, count: usize| {
        let slot = outcomes.entry(kind).or_insert(0);
        *slot = slot.saturating_add(count);
    };
    for discrepancy in file.discrepancies() {
        add(String::from(discrepancy.kind()), 1);
    }
    let mut failure = None;
    for message in file.messages() {
        add(String::from("batch-message"), 1);
        let case = one(id, message, None, guide, targets, client).await;
        for (kind, count) in case.outcomes() {
            add(kind.clone(), *count);
        }
        if failure.is_none() {
            failure = case.failure().map(str::to_owned);
        }
    }
    match failure {
        Some(reason) => Case::fail(id, reason).with_outcomes(outcomes),
        None => Case::pass(id).with_outcomes(outcomes),
    }
}

/// Runs one framed message through the face and returns its verdict.
async fn one(
    id: &str,
    bytes: &[u8],
    expected: Option<&Path>,
    guide: &ferrobridge_hl7v2::map::maps::Maps,
    targets: &Targets,
    client: &Terminology,
) -> Case {
    let inbound = match inbound::receive(bytes, Charset::Ascii, structure_for, support::STAMP) {
        Received::Parsed(inbound) => inbound,
        Received::Answered { code, reply, .. } => {
            return Case::fail(id, answer_reason(&format!("{code:?}"), &reply));
        }
        Received::Unanswerable => {
            return Case::fail(id, "unanswerable: no MSH header can be read");
        }
    };
    let parsed = inbound.parsed();
    if parsed.message().message_type(1) == Some("ACK") {
        let mut outcomes = BTreeMap::new();
        outcomes.insert(String::from("acknowledgment-not-mapped"), 1);
        return Case::pass(id).with_outcomes(outcomes);
    }
    let mapped = match map(parsed, guide, Some(client), &MediaTypes::default()).await {
        Ok(mapped) => mapped,
        Err(error) => {
            return Case::fail(id, format!("the map refuses it: {}", chain(&error)));
        }
    };
    let mut outcomes = counted(&mapped);
    if let Some(path) = expected {
        match expected_bundle(path) {
            Ok(expected) => compare(
                mapped.bundle(),
                &expected,
                parsed.structure_name(),
                targets,
                &mut outcomes,
            ),
            Err(_) => {
                outcomes.insert(String::from("compare:unreadable-expected"), 1);
            }
        }
    }
    let Some(object) = mapped.bundle().as_object() else {
        return Case::fail(id, "the map wrote no Bundle object").with_outcomes(outcomes);
    };
    if let Err(error) = fhir_types::r4::bundle::Bundle::from_json(
        object,
        &mut fhir_types::codec::Path::root("Bundle"),
    ) {
        return Case::fail(id, format!("{UNDECODABLE}: {error}")).with_outcomes(outcomes);
    }
    if !keeps_bdl_12(mapped.bundle()) {
        return Case::fail(id, HEADERLESS).with_outcomes(outcomes);
    }
    if !resolves(mapped.bundle()) {
        return Case::fail(id, DANGLING).with_outcomes(outcomes);
    }
    Case::pass(id).with_outcomes(outcomes)
}

/// Runs every message through the guide with the crate's shipped supplements
/// over it, as the face runs it, and records the verdicts of `corpus`.
///
/// A difference from an expected Bundle is classified against the guide
/// alone ([`Targets`]), so a class names what the guide lacks whatever the
/// supplements fill.
async fn measure(corpus: Corpus, messages: &[Message]) -> Result<(), Box<dyn Error>> {
    let targets = Targets::of(support::corpus());
    let shipped = support::shipped();
    let tables = PackageTables::load(&[&support::package(), &support::values()])?;
    let (_server, client) = tables.serve().await?;
    let listed = refusals::expected()?;
    let mut cases = Vec::with_capacity(messages.len());
    for message in messages {
        let expected = listed.get(&message.id);
        cases.push(run(message, shipped, &targets, &client, expected).await);
    }
    let outcome = record(corpus, &cases)?;
    assert!(
        outcome.regressed.is_empty(),
        "cases the {corpus} pass list records no longer pass: {:?}",
        outcome.regressed
    );
    let undecodable: Vec<(&str, &str)> = cases
        .iter()
        .filter_map(|case| Some((case.id(), case.failure()?)))
        .filter(|(_, failure)| failure.starts_with(UNDECODABLE))
        .collect();
    assert_eq!(
        undecodable,
        Vec::<(&str, &str)>::new(),
        "every Bundle the {corpus} corpus maps decodes as R4"
    );
    let headerless: Vec<&str> = cases
        .iter()
        .filter(|case| case.failure() == Some(HEADERLESS))
        .map(Case::id)
        .collect();
    assert_eq!(
        headerless,
        Vec::<&str>::new(),
        "every message Bundle the {corpus} corpus maps opens with its MessageHeader (bdl-12)"
    );
    let unresolved: Vec<&str> = cases
        .iter()
        .filter(|case| case.failure() == Some(DANGLING))
        .map(Case::id)
        .collect();
    assert_eq!(
        unresolved,
        Vec::<&str>::new(),
        "no reference in a Bundle the {corpus} corpus maps names a resource left out of it"
    );
    let left_out: usize = cases
        .iter()
        .filter_map(|case| case.outcomes().get("undecodable"))
        .sum();
    assert_eq!(
        left_out, 0,
        "no resource of the {corpus} corpus is left out of its Bundle for failing to decode"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance_the_vendored_hl7v2_corpora_hold_their_pass_list() -> Result<(), Box<dyn Error>>
{
    let mut messages = converter()?;
    messages.extend(reportstream()?);
    messages.extend(v2_to_fhir()?);
    measure(Corpus::Hl7v2, &messages).await
}

/// Whether the build-time sets are on disk, or why the smoke corpus skips.
#[expect(
    clippy::print_stderr,
    reason = "a corpus whose build-time sets are absent says it skipped"
)]
fn fetched(nist: &Path, aira: &Path) -> bool {
    let present = ["lri-r2", "loi-r1", "ss-r2"]
        .iter()
        .all(|branch| nist.join(branch).join("src").is_dir())
        && aira.join("examples").is_dir();
    if !present {
        eprintln!(
            "skipped: the NIST and AIRA sets are fetched at build time; run scripts/vendor/hl7v2-samples.sh --build-time"
        );
    }
    present
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance_the_fetched_hl7v2_corpora_hold_their_pass_list() -> Result<(), Box<dyn Error>>
{
    let nist_root = Path::new(VENDOR).join("nist");
    let aira_root = Path::new(VENDOR).join("aira-mqe");
    if !fetched(&nist_root, &aira_root) {
        return Ok(());
    }
    let mut messages = nist(&nist_root)?;
    messages.extend(aira(&aira_root)?);
    measure(Corpus::Hl7v2Smoke, &messages).await
}
