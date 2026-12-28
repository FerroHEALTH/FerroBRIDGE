// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Read and vread, and the lookups the other interactions share with them.
//!
//! A read resolves the logical id through the identity map to one composition
//! and maps that composition back with the program the map recorded. An id the
//! map does not know is `404`; a composition the CDR reports deleted is `410`
//! (no specification governs this: our own design). A vread does the same for the composition
//! version whose version tree id is the `[vid]` a write's `Location` named
//! (<https://hl7.org/fhir/R4/http.html#vread>). Both answer `Last-Modified`
//! from the commit time the version carries. A read of a composition whose
//! latest version is a draft gives the finished version below it
//! ([`crate::cdr::drafts`]).

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use http::HeaderMap;
use http::StatusCode;
use http::Uri;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::version_tree_id::VersionTreeId;
use openehr_its::rest::generated::ehr::client::VersionedCompositionRevisionHistoryOutcome;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::CdrClient;
use crate::cdr::drafts::is_draft;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::draft;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::Body;
use crate::facade::handlers::laboratory_group::Held;
use crate::facade::handlers::laboratory_group::read_in;
use crate::facade::handlers::laboratory_group::report_of;
use crate::facade::handlers::not_given::NotGiven;
use crate::facade::handlers::render;
use crate::facade::handlers::subset;
use crate::facade::handlers::write;
use crate::facade::handlers::{readable, supported};
use crate::facade::ingest::Refused;
use crate::facade::ingest::refusal;
use crate::facade::ingest::refusal::about_another;
use crate::facade::ingest::refusal::not_admitted;
use crate::facade::ingest::refusal::of_another_result;
use crate::facade::orders;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::request::Inbound;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::record::CompositionBinding;

pub(crate) mod version;

use version::{canonical, given, stored};

/// `GET [base]/{type}/{id}`.
pub(crate) async fn read(
    facade: &Facade,
    client: &CdrClient,
    resource_type: &str,
    id: &str,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<axum::response::Response, Refusal> {
    let (internal, binding) = bound(facade, (headers, uri), (resource_type, id), readable).await?;
    let placed = Placed::of(facade, &binding, &internal)?;
    let read = placed.fetch(facade, client, &binding).await?;
    let modified = last_modified(&read)?;
    let rendered = placed
        .render(facade, client, &read, (resource_type, &internal, &binding))
        .await?;
    Ok(answer(&rendered, &read.version, modified))
}

/// The document Bundle of one mapped Composition, with what it was
/// assembled from.
#[derive(Debug)]
pub(crate) struct Assembled {
    /// The document Bundle.
    pub(crate) bundle: fhir_types::codec::Object,
    /// The composition the document carries, canonical.
    pub(crate) composition: CanonicalComposition,
    /// Whether that version is a draft, with no finished one below it.
    pub(crate) draft: bool,
}

/// One bound Composition, at the version a document is assembled from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Located<'a> {
    /// The program of the Composition context.
    pub(crate) program: &'a Loaded,
    /// The EHR the composition is in.
    pub(crate) ehr_id: &'a EhrId,
    /// The logical id of the Composition.
    pub(crate) id: &'a FhirResourceId,
    /// What the identity map binds to the id.
    pub(crate) binding: &'a CompositionBinding,
    /// The composition version.
    pub(crate) version: &'a ObjectVersionId,
    /// The composition at that version, canonical.
    pub(crate) composition: &'a CanonicalComposition,
    /// Whether the version is a draft.
    pub(crate) draft: bool,
    /// Whether a draft stands over it as a later version.
    pub(crate) later_draft: bool,
}

/// Returns the document of `Composition/[id]`, the version a read gives of the
/// composition the identity map binds to `id`
/// (<https://hl7.org/fhir/R4/composition-operation-document.html>).
///
/// The Composition is read as an instance read reads it, and every resource
/// its context's outbound run creates follows it in the Bundle
/// [`crate::facade::document`] assembles. A Composition that another
/// resource's mapping creates has no context of its own to run, so it is
/// refused (no specification governs this: our own design).
pub(crate) async fn assembled(
    facade: &Facade,
    access: &ferrohealth_smart::resource::Access,
    client: &CdrClient,
    id: &str,
) -> Result<Assembled, Refusal> {
    supported(facade, COMPOSITION)?;
    let internal = internal_id(id)?;
    let binding = binding(facade, COMPOSITION, &internal)
        .await?
        .ok_or_else(|| unknown(COMPOSITION, id))?;
    if binding.created.is_some() {
        return Err(reply::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "Composition/{id} is created by another resource's mapping, so no Composition context assembles its document"
            )),
        ));
    }
    let placed = Placed::of(facade, &binding, &internal)?;
    let read = placed.fetch(facade, client, &binding).await?;
    read.goes_out(COMPOSITION, &internal)?;
    let bundle = assemble(
        facade,
        access,
        client,
        Located {
            program: &placed.program,
            ehr_id: &placed.ehr_id,
            id: &internal,
            binding: &binding,
            version: &read.version,
            composition: &read.composition,
            draft: is_draft(read.state),
            later_draft: read.later_draft,
        },
    )
    .await?;
    Ok(Assembled {
        bundle,
        composition: read.composition,
        draft: is_draft(read.state),
    })
}

