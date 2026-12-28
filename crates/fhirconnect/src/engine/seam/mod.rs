// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a run asks of its caller.
//!
//! A run asks for the functions a `mappingCode` names, the resources a
//! reference points at, the identity of a resource the run creates, the
//! terminology server a `conceptmap` translates through, and the demographics
//! endpoint a party reference resolves through.
//!
//! The engine makes no call of its own. Going into openEHR, a `reference`
//! mapping maps the referenced resource, which "should" be fetched when it is
//! not in the Bundle, and "if not possible, the engine proceeds with the
//! mapping" (`docs/specs/fhirconnect/modules/ROOT/pages/engine/references.adoc`),
//! so the fetch is a seam and a reference it cannot resolve is a declared
//! skip. Coming out of openEHR, `reference` and `hierarchy.split` create
//! resources, and no specification says which id a created resource takes, so
//! that is a seam too; the default derives it from the request. No
//! specification governs the shape of either seam: our own design.

use core::error::Error;
use core::fmt;

use fhir_types::codec::Value;

use crate::engine::bundle::Entry;
use crate::engine::bundle::absolute;
use crate::engine::bundle::resolve;
use crate::engine::demographics::Demographics;
use crate::engine::demographics::NoDemographics;
use crate::engine::linked::LinkedCompositions;
use crate::engine::terminology::NoTerminology;
use crate::engine::terminology::Terminology;
use crate::engine::traverse::functions::MappingFunctions;
use crate::engine::traverse::functions::NoMappingFunctions;
use crate::resolve::program::binding::ResourceType;

pub mod identity;

use identity::{DerivedIdentity, IdentitySink, ResourceIdentity};

/// Where the resource a FHIR reference points at comes from.
pub trait ReferenceSource: fmt::Debug + Send + Sync {
    /// Returns the resource `reference` points at, `None` when the source
    /// holds none.
    ///
    /// # Errors
    ///
    /// Returns [`ReferenceError`] when the source could not answer, which is
    /// a failure and never an absence.
    fn fetch(
        &self,
        reference: &str,
        expected: &ResourceType,
    ) -> Result<Option<Value>, ReferenceError>;

    /// Returns where `reference` points: its address once it is resolved, and
    /// the resource when that travels with the request itself.
    ///
    /// A resource this source gets from a server is none of the request, and
    /// neither is one it does not hold.
    ///
    /// # Errors
    ///
    /// Returns [`ReferenceError`] when the request holds several resources the
    /// reference names.
    fn whereabouts(&self, reference: &str) -> Result<Whereabouts, ReferenceError>;
}

/// Where a reference points ([`ReferenceSource::whereabouts`]).
#[derive(Clone, PartialEq)]
pub struct Whereabouts {
    /// The resolved address, `None` for a resource of the request that states none.
    address: Option<String>,
    /// The resource, when the request holds it.
    member: Option<Value>,
}

impl fmt::Debug for Whereabouts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Whereabouts")
            .field("addressed", &self.address.is_some())
            .field("member", &self.member.is_some())
            .finish()
    }
}

impl Whereabouts {
    /// Returns the whereabouts of a resource outside the request, at `address`.
    #[must_use]
    pub fn outside(address: impl Into<String>) -> Self {
        Self {
            address: Some(address.into()),
            member: None,
        }
    }

    /// Returns the whereabouts of `resource`, which the request holds at
    /// `full_url`.
    #[must_use]
    pub const fn within(full_url: Option<String>, resource: Value) -> Self {
        Self {
            address: full_url,
            member: Some(resource),
        }
    }

    /// Returns the resolved address.
    #[must_use]
    pub fn address(&self) -> Option<&str> {
        self.address.as_deref()
    }

    /// Returns the resource of the request, consuming the whereabouts.
    #[must_use]
    pub fn into_member(self) -> Option<Value> {
        self.member
    }
}

