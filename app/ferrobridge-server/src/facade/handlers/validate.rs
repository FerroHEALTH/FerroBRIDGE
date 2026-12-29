// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `$validate`: the dry run that commits nothing.
//!
//! `POST [base]/{type}/$validate` runs the full inbound path and answers `200`
//! with an `OperationOutcome` whose issues are `information`, naming the
//! template and where the composition would be written, when the resource
//! would commit, and `error` with the validator's message verbatim when it
//! would not. The operation-level statuses mirror the create path, so the dry
//! run cannot lie about the door it models
//! (<https://hl7.org/fhir/R4/resource-operation-validate.html>). No
//! specification governs the issue content: our own design.
//!
//! ITS-REST 1.1.0 documents no composition-validation route
//! (`ehr-codegen.openapi.yaml` defines `/ehr/{ehr_id}/composition` and
//! `/ehr/{ehr_id}/composition/{uid_based_id}` and nothing else), and a commit
//! the bridge never finalises would still write a version, so the validator
//! here is the bridge's own: the engine run, the template-index validation
//! that `build_composition` performs, and the strict RM read. The outcome says
//! so in `issue.details`.

use ferrohealth_smart::scope::Permission;
use fhir_types::r4::operation_outcome::OperationOutcome;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::origin::SourceItem;
use fhirconnect::engine::seam::NoReferenceSource;
use fhirconnect::operations::issues::of_warning;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::facade::Facade;
use crate::facade::compartment;
use crate::facade::context::Context;
use crate::facade::engine;
use crate::facade::handlers::write;
use crate::facade::ingest::meaning;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::part;
use crate::facade::party;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::identity::PersonId;
use crate::identity::ehr::Policy;
use crate::identity::person::Person;
use crate::terminology::Direction;

/// What the outcome names as the validator that ran.
const VALIDATOR: &str = "the FerroBRIDGE mapping engine, the Web Template validation of the composition build, and the strict openEHR RM reader; openEHR ITS-REST 1.1.0 documents no composition-validation route, and this dry run commits nothing";

/// `POST [base]/{type}/$validate`.
///
/// `operator` is the operator scope when inbound authentication is on, which
/// admits the dry run without a clinical write scope.
pub(crate) async fn validate(
    cx: Context<'_>,
    operator: Option<&str>,
    resource_type: &str,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    let Context {
        facade,
        access,
        headers,
        uri,
    } = cx;
    if let Some(loaded) = facade.programs().party(resource_type) {
        return party_of(cx, operator, loaded, body).await;
    }
    let inbound = crate::facade::handlers::inbound(facade, resource_type, (headers, uri), body)?;
    let program = &write::select_program(facade, &inbound, headers)?;
    if let Some(issue) = part::refused(program) {
        return Ok(judged(issue));
    }
    let subject = match inbound.subject(&facade.settings().subject) {
        Ok(subject) => subject,
        Err(refusal) => {
            let refused = ferrohealth_server::run::chain(&refusal);
            let issue = Issue::error(IssueType::Required).diagnosing(refused);
            return Ok(judged(issue.at(format!("{resource_type}.subject"))));
        }
    };
    let client = facade.client_for(headers, access).await?;
    let patients = facade.patients(&client, access);
    let person = patients.look_up_current(subject).await?;
    admit(
        &patients,
        (access, operator),
        resource_type,
        person.as_ref().map(Person::current),
    )
    .await?;
    // NOTE: no specification governs this: our own design, one instant serves
    // every defaulted time of one run, and this one is discarded with the
    // composition it builds.
    let now = jiff::Timestamp::now().to_string();
    let resolved = crate::facade::references::resolve(facade, &client, inbound.document()).await;
    // NOTE: R4 operation-resource-validate.html: validation changes nothing, so a linked
    // composition is answered with the probe URI and never committed (our own design).
    let linker = crate::facade::ingest::linked::Linker::default();
    let built = match facade
        .translator()
        .run(Direction::ToOpenehr, |terminology| {
            engine::inbound_from(
                program.program(),
                program.index(),
                inbound.document(),
                &now,
                facade.settings(),
                engine::origin_of(facade.settings(), SourceItem::of(inbound.document()), None),
                &fhirconnect::engine::seam::Seams::default()
                    .with_functions(&Library)
                    .with_terminology(terminology)
                    .with_demographics(facade.demographics())
                    .with_references(&resolved)
                    .with_linked(&linker),
            )
        })
        .await
    {
        Ok(outcome) => outcome,
        // NOTE: R4 operation-resource-validate.html: the outcome judges the resource, so an
        // unfetched reference or a failed terminology server is upstream and never "invalid".
        Err(error)
            if crate::facade::references::unfetched(&error).is_some()
                || crate::terminology::failed_upstream(&error) =>
        {
            return Err(crate::facade::ingest::refusal::engine_refusal(&error).into());
        }
        Err(error) => return Ok(invalid(&ferrohealth_server::run::chain(&error))),
    };
    let (missing, _) = meaning::not_kept(
        (facade.translator(), facade.demographics()),
        program,
        (inbound.document(), &resolved, &[]),
        &built,
        built.value(),
        &crate::facade::ingest::order::just_written(),
    )
    .await
    .map_err(|error| crate::facade::ingest::refusal::engine_refusal(&error))?;
    let changed: Vec<Issue> = meaning::changed(&missing, false).collect();
    if let Some(refused) = changing(&changed) {
        return Ok(refused);
    }
    if let Some(refused) = unreadable(built.value())? {
        return Ok(invalid(&refused));
    }
    let issues = [
        would_commit(built.value().template_id()),
        Issue::information(IssueType::Informational)
            .diagnosing(disposition(facade, person.as_ref().map(Person::current)).await?)
            .detailing(VALIDATOR),
    ];
    let losses = meaning::losses((inbound.document(), &resolved), &built, (&missing, None));
    // NOTE: `engine/rest-api.adoc` §Reporting partial results with `OperationOutcome`;
    // each declared loss renders as the operations lane renders it, located by its
    // FHIRPath in `expression` and its openEHR path in a `details.coding`.
    let outcome = OperationOutcome {
        issue: issues
            .iter()
            .map(Issue::build)
            .chain(losses.iter().map(of_warning))
            .chain(resolved.skipped().iter().map(unresolved))
            .collect(),
        ..OperationOutcome::default()
    };
    Ok(reply::built(StatusCode::OK, &outcome, &[]))
}