/// Returns the document Bundle of the Composition `located` names.
///
/// The caller needs read on every type the Bundle carries, as a read of
/// each would. The status of the Composition speaks for the document, so the
/// document of a draft is `preliminary` and holds every entry, and the
/// Composition of a document with a later draft carries its mark (no
/// specification governs this: our own design).
pub(crate) async fn assemble(
    facade: &Facade,
    access: &ferrohealth_smart::resource::Access,
    client: &CdrClient,
    located: Located<'_>,
) -> Result<fhir_types::codec::Object, Refusal> {
    let Located {
        program,
        ehr_id,
        id,
        binding,
        version,
        composition,
        draft,
        later_draft,
    } = located;
    let entry = entry_named(program, composition, binding, id)?;
    let order = orders::standing_of(
        facade,
        client,
        program.program(),
        (ehr_id, version),
        composition,
        &entry,
    )
    .await;
    let composition = entry.view(composition);
    let source = render::composition_url(client.base_url(), ehr_id, version)?;
    let subject = render::subject_of(facade, ehr_id).await?;
    let (mut own, created) = render::render_document(
        program.program(),
        program.index(),
        &composition,
        render::Origin::new(facade, id, version, &source, subject.as_ref())
            .ordered(&order)
            .of_draft(draft),
        &facade.translator().session(),
    )
    .await
    .or_else(|refused| not_given(refused, (COMPOSITION, id), (version, &*composition), &entry))?;
    render::log_outcome(&own);
    if let Some(uncarried) = entry.uncarried() {
        subset::mark_beside(&mut own.body, uncarried, None);
    }
    if later_draft {
        subset::mark_later_draft(&mut own.body);
    }
    let kinds: BTreeSet<&str> = created
        .iter()
        .filter_map(|rendered| rendered.body.get("resourceType").and_then(Value::as_str))
        .collect();
    let patients = facade.patients(client, access);
    for kind in kinds {
        crate::facade::compartment::admit_ehr(
            (facade, access),
            &patients,
            ferrohealth_smart::scope::Permission::Read,
            kind,
            ehr_id,
        )
        .await?;
    }
    let custodian = fhir_types::codec::Json::to_json(&facade.settings().custodian.organization())
        .map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception)
                .diagnosing(format!("the custodian does not encode: {error}")),
        )
    })?;
    let base = url::Url::parse(&facade.settings().base_url).map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception)
                .diagnosing(format!("the facade base URL does not parse: {error}")),
        )
    })?;
    Ok(crate::facade::document::assemble(
        crate::facade::document::Parts {
            composition: own.body,
            created: created.into_iter().map(|rendered| rendered.body).collect(),
            base: &base,
            source: &source,
            timestamp: &jiff::Timestamp::now().to_string(),
            custodian: &custodian,
        },
    ))
}

/// The one type `$document` is defined on.
pub(crate) const COMPOSITION: &str = "Composition";