/// The source of a run that was given none: it refuses every reference.
///
/// FHIRconnect lets an engine proceed without a resource it attempted to get
/// and could not (`engine/references.adoc`). A run nobody gave a source
/// attempted nothing, so a mapping that reads through a reference refuses
/// there, and content is never left out for a caller's omission (no
/// specification governs this: our own design).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoReferenceSource;

impl ReferenceSource for NoReferenceSource {
    fn fetch(
        &self,
        reference: &str,
        _expected: &ResourceType,
    ) -> Result<Option<Value>, ReferenceError> {
        Err(ReferenceError::Fetch {
            reference: String::from(reference),
            source: Box::new(NoSource),
        })
    }

    fn whereabouts(&self, reference: &str) -> Result<Whereabouts, ReferenceError> {
        Ok(Whereabouts::outside(reference))
    }
}

/// The source of a caller that holds every resource it can get already: it
/// answers each further reference as absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoReferences;

impl ReferenceSource for NoReferences {
    fn fetch(
        &self,
        _reference: &str,
        _expected: &ResourceType,
    ) -> Result<Option<Value>, ReferenceError> {
        Ok(None)
    }

    fn whereabouts(&self, reference: &str) -> Result<Whereabouts, ReferenceError> {
        Ok(Whereabouts::outside(reference))
    }
}

/// The entries of one Bundle, looked up before a further source.
///
/// A reference names an entry by the R4 rules for resolving a reference
/// inside a Bundle (<https://hl7.org/fhir/R4/bundle.html#references>,
/// §2.36.4.1), the same resolver the `$toopenehr` subject check runs: an
/// absolute reference matches a `fullUrl`, a relative `<type>/<id>` is read
/// against the service base of the referrer's server `fullUrl`, and a
/// version-specific reference matches the entry's `meta.versionId`.
#[derive(Debug)]
pub struct BundleReferences<'source> {
    entries: Vec<Entry>,
    referrer: Option<String>,
    further: &'source dyn ReferenceSource,
}

impl<'source> BundleReferences<'source> {
    /// Creates a source over the entries of one Bundle, each with its
    /// `fullUrl` when it carries one, asking `further` for what the Bundle
    /// does not hold.
    #[must_use]
    pub fn new(
        entries: Vec<(Option<String>, Value)>,
        further: &'source dyn ReferenceSource,
    ) -> Self {
        Self {
            entries,
            referrer: None,
            further,
        }
    }

    /// Returns this source with the `fullUrl` of the entry whose references
    /// it resolves, which a relative reference is read against.
    #[must_use]
    pub fn with_referrer(mut self, full_url: impl Into<String>) -> Self {
        self.referrer = Some(full_url.into());
        self
    }

    /// Returns the one entry `reference` names and its place in the Bundle,
    /// `None` when it names none or several.
    #[must_use]
    pub fn entry(&self, reference: &str) -> Option<(usize, &Value)> {
        let found = resolve(&self.entries, self.referrer.as_deref(), reference);
        let [only] = *found.as_slice() else {
            return None;
        };
        self.entries.get(only).map(|(_, resource)| (only, resource))
    }
}

impl ReferenceSource for BundleReferences<'_> {
    fn fetch(
        &self,
        reference: &str,
        expected: &ResourceType,
    ) -> Result<Option<Value>, ReferenceError> {
        let found = resolve(&self.entries, self.referrer.as_deref(), reference);
        match *found.as_slice() {
            [] if ["urn:uuid:", "urn:oid:"]
                .iter()
                .any(|scheme| reference.starts_with(scheme)) =>
            {
                Err(ReferenceError::Fetch {
                    reference: String::from(reference),
                    source: Box::new(NoEntry),
                })
            }
            [] => self.further.fetch(reference, expected),
            [only] => Ok(self.entries.get(only).map(|(_, resource)| resource.clone())),
            ref several => Err(ReferenceError::Ambiguous {
                reference: String::from(reference),
                count: several.len(),
            }),
        }
    }

    fn whereabouts(&self, reference: &str) -> Result<Whereabouts, ReferenceError> {
        let referrer = self.referrer.as_deref();
        match *resolve(&self.entries, referrer, reference).as_slice() {
            [] => self
                .further
                .whereabouts(&absolute(referrer, reference).unwrap_or_else(|| reference.into())),
            [only] => Ok(match self.entries.get(only) {
                Some((full_url, resource)) => {
                    Whereabouts::within(full_url.clone(), resource.clone())
                }
                None => Whereabouts::outside(reference),
            }),
            ref several => Err(ReferenceError::Ambiguous {
                reference: String::from(reference),
                count: several.len(),
            }),
        }
    }
}

