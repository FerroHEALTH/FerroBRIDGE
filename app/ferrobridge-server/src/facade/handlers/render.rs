// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Turning a stored composition into the resource the facade answers with.
//!
//! The engine maps the composition back to FHIR, and this module adds the
//! facts the engine has no way to know: the logical id the identity map
//! holds, the `meta.versionId` the CDR's version tree names, the
//! `meta.source` that points at the composition version the content came
//! from, and the subject the identity map binds to the composition's EHR when
//! the mapping wrote none (no specification governs the identity: our own
//! design). Every resource the run creates beside it is bound under an id of
//! its own, and [`render_created`] answers one of them. The answer is then
//! checked against the required elements of the element table, so no
//! interaction answers an invalid instance.

use crate::cdr::ids::EhrId;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::SkipReason;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::engine::traverse::occurrence::split_into;
use fhirconnect::resolve::program::Program;
use fhirconnect::tree::json_kind;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use url::Url;

use crate::facade::Facade;
use crate::facade::engine;
use crate::facade::handlers::alert;
use crate::facade::handlers::complete;
use crate::facade::handlers::disputed;
use crate::facade::handlers::narrative;
use crate::facade::handlers::not_given;
use crate::facade::handlers::subset;
use crate::facade::handlers::unshown;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::status;
use crate::hl7v2::correction::sentence;
use crate::identity::FhirResourceId;
use crate::identity::created::CreatedIdentities;
use crate::identity::record::CompositionBinding;
use crate::identity::store::Store;
use crate::terminology::{Direction, Session};
use ferrohealth_usage_report::window::Window;

/// What one rendered resource carries beside its body.
#[derive(Debug, Clone)]
pub(crate) struct Rendered {
    /// The resource, ready for the wire.
    pub(crate) body: Object,
    /// The losses the run declared, as issues a caller may report.
    pub(crate) warnings: Vec<Warning>,
    /// The element paths the facade filled from the identity binding.
    pub(crate) filled: Vec<&'static str>,
}

/// Returns the subject the identity map binds to `ehr_id`, as the reference
/// a rendered resource names it by, when the map knows one.
///
/// # Errors
///
/// The refusal an identity-store failure renders as.
pub(crate) async fn subject_of(facade: &Facade, ehr_id: &EhrId) -> Result<Option<Value>, Refused> {
    let person = facade
        .store()
        .person_of(ehr_id)
        .await
        .map_err(|error| crate::facade::ingest::refusal::store_refusal(&error))?;
    let Some(person) = person else {
        return Ok(None);
    };
    let literal = crate::facade::patients::reference_of(
        &facade.settings().subject,
        facade.store(),
        &facade.programs(),
        &person,
    )
    .await?;
    Ok(Some(complete::reference_to(&person, literal)))
}

/// Where one rendered resource comes from: the composition version, the
/// logical id the map holds, and the subject the map binds to its EHR.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Origin<'a> {
    /// The logical id the identity map holds for the entry's own resource.
    pub(crate) id: &'a FhirResourceId,
    /// The composition version the content came from.
    pub(crate) version: &'a ObjectVersionId,
    /// The ITS-REST URL of that version.
    pub(crate) source: &'a Url,
    /// The subject reference [`subject_of`] answered, when the map knows one.
    pub(crate) subject: Option<&'a Value>,
    /// The identity map every resource the run creates is bound in.
    pub(crate) store: &'a dyn Store,
    /// The usage report's window an engine refusal of the run is counted in.
    pub(crate) usage: &'a Window,
    /// The traffic record the run's resource is counted in, mapped or refused.
    /// `None` when the render answers a write, which counted its record.
    pub(crate) traffic: Option<&'a crate::traffic::Traffic>,
    /// The demographics endpoint every party reference resolves through.
    pub(crate) demographics: &'a dyn Demographics,
    /// The binding of the entry when the run only counts its resources, so
    /// it records no identity; `None` records every created resource.
    pub(crate) standing: Option<&'a CompositionBinding>,
    /// What became of the order the entry is; nothing is known of it unless
    /// `Origin::ordered` says so.
    pub(crate) order: &'a Standing,
    /// Whether the version is a draft, so no resource of it is called
    /// finished.
    pub(crate) draft: bool,
    /// Whether a resource says that the record holds more than it carries.
    pub(crate) marked: bool,
}