/// Answers `$validate` of a party resource: the party the create builds, and
/// the elements it has no place for and the addresses and numbers that have
/// ended, which refuse the create.
async fn party_of(
    cx: Context<'_>,
    operator: Option<&str>,
    loaded: &Loaded,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    cx.facade.programs().ready(loaded).map_err(Refusal::from)?;
    crate::facade::handlers::guard(cx.headers, cx.uri, crate::facade::handlers::Body::Present)?;
    let resource_type = loaded.program().resource().as_str();
    let inbound = crate::facade::handlers::read::parse(body, resource_type)?;
    if operator.is_none_or(|scope| !cx.access.has_scope(scope)) {
        party::admit(cx.access, Permission::Create, resource_type, None)?;
    }
    let document = inbound.document();
    let now = jiff::Timestamp::now();
    party::ehds::typed_identifiers(loaded, document, None)?;
    let built = party::write::build(cx.facade, loaded, document, &now).await?;
    let missing = party::write::missing(cx.facade, loaded, document, &built).await?;
    let mut refused = party::unkept::issues(document, &missing);
    refused.extend(party::ended::issues(
        party::ended::Party {
            document,
            missing: &missing,
        },
        None,
        &now,
    ));
    if let Some(refused) = changing(&refused) {
        return Ok(refused);
    }
    let losses = meaning::losses((document, &NoReferenceSource), &built, (&missing, None));
    let template_id = loaded.program().template().id();
    let would = Issue::information(IssueType::Informational)
        .diagnosing(format!(
            "the resource maps to a party of {} that this server would commit",
            template_id.as_str()
        ))
        .detailing(VALIDATOR);
    let outcome = OperationOutcome {
        issue: std::iter::once(would.build())
            .chain(losses.iter().map(of_warning))
            .collect(),
        ..OperationOutcome::default()
    };
    Ok(reply::built(StatusCode::OK, &outcome, &[]))
}

/// Returns the answer for a resource whose record would say something else than it
/// does, which a write refuses; `None` when `changed` names no such element.
fn changing(changed: &[Issue]) -> Option<axum::response::Response> {
    (!changed.is_empty()).then(|| reply::issues(StatusCode::OK, changed, &[]))
}

