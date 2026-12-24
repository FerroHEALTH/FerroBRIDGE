// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET [base]/Patient/[id]/$summary` and
//! `GET [base]/Patient/$summary?identifier=[system]|[value]`: the patient
//! summary of one patient.
//!
//! The IPS operation "returns an IPS document", generated on demand, which
//! "SHOULD represent the latest available information", and its `profile`
//! input names the `Composition` profile the document conforms to, the IPS
//! `Composition-uv-ips` when none is named (HL7 IPS 2.0.1,
//! `OperationDefinition/summary`). This server answers the IPS 2.0.1 form by
//! default and the HL7 Europe Patient Summary form when `profile` names
//! `composition-eu-eps`. When `profile` names the MyHealth@EU Core 1.0.1
//! `composition-myhealtheu-core`, it answers the HL7 Europe form, which that
//! profile constrains, with each concept at a Core required binding
//! translated into the binding's system on the terminology server
//! ([`MYHEALTH_EU_CORE`]).
//!
//! By its logical id the patient is the party the `Patient` context renders.
//! By identifier it is the patient the identity source answers over ITI-78,
//! so a CDR that holds its patients by pseudonym needs no demographics of its
//! own; the document then carries neither the pseudonym nor the identity
//! source's own id. The record is every current composition of the patient's EHR that can hold an entry of
//! the summary, whatever its template (`record`), read as the
//! caller through [`Facade::client_for`], so the CDR applies the caller's own
//! access rules. Before it is served, the document is validated in process
//! against the form's `Bundle` profile; a document that breaks it answers
//! `422` with the validator's issues and is never served. A `patient/` token
//! for another patient answers `404`, and so does an identifier nobody is
//! known by, so the answer says nothing of whether that patient exists. No specification governs these rules: our own
//! design.

mod assemble;
mod record;
pub mod terminology;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::Path;
use axum::response::Response;
use eehrxf::crosswalk::patient_summary::EPS_COMPOSITION;
use eehrxf::crosswalk::patient_summary::PATIENT_SUMMARY_TEMPLATE;
use eehrxf::document::IPS_COMPOSITION;
use eehrxf::document::form::Form;
use eehrxf::document::form::IPS_PATIENT_SUMMARY_FORM;
use eehrxf::document::form::PATIENT_SUMMARY_FORM;
use eehrxf::mapping::Mapping;
use eehrxf::mapping::MappingError;
use eehrxf::mappings::EPS;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::conform::Finding;
use eehrxf::receive::validation::ValidationError;
use eehrxf::record::Gathered;
use eehrxf::terminology::translation::Binding;
use eehrxf::terminology::translation::MYHEALTH_EU_CORE;
use ferrobridge_validator::set::PackageSet;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Json;
use fhir_types::codec::Value;
use fhir_types::r4::capability_statement::CapabilityStatementRestResource;
use fhir_types::r4::capability_statement::CapabilityStatementRestResourceOperation;
use fhir_types::r4::patient::Patient;
use fhir_types::r4::resource::Resource;
use http::HeaderMap;
use http::StatusCode;
use http::Uri;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_mapping_core::template::TemplateSource;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::compartment;
use crate::facade::context::Context;
use crate::facade::context::Entry;
use crate::facade::handlers::Body;
use crate::facade::ingest::Cause;
use crate::facade::media;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::party;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::identity::PersonId;
use crate::identity::ehr;
use crate::identity::subject::Subject;
use crate::identity::subject::SubjectLink;

/// The resource type the operation is defined on.
pub const PATIENT: &str = "Patient";

/// The operation's name.
pub const OPERATION: &str = "summary";

/// The canonical `OperationDefinition` of the operation (HL7 IPS 2.0.1).
pub const DEFINITION: &str = "http://hl7.org/fhir/uv/ips/OperationDefinition/summary";

/// The version of the IPS guide whose `Composition-uv-ips` this server
/// writes.
const IPS_VERSION: &str = "2.0.1";

/// The version of the HL7 Europe Patient Summary guide whose
/// `composition-eu-eps` this server writes.
const EPS_VERSION: &str = "1.0.0-ballot";

/// The canonical URL of the MyHealth@EU Core `Composition` profile.
pub const MYHEALTH_EU_COMPOSITION: &str =
    "http://fhir.ehdsi.eu/core/StructureDefinition/composition-myhealtheu-core";