/// The standing of an entry whose record nobody asked.
const UNASKED: &Standing = &Standing {
    own: false,
    later: Vec::new(),
};

impl<'a> Origin<'a> {
    /// Returns this origin for a resource that is sent and not read, which carries
    /// no mark of what the record holds beside it.
    ///
    /// R4 has the tag keep an incomplete resource from being written over a
    /// complete one (<https://hl7.org/fhir/R4/http.html#summary>), so a strict
    /// endpoint refuses a `PUT` that carries it and keeps the older value.
    #[must_use]
    pub(crate) const fn unmarked(mut self) -> Self {
        self.marked = false;
        self
    }

    /// Returns the origin of the content of version `version`, ITS-REST URL
    /// `source`, bound to `id`, with the facade's identity map, usage window
    /// and demographics endpoint.
    #[must_use]
    pub(crate) fn new(
        facade: &'a Facade,
        id: &'a FhirResourceId,
        version: &'a ObjectVersionId,
        source: &'a Url,
        subject: Option<&'a Value>,
    ) -> Self {
        Self {
            id,
            version,
            source,
            subject,
            store: facade.store(),
            usage: facade.usage(),
            traffic: Some(facade.traffic()),
            demographics: facade.demographics(),
            standing: None,
            order: UNASKED,
            draft: false,
            marked: true,
        }
    }

    /// Returns this origin for an entry of which `order` is known.
    #[must_use]
    pub(crate) const fn ordered(mut self, order: &'a Standing) -> Self {
        self.order = order;
        self
    }

    /// Returns this origin for a version that is a draft when `draft` says
    /// so ([`crate::facade::draft`]).
    #[must_use]
    pub(crate) const fn of_draft(mut self, draft: bool) -> Self {
        self.draft = draft;
        self
    }

    /// Returns this origin for a run that only counts its resources: the
    /// entry stands bound by `binding`, and nothing is recorded.
    #[must_use]
    pub(crate) const fn counting(mut self, binding: &'a CompositionBinding) -> Self {
        self.standing = Some(binding);
        self
    }

    /// Returns this origin for the representation a write answers with: the
    /// write counted its record in the traffic record, so the render does not.
    #[must_use]
    pub(crate) const fn answering_write(mut self) -> Self {
        self.traffic = None;
        self
    }
}

/// Returns the resource `composition` maps to, decorated with its identity
/// and checked against the required elements R4 gives its type.
///
/// Every resource the run creates beside it is bound in the identity map
/// under an id of its own and stays out of the body: the reference the
/// mapping wrote names it as `<Type>/<id>`, which a read answers
/// ([`render_created`]). A contained resource "does not have an independent
/// existence apart from the resource that contains it"
/// (<https://hl7.org/fhir/R4/references.html#contained>), so none is
/// contained.
///
/// # Errors
///
/// The `404` of an entry that gives several resources, each under an id of its
/// own, the engine's refusal, and the `500` of [`complete::refusal`] naming
/// every required element neither the mapping nor the binding supplies.
pub(crate) async fn render(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: Origin<'_>,
    session: &Session<'_>,
) -> Result<Rendered, Refused> {
    let resource_type = program.resource().as_str();
    let (value, _created, warnings) =
        produce(program, index, composition, &origin, session).await?;
    let body = resource_object(value, resource_type)?;
    if part_id(program, index, composition, &body)?.is_some() {
        return Err(Refused::new(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(format!(
                "{resource_type}/{} names an entry of the record that holds several resources, such \
                 as the medicines of one order, and each has an id of its own; search for them",
                origin.id
            )),
        ));
    }
    decorate(
        body,
        resource_type,
        origin.id,
        &origin,
        Some(program.profile().url().as_str()),
        warnings,
    )
}

