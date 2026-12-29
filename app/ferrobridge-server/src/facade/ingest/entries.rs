// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mapping of every entry of a Bundle, before anything reaches the CDR.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::resolve::select::SelectError;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::part;
use crate::facade::patients::Named;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;
use crate::facade::request::RequestError;
use crate::identity::person::Person;
use crate::identity::subject::Subject;
use crate::identity::subject::SubjectLink;
use ferrohealth_server::run::chain;

use super::Cause;
use super::Consumed;
use super::Ingest;
use super::Mapped;
use super::Mapping;
use super::Partition;
use super::Pending;
use super::Provenance;
use super::Refused;
use super::SkipReason;
use super::Skipped;
use super::UnmappedEntries;
use super::binding::Engined;
use super::linked::InBundle;
use super::linked::bundle_link;

/// Returns the subject a Bundle-local reference of `inbound` names: the
/// Patient entry it references, by that entry's identifier in the first
/// accepted domain.
///
/// A reference whose value is another entry's `fullUrl` resolves to that
/// entry (R4 `Bundle.entry.fullUrl`; <https://hl7.org/fhir/R4/bundle.html#references>),
/// so a `urn:uuid` a message Bundle allocates per message never becomes a
/// person key of its own. `None` when `inbound` names its subject by
/// identifier or the reference names no entry of the Bundle; the reference
/// is then read as [`Inbound::subject`] reads it.
fn local_subject(
    inbound: &Inbound,
    locals: &BTreeMap<&str, &Value>,
    link: &SubjectLink,
) -> Option<Result<Subject, RequestError>> {
    let document = inbound.document();
    let reference = document
        .get("subject")
        .or_else(|| document.get("patient"))?;
    if reference.get("identifier").is_some() {
        return None;
    }
    let target = locals.get(reference.get("reference")?.as_str()?)?;
    Some(
        link.patient(target)
            .map_err(|source| RequestError::Link { source }),
    )
}

/// One entry's `fullUrl`, its resource and what mapping it produced.
type EntryResult<'e> = (String, Option<&'e Value>, Result<Mapping, Issue>);

/// Returns, for each literal reference to a resource that a mapped entry holds with its own,
/// the `fullUrl` of the first entry that does.
///
/// An entry that says there is no such thing, such as a statement about a `Device` that says
/// "no known devices", is refused as a whole ([`super::meaning::all_kept`]), so what it refers
/// to is named by that refusal and by no other one.
fn consumers_of(results: &[EntryResult<'_>]) -> BTreeMap<String, String> {
    let mut consumers = BTreeMap::new();
    for (_, _, result) in results {
        if let Ok(Mapping::Mapped(one, _)) = result {
            let mut taken = one.consumed.clone();
            if one.missing.iter().any(Missing::is_excluded) {
                references_of(one.inbound.document(), &mut taken);
            }
            for literal in taken {
                consumers
                    .entry(literal)
                    .or_insert_with(|| one.full_url.clone());
            }
        }
    }
    consumers
}

/// Adds each literal reference of `value` to `found`.
fn references_of(value: &Value, found: &mut Vec<String>) {
    if let Some(literal) = value.get("reference").and_then(Value::as_str) {
        found.push(literal.to_owned());
    }
    match value {
        Value::Object(members) => members
            .iter()
            .for_each(|(_, member)| references_of(member, found)),
        Value::Array(items) => items.iter().for_each(|item| references_of(item, found)),
        _ => {}
    }
}

/// Returns each literal reference that names the entry at `full_url`.
fn names_of(full_url: &str, resource: Option<&Value>) -> impl Iterator<Item = String> + use<> {
    let part = |name: &str| resource.and_then(|resource| resource.get(name)?.as_str());
    let typed = part("resourceType")
        .zip(part("id"))
        .map(|(kind, id)| format!("{kind}/{id}"));
    std::iter::once(full_url.to_owned()).chain(typed)
}

/// Returns the `fullUrl` of the entry that consumed the entry at `full_url`,
/// another than itself.
///
/// A literal reference names an entry by its `fullUrl`, or by its
/// `<Type>/<id>` when it carries an id
/// (<https://hl7.org/fhir/R4/bundle.html#references>), as the Bundle
/// reference source resolves it.
fn consumer<'c>(
    consumers: &'c BTreeMap<String, String>,
    full_url: &str,
    resource: &Value,
) -> Option<&'c str> {
    names_of(full_url, Some(resource))
        .find_map(|key| consumers.get(&key))
        .filter(|by| by.as_str() != full_url)
        .map(String::as_str)
}