/// `GET [base]/{type}/{id}/_history/{vid}`.
///
/// The `[vid]` is the version tree id every write answers in its `Location`
/// and `ETag`, so the version it names is the one of that version tree id in
/// the revision history of the container the map binds (no specification
/// governs the inversion: our own design). A `[vid]` that is no version tree
/// id, or that the history does not list, is `404`; a version the CDR reports
/// deleted is `410`, and an earlier version stays readable after the latest
/// was deleted.
pub(crate) async fn vread(
    facade: &Facade,
    client: &CdrClient,
    target: (&str, &str, &str),
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<axum::response::Response, Refusal> {
    let (resource_type, id, vid) = target;
    let (internal, binding) = bound(facade, (headers, uri), (resource_type, id), readable).await?;
    let placed = Placed::of(facade, &binding, &internal)?;
    let tree = version_tree(resource_type, id, vid)?;
    let history = history(client, &placed.ehr_id, &placed.container).await?;
    let revision = history
        .items
        .iter()
        .find(|item| item.version_id.version_tree_id().value() == tree.value())
        .ok_or_else(|| unknown_version(resource_type, id, vid))?;
    let version = revision.version_id.clone();
    let held = stored(client, &placed.ehr_id, &placed.container, Some(&version)).await?;
    if held.uid != version {
        return Err(reply::refusal(
            StatusCode::BAD_GATEWAY,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the CDR answered version {} where {} was asked for",
                held.uid.value(),
                version.value()
            )),
        ));
    }
    let read = placed.read(facade, held, &binding)?;
    let modified = last_modified(&read)?;
    let rendered = placed
        .render(facade, client, &read, (resource_type, &internal, &binding))
        .await?;
    Ok(answer(&rendered, &version, modified))
}

/// Returns the current resource `resource_type/id` names, as a read answers
/// it, or `None` when the identity map binds no such resource.
///
/// A reference a request names reads its target this way, so the target is
/// the resource a client would read (no specification governs this: our own
/// design).
///
/// # Errors
///
/// Every refusal a read answers, carrying its status.
pub(crate) async fn current(
    facade: &Facade,
    client: &CdrClient,
    resource_type: &str,
    id: &FhirResourceId,
) -> Result<Option<fhir_types::codec::Object>, Refusal> {
    let Some(binding) = binding(facade, resource_type, id).await? else {
        return Ok(None);
    };
    let placed = Placed::of(facade, &binding, id)?;
    let read = placed.fetch(facade, client, &binding).await?;
    let rendered = placed
        .render(facade, client, &read, (resource_type, id, &binding))
        .await?;
    Ok(Some(rendered.body))
}

/// The composition version a read answers from.
struct Read {
    /// The version.
    version: ObjectVersionId,
    /// Its commit audit.
    audit: AuditDetails,
    /// Its lifecycle state.
    state: VersionLifecycleState,
    /// Its content, canonical.
    composition: CanonicalComposition,
    /// Whether a draft stands over it as a later version.
    later_draft: bool,
}

impl Read {
    /// Refuses the resource `resource_type/id` of a draft that does not go out
    /// as that type ([`draft`]).
    fn goes_out(&self, resource_type: &str, id: &FhirResourceId) -> Result<(), Refused> {
        if draft::goes_out(resource_type, self.state) {
            return Ok(());
        }
        Err(draft::unfinished(&format!(
            "{resource_type}/{}",
            id.as_str()
        )))
    }
}

/// Where the identity map places one bound resource: the program that maps
/// it, and the EHR and versioned composition that hold it.
struct Placed {
    /// The loaded program of the binding's context.
    program: Loaded,
    /// The EHR the composition is in.
    ehr_id: EhrId,
    /// The versioned composition that holds the resource.
    container: HierObjectId,
}

impl Placed {
    /// Returns where `binding` places the resource `id`.
    fn of(
        facade: &Facade,
        binding: &CompositionBinding,
        id: &FhirResourceId,
    ) -> Result<Self, Refusal> {
        Ok(Self {
            program: program_of(facade, binding)?,
            ehr_id: binding.ehr(id).map_err(|error| stored_identifier(&error))?,
            container: binding
                .container(id)
                .map_err(|error| stored_identifier(&error))?,
        })
    }

    /// Returns the version of the placed composition a read gives, read
    /// against the template `binding` names.
    async fn fetch(
        &self,
        facade: &Facade,
        client: &CdrClient,
        binding: &CompositionBinding,
    ) -> Result<Read, Refusal> {
        let (held, later_draft) = given(client, &self.ehr_id, &self.container).await?;
        Ok(Read {
            later_draft,
            ..self.read(facade, held, binding)?
        })
    }

    /// Returns `held` read against the template `binding` names.
    fn read(
        &self,
        facade: &Facade,
        held: Stored,
        binding: &CompositionBinding,
    ) -> Result<Read, Refusal> {
        Ok(Read {
            composition: canonical(
                facade,
                &self.ehr_id,
                &held.composition,
                &binding.template_id,
            )?,
            version: held.uid,
            audit: held.audit,
            state: held.state,
            later_draft: false,
        })
    }