/// Whether the entry `composition` is narrowed to gives several resources, such
/// as the medicines of one order.
///
/// # Errors
///
/// The refusal of a template that cannot answer for the entry.
pub(crate) fn gives_several(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<bool, Refused> {
    split_into(program, index, composition)
        .map(|count| count > 1)
        .map_err(|error| Refused::of_answer(&status::of_outbound_refusal(&error)))
}

/// Returns the id the run gave `body`, the entry's own resource, when the entry
/// `composition` is narrowed to gives several, and `None` when it gives one.
///
/// The engine names each part of an entry by what it holds
/// ([`fhirconnect::engine::seam::identity::IdentityRequest::with_part`]), so an
/// id never comes to mean another part. The entry's own id then names none of
/// them (no specification governs this: our own design).
fn part_id(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    body: &Object,
) -> Result<Option<FhirResourceId>, Refused> {
    let several = gives_several(program, index, composition)?;
    body.get("id")
        .and_then(Value::as_str)
        .filter(|_| several)
        .map(|id| created_id(id, program.resource().as_str()))
        .transpose()
}

/// Returns the resource of type `resource_type` and id `id` the outbound run
/// over `composition` creates, decorated as [`render`] decorates the entry's
/// own resource.
///
/// A part of an entry claims the profile of the context, as the entry's own
/// resource does. Any other created resource claims none, because the context
/// maps the parent's (no specification governs this: our own design).
///
/// # Errors
///
/// A `404` when the run no longer creates that resource, the engine's
/// refusal, and the `500` of [`complete::refusal`].
pub(crate) async fn render_created(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: Origin<'_>,
    target: (&str, &FhirResourceId),
    session: &Session<'_>,
) -> Result<Rendered, Refused> {
    let (resource_type, id) = target;
    let (value, created, warnings) = produce(program, index, composition, &origin, session).await?;
    let own = resource_object(value, program.resource().as_str())?;
    let several = part_id(program, index, composition, &own)?.is_some();
    let first = several.then_some(Value::Object(own));
    let found = first.into_iter().chain(created).find(|resource| {
        resource.get("resourceType").and_then(Value::as_str) == Some(resource_type)
            && resource.get("id").and_then(Value::as_str) == Some(id.as_str())
    });
    let Some(Value::Object(body)) = found else {
        return Err(Refused::new(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(format!(
                "{resource_type}/{id} names a resource the composition version no longer gives: it was \
                 changed or removed, or an earlier release gave it another id; a search answers \
                 the resources of now"
            )),
        ));
    };
    let profile = (several && resource_type == program.resource().as_str())
        .then(|| program.profile().url().as_str());
    decorate(body, resource_type, id, &origin, profile, warnings)
}

/// What one outbound run answers a search with.
pub(crate) struct Units {
    /// Every resource of the program's own type, the entry's own first.
    pub(crate) own: Vec<(FhirResourceId, Rendered)>,
    /// Every resource of another type the run creates, with its type, which
    /// an `_include` may add.
    pub(crate) others: Vec<(String, FhirResourceId, Rendered)>,
}

/// Returns every resource of the program's own type the outbound run over
/// `composition` answers: the entry's own resource first, then each one the
/// run creates beside it (a further `hierarchy.split` occurrence), in the
/// order the run creates them, each decorated as [`render`] decorates the
/// entry's own; and beside them every created resource of another type.
///
/// A search lists all of the own type, because each is a resource of the
/// searched type this server serves (no specification governs how a created
/// resource is reached from a row: our own design). The declared losses of
/// the run travel with the entry's own resource alone.
///
/// # Errors
///
/// The engine's refusal, the `500` of a created resource whose id is outside
/// the R4 grammar, and the `500` of [`complete::refusal`].
pub(crate) async fn render_units(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: Origin<'_>,
    session: &Session<'_>,
) -> Result<Units, Refused> {
    let resource_type = program.resource().as_str();
    let (own, created) = produce_own(program, index, composition, &origin, session).await?;
    let mut units = Units {
        own: vec![own],
        others: Vec::new(),
    };
    for resource in created {
        let Value::Object(body) = resource else {
            continue;
        };
        let Some(created_type) = body
            .get("resourceType")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        let text = body.get("id").and_then(Value::as_str).unwrap_or_default();
        let id = created_id(text, &created_type)?;
        let profile = (created_type == resource_type).then(|| program.profile().url().as_str());
        let rendered = decorate(body, &created_type, &id, &origin, profile, Vec::new())?;
        if created_type == resource_type {
            units.own.push((id, rendered));
        } else {
            units.others.push((created_type, id, rendered));
        }
    }
    Ok(units)
}

/// Runs the outbound mapping of `composition` and returns its own resource,
/// decorated with its identity and profile, with the id it answers under, and
/// the resources it created.
///
/// Of an entry that gives several resources that is the first, under the id made
/// of what it holds. A write answers with it, since what is committed is never
/// answered as not found.
///
/// # Errors
///
/// The refusals of [`render`], less its `404`.
pub(crate) async fn produce_own(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: &Origin<'_>,
    session: &Session<'_>,
) -> Result<((FhirResourceId, Rendered), Vec<Value>), Refused> {
    let resource_type = program.resource().as_str();
    let (value, created, warnings) = produce(program, index, composition, origin, session).await?;
    let body = resource_object(value, resource_type)?;
    let id = part_id(program, index, composition, &body)?.unwrap_or_else(|| origin.id.clone());
    let own = decorate(
        body,
        resource_type,
        &id,
        origin,
        Some(program.profile().url().as_str()),
        warnings,
    )?;
    Ok(((id, own), created))
}

/// Reads the id of a resource the run created as a `kind`, a `500` when it
/// is outside the R4 grammar.
fn created_id(text: &str, kind: &str) -> Result<FhirResourceId, Refused> {
    FhirResourceId::new(text).map_err(|error| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "a {kind} the mapping created carries an id outside the R4 grammar: {error}"
            )),
        )
    })
}