/// Returns why the strict reader refuses `built`, if it does.
fn unreadable(built: &CanonicalComposition) -> Result<Option<String>, Refusal> {
    let text = serde_json::to_string(built.value()).map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the built composition could not be written: {error}"
            )),
        )
    })?;
    Ok(openehr_its::json::from_canonical_json::<Composition>(&text)
        .err()
        .map(|error| error.to_string()))
}

/// Returns the issue that says the resource would be stored under the template
/// `template_id`.
fn would_commit(template_id: &str) -> Issue {
    Issue::information(IssueType::Informational)
        .diagnosing(format!(
            "the resource maps to a composition of {template_id} that this server would commit"
        ))
        .detailing(VALIDATOR)
}

/// Returns the warning issue of one reference the dry run did not resolve.
///
/// The engine proceeds without it, as `engine/references.adoc` allows ("If not
/// possible, the engine proceeds with the mapping"), and the issue names why.
fn unresolved(
    skipped: &crate::facade::references::Unresolved,
) -> fhir_types::r4::operation_outcome::OperationOutcomeIssue {
    Issue::warning(IssueType::NotFound)
        .diagnosing(format!(
            "the reference {} was not resolved, and the mapping proceeds without it: {}",
            skipped.reference(),
            skipped.reason()
        ))
        .build()
}

/// Returns where the composition would be written, as the create path would
/// resolve it.
///
/// The dry run reads the identity map, which is local, and never asks the
/// CDR, so an EHR the map does not know yet is reported by the policy that
/// would decide it rather than looked up. No specification governs this: our
/// own design.
async fn disposition(facade: &Facade, person: Option<&PersonId>) -> Result<String, Refusal> {
    // NOTE: no specification governs this: our own design; a dry run gives nobody a pseudonym, and
    // a patient without one has no EHR yet.
    let known = match person {
        Some(person) => facade
            .store()
            .ehr_of(person)
            .await
            .map_err(|error| reply::exception(&error))?,
        None => None,
    };
    let subject = person.map_or_else(
        || String::from("a patient who has no pseudonym yet"),
        |person| format!("the subject {person}"),
    );
    Ok(match (known, facade.settings().ehr_policy) {
        (Some(ehr_id), _) => format!(
            "the composition would be written into the EHR {} that the identity map holds for \
             {subject}",
            ehr_id.as_str()
        ),
        (None, Policy::Existing) => format!(
            "the identity map holds no EHR for {subject}; the create path looks it up \
             in the CDR and refuses when none exists, because the facade writes into an \
             existing EHR only"
        ),
        (None, Policy::CreateOnFirstWrite) => format!(
            "the identity map holds no EHR for {subject}; the create path looks it up \
             in the CDR and creates one when none exists"
        ),
    })
}

/// Returns the `200` that reports a resource which would not commit.
///
/// The validator's message travels verbatim, which is what makes the dry run
/// worth running.
fn invalid(message: &str) -> axum::response::Response {
    judged(Issue::error(IssueType::Invalid).diagnosing(String::from(message)))
}

/// Returns the `200` whose one issue is why the resource would not commit, with the
/// validator that said so.
fn judged(issue: Issue) -> axum::response::Response {
    reply::issues(StatusCode::OK, &[issue.detailing(VALIDATOR)], &[])
}

/// Admits a dry run of a write of `resource_type` about `person`: a caller who
/// may create or update it, or one whose token holds the scope `operator`.
///
/// # Errors
///
/// Returns the `403` refusal of any other caller.
// NOTE: no specification governs this: our own design, a dry run commits
// nothing, so the operator scope admits it like the guard does.
async fn admit(
    patients: &crate::facade::patients::Patients<'_>,
    (access, operator): (&ferrohealth_smart::resource::Access, Option<&str>),
    resource_type: &str,
    person: Option<&PersonId>,
) -> Result<(), Refusal> {
    if operator.is_some_and(|operator| access.has_scope(operator)) {
        return Ok(());
    }
    for permission in [Permission::Create, Permission::Update] {
        if compartment::admit_person(patients, access, permission, resource_type, person)
            .await
            .is_ok()
        {
            return Ok(());
        }
    }
    Err(crate::facade::guard::forbidden())
}