/// The run was given no source of referenced resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the run was given no source of referenced resources")]
pub struct NoSource;

/// The reference names an entry by a URN, and the Bundle holds no such entry.
///
/// A `urn:uuid` or a `urn:oid` is no address to get a resource from, so it
/// names an entry of the same Bundle (<https://hl7.org/fhir/R4/bundle.html#references>).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the bundle does not hold the entry it names")]
pub struct NoEntry;

/// Why a reference or an identity could not be answered.
#[derive(Debug, thiserror::Error)]
pub enum ReferenceError {
    /// The source failed while fetching the reference.
    #[error("the resource {reference} could not be fetched")]
    Fetch {
        /// The reference the source was asked for.
        reference: String,
        /// The failure the source reported.
        #[source]
        source: Box<dyn Error + Send + Sync>,
    },
    /// The reference points at a resource of another type.
    #[error("{reference} resolves to a {found}, and the mapping reads a {expected}")]
    WrongType {
        /// The reference that was resolved.
        reference: String,
        /// The resource type the mapping names.
        expected: String,
        /// The resource type the source answered with.
        found: String,
    },
    /// The reference names more than one entry of the Bundle.
    ///
    /// Two entries answer one reference when they share a `fullUrl`, which
    /// the R4 Bundle invariant `bdl-7` allows only for different versions of
    /// one resource (<https://hl7.org/fhir/R4/bundle.html>), or, read against
    /// no server `fullUrl`, a `resourceType` and `id`; a reference that names
    /// no version cannot choose between them.
    #[error("{reference} names {count} entries of the bundle")]
    Ambiguous {
        /// The reference that was resolved.
        reference: String,
        /// How many entries it names.
        count: usize,
    },
    /// The caller could not link the composition of the resource a `link`
    /// names.
    #[error("the composition of {reference} could not be linked")]
    Link {
        /// The reference the `link` names.
        reference: String,
        /// Why the caller could not link it.
        #[source]
        source: Box<dyn Error + Send + Sync>,
    },
    /// The sink could not assign an id.
    #[error("no id could be assigned to the {resource_type} the run creates")]
    Identity {
        /// The type of the resource the run creates.
        resource_type: String,
        /// The failure the sink reported.
        #[source]
        source: Box<dyn Error + Send + Sync>,
    },
}

/// Everything a run calls out to, in one place.
///
/// [`Seams::default`] registers no function, resolves no reference, derives
/// every created id with [`DerivedIdentity`], leaves the id of the mapped
/// resource to the operations' own derivation (no [`ResourceIdentity`]) and
/// translates through [`NoTerminology`], so a `conceptmap` fails closed.
///
/// Every seam trait is `Send + Sync`, so the seams of one run are `Send` and
/// an async caller can hold them across an `.await`
/// (<https://doc.rust-lang.org/std/marker/trait.Sync.html>).
#[derive(Debug, Clone, Copy)]
pub struct Seams<'seam> {
    functions: &'seam dyn MappingFunctions,
    references: &'seam dyn ReferenceSource,
    identities: &'seam dyn IdentitySink,
    terminology: &'seam dyn Terminology,
    demographics: &'seam dyn Demographics,
    resources: Option<&'seam dyn ResourceIdentity>,
    linked: Option<&'seam dyn LinkedCompositions>,
}

// NOTE: no specification governs this: our own design, the seams of a run cross
// an `.await` in an async caller, so a seam trait that loses `Sync` fails here.
const _: fn() = || {
    const fn send<T: Send + Sync>() {}
    send::<Seams<'static>>();
};