/// Returns the resource `composition` maps to and every resource the
/// outbound run creates beside it, of any type, in the order the run creates
/// them, each decorated as [`render`] and [`render_created`] decorate them:
/// the parts of a `Composition/$document` answer ([`crate::facade::document`]).
///
/// # Errors
///
/// The engine's refusal, the `500` of a created resource whose id is outside
/// the R4 grammar, and the `500` of [`complete::refusal`].
pub(crate) async fn render_document(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: Origin<'_>,
    session: &Session<'_>,
) -> Result<(Rendered, Vec<Rendered>), Refused> {
    let ((_id, own), created) = produce_own(program, index, composition, &origin, session).await?;
    let mut parts = Vec::with_capacity(created.len());
    for resource in created {
        let Value::Object(body) = resource else {
            continue;
        };
        let kind = body
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let text = body.get("id").and_then(Value::as_str).unwrap_or_default();
        let id = created_id(text, &kind)?;
        let profile =
            (kind == program.resource().as_str()).then(|| program.profile().url().as_str());
        parts.push(decorate(body, &kind, &id, &origin, profile, Vec::new())?);
    }
    Ok((own, parts))
}

/// Runs the outbound mapping, binding every resource it creates under the
/// entry's own resource.
///
/// The `conceptmap` codes are resolved by probe runs that bind nothing
/// ([`DerivedIdentity`]), so only the one final run writes to the identity
/// map. A counting run ([`Origin::counting`]) writes to it not at all.
async fn produce(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    origin: &Origin<'_>,
    session: &Session<'_>,
) -> Result<(Value, Vec<Value>, Vec<Warning>), Refused> {
    let resolved = session
        .resolve(Direction::ToFhir, |terminology| {
            engine::outbound(
                program,
                index,
                composition,
                (&DerivedIdentity, origin.order),
                terminology,
                origin.demographics,
            )
        })
        .await;
    let resource_type = program.resource().as_str();
    let identities = match origin.standing {
        Some(binding) => {
            CreatedIdentities::standing(origin.store, resource_type, origin.id, binding.clone())
        }
        None => CreatedIdentities::new(origin.store, resource_type, origin.id)
            .await
            .map_err(|error| created_refusal(&error))?,
    };
    let produced = engine::outbound(
        program,
        index,
        composition,
        (&identities, origin.order),
        &resolved,
        origin.demographics,
    )
    .map_err(|error| {
        crate::usage_report::record_mapping_failure(origin.usage);
        not_given::marked(
            Refused::of_answer(&status::of_outbound_refusal(&error)),
            &error,
        )
    });
    if origin.standing.is_none()
        && let Some(traffic) = origin.traffic
    {
        traffic.record_run(program.context().as_str(), produced.is_ok());
    }
    let produced = produced?;
    if origin.standing.is_none() {
        identities
            .persist()
            .await
            .map_err(|error| created_refusal(&error))?;
    }
    let warnings = produced.warnings().to_vec();
    let (mut value, mut created) = produced.into_parts();
    if let Value::Object(body) = &mut value {
        narrative::fill(body, composition, &warnings);
    }
    let sentences = sentence::shown_in(composition.value());
    for resource in std::iter::once(&mut value).chain(&mut created) {
        if let Value::Object(body) = resource {
            unshown::fill(body, (index, composition), &warnings);
            disputed::note(body, &sentences);
            alert::settle(body, composition, &jiff::Timestamp::now());
        }
    }
    // NOTE: no specification governs this: our own design; a counting run answers no body.
    if origin.standing.is_none() {
        for resource in std::iter::once(&mut value).chain(&mut created) {
            if let Value::Object(body) = resource {
                complete::address(session, body, resource_type).await?;
            }
        }
    }
    Ok((value, created, warnings))
}