    /// Renders the resource `bound` names from `read`, a version of the
    /// placed composition, as a read answers it.
    ///
    /// A draft answers a resource only as a type that has a word for it
    /// ([`draft`]); any other is a `404` that says why.
    async fn render(
        &self,
        facade: &Facade,
        client: &CdrClient,
        read: &Read,
        bound: (&str, &FhirResourceId, &CompositionBinding),
    ) -> Result<render::Rendered, Refusal> {
        let (resource_type, id, binding) = bound;
        read.goes_out(resource_type, id)?;
        let version = &read.version;
        let entry = entry_named(&self.program, &read.composition, binding, id)?;
        let told_apart = !entry.is_admitted() || entry.uncarried().is_some();
        let place = if told_apart && entry.standing().is_some() {
            let held = Held {
                ehr_id: &self.ehr_id,
                version,
                composition: &read.composition,
            };
            Some(report_of(facade, client, held, &entry).await?)
        } else {
            None
        };
        if let Some(ref place) = place
            && !entry.is_admitted()
        {
            let named = format!("{resource_type}/{}", id.as_str());
            return Err(of_another_result(&named, place).into());
        }
        let order = orders::standing_of(
            facade,
            client,
            self.program.program(),
            (&self.ehr_id, version),
            &read.composition,
            &entry,
        )
        .await;
        let composition = entry.view(&read.composition);
        let source = render::composition_url(client.base_url(), &self.ehr_id, version)?;
        let subject = render::subject_of(facade, &self.ehr_id).await?;
        let mut rendered = render_bound(
            facade,
            &self.program,
            &composition,
            bound,
            render::Origin::new(facade, id, version, &source, subject.as_ref())
                .ordered(&order)
                .of_draft(is_draft(read.state)),
        )
        .await
        .or_else(|refused| {
            not_given(
                refused,
                (resource_type, id),
                (version, &*composition),
                &entry,
            )
        })?;
        if let Some(uncarried) = entry.uncarried() {
            let place = place.map(|place| read_in(&BTreeSet::from([place])));
            subset::mark_beside(&mut rendered.body, uncarried, place);
        }
        if read.later_draft {
            subset::mark_later_draft(&mut rendered.body);
        }
        Ok(rendered)
    }
}

/// Returns the `200` of a read of `rendered`, version `version`, last
/// modified at `modified`, with its losses logged.
fn answer(
    rendered: &render::Rendered,
    version: &ObjectVersionId,
    modified: Option<String>,
) -> axum::response::Response {
    render::log_outcome(rendered);
    reply::resource(
        StatusCode::OK,
        &rendered.body,
        &answer_headers(version, modified),
    )
}

/// Returns the answer to a read of `named` that was `refused`, in the words a
/// search has for it when its `entry` of the version `read` holds several values.
fn not_given<T>(
    refused: Refused,
    (resource_type, id): (&str, &FhirResourceId),
    read: (&ObjectVersionId, &CanonicalComposition),
    entry: &Entry,
) -> Result<T, Refused> {
    let named = (resource_type, std::slice::from_ref(id));
    Err(NotGiven::of(refused, named, read, entry)?.refusal())
}

/// Renders the resource `bound` names in `composition`, narrowed to the entry
/// its binding names: the entry's own resource, or the one its parent's
/// outbound run creates.
///
/// A created resource is answered by running the parent's mapping again with
/// the parent as the origin and picking the created resource of the id asked
/// for (no specification governs this: our own design).
pub(crate) async fn render_bound(
    facade: &Facade,
    program: &Loaded,
    composition: &CanonicalComposition,
    bound: (&str, &FhirResourceId, &CompositionBinding),
    origin: render::Origin<'_>,
) -> Result<render::Rendered, Refused> {
    let (resource_type, internal, binding) = bound;
    let Some(ref created) = binding.created else {
        return render::render(
            program.program(),
            program.index(),
            composition,
            origin,
            &facade.translator().session(),
        )
        .await;
    };
    let parent = created
        .parent()
        .map_err(|error| refusal::stored_identifier(&error))?;
    if facade
        .store()
        .binding_of(&created.parent_type, &parent)
        .await
        .map_err(|error| refusal::store_refusal(&error))?
        .is_none()
    {
        return Err(Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the identity map binds {resource_type}/{internal} to {}/{parent}, which it does not bind",
                created.parent_type
            )),
        ));
    }
    render::render_created(
        program.program(),
        program.index(),
        composition,
        render::Origin {
            id: &parent,
            ..origin
        },
        (resource_type, internal),
        &facade.translator().session(),
    )
    .await
}