/// The version of MyHealth@EU Core whose bindings this server meets.
const MYHEALTH_EU_VERSION: &str = "1.0.1";

/// The document a `profile` input asks for: the profile it names, the form
/// the document is written in, and the bindings its codes meet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Requested {
    /// The canonical URL of the `Composition` profile asked for.
    profile: &'static str,
    /// The form the document is written in.
    form: &'static Form,
    /// The value-set bindings its codes meet through the terminology server.
    bindings: &'static [Binding],
}

impl Requested {
    /// The IPS 2.0.1 document.
    const IPS: Self = Self {
        profile: IPS_COMPOSITION,
        form: &IPS_PATIENT_SUMMARY_FORM,
        bindings: &[],
    };

    /// The HL7 Europe Patient Summary document.
    const EPS: Self = Self {
        profile: EPS_COMPOSITION,
        form: &PATIENT_SUMMARY_FORM,
        bindings: &[],
    };

    /// The HL7 Europe Patient Summary document with the MyHealth@EU Core
    /// bindings met.
    const MYHEALTH_EU: Self = Self {
        profile: MYHEALTH_EU_COMPOSITION,
        form: &PATIENT_SUMMARY_FORM,
        bindings: &MYHEALTH_EU_CORE,
    };
}

/// What the operation runs on: the EPS project compiled against the patient
/// summary template, the profile packages the document is validated over,
/// and the operator the document names.
#[derive(Debug)]
pub struct Summary {
    /// The EPS project of `eehrxf`, compiled.
    mapping: Mapping,
    /// The packages the document is validated over.
    packages: Arc<PackageSet>,
    /// The name of the organisation that operates this server.
    operator: String,
}

impl Summary {
    /// Compiles the EPS project against `template`, the patient summary
    /// template the CDR serves, over `packages`, naming `operator`.
    ///
    /// # Errors
    ///
    /// The [`MappingError`] of a project that does not compile against the
    /// template.
    pub fn new(
        template: &TemplateSource,
        packages: Arc<PackageSet>,
        operator: String,
    ) -> Result<Self, MappingError> {
        Ok(Self {
            mapping: Mapping::compile_project(template, &EPS)?,
            packages,
            operator,
        })
    }

    /// Returns the id of the template the project compiles against.
    #[must_use]
    pub const fn template_id() -> &'static str {
        PATIENT_SUMMARY_TEMPLATE
    }
}