/// Returns the `500` a created resource whose identity cannot be recorded
/// answers.
fn created_refusal(error: &crate::identity::created::CreatedError) -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(format!(
            "a resource the mapping created has no identity: {error}"
        )),
    )
}

/// Writes the identity of one rendered resource onto `body` and checks it
/// against the required elements R4 gives `resource_type`.
fn decorate(
    mut body: Object,
    resource_type: &str,
    id: &FhirResourceId,
    origin: &Origin<'_>,
    profile: Option<&str>,
    warnings: Vec<Warning>,
) -> Result<Rendered, Refused> {
    let filled: Vec<&'static str> =
        complete::fill_subject(&mut body, resource_type, origin.subject)
            .into_iter()
            .collect();
    body.insert(String::from("id"), Value::String(String::from(id.as_str())));
    let mut meta = body
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    meta.insert(
        String::from("versionId"),
        Value::String(String::from(origin.version.version_tree_id().value())),
    );
    // NOTE: `Meta.source` is "a uri that identifies the source system"
    // (<https://hl7.org/fhir/R4/resource.html#Meta>), so the openEHR version
    // uid travels as the ITS-REST URL of that exact version.
    meta.insert(
        String::from("source"),
        Value::String(origin.source.to_string()),
    );
    if let Some(profile) = profile {
        meta.insert(
            String::from("profile"),
            Value::Array(vec![Value::String(String::from(profile))]),
        );
    }
    body.insert(String::from("meta"), Value::Object(meta));
    subset::quote(&mut body, resource_type);
    subset::tell_left(&mut body, resource_type, &warnings);
    if origin.marked {
        subset::mark(&mut body, &warnings);
    }
    if origin.draft {
        crate::facade::draft::mark(&mut body, resource_type);
    }
    let absent = complete::absent_required(&body, resource_type);
    if !absent.is_empty() {
        tracing::error!(
            resource_type,
            absent = absent.join(", "),
            "the rendered resource lacks elements R4 requires"
        );
        return Err(complete::refusal(resource_type, &absent));
    }
    Ok(Rendered {
        body,
        warnings,
        filled,
    })
}

/// Returns the resource object an outbound run produced.
///
/// The value is mapped clinical content, so a refusal names only its shape:
/// the resource type the program maps and the JSON kind the engine produced.
/// The status is the table's [`status::INTERNAL`] row, because the engine is
/// the bridge's own.
fn resource_object(value: Value, resource_type: &str) -> Result<Object, Refused> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(Refused::of_answer(&status::Answer::new(
            status::INTERNAL,
            format!(
                "the engine produced {} where a {resource_type} resource object belongs",
                json_kind(&other)
            ),
        ))),
    }
}
/// Records what the facade filled on one rendered resource and the declared
/// set of losses its outbound run took.
///
/// A fill is counted with the element paths it wrote. A warning is a loss the
/// specification itself declares, never a swallowed failure, and is logged as
/// its [`loss_kind`] and its location, never its display text, which can
/// hold a reference literal. Neither line holds clinical content.
pub(crate) fn log_outcome(rendered: &Rendered) {
    if !rendered.filled.is_empty() {
        tracing::info!(
            filled = rendered.filled.len(),
            elements = rendered.filled.join(", "),
            "the facade filled required elements from the identity binding"
        );
    }
    if rendered.warnings.is_empty() {
        return;
    }
    tracing::debug!(
        declared = rendered.warnings.len(),
        losses = rendered
            .warnings
            .iter()
            .map(located)
            .collect::<Vec<String>>()
            .join("; "),
        "the outbound mapping declared losses"
    );
}