/// Returns the refusal of a Bundle no entry of which mapped, naming every
/// entry that was skipped and why.
pub(super) fn nothing_mapped<P>(partition: &Partition<P>) -> Refused {
    let mut issues = vec![
        Issue::error(IssueType::Required)
            .diagnosing("the Bundle carries no entry this server maps"),
    ];
    for slot in &partition.pending {
        if let Pending::Skipped(skipped) = slot {
            let why = match skipped.reason {
                SkipReason::NoProgramForType => {
                    format!("no loaded mapping answers for {}", skipped.resource_type)
                }
                SkipReason::NoProgramForProfiles { ref profiles } => format!(
                    "no loaded mapping for {} claims one of the profiles [{}]",
                    skipped.resource_type,
                    profiles.join(", ")
                ),
                SkipReason::ReadOnly => format!(
                    "the mapping for {} derives it from the record and writes nothing into openEHR",
                    skipped.resource_type
                ),
                SkipReason::StoredApart | SkipReason::LeftOutBefore | SkipReason::DiffersBefore => {
                    format!(
                        "an earlier delivery was stored without this {}",
                        skipped.resource_type
                    )
                }
            };
            issues.push(
                Issue::error(IssueType::NotSupported)
                    .diagnosing(why)
                    .at(skipped.full_url.clone()),
            );
        }
    }
    Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues).with_cause(Cause::NothingMapped)
}

/// What one subject resolves to.
#[derive(Clone)]
pub(super) struct Resolved<P> {
    /// The person.
    pub(super) person: P,
    /// The patient number the composition is recorded under, when it is.
    pub(super) number: Option<ihe_iti::pixm::identifier::SourceIdentifier>,
}

/// How the subject of an entry is resolved: a delivery asks for its
/// pseudonym, a trial only for what is known.
#[async_trait::async_trait]
pub(super) trait Resolve: Send + Sync {
    /// What one subject resolves to.
    type Person: Clone + PartialEq + Send + Sync;

    /// Resolves `subject` for `ingest`.
    async fn resolve(
        &self,
        ingest: &Ingest<'_>,
        subject: Subject,
    ) -> Result<Resolved<Self::Person>, Refused>;
}

/// The resolution of a delivery, whose question may make the pseudonym.
pub(super) struct Minted;

#[async_trait::async_trait]
impl Resolve for Minted {
    type Person = Person;

    async fn resolve(
        &self,
        ingest: &Ingest<'_>,
        subject: Subject,
    ) -> Result<Resolved<Person>, Refused> {
        let Named { person, number } = ingest.person_of(subject).await?;
        Ok(Resolved { person, number })
    }
}