/// Returns the internal id and the binding of `target`, a read's first
/// steps: the request guard, the check `typed` makes of the type, and the
/// identity lookup, which answers `404` for a resource the map does not bind.
async fn bound(
    facade: &Facade,
    (headers, uri): (&HeaderMap, &Uri),
    (resource_type, id): (&str, &str),
    typed: fn(&Facade, &str) -> Result<(), Refusal>,
) -> Result<(FhirResourceId, CompositionBinding), Refusal> {
    crate::facade::handlers::guard(headers, uri, Body::Absent)?;
    typed(facade, resource_type)?;
    let internal = internal_id(id)?;
    let binding = binding(facade, resource_type, &internal)
        .await?
        .ok_or_else(|| unknown(resource_type, id))?;
    Ok((internal, binding))
}

/// Reads the version tree id `vid` of `resource_type/id`; a `[vid]` that is
/// no version tree id names no version, so it is `404`.
///
/// # Errors
///
/// The `404` of a `[vid]` that does not parse.
pub(crate) fn version_tree(
    resource_type: &str,
    id: &str,
    vid: &str,
) -> Result<VersionTreeId, Refusal> {
    VersionTreeId::new(vid).map_err(|error| {
        reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(format!(
                "{resource_type}/{id} has no version {vid}: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })
}

/// Reads one request body as a resource of `resource_type`.
pub(crate) fn parse(body: &[u8], resource_type: &str) -> Result<Inbound, Refusal> {
    Inbound::read(body, resource_type).map_err(|error| {
        let (status, code, location) = match &error {
            crate::facade::request::RequestError::Structure { location, .. } => (
                StatusCode::BAD_REQUEST,
                IssueType::Structure,
                Some(location.clone()),
            ),
            crate::facade::request::RequestError::NotJson { .. }
            | crate::facade::request::RequestError::NotAnObject => {
                (StatusCode::BAD_REQUEST, IssueType::Structure, None)
            }
            _ => (StatusCode::BAD_REQUEST, IssueType::Invalid, None),
        };
        let mut issue = Issue::error(code).diagnosing(ferrohealth_server::run::chain(&error));
        if let Some(path) = location {
            issue = issue.at(path);
        }
        reply::refusal(status, issue)
    })
}

/// Returns the logical id `id` names, or the `404` a malformed one answers.
///
/// An id outside the R4 grammar can name no resource this server holds
/// (<https://hl7.org/fhir/R4/resource.html>), so it reads as unknown rather
/// than as a malformed request.
pub(crate) fn internal_id(id: &str) -> Result<FhirResourceId, Refusal> {
    FhirResourceId::new(id).map_err(|error| {
        reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(ferrohealth_server::run::chain(&error)),
        )
    })
}

/// Returns what the identity map holds for one logical id.
pub(crate) async fn binding(
    facade: &Facade,
    resource_type: &str,
    id: &FhirResourceId,
) -> Result<Option<CompositionBinding>, Refusal> {
    facade
        .store()
        .binding_of(resource_type, id)
        .await
        .map_err(|error| write::store_refusal(&error))
}

/// Returns the program the identity map recorded for one binding.
pub(crate) fn program_of(facade: &Facade, binding: &CompositionBinding) -> Result<Loaded, Refusal> {
    let programs = facade.programs();
    let loaded = programs
        .by_context(&binding.context)
        .cloned()
        .ok_or_else(|| {
            reply::refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(format!(
                    "the identity map names the context {}, which this deployment did not load",
                    binding.context
                )),
            )
        })?;
    programs.ready(&loaded)?;
    Ok(loaded)
}

/// Returns the one entry of `composition` that `binding` names, whose resource
/// is answered.
///
/// A version that no longer holds the entry holds no such resource, so it is
/// `404`, and so is an entry about somebody else than the patient or one the
/// condition of its context does not admit (no specification governs the entry
/// identity: our own design). A laboratory result that belongs to another one is
/// returned and not admitted, and [`Placed::render`] refuses it by its report.
fn entry_named(
    program: &Loaded,
    composition: &CanonicalComposition,
    binding: &CompositionBinding,
    id: &FhirResourceId,
) -> Result<Entry, Refusal> {
    let entry = engine::entry::entry_named(
        program.program(),
        program.index(),
        composition,
        &binding.entry_path,
    )
    .map_err(|error| Refusal::from(Refused::from(error)))?
    .ok_or_else(|| {
        reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(format!(
                "{}/{} names an entry the composition version does not hold under this id; search for the resource again",
                binding.resource_type,
                id.as_str()
            )),
        )
    })?;
    if !entry.is_about_patient() {
        let named = format!("{}/{}", binding.resource_type, id.as_str());
        return Err(about_another(&named).into());
    }
    if !entry.is_admitted() && entry.standing().is_none() {
        let named = format!("{}/{}", binding.resource_type, id.as_str());
        return Err(not_admitted(&named).into());
    }
    Ok(entry)
}

/// Reads the revision history of the composition container `container`.
///
/// A `404` is the CDR not holding the container
/// (`ehr-codegen.openapi.yaml`, `versioned_composition_revision_history`).
async fn history(
    client: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
) -> Result<RevisionHistory, Refusal> {
    let answered = client
        .revision_history(ehr_id, container)
        .await
        .map_err(|error| write::refuse(&status::of_client_error(&error)))?;
    match answered.outcome {
        VersionedCompositionRevisionHistoryOutcome::Ok { body, .. } => Ok(body),
        VersionedCompositionRevisionHistoryOutcome::NotFound { body } => {
            Err(write::refuse(&status::Answer::new(
                status::NOT_FOUND,
                crate::cdr::error::diagnostics(StatusCode::NOT_FOUND, &body),
            )))
        }
    }
}

/// Returns the `Last-Modified` value of one version: its commit time as an
/// HTTP-date (<https://hl7.org/fhir/R4/http.html#read>).
///
/// The time is the one of the version's commit audit (openEHR RM Common IM,
/// `VERSION.commit_audit`). A commit time with no UTC offset names no instant,
/// so the answer carries no `Last-Modified`; one that is no ISO 8601 date-time
/// at all is a CDR defect and answers `502`.
fn last_modified(read: &Read) -> Result<Option<String>, Refusal> {
    let committed = match &read.audit {
        AuditDetails::AuditDetails(audit) => &audit.time_committed.value,
        AuditDetails::Attestation(attestation) => &attestation.time_committed.value,
    };
    if let Ok(instant) = committed.parse::<jiff::Timestamp>() {
        return jiff::fmt::rfc2822::DateTimePrinter::new()
            .timestamp_to_rfc9110_string(&instant)
            .map(Some)
            .map_err(|error| bad_commit_time(&read.version, committed, &error));
    }
    // NOTE: a parse failure IS the answer here: ISO 8601 lets a date-time omit
    // its offset (openEHR RM Data Types IM, `DV_DATE_TIME`), and a local time
    // names no instant an HTTP-date can carry.
    committed
        .parse::<jiff::civil::DateTime>()
        .map(|_local| None)
        .map_err(|error| bad_commit_time(&read.version, committed, &error))
}

/// Returns the `502` a commit time that is no ISO 8601 date-time answers.
fn bad_commit_time(version: &ObjectVersionId, committed: &str, error: &jiff::Error) -> Refusal {
    reply::refusal(
        StatusCode::BAD_GATEWAY,
        Issue::error(IssueType::Exception).diagnosing(format!(
            "the CDR records version {} as committed at `{committed}`, which is no date-time: {error}",
            version.value()
        )),
    )
}

/// Returns the headers a read or vread answers: the `ETag` of `version`, and
/// `Last-Modified` when the commit time names an instant.
fn answer_headers(version: &ObjectVersionId, modified: Option<String>) -> Vec<reply::Header> {
    let mut headers = vec![reply::Header::entity_tag(version.version_tree_id().value())];
    headers.extend(modified.map(|value| reply::Header::last_modified(&value)));
    headers
}

/// Returns the `404` a `[vid]` the revision history does not list answers.
fn unknown_version(resource_type: &str, id: &str, vid: &str) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound)
            .diagnosing(format!("{resource_type}/{id} has no version {vid}")),
    )
}
/// Returns the `404` an id the map does not know answers.
fn unknown(resource_type: &str, id: &str) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound)
            .diagnosing(format!("no mapping knows {resource_type}/{id}")),
    )
}

/// Returns the refusal a malformed stored identifier renders as.
pub(crate) fn stored_identifier(error: &impl std::fmt::Display) -> Refusal {
    reply::refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(format!(
            "the identity map holds an openEHR identifier this version cannot read: {error}"
        )),
    )
}