/// Returns the value-free label of one declared loss.
///
/// The label names the variant of [`Loss`], and of [`SkipReason`] for a
/// skipped mapping, and carries none of the strings either holds. No
/// specification governs the labels: our own design.
pub(crate) const fn loss_kind(loss: &Loss) -> &'static str {
    match *loss {
        Loss::Skipped { ref reason, .. } => match *reason {
            SkipReason::Unidirectional => "skipped-unidirectional",
            SkipReason::PreprocessorGate { .. } => "skipped-preprocessor-gate",
            SkipReason::UnresolvedReference { .. } => "skipped-unresolved-reference",
            SkipReason::EmptyReference => "skipped-empty-reference",
            SkipReason::NoPlace => "skipped-no-place",
            SkipReason::UnmappedLink { .. } => "skipped-unmapped-link",
            SkipReason::LinkedResource { .. } => "skipped-linked-resource",
            SkipReason::TermMappingMatch { .. } => "skipped-term-mapping-match",
            SkipReason::TermMappingUncarried { .. } => "skipped-term-mapping-uncarried",
            SkipReason::DefiningCodeUncarried { .. } => "skipped-defining-code-uncarried",
            SkipReason::Untranslated { .. } => "skipped-untranslated",
            SkipReason::EhrStatusSubject => "skipped-ehr-status-subject",
            SkipReason::EventFunctionUncarried { .. } => "skipped-event-function-uncarried",
            SkipReason::NullReasonUncarried => "skipped-null-reason-uncarried",
        },
        Loss::Defaulted { .. } => "defaulted",
        Loss::LastOfMany { .. } => "last-of-many",
        Loss::OneWayFallback { .. } => "one-way-fallback",
        Loss::UnmappedOccurrences { .. } => "unmapped-occurrences",
        Loss::InapplicableOccurrences { .. } => "inapplicable-occurrences",
        Loss::Absent { .. } => "absent",
        Loss::Uncovered { .. } => "uncovered",
        Loss::AnotherSubject { .. } => "another-subject",
        Loss::Unread { .. } => "unread",
        Loss::Beside { .. } => "beside",
        Loss::NotStored => "not-stored",
        Loss::EarlierTemplate { .. } => "earlier-template",
        Loss::Unlinked(_) => "unlinked-entry",
        Loss::Contradicted => "contradicted-status",
        Loss::Corrected => "corrected",
        Loss::PartyParts { .. } => "party-parts",
        Loss::InWords => "in-words",
        Loss::StatedInWords { .. } => "stated-in-words",
        Loss::OtherWords => "other-words",
        Loss::StillOrdered => "still-ordered",
        Loss::InComment => "in-comment",
        Loss::FurtherAuthor => "further-author",
        Loss::Replaced { .. } => "replaced",
        Loss::LeftOut { .. } => "left-out",
        Loss::LeftBehind { .. } => "left-behind",
        Loss::OfAnother { .. } => "of-another",
        Loss::Unseen { .. } => "unseen",
        Loss::StillHeld { .. } => "still-held",
        Loss::ChangedResult { is_sent: true } => "observer-of-before",
        Loss::ChangedResult { is_sent: false } => "without-observer",
        Loss::DayKept => "day-kept",
        Loss::QuoteChanged { .. } => "quote-changed",
        Loss::DisplayWarned { .. } => "display-warned",
    }
}

/// Returns one warning as its kind and the paths of its location, for the
/// loss log.
fn located(warning: &Warning) -> String {
    let location = warning.location();
    format!(
        "{} fhir={} openehr={}",
        loss_kind(warning.loss()),
        location.fhir().unwrap_or("-"),
        location.openehr().unwrap_or("-")
    )
}