impl Ingest<'_> {
    /// Maps every entry, collecting the refusals rather than stopping at the
    /// first.
    ///
    /// Every entry is mapped first, and an entry another entry's mapping
    /// consumed through a `slotContext` is then passed over as a root
    /// ([`Consumed`]), whatever its own mapping did. `subjects` resolves the
    /// subject of each mapped entry.
    pub(super) async fn map_entries<R: Resolve>(
        &self,
        entries: &[Value],
        unmapped: UnmappedEntries,
        provenance: &Provenance,
        subjects: &R,
    ) -> Partition<R::Person> {
        let mut partition = Partition::default();
        let locals: BTreeMap<&str, &Value> = entries
            .iter()
            .filter_map(|entry| Some((entry.get("fullUrl")?.as_str()?, entry.get("resource")?)))
            .collect();
        let mut results = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            if self.matched.contains(&index) {
                continue;
            }
            // NOTE: R4 http.html §3.1.0.11.2, a POST entry's id "is ignored", and a PUT
            // entry names the facade's own id in `request.url`, so no FHIR entry keys a source.
            let created = *provenance == Provenance::EachResource;
            let full_url = entry
                .get("fullUrl")
                .and_then(Value::as_str)
                .map_or_else(|| format!("Bundle.entry[{index}]"), str::to_owned);
            let resource = entry.get("resource");
            let result = match resource {
                Some(resource) => {
                    self.map_one(resource, (&full_url, index, created), &locals, provenance)
                        .await
                }
                None => Err(Issue::error(IssueType::Required)
                    .diagnosing("the entry carries no resource")
                    .at(full_url.clone())),
            };
            results.push((full_url, resource, result));
        }
        let consumers = consumers_of(&results);
        let sent: BTreeSet<String> = results
            .iter()
            .flat_map(|(full_url, resource, _)| names_of(full_url, *resource))
            .collect();
        for (_, _, result) in &mut results {
            if let Ok(Mapping::Mapped(one, _)) = result {
                // What the Bundle does not carry is read elsewhere and stays there, so nothing
                // of it is lost.
                one.through
                    .retain(|(literal, _)| *literal != one.full_url && sent.contains(literal));
                one.losses.extend(super::meaning::left_out(&one.through));
            }
        }
        let mut known = BTreeMap::new();
        for (full_url, resource, result) in results {
            if let Some(by) =
                resource.and_then(|resource| consumer(&consumers, &full_url, resource))
            {
                partition.pending.push(Pending::Consumed(Consumed {
                    resource_type: resource
                        .and_then(|resource| resource.get("resourceType"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    by: by.to_owned(),
                    full_url,
                }));
                continue;
            }
            match result {
                Ok(Mapping::Mapped(mut one, subject)) => {
                    let resolved = self.memoized(subjects, &mut known, subject).await;
                    let Resolved { person, number } = match resolved {
                        Ok(resolved) => resolved,
                        Err(refused) => {
                            partition.refused.get_or_insert(refused);
                            continue;
                        }
                    };
                    one.number = number;
                    match partition.subject {
                        None => partition.subject = Some(person),
                        Some(ref held) if held == &person => {}
                        Some(_) => {
                            partition.failures.push(
                                Issue::error(IssueType::Processing)
                                    .diagnosing(
                                        "the Bundle references more than one subject, and one Bundle maps to one composition",
                                    )
                                    .at(one.full_url.clone()),
                            );
                        }
                    }
                    partition
                        .pending
                        .push(Pending::Mapped(partition.mapped.len()));
                    partition.mapped.push(*one);
                }
                Ok(Mapping::Unmapped(skipped, issue)) => match unmapped {
                    UnmappedEntries::Refuse => partition.failures.push(issue),
                    UnmappedEntries::SkipAndCount => {
                        partition.pending.push(Pending::Skipped(skipped));
                    }
                },
                Ok(Mapping::Held(refused)) => {
                    partition.refused.get_or_insert(refused);
                }
                Err(issue) => partition.failures.push(issue),
            }
        }
        partition
    }

    /// Returns the person `subject` is, asking the identity source once per
    /// identifier of one Bundle.
    async fn memoized<R: Resolve>(
        &self,
        subjects: &R,
        known: &mut BTreeMap<(String, String), Resolved<R::Person>>,
        subject: Subject,
    ) -> Result<Resolved<R::Person>, Refused> {
        use secrecy::ExposeSecret;

        let Subject::Identified(ref source) = subject else {
            return subjects.resolve(self, subject).await;
        };
        let key = (
            source.system().to_owned(),
            source.value().expose_secret().to_owned(),
        );
        if let Some(resolved) = known.get(&key) {
            return Ok(resolved.clone());
        }
        let resolved = subjects.resolve(self, subject).await?;
        known.insert(key, resolved.clone());
        Ok(resolved)
    }

    /// Returns the program that maps `inbound`, the entry `full_url`, or what
    /// becomes of an entry no program takes.
    ///
    /// # Errors
    ///
    /// Returns the [`Issue`] of a resource whose profiles name no one program.
    fn program_for(
        &self,
        inbound: &Inbound,
        full_url: &str,
    ) -> Result<Result<&Loaded, Mapping>, Issue> {
        if !self.programs.supports(inbound.resource_type()) {
            return Ok(Err(untaken(
                (full_url, inbound),
                SkipReason::NoProgramForType,
                Issue::error(IssueType::NotSupported)
                    .diagnosing(format!(
                        "no loaded mapping answers for {}",
                        inbound.resource_type()
                    ))
                    .at(String::from(full_url)),
            )));
        }
        let program = match self.programs.select(inbound.profiles(), None) {
            Ok(program) => program,
            Err(error) => {
                let issue = Issue::error(IssueType::NotSupported)
                    .diagnosing(error.to_string())
                    .at(String::from(full_url));
                return match error {
                    SelectError::NoMatch { .. } => Ok(Err(untaken(
                        (full_url, inbound),
                        SkipReason::NoProgramForProfiles {
                            profiles: inbound.profiles().to_vec(),
                        },
                        issue,
                    ))),
                    _ => Err(issue),
                };
            }
        };
        if let Err(refused) = self.programs.ready(program) {
            return Ok(Err(Mapping::Held(refused)));
        }
        if let Some(issue) = super::selection::only_reads(program) {
            return Ok(Err(untaken(
                (full_url, inbound),
                SkipReason::ReadOnly,
                issue.at(String::from(full_url)),
            )));
        }
        Ok(Ok(program))
    }

    /// Maps one Bundle entry, naming it by its `fullUrl` on refusal.
    ///
    /// `locals` holds every entry of the Bundle by its `fullUrl`, so a
    /// subject reference to another entry is read through that entry
    /// ([`local_subject`]).
    async fn map_one(
        &self,
        resource: &Value,
        (full_url, position, created): (&str, usize, bool),
        locals: &BTreeMap<&str, &Value>,
        provenance: &Provenance,
    ) -> Result<Mapping, Issue> {
        let inbound = Inbound::of(resource.clone(), "").map_err(|error| {
            Issue::error(IssueType::Structure)
                .diagnosing(chain(&error))
                .at(String::from(full_url))
        })?;
        let inbound = if created { inbound.created() } else { inbound }
            .with_original_content(self.original_contents.get(&position).cloned())
            .attributed(self.attributions.get(full_url).cloned());
        let program = match self.program_for(&inbound, full_url)? {
            Ok(program) => program,
            Err(not_mapped) => return Ok(not_mapped),
        };
        if !self.updates.contains_key(&position)
            && let Some(issue) = part::refused(program)
        {
            return Err(issue.at(String::from(full_url)));
        }
        let link = &self.settings.subject;
        let subject = match local_subject(&inbound, locals, link) {
            Some(local) => local.map_err(|error| chain(&error)),
            None => inbound.subject(link).map_err(|error| chain(&error)),
        }
        .map_err(|text| {
            Issue::error(IssueType::Required)
                .diagnosing(text)
                .at(String::from(full_url))
        })?;
        let writes = self.writes_at(program, position, provenance).await;
        let (program, part, order) = match writes {
            Ok(writes) => writes,
            Err(refused) => return Ok(Mapping::Held(refused)),
        };
        let Engined {
            composition,
            instant,
            consumed,
            subject: offered,
            losses,
            arrived,
            reached,
            missing,
            through,
        } = self
            .run_linking(
                &program,
                &inbound,
                provenance,
                (Some(&InBundle), part.as_ref(), &order),
            )
            .await
            .map_err(|error| entry_refusal(&error, full_url))?;
        let rm = composition_of(&composition).map_err(|issue| issue.at(String::from(full_url)))?;
        Ok(Mapping::Mapped(
            Box::new(Mapped {
                full_url: String::from(full_url),
                position,
                template_id: String::from(composition.template_id()),
                inbound,
                program,
                built: composition,
                composition: Box::new(rm),
                instant,
                consumed,
                number: None,
                offered,
                losses,
                arrived,
                reached,
                nodes: Vec::new(),
                corrects: false,
                compared: None,
                missing,
                through,
                part: part.is_some(),
            }),
            subject,
        ))
    }
}