impl Default for Seams<'_> {
    fn default() -> Self {
        Self {
            functions: &NoMappingFunctions,
            references: &NoReferenceSource,
            identities: &DerivedIdentity,
            terminology: &NoTerminology,
            demographics: &NoDemographics,
            resources: None,
            linked: None,
        }
    }
}

impl<'seam> Seams<'seam> {
    /// Returns these seams with `functions` as the `mappingCode` registry.
    #[must_use]
    pub fn with_functions(mut self, functions: &'seam dyn MappingFunctions) -> Self {
        self.functions = functions;
        self
    }

    /// Returns these seams with `references` as the reference source.
    #[must_use]
    pub fn with_references(mut self, references: &'seam dyn ReferenceSource) -> Self {
        self.references = references;
        self
    }

    /// Returns these seams with `identities` as the identity sink.
    #[must_use]
    pub fn with_identities(mut self, identities: &'seam dyn IdentitySink) -> Self {
        self.identities = identities;
        self
    }

    /// Returns the `mappingCode` registry.
    #[must_use]
    pub fn functions(&self) -> &'seam dyn MappingFunctions {
        self.functions
    }

    /// Returns the reference source.
    #[must_use]
    pub fn references(&self) -> &'seam dyn ReferenceSource {
        self.references
    }

    /// Returns these seams with `terminology` as the server a `conceptmap`
    /// translates through.
    #[must_use]
    pub fn with_terminology(mut self, terminology: &'seam dyn Terminology) -> Self {
        self.terminology = terminology;
        self
    }

    /// Returns the identity sink.
    #[must_use]
    pub fn identities(&self) -> &'seam dyn IdentitySink {
        self.identities
    }

    /// Returns the terminology server.
    #[must_use]
    pub fn terminology(&self) -> &'seam dyn Terminology {
        self.terminology
    }

    /// Returns these seams with `demographics` as the endpoint a party
    /// reference resolves through.
    #[must_use]
    pub fn with_demographics(mut self, demographics: &'seam dyn Demographics) -> Self {
        self.demographics = demographics;
        self
    }

    /// Returns the demographics endpoint.
    #[must_use]
    pub fn demographics(&self) -> &'seam dyn Demographics {
        self.demographics
    }

    /// Returns these seams with `resources` as what assigns the id of the
    /// resource a `$tofhir` run maps.
    #[must_use]
    pub fn with_resource_identity(mut self, resources: &'seam dyn ResourceIdentity) -> Self {
        self.resources = Some(resources);
        self
    }

    /// Returns what assigns the id of the mapped resource, `None` when the
    /// run derives it (`crate::operations::run`).
    #[must_use]
    pub fn resource_identity(&self) -> Option<&'seam dyn ResourceIdentity> {
        self.resources
    }

    /// Returns these seams with `linked` as where the composition each
    /// linked resource was committed as
    /// ([`crate::engine::linked`]).
    #[must_use]
    pub fn with_linked(mut self, linked: &'seam dyn LinkedCompositions) -> Self {
        self.linked = Some(linked);
        self
    }

    /// Returns where linked compositions stand, `None` when the run produces
    /// one composition and refuses a `link` that names a resource.
    #[must_use]
    pub fn linked(&self) -> Option<&'seam dyn LinkedCompositions> {
        self.linked
    }
}

#[cfg(test)]
mod tests {
    use super::BundleReferences;
    use super::NoReferences;
    use super::ReferenceError;
    use super::ReferenceSource;
    use super::identity::DerivedIdentity;
    use super::identity::IdentityRequest;
    use super::identity::IdentitySink;
    use crate::resolve::program::binding::ResourceType;
    use fhir_types::codec::Value;