/// Returns the ITS-REST URL of one composition version, below `base` whether
/// or not it ends with a `/`.
pub(crate) fn composition_url(
    base: &Url,
    ehr_id: &EhrId,
    version: &ObjectVersionId,
) -> Result<Url, Refused> {
    let mut url = base.clone();
    url.path_segments_mut()
        .map_err(|()| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(
                    "the composition URL could not be built: the configured CDR base takes no path",
                ),
            )
        })?
        .pop_if_empty()
        .extend(["ehr", ehr_id.as_str(), "composition", version.value()]);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::{Rendered, composition_url, log_outcome, resource_object};
    use crate::cdr::ids::EhrId;
    use fhir_types::codec::Value;
    use fhirconnect::engine::outcome::Location;
    use fhirconnect::engine::outcome::Loss;
    use fhirconnect::engine::outcome::SkipReason;
    use fhirconnect::engine::outcome::Warning;
    use http::StatusCode;
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    /// A synthetic value no refusal may carry onto the wire.
    const MARKER: &str = "ferrobridge-synthetic-clinical-marker";

    #[tokio::test]
    async fn an_output_that_is_no_object_is_refused_by_its_shape_alone() {
        let produced = Value::Array(vec![Value::String(String::from(MARKER))]);
        let refusal =
            resource_object(produced, "Condition").expect_err("an array is no resource object");
        let response = crate::facade::reply::Refusal::from(refusal).into_response();
        assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, response.status());
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("the refusal body reads");
        let text = String::from_utf8(bytes.to_vec()).expect("the body is UTF-8");
        assert!(
            text.contains("the engine produced an array where a Condition resource object belongs"),
            "{text}"
        );
        assert!(
            !text.contains(MARKER),
            "the produced value reached the wire: {text}"
        );
    }

    #[test]
    fn the_loss_log_carries_kinds_and_locations_and_no_reference_literal() {
        let warnings = vec![
            Warning::new(
                Loss::Skipped {
                    mapping: String::from("asserter"),
                    reason: SkipReason::UnresolvedReference {
                        reference: String::from("Patient/123"),
                    },
                },
                Location::default()
                    .with_fhir("Condition.asserter")
                    .with_openehr("/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]"),
            ),
            Warning::new(
                Loss::Skipped {
                    mapping: String::from("recorder"),
                    reason: SkipReason::UnresolvedReference {
                        reference: String::from("Practitioner/Synthetic-Marker"),
                    },
                },
                Location::default().with_fhir("Condition.recorder"),
            ),
        ];
        let rendered = Rendered {
            body: fhir_types::codec::Object::default(),
            warnings,
            filled: Vec::new(),
        };
        let logs = Capture::default();
        let subscriber = {
            use tracing_subscriber::layer::SubscriberExt as _;
            tracing_subscriber::registry()
                .with(tracing_subscriber::EnvFilter::new("debug"))
                .with(ferrohealth_telemetry::console::layer(
                    ferrohealth_telemetry::section::Rendering::Json,
                    false,
                    logs.clone(),
                ))
        };
        tracing::subscriber::with_default(subscriber, || log_outcome(&rendered));
        let text = logs.text();
        assert!(
            text.contains("declared losses"),
            "the loss line is written: {text}"
        );
        assert!(
            text.contains("skipped-unresolved-reference fhir=Condition.asserter"),
            "{text}"
        );
        assert!(
            text.contains("skipped-unresolved-reference fhir=Condition.recorder"),
            "{text}"
        );
        assert!(
            !text.contains("Patient/123"),
            "a reference literal reached the log: {text}"
        );
        assert!(
            !text.contains("Synthetic-Marker"),
            "a display name reached the log: {text}"
        );
    }

    /// A `tracing` writer that keeps every line in memory.
    #[derive(Debug, Clone, Default)]
    struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl Capture {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().expect("the capture lock holds")).into_owned()
        }
    }

    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("the capture lock holds")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_object_output_passes_through() {
        let Value::Object(object) = Value::from_serde_json(serde_json::json!({
            "resourceType": "Condition"
        })) else {
            panic!("the literal is an object");
        };
        let passed = resource_object(Value::Object(object.clone()), "Condition")
            .expect("an object is the resource");
        assert_eq!(object, passed);
    }

    #[test]
    fn the_source_url_names_the_ehr_and_the_exact_version() {
        let base: url::Url = "http://cdr.invalid/openehr/v1/"
            .parse()
            .expect("a legal base URL");
        let ehr = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11").expect("a legal ehr_id");
        let version = ObjectVersionId::new("8849182c-82ad-4088-a07f-48ead4180515::ferroehr::2")
            .expect("a legal version id");
        let slashless: url::Url = "http://cdr.invalid/openehr/v1"
            .parse()
            .expect("a legal base");
        for base in [base, slashless] {
            let built = composition_url(&base, &ehr, &version).expect("the URL builds");
            assert_eq!(
                "http://cdr.invalid/openehr/v1/ehr/bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11/composition/8849182c-82ad-4088-a07f-48ead4180515::ferroehr::2",
                built.as_str()
            );
        }
    }
}