/// Declares the operation on the `Patient` entry of `resources`, in type
/// order, with an entry of its own when no context maps `Patient`.
pub(crate) fn declare(resources: &mut Vec<CapabilityStatementRestResource>) {
    let operation = CapabilityStatementRestResourceOperation {
        name: OPERATION.into(),
        definition: DEFINITION.into(),
        ..CapabilityStatementRestResourceOperation::default()
    };
    let at = resources.partition_point(|entry| entry.r#type.value.as_deref() < Some(PATIENT));
    match resources
        .get_mut(at)
        .filter(|entry| entry.r#type.value.as_deref() == Some(PATIENT))
    {
        Some(patient) => patient.operation.push(operation),
        None => resources.insert(
            at,
            CapabilityStatementRestResource {
                r#type: PATIENT.into(),
                operation: vec![operation],
                ..CapabilityStatementRestResource::default()
            },
        ),
    }
}

/// `GET [base]/{type}/{id}/$summary`.
pub async fn route(entry: Entry, Path((resource_type, id)): Path<(String, String)>) -> Response {
    let cx = entry.context();
    summarize(cx, &resource_type, Some(id))
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `GET [base]/{type}/$summary`, whose `identifier` names the patient.
pub async fn type_route(entry: Entry, Path(resource_type): Path<String>) -> Response {
    let cx = entry.context();
    summarize(cx, &resource_type, None)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// The operation behind [`route`] and [`type_route`], on the patient `id`
/// names, or the `identifier` input when the path names none.
async fn summarize(
    cx: Context<'_>,
    resource_type: &str,
    id: Option<String>,
) -> Result<Response, Refusal> {
    if resource_type != PATIENT {
        return Err(unsupported(format!(
            "$summary is an operation of Patient, not of {resource_type}"
        )));
    }
    if cx.facade.summary().is_none() {
        return Err(unsupported(String::from(
            "this server serves no patient summary; GET /fhir/metadata names its operations",
        )));
    }
    crate::facade::handlers::guard(cx.headers, cx.uri, Body::Absent)?;
    let inputs = inputs_of(cx.uri)?;
    let subject = subject_of(&cx.facade.settings().subject, id, inputs.identifier)?;
    let object = document(cx.facade, cx.access, &subject, cx.headers, inputs.requested).await?;
    Ok(reply::resource(StatusCode::OK, &object, &[]))
}

/// Returns the patient summary of the patient `subject` names, in the form
/// `requested`, read as `access` with the credential `headers` carry,
/// validated before it is returned.
///
/// # Errors
///
/// The [`Refusal`] the operation answers: an unknown or unreachable
/// patient, a CDR or terminology failure, or a document that breaks its
/// profile.
pub(crate) async fn document(
    facade: &Facade,
    access: &Access,
    subject: &Subject,
    headers: &HeaderMap,
    requested: Requested,
) -> Result<fhir_types::codec::Object, Refusal> {
    let form = requested.form;
    let Some(summary) = facade.summary() else {
        return Err(unsupported(String::from(
            "this server serves no patient summary; GET /fhir/metadata names its operations",
        )));
    };
    facade.programs().template_ready(Summary::template_id())?;
    let client = facade.client_for(headers, access).await?;
    let (mut patient, person) = match subject {
        Subject::Patient(id) => Box::pin(by_id(facade, &client, access, id)).await?,
        Subject::Identified(source) => {
            Box::pin(by_identifier(facade, &client, access, source)).await?
        }
    };
    let gathered = gathered(facade, &client, &person).await?;
    let timestamp = jiff::Timestamp::now().to_string();
    let base = facade.settings().base_url.trim_end_matches('/').to_owned();
    let named = match subject {
        Subject::Patient(id) => id.as_str(),
        Subject::Identified(_) => person.id(),
    };
    let identifier = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!(
            "{base}/Patient/{named}/$summary?profile={}&at={timestamp}",
            requested.profile
        )
        .as_bytes(),
    );
    if patient.id.is_none() {
        patient.id = Some(uuid::Uuid::new_v5(&identifier, PATIENT.as_bytes()).to_string());
    }
    let terminology = facade.translator().client().cloned().map_or_else(
        eehrxf::terminology::Terminology::none,
        |client| {
            eehrxf::terminology::Terminology::server(Arc::new(terminology::Server::new(client)))
        },
    );
    let mut unfit = BTreeSet::new();
    loop {
        let assembled = Box::pin(assemble::assemble(
            assemble::Inputs {
                form,
                bindings: requested.bindings,
                base: &base,
                identifier: format!("urn:uuid:{identifier}"),
                timestamp: timestamp.clone(),
                patient: patient.clone(),
                operator: &summary.operator,
                custodian: &facade.settings().custodian,
                record: &gathered,
                unfit: &unfit,
            },
            &summary.mapping,
            &terminology,
        ))
        .await
        .map_err(|error| internal(ferrohealth_server::run::chain(&error)))?;
        let object = Json::to_json(&assembled.bundle).map_err(|error| {
            internal(format!("the patient summary could not be encoded: {error}"))
        })?;
        for kind in entry_kinds(&object, &assembled.authored) {
            compartment::admit_person(facade, access, Permission::Read, &kind, Some(&person))
                .await?;
        }
        let findings = findings(summary, facade, form, &object).await?;
        if findings.is_empty() {
            return Ok(object);
        }
        // NOTE: no specification governs this: our own design; an entry recorded for another purpose
        // that breaks the profile is named and left out, once, so it never keeps the rest unread.
        let broken = broken_by(&findings, &object, &assembled.gathered);
        if broken.is_empty() || !unfit.is_empty() {
            return Err(nonconformant(form, &findings));
        }
        unfit = broken;
    }
}

/// The runs of `gathered` whose resource, or one it refers to, a finding
/// names; none when a finding names anything else, since leaving entries out
/// would then not make the document conform.
fn broken_by(
    findings: &[Finding],
    object: &fhir_types::codec::Object,
    gathered: &BTreeMap<String, usize>,
) -> BTreeSet<usize> {
    let entries: Vec<&Value> = object
        .get("entry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let url = |entry: &Value| {
        entry
            .get("fullUrl")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut broken = BTreeSet::new();
    for finding in findings {
        let named = finding
            .location
            .strip_prefix("Bundle.entry[")
            .and_then(|rest| rest.split_once(']'))
            .and_then(|(position, _)| position.parse::<usize>().ok())
            .and_then(|position| entries.get(position))
            .and_then(|entry| url(entry));
        let Some(named) = named else {
            return BTreeSet::new();
        };
        let run = gathered.get(&named).copied().or_else(|| {
            entries
                .iter()
                .filter_map(|entry| Some((gathered.get(&url(entry)?)?, entry)))
                .find(|(_, entry)| refers_to(entry, &named))
                .map(|(run, _)| *run)
        });
        let Some(run) = run else {
            return BTreeSet::new();
        };
        broken.insert(run);
    }
    broken
}

/// Whether `value` holds the text `url`, as a reference to it does.
fn refers_to(value: &Value, url: &str) -> bool {
    value.as_str() == Some(url)
        || value
            .as_array()
            .is_some_and(|items| items.iter().any(|item| refers_to(item, url)))
        || value
            .as_object()
            .is_some_and(|object| object.values().any(|held| refers_to(held, url)))
}

/// Returns the patient `id` names, as the `Patient` party context renders it,
/// and the person it is.
async fn by_id(
    facade: &Facade,
    client: &CdrClient,
    access: &Access,
    id: &str,
) -> Result<(Patient, PersonId), Refusal> {
    party::admit(access, Permission::Read, PATIENT, Some(id)).map_err(|_refused| unknown(id))?;
    let loaded = facade.programs().party(PATIENT).cloned().ok_or_else(|| {
        unsupported(String::from(
            "this server serves no Patient by its logical id; name the patient with \
             GET Patient/$summary?identifier=[system]|[value]",
        ))
    })?;
    let uid = party::party_id(PATIENT, id).map_err(|_refused| unknown(id))?;
    facade.programs().ready(&loaded)?;
    let person = facade
        .patients(client, access)
        .person_of_patient(id)
        .await?;
    let (demographic, class) = party::reach(client, &loaded)?;
    let held = party::get(demographic, class, PATIENT, uid.value()).await?;
    let rendered = party::render(
        facade.renders(),
        &loaded,
        &party::accept(&loaded, PATIENT, id, &held)?,
        &held.version,
    )
    .await?;
    crate::cdr::reach::touched(
        crate::cdr::reach::Touch::Read,
        None,
        crate::cdr::reach::canonical(&held.value),
    );
    Ok((patient_of(&rendered)?, person))
}

/// Returns the patient `source` names, as the identity source answers it, and
/// the person it is.
///
/// The patient keeps no `id`, no `meta` and no reference to a resource of the
/// identity source, which the document could not resolve.
async fn by_identifier(
    facade: &Facade,
    client: &CdrClient,
    access: &Access,
    source: &SourceIdentifier,
) -> Result<(Patient, PersonId), Refusal> {
    let patients = facade.patients(client, access);
    let person = patients
        .person(Subject::Identified(source.clone()))
        .await
        .map_err(|refused| match refused.cause() {
            Some(Cause::PatientUnknown) => unidentified(),
            _ => Refusal::from(refused),
        })?;
    if !matches!(
        access.reach(Permission::Read, PATIENT),
        Some(Compartment::Any)
    ) {
        compartment::admit_person(facade, access, Permission::Read, PATIENT, Some(&person))
            .await
            .map_err(|_refused| unidentified())?;
    }
    let answered = patients.demographics(source).await?;
    let patient = Patient {
        id: None,
        meta: None,
        general_practitioner: Vec::new(),
        managing_organization: None,
        link: Vec::new(),
        ..answered
    };
    Ok((patient, person))
}

/// Returns what the record of `person` holds for a summary, read through
/// `client`.
async fn gathered(
    facade: &Facade,
    client: &CdrClient,
    person: &PersonId,
) -> Result<Gathered, Refusal> {
    let compositions =
        match ehr::resolve(client, facade.store(), person, ehr::Policy::Existing).await {
            Ok(ensured) => {
                crate::cdr::reach::opened(&ensured.id);
                record::compositions(client, &ensured.id).await?
            }
            // NOTE: no specification governs this: our own design; a patient with no EHR has an
            // empty record, which says nothing about what the patient has.
            Err(ehr::EhrError::Absent { .. }) => Vec::new(),
            Err(error) => {
                return Err(Refusal::from(crate::facade::ingest::refusal::ehr_refusal(
                    &error,
                )));
            }
        };
    Ok(eehrxf::record::gather(&compositions))
}

/// The inputs of one call.
struct Inputs {
    /// The document the `profile` input names, the IPS document when it names
    /// none.
    requested: Requested,
    /// The `identifier` input.
    identifier: Option<String>,
}

/// Returns the inputs `uri` carries.
fn inputs_of(uri: &Uri) -> Result<Inputs, Refusal> {
    let mut requested = Requested::IPS;
    let mut identifier = None;
    for (name, value) in media::query_pairs(uri.query().unwrap_or_default().as_bytes()) {
        match name.as_str() {
            "profile" => requested = profile_named(&value)?,
            "identifier" => {
                if identifier.replace(value).is_some() {
                    return Err(bad_request(
                        IssueType::Invalid,
                        String::from("$summary takes one identifier"),
                    ));
                }
            }
            "_format" | "_pretty" => {}
            other => {
                return Err(bad_request(
                    IssueType::NotSupported,
                    format!("$summary takes no parameter {other:?}"),
                ));
            }
        }
    }
    Ok(Inputs {
        requested,
        identifier,
    })
}

/// Returns the patient a call names: by `id`, its path, or by `identifier`,
/// `[system]|[value]`, as `link` accepts it.
fn subject_of(
    link: &SubjectLink,
    id: Option<String>,
    identifier: Option<String>,
) -> Result<Subject, Refusal> {
    match (id, identifier) {
        (Some(id), None) => Ok(Subject::Patient(id)),
        (Some(_), Some(_)) => Err(bad_request(
            IssueType::Invalid,
            String::from("the path names the patient, so $summary takes no identifier beside it"),
        )),
        (None, None) => Err(bad_request(
            IssueType::Required,
            String::from("Patient/$summary needs identifier=[system]|[value]"),
        )),
        (None, Some(token)) => {
            let (system, value) = token
                .split_once('|')
                .map_or((None, token.as_str()), |(system, value)| {
                    (Some(system).filter(|system| !system.is_empty()), value)
                });
            link.identified(system, value).map_err(|error| {
                bad_request(IssueType::Value, ferrohealth_server::run::chain(&error))
            })
        }
    }
}

/// Returns the document the `profile` canonical `value` names, with or
/// without its version.
///
/// # Errors
///
/// The `400` of a profile this server does not write.
pub(crate) fn profile_named(value: &str) -> Result<Requested, Refusal> {
    let (url, version) = match value.split_once('|') {
        Some((url, version)) => (url, Some(version)),
        None => (value, None),
    };
    match (url, version) {
        (IPS_COMPOSITION, None | Some(IPS_VERSION)) => Ok(Requested::IPS),
        (EPS_COMPOSITION, None | Some(EPS_VERSION)) => Ok(Requested::EPS),
        (MYHEALTH_EU_COMPOSITION, None | Some(MYHEALTH_EU_VERSION)) => Ok(Requested::MYHEALTH_EU),
        _ => Err(bad_request(
            IssueType::NotSupported,
            format!(
                "this server writes {IPS_COMPOSITION}|{IPS_VERSION}, \
                 {EPS_COMPOSITION}|{EPS_VERSION} and \
                 {MYHEALTH_EU_COMPOSITION}|{MYHEALTH_EU_VERSION}, not {value}"
            ),
        )),
    }
}

/// Returns the document a patient summary is written as when none is
/// named: IPS 2.0.1, the content specification the Yellow Button declares.
#[must_use]
pub(crate) const fn default_profile() -> Requested {
    Requested::IPS
}

/// Returns the `Patient` the party context rendered.
fn patient_of(rendered: &fhir_types::codec::Object) -> Result<Patient, Refusal> {
    match Resource::from_json(rendered, &mut fhir_types::codec::Path::root(PATIENT)) {
        Ok(Resource::Patient(patient)) => Ok(*patient),
        Ok(_) => Err(internal(String::from(
            "the Patient party context rendered no Patient",
        ))),
        Err(error) => Err(internal(format!(
            "the Patient the party context rendered does not decode: {error}"
        ))),
    }
}

/// The resource types of the document's entries but its `Composition`, its
/// `Patient` and the authors this server wrote, each once.
fn entry_kinds(bundle: &fhir_types::codec::Object, authored: &[String]) -> Vec<String> {
    let mut kinds: Vec<String> = bundle
        .get("entry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|entry| {
            entry
                .get("fullUrl")
                .and_then(Value::as_str)
                .is_none_or(|url| !authored.iter().any(|held| held == url))
        })
        .filter_map(|entry| entry.get("resource").and_then(Value::as_object))
        .filter_map(|resource| resource.get("resourceType").and_then(Value::as_str))
        .filter(|kind| !matches!(*kind, "Composition" | PATIENT))
        .map(str::to_owned)
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// Validates `object`, the document, against the `Bundle` profile of
/// `form` over the summary's packages, asking the `[terminology]` server the
/// bindings the packages cannot decide, and returns every finding that keeps
/// it from being served.
///
/// # Errors
///
/// The refusal of a document that breaks the document rules, and of a
/// terminology server or a package set that gives no answer.
async fn findings(
    summary: &Summary,
    facade: &Facade,
    form: &Form,
    object: &fhir_types::codec::Object,
) -> Result<Vec<Finding>, Refusal> {
    let text = serde_json::to_string(object)
        .map_err(|error| internal(format!("the patient summary could not be encoded: {error}")))?;
    let document = ReceivedDocument::read(&text).map_err(|error| {
        tracing::warn!(
            profile = form.bundle,
            "a patient summary broke the document rules and was not served"
        );
        reply::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::Processing).diagnosing(format!(
                "the patient summary breaks the document rules: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })?;
    match document
        .validate(&summary.packages, form.bundle, facade.translator().client())
        .await
    {
        Ok(_) => Ok(Vec::new()),
        Err(ValidationError::NonConformant { findings }) => Ok(findings),
        Err(error @ ValidationError::Terminology { .. }) => Err(reply::refusal(
            StatusCode::BAD_GATEWAY,
            Issue::error(IssueType::Exception).diagnosing(error.to_string()),
        )),
        Err(error) => Err(internal(ferrohealth_server::run::chain(&error))),
    }
}

/// The `422` of a document of `form` that breaks its profile in `findings`.
fn nonconformant(form: &Form, findings: &[Finding]) -> Refusal {
    tracing::warn!(
        findings = findings.len(),
        profile = form.bundle,
        "a patient summary broke its profile and was not served"
    );
    let issues: Vec<Issue> = findings
        .iter()
        .map(|finding| {
            Issue::error(IssueType::Processing)
                .diagnosing(format!("{}: {finding}", finding.profile))
                .at(finding.location.clone())
        })
        .collect();
    reply::refusals(StatusCode::UNPROCESSABLE_ENTITY, &issues, &[])
}

/// The `404` of an operation this server does not serve.
fn unsupported(text: String) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotSupported).diagnosing(text),
    )
}

/// The `404` of a patient the caller cannot reach or that does not exist.
fn unknown(id: &str) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound).diagnosing(format!("Patient/{id} is not known")),
    )
}

/// The `404` of an identifier no patient the caller can reach is known by.
fn unidentified() -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound).diagnosing("no patient is known by this identifier"),
    )
}

/// The `400` of an input the operation does not take.
fn bad_request(code: IssueType, text: String) -> Refusal {
    reply::refusal(StatusCode::BAD_REQUEST, Issue::error(code).diagnosing(text))
}

/// The `502` of a CDR answer the operation cannot read.
fn bad_gateway(text: &str) -> Refusal {
    reply::refusal(
        StatusCode::BAD_GATEWAY,
        Issue::error(IssueType::Exception).diagnosing(text),
    )
}

/// The `500` of a failure of this server.
fn internal(text: String) -> Refusal {
    reply::refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(text),
    )
}