    #[test]
    fn a_derived_id_is_stable_and_inside_the_id_grammar() {
        let request = IdentityRequest::new("Condition", "Condition", "context")
            .with_occurrence(vec![2])
            .with_unique(vec![String::from("left")]);
        let first = DerivedIdentity
            .identify(&request)
            .expect("a digest is total");
        let second = DerivedIdentity
            .identify(&request)
            .expect("a digest is total");
        assert_eq!(first, second, "the same request derives the same id");
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|character| character.is_ascii_hexdigit()));
    }

    #[test]
    fn two_occurrences_derive_two_ids() {
        let at = |position: u32| {
            DerivedIdentity
                .identify(
                    &IdentityRequest::new("Condition", "Condition", "context")
                        .with_occurrence(vec![position]),
                )
                .expect("a digest is total")
        };
        assert_ne!(at(1), at(2));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_bundle_entry_answers_by_full_url_and_by_type_and_id() {
        let specimen = Value::from_serde_json(serde_json::json!({
            "resourceType": "Specimen",
            "id": "synthetic-specimen-1"
        }));
        let source = BundleReferences::new(
            vec![(Some(String::from("urn:uuid:5e3c")), specimen.clone())],
            &NoReferences,
        );
        let expected = ResourceType::new("Specimen");
        assert_eq!(
            source
                .fetch("urn:uuid:5e3c", &expected)
                .expect("no failure"),
            Some(specimen.clone())
        );
        assert_eq!(
            source
                .fetch("Specimen/synthetic-specimen-1", &expected)
                .expect("no failure"),
            Some(specimen)
        );
        assert_eq!(
            source
                .fetch("Specimen/another", &expected)
                .expect("no failure"),
            None
        );
    }

    /// Returns a synthetic `Specimen` with `id`, at `version` when given.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn specimen(id: &str, version: Option<&str>) -> Value {
        let mut resource = serde_json::json!({ "resourceType": "Specimen", "id": id });
        if let (Some(version), Some(object)) = (version, resource.as_object_mut()) {
            object.insert(
                String::from("meta"),
                serde_json::json!({ "versionId": version }),
            );
        }
        Value::from_serde_json(resource)
    }

    #[test]
    fn a_relative_reference_is_read_against_the_server_base_of_the_referrer() {
        // bundle.html §2.36.4.1: a relative reference is relative to the
        // server base of the referrer's fullUrl.
        let near = specimen("synthetic-specimen-1", None);
        let far = specimen("synthetic-specimen-1", None);
        let source = BundleReferences::new(
            vec![
                (
                    Some(String::from(
                        "http://example.net/fhir/Specimen/synthetic-specimen-1",
                    )),
                    far,
                ),
                (
                    Some(String::from(
                        "http://example.org/fhir/Specimen/synthetic-specimen-1",
                    )),
                    near.clone(),
                ),
            ],
            &NoReferences,
        )
        .with_referrer("http://example.org/fhir/Observation/synthetic-9");
        let expected = ResourceType::new("Specimen");
        assert_eq!(
            source
                .fetch("Specimen/synthetic-specimen-1", &expected)
                .expect("no failure"),
            Some(near)
        );
    }

    #[test]
    fn a_versioned_reference_answers_the_entry_at_that_version() {
        let url = "http://example.org/fhir/Specimen/synthetic-specimen-1";
        let second = specimen("synthetic-specimen-1", Some("2"));
        let source = BundleReferences::new(
            vec![
                (
                    Some(String::from(url)),
                    specimen("synthetic-specimen-1", Some("1")),
                ),
                (Some(String::from(url)), second.clone()),
            ],
            &NoReferences,
        )
        .with_referrer("http://example.org/fhir/Observation/synthetic-9");
        let expected = ResourceType::new("Specimen");
        assert_eq!(
            source
                .fetch("Specimen/synthetic-specimen-1/_history/2", &expected)
                .expect("no failure"),
            Some(second)
        );
        let refused = source
            .fetch(url, &expected)
            .expect_err("two versions answer an unversioned reference");
        assert!(
            matches!(refused, ReferenceError::Ambiguous { count: 2, .. }),
            "the refusal counts the entries: {refused}"
        );
    }
}