/// Returns the entry `inbound` at `full_url` as one no mapping takes into openEHR,
/// for `reason`, with the `issue` that refuses it.
fn untaken((full_url, inbound): (&str, &Inbound), reason: SkipReason, issue: Issue) -> Mapping {
    Mapping::Unmapped(
        Skipped {
            full_url: String::from(full_url),
            resource_type: String::from(inbound.resource_type()),
            reason,
        },
        issue,
    )
}

/// Returns `built` as the strict reader reads it, or the issue that says why it
/// is no composition.
fn composition_of(built: &CanonicalComposition) -> Result<Composition, Issue> {
    let text = serde_json::to_string(built.value()).map_err(|error| {
        Issue::error(IssueType::Exception).diagnosing(format!(
            "the built composition could not be written: {error}"
        ))
    })?;
    openehr_its::json::from_canonical_json::<Composition>(&text).map_err(|error| {
        Issue::error(IssueType::Processing).diagnosing(format!(
            "the built composition is no valid openEHR COMPOSITION: {error}"
        ))
    })
}

impl Ingest<'_> {
    /// Maps the resource of `entry` again through `rooted`, the entry's
    /// program taken at the root its standing entry sits under, so an update
    /// in a Bundle keeps the entry under its root.
    ///
    /// FHIRconnect v1.0.0 is silent on a start archetype carried at several
    /// template nodes: no specification governs this, our own design.
    ///
    /// # Errors
    ///
    /// Returns the [`Refused`] of the engine's refusal, on the
    /// [`crate::facade::status::UPSTREAM`] row when the run failed upstream
    /// and as a `422` otherwise, as a Bundle entry the engine refuses answers.
    pub(super) async fn rebuild(
        &self,
        entry: &mut Mapped,
        rooted: Loaded,
        provenance: &Provenance,
        order: &Standing,
    ) -> Result<(), Refused> {
        let Engined {
            composition,
            instant,
            consumed,
            subject,
            losses,
            arrived,
            reached,
            missing,
            through,
        } = self
            .run_linking(
                &rooted,
                &entry.inbound,
                provenance,
                (Some(&InBundle), None, order),
            )
            .await
            .map_err(|error| {
                let issue = entry_refusal(&error, &entry.full_url);
                let upstream = crate::facade::status::UPSTREAM;
                let status = if issue.code() == upstream.issue() {
                    upstream.status()
                } else {
                    StatusCode::UNPROCESSABLE_ENTITY
                };
                Refused::of(status, vec![issue])
            })?;
        entry.program = rooted;
        entry.built = composition;
        entry.instant = instant;
        entry.consumed = consumed;
        entry.offered = subject;
        entry.losses = losses;
        entry.arrived = arrived;
        entry.missing = missing;
        entry.through = through;
        entry.reached = reached;
        let nodes = std::mem::take(&mut entry.nodes);
        super::nodes::stamp(entry, nodes, &self.attributions)
    }
}

/// Returns the issue that refuses a Bundle whose entry at `full_url` the
/// engine refused with `error`, located at that entry and at each resource it names on the
/// way to the one that was refused.
///
/// A run refused because a referenced resource could not be fetched, or
/// because the terminology server failed, failed upstream and takes the
/// [`crate::facade::status::UPSTREAM`] row's issue type; a `link` naming a
/// resource, which a Bundle cannot commit ([`InBundle`]), is `not-supported`;
/// any other refusal is the mapping's own `processing` (no specification
/// governs the choice: our own design).
fn entry_refusal(error: &EngineError, full_url: &str) -> Issue {
    let code = if crate::facade::references::unfetched(error).is_some()
        || crate::terminology::failed_upstream(error)
    {
        crate::facade::status::UPSTREAM.issue()
    } else if bundle_link(error) {
        IssueType::NotSupported
    } else {
        IssueType::Processing
    };
    let issue = Issue::error(code)
        .diagnosing(chain(error))
        .because(error.without_value())
        .at(String::from(full_url));
    let entered = error.referenced().into_iter();
    entered.fold(issue, Issue::at)
}
