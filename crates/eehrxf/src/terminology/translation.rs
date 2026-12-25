// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The codes of a mapped resource that are in no preferred system,
//! translated through the configured terminology server.
//!
//! [`Translator::translate`] applies to a FHIR resource the rule
//! [`transcode_with`](crate::terminology::transcode::transcode_with)
//! applies to one openEHR text item. Each `CodeableConcept` of the
//! resource none of whose codings is in a preferred system is asked of
//! `ConceptMap/$translate` (<https://hl7.org/fhir/R4/terminology-service.html>)
//! for each original coding into each target system, and every `equivalent`
//! or `equal` match ([`ACCEPTED_EQUIVALENCES`](crate::terminology::ACCEPTED_EQUIVALENCES))
//! is added after the codings the concept carries, which stay as recorded.
//! With no server configured, the resource is left as it is: the codes are
//! transferred as recorded, the interim rule of the eHealth Network
//! Guidelines on Patient Summary, Release 3.4, Art 10(7). A server that
//! refuses or does not answer fails the translation; it is never taken as
//! no translation.
//!
//! A bare `Coding` element holds one code and has no room for a second, so
//! it is left as recorded. The resource's `meta` and the resources it
//! contains are not translated.
//!
//! A code system the record names by a short name, such as an openEHR
//! terminology id, is first asked of the server's registry, and a name it
//! registers for one system becomes that system's address. Any other name stays as
//! recorded and is answered by [`Translator::unregistered`]. No specification
//! governs the lookup: our own design.
//!
//! A translator given [`Binding`]s ([`Translator::with_bindings`]) also asks,
//! for each concept at a bound element that carries no coding in the
//! binding's systems, for a translation into its targets, whether or not the
//! concept is in a preferred system. A document bound for the MyHealth@EU
//! Core profiles ([`MYHEALTH_EU_CORE`]) so carries the source's SNOMED CT
//! diagnosis and the ICD-10 coding the server maps it to, the original
//! and the mapped coding draft `EEHRxF` Art 6(2) keeps side by side; a
//! laboratory report bound for MyHealth@EU Laboratory
//! ([`MYHEALTH_EU_LABORATORY`]) so carries the LOINC code of a result recorded
//! in NPU. A bound concept no translation reaches is an [`Unbound`] outcome.
//!
//! A translator given a language ([`Translator::with_designations`]) gives
//! each coding a translation adds the server's designation in that language,
//! such as the designations of the MyHealth@EU Master Value Sets Catalogue a
//! national contact point asks for.

use std::collections::BTreeMap;

use fhir_types::codec::DecodeError;
use fhir_types::codec::EncodeError;
use fhir_types::codec::Json;
use fhir_types::codec::Object;
use fhir_types::codec::Path;
use fhir_types::codec::Value;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::resource::Resource;

use crate::terminology::Candidate;
use crate::terminology::Terminology;
use crate::terminology::TerminologyError;
use crate::terminology::Translated;
use crate::terminology::Unwalkable;
use crate::terminology::ehn;
use crate::terminology::system;
use crate::terminology::walk;
use crate::terminology::walk::Coded;
use crate::terminology::walk::Step;

/// Why the codes of a resource cannot be translated.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TranslationError {
    /// The resource does not encode as FHIR JSON.
    #[error("the resource does not encode as FHIR JSON")]
    Encode {
        /// Why.
        #[source]
        source: EncodeError,
    },
    /// The resource holds an element the R4 element table does not
    /// describe.
    #[error("{location} is an element the R4 element table does not describe")]
    Unwalkable {
        /// The element path, with indexes.
        location: String,
    },
    /// The resource with its translations added does not decode.
    #[error("the resource with its translations does not decode")]
    Decode {
        /// Why.
        #[source]
        source: DecodeError,
    },
    /// The terminology server gave no answer.
    #[error("the terminology server gave no translation")]
    Terminology(#[from] TerminologyError),
}

/// The R4 extension that carries a translation of a string element.
pub const TRANSLATION: &str = "http://hl7.org/fhir/StructureDefinition/translation";

/// A required binding of a target profile: the element, the value set, the
/// code systems the value set draws on and those a translation is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    /// The R4 element path the binding is on, such as `Condition.code`.
    pub element: &'static str,
    /// The canonical URL of the bound value set.
    pub value_set: &'static str,
    /// Every system URI the value set's members are drawn from: a concept
    /// with a coding in one of them, outside the targets, is asked of
    /// `ValueSet/$validate-code` whether it is a member.
    pub systems: &'static [&'static str],
    /// The systems of [`Binding::systems`] a concept that is no member is
    /// asked a translation into; a coding in one of them meets the binding.
    pub targets: &'static [&'static str],
}

/// The International Classification of Diseases for Oncology, third
/// edition, which MyHealth@EU `eHDSIOncologyDisease` draws on.
const ICD_O_3: &str = "http://terminology.hl7.org/CodeSystem/icd-o-3";

/// The IPS absent and unknown codes, which the MyHealth@EU `WithExceptions`
/// problem, allergen and procedure value sets include.
const ABSENT_UNKNOWN: &str = "http://hl7.org/fhir/uv/ips/CodeSystem/absent-unknown-uv-ips";

/// The EMA SPOR substance identifiers, which MyHealth@EU `eHDSISubstance`
/// draws on.
const SPOR_SUBSTANCE: &str = "https://spor.ema.europa.eu/v2/SubstanceDefinition";

/// The MyHealth@EU Core 1.0.1 required bindings a source's codes may not
/// meet.
///
/// Each names every system its value set draws on, resolved through the
/// Master Value Sets Catalogue 9.1.0 Core depends on, and asks a concept in
/// none of them for its ICD-10 or ATC code. The Vaccination 10.0.0-preview
/// guide adds no binding beyond these on an element the shipped mappings
/// write: the vaccination's `Immunization.vaccineCode` takes SNOMED CT and
/// ATC (`eHDSIVaccine`), and no shipped mapping writes its
/// `Immunization.protocolApplied.targetDisease`. The Hospital Discharge
/// Report 9.2.0 guide adds the procedure binding of
/// [`MYHEALTH_EU_DISCHARGE`].
// NOTE: MyHealth@EU Core 1.0.1 eHDSIProblemWithExceptions draws on ICD-10, Orphacode and ICD-O-3,
// and eHDSIAllergenWithExceptions on SNOMED CT, ATC and SPOR, both beside absent-unknown codes.
pub const MYHEALTH_EU_CORE: [Binding; 2] = [
    Binding {
        element: "Condition.code",
        value_set: "http://fhir.ehdsi.eu/core/ValueSet/eHDSIProblemWithExceptions",
        systems: &[ehn::ICD_10, ehn::ORPHACODE, ICD_O_3, ABSENT_UNKNOWN],
        targets: &[ehn::ICD_10],
    },
    Binding {
        element: "AllergyIntolerance.code",
        value_set: "http://fhir.ehdsi.eu/core/ValueSet/eHDSIAllergenWithExceptions",
        systems: &[ehn::SNOMED_CT, ehn::ATC, SPOR_SUBSTANCE, ABSENT_UNKNOWN],
        targets: &[ehn::ATC],
    },
];

/// The MyHealth@EU Hospital Discharge Report 9.2.0 required bindings a
/// source's codes may not meet: [`MYHEALTH_EU_CORE`], and `Procedure.code`
/// to `eHDSIProcedureWithExceptions`.
///
/// The guide's procedure section entries take Core's
/// `procedure-myhealtheu-core`, which binds `Procedure.code` to a value set
/// of SNOMED CT procedures, the IPS absent and unknown procedures and the
/// exceptional null flavors, so a procedure recorded in a local code system
/// is asked for its SNOMED CT code. The report's `Condition.code` is Core's
/// binding, and its `Condition.bodySite` takes SNOMED CT
/// (`eHDSIBodySiteWithExceptions`), the system the source records.
// NOTE: MyHealth@EU HDR 9.2.0, CI build of 2026-12-04, tarball sha256
// a56f7bba0da6633ff5f96ebf352a98e551579506897726c83ebdb9fda92acf21: composition-hdr-myhealtheu
// points its procedure section entries at Core 1.0.1's procedure-myhealtheu-core.
pub const MYHEALTH_EU_DISCHARGE: [Binding; 3] = [
    MYHEALTH_EU_CORE[0],
    MYHEALTH_EU_CORE[1],
    Binding {
        element: "Procedure.code",
        value_set: "http://fhir.ehdsi.eu/core/ValueSet/eHDSIProcedureWithExceptions",
        systems: &[ehn::SNOMED_CT, ABSENT_UNKNOWN],
        targets: &[ehn::SNOMED_CT],
    },
];

/// The MyHealth@EU Laboratory 9.2.0 required bindings, on elements the shipped
/// mappings write, whose value set takes no system a source records beside it.
///
/// `Observation-resultslab-lab-myhealtheu` binds `Observation.code`, and
/// `ServiceRequest-lab-myhealtheu` binds `ServiceRequest.code`, to
/// `eHDSILabCodeWithExceptions`, whose members are LOINC codes (MyHealth@EU
/// Core 1.0.1 over the Master Value Sets Catalogue 9.1.0 the guide depends
/// on), so a result recorded in NPU is asked for its LOINC code. The guide's
/// other required bindings on written elements take SNOMED CT, the system the
/// source records them in, and need no translation: `Observation.value[x]`
/// (`eHDSIResultsCodedValueLaboratory`), `Observation.method`
/// (`eHDSILabTechniqueWithExceptions`), `Specimen.type`
/// (`eHDSILabSpecimenTypeWithExceptions`), `Specimen.collection.bodySite`
/// (`eHDSIBodySiteWithExceptions`) and `ServiceRequest.reasonCode`
/// (`eHDSIOrderReasonWithExceptions`, ICD-10, SNOMED CT and Orphacode). The
/// report's `DiagnosticReport.code` and the composition's type and category
/// are LOINC codes the document assembly writes.
pub const MYHEALTH_EU_LABORATORY: [Binding; 2] = [
    Binding {
        element: "Observation.code",
        value_set: "http://fhir.ehdsi.eu/core/ValueSet/eHDSILabCodeWithExceptions",
        systems: &[ehn::LOINC],
        targets: &[ehn::LOINC],
    },
    Binding {
        element: "ServiceRequest.code",
        value_set: "http://fhir.ehdsi.eu/core/ValueSet/eHDSILabCodeWithExceptions",
        systems: &[ehn::LOINC],
        targets: &[ehn::LOINC],
    },
];

/// A concept at a bound element that carries no coding in the binding's
/// systems after translation: the typed outcome of a mapping the server
/// does not make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbound {
    /// Where the concept is, as an element path.
    pub location: String,
    /// The binding the concept does not meet.
    pub binding: Binding,
    /// The concept's codings, as system and code.
    pub originals: Vec<(String, String)>,
}

/// A concept in no preferred system that no translation covered: where it
/// is and its codings, the mapping gap a run report counts and a consumer
/// finds again in the resource by its location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untranslated {
    /// Where the concept is, as an element path with indexes.
    pub location: String,
    /// The concept's codings, as system and code.
    pub originals: Vec<(String, String)>,
}

/// A concept to translate: where it is, its codings as system and code, the
/// systems to ask for, and the binding it must meet, when bound.
struct Pending<'t> {
    location: String,
    steps: Vec<Step>,
    originals: Vec<(String, String)>,
    targets: Vec<&'t str>,
    preferred: bool,
    binding: Option<Binding>,
    verify: bool,
}

/// The translator of the resources of one document: the configured
/// terminology, the systems it translates into, and every answer it has
/// had, so each code and target is asked once per document.
#[derive(Debug)]
pub struct Translator<'t> {
    terminology: &'t Terminology,
    targets: &'t [&'t str],
    bindings: &'t [Binding],
    asked: BTreeMap<(String, String, String), Vec<Translated>>,
    english: bool,
    designations: Option<&'t str>,
    mapped: Vec<Mapping>,
    unmapped: Vec<Untranslated>,
    unbound: Vec<Unbound>,
    registered: BTreeMap<String, Option<String>>,
    unregistered: Vec<String>,
}

/// One coding a translation added, with its mapping provenance (draft
/// `EEHRxF` Art 6(2) and (3)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    /// Where the concept is, as an element path.
    pub location: String,
    /// The original coding, as system and code.
    pub original: (String, String),
    /// The translation.
    pub translated: Translated,
}

impl<'t> Translator<'t> {
    /// Returns the translator that asks `terminology` for translations into
    /// each of `targets`, nothing asked yet.
    #[must_use]
    pub const fn new(terminology: &'t Terminology, targets: &'t [&'t str]) -> Self {
        Self {
            terminology,
            targets,
            bindings: &[],
            asked: BTreeMap::new(),
            english: false,
            designations: None,
            mapped: Vec::new(),
            unmapped: Vec::new(),
            unbound: Vec::new(),
            registered: BTreeMap::new(),
            unregistered: Vec::new(),
        }
    }

    /// Returns the translator that also meets each of `bindings`: a concept
    /// at a bound element with no coding in the binding's systems is asked
    /// for a translation into its targets, such as [`MYHEALTH_EU_CORE`] for a
    /// document bound for the MyHealth@EU Core profiles.
    #[must_use]
    pub const fn with_bindings(mut self, bindings: &'t [Binding]) -> Self {
        self.bindings = bindings;
        self
    }

    /// Returns each concept at a bound element that no translation brought
    /// into its binding's systems.
    #[must_use]
    pub fn unbound(&self) -> &[Unbound] {
        &self.unbound
    }

    /// Returns each code system name that stayed as recorded, since no address
    /// is registered for it, once for each resource that holds it.
    #[must_use]
    pub fn unregistered(&self) -> &[String] {
        &self.unregistered
    }

    /// Returns the translator for content not written in English: a concept
    /// no translation covers then carries the English designation of each
    /// of its codings, as draft `EEHRxF` Art 6(3) asks.
    #[must_use]
    pub const fn for_non_english(mut self) -> Self {
        self.english = true;
        self
    }

    /// Returns the translator that gives each coding a translation adds the
    /// server's designation in `language`, a BCP 47 tag, where the server
    /// holds one, as [`Translator::for_non_english`] gives an uncovered
    /// concept the English one.
    #[must_use]
    pub const fn with_designations(mut self, language: &'t str) -> Self {
        self.designations = Some(language);
        self
    }

    /// Returns every coding the translator added, with its provenance.
    #[must_use]
    pub fn mapped(&self) -> &[Mapping] {
        &self.mapped
    }

    /// Returns each concept in no preferred system that no translation
    /// covered, with its location and its original codings.
    #[must_use]
    pub fn unmapped(&self) -> &[Untranslated] {
        &self.unmapped
    }

    /// Returns `resource` with every `equivalent` or `equal` translation of
    /// each of its concepts that has no coding whose system `preferred`
    /// admits, or that sits at a bound element with no coding in the
    /// binding's systems, added after the concept's own codings.
    ///
    /// A code system the resource names without an address takes the one the
    /// server registers for the name; a name it registers for none, or for
    /// several, stays and is in [`Translator::unregistered`].
    ///
    /// With no server configured, `resource` is answered as it is.
    ///
    /// # Errors
    ///
    /// [`TranslationError::Terminology`] for a `$translate` or a registry
    /// search that gives no answer, [`TranslationError::Encode`] and [`TranslationError::Decode`]
    /// for a resource that does not encode or decode, and
    /// [`TranslationError::Unwalkable`] for one holding an element the R4
    /// table does not describe.
    pub async fn translate(
        &mut self,
        resource: &Resource,
        preferred: impl Fn(&str) -> bool + Sync,
    ) -> Result<Resource, TranslationError> {
        let mut object =
            Json::to_json(resource).map_err(|source| TranslationError::Encode { source })?;
        let kind = object
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or("Resource")
            .to_owned();
        let named = self.address(&mut object, &kind).await?;
        // NOTE: eHN PS Art 10(7) is the rule when no transcoding exists, and the server is
        // optional, so with none configured each code is transferred as recorded.
        if !self.terminology.is_configured() {
            return Ok(resource.clone());
        }
        let pending = untranscoded(&object, &kind, &preferred, self.targets, self.bindings)?;
        if pending.is_empty() && !named {
            return Ok(resource.clone());
        }
        let mut changed = named;
        for concept in pending {
            let binding = self
                .unmet(concept.binding, concept.verify, &concept.originals)
                .await?;
            let mut asked = concept.targets.clone();
            for system in binding.iter().flat_map(|binding| binding.targets) {
                if !asked.contains(system) {
                    asked.push(system);
                }
            }
            if asked.is_empty() {
                continue;
            }
            let added = self.equivalents(&concept.originals, &asked).await?;
            if let Some(binding) = binding {
                let met = added.iter().any(|(_, held)| {
                    identity(&held.coding)
                        .is_some_and(|(system, _)| binding.systems.contains(&system))
                });
                if !met {
                    self.unbound.push(Unbound {
                        location: concept.location.clone(),
                        binding,
                        originals: concept.originals.clone(),
                    });
                }
            }
            let codings = codings_at(&mut object, &concept.steps).ok_or_else(|| {
                TranslationError::Unwalkable {
                    location: concept.location.clone(),
                }
            })?;
            if added.is_empty() {
                if !concept.preferred {
                    self.unmapped.push(Untranslated {
                        location: concept.location.clone(),
                        originals: concept.originals.clone(),
                    });
                    if self.english {
                        changed |= self.designate(codings, "en").await?;
                    }
                }
                continue;
            }
            changed = true;
            let first = codings.len();
            for (original, translated) in added {
                let encoded = Json::to_json(&translated.coding)
                    .map_err(|source| TranslationError::Encode { source })?;
                codings.push(Value::Object(encoded));
                self.mapped.push(Mapping {
                    location: concept.location.clone(),
                    original,
                    translated,
                });
            }
            if let (Some(language), Some(added)) = (self.designations, codings.get_mut(first..)) {
                self.designate(added, language).await?;
            }
        }
        if !changed {
            return Ok(resource.clone());
        }
        Resource::from_json(&object, &mut Path::root(&kind))
            .map_err(|source| TranslationError::Decode { source })
    }

    /// Gives each coding of `object`, a resource of type `kind`, whose system
    /// is a name the address the server registers for it, and answers whether
    /// any changed.
    async fn address(&mut self, object: &mut Object, kind: &str) -> Result<bool, TranslationError> {
        let unwalkable = |refused: Unwalkable| TranslationError::Unwalkable {
            location: refused.location,
        };
        for name in system::names(object, kind).map_err(unwalkable)? {
            if !self.registered.contains_key(&name) {
                let found = self.terminology.system_named(&name).await?;
                self.registered.insert(name.clone(), found);
            }
            if self.registered.get(&name).is_none_or(Option::is_none) {
                self.unregistered.push(name);
            }
        }
        system::rewrite_systems(object, kind, |name| {
            self.registered.get(name).cloned().flatten()
        })
        .map_err(unwalkable)
    }

    /// Gives each of `codings` the designation in `language` the server holds
    /// for it: as its `display` when it has none, and otherwise in the R4
    /// `translation` extension of its `display`
    /// (<https://hl7.org/fhir/R4/extension-translation.html>), and answers
    /// whether any changed.
    async fn designate(
        &self,
        codings: &mut [Value],
        language: &str,
    ) -> Result<bool, TerminologyError> {
        let mut changed = false;
        for coding in codings.iter_mut() {
            let Value::Object(coding) = coding else {
                continue;
            };
            let text = |key: &str| match coding.get(key) {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            };
            let (Some(system), Some(code)) = (text("system"), text("code")) else {
                continue;
            };
            let Some(designation) = self
                .terminology
                .designation(&system, &code, language)
                .await?
            else {
                continue;
            };
            changed = true;
            if !coding.contains_key("display") {
                coding.insert("display".into(), Value::String(designation));
                continue;
            }
            let part = |url: &str, key: &str, value: String| {
                Value::Object(Object::from([
                    ("url".to_owned(), Value::String(url.to_owned())),
                    (key.to_owned(), Value::String(value)),
                ]))
            };
            let translation = Value::Object(Object::from([
                ("url".to_owned(), Value::String(TRANSLATION.to_owned())),
                (
                    "extension".to_owned(),
                    Value::Array(vec![
                        part("lang", "valueCode", language.to_owned()),
                        part("content", "valueString", designation),
                    ]),
                ),
            ]));
            let element = coding
                .entry("_display".to_owned())
                .or_insert_with(|| Value::Object(Object::new()));
            if let Value::Object(element) = element {
                let extensions = element
                    .entry("extension".to_owned())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(extensions) = extensions {
                    extensions.push(translation);
                }
            }
        }
        Ok(changed)
    }

    /// Returns `binding` unless `originals` already meet it: when `verify`,
    /// the concept carries a code in one of the binding's systems, and
    /// `ValueSet/$validate-code` decides whether it is in the value set.
    // NOTE: MyHealth@EU Core 1.0.1 eHDSIAllergenWithExceptions takes SNOMED CT only through the
    // 470 enumerated eHDSIAllergenNoDrug concepts, so a code's system does not decide membership.
    async fn unmet(
        &self,
        binding: Option<Binding>,
        verify: bool,
        originals: &[(String, String)],
    ) -> Result<Option<Binding>, TerminologyError> {
        let Some(binding) = binding.filter(|_| verify) else {
            return Ok(binding);
        };
        let concept = CodeableConcept {
            coding: originals
                .iter()
                .map(|(system, code)| Coding {
                    system: Some(system.as_str().into()),
                    code: Some(code.as_str().into()),
                    ..Coding::default()
                })
                .collect(),
            ..CodeableConcept::default()
        };
        let member = self
            .terminology
            .validate(binding.value_set, &Candidate::Concept(Box::new(concept)))
            .await?;
        Ok((!member).then_some(binding))
    }

    /// Returns every accepted translation of `originals` into `targets`, in
    /// order, leaving out a coding the originals or an earlier translation
    /// already carry.
    async fn equivalents(
        &mut self,
        originals: &[(String, String)],
        targets: &[&str],
    ) -> Result<Vec<((String, String), Translated)>, TerminologyError> {
        let mut added: Vec<((String, String), Translated)> = Vec::new();
        for (system, code) in originals {
            for target in targets {
                let key = (system.clone(), code.clone(), (*target).to_owned());
                if !self.asked.contains_key(&key) {
                    let found = self.terminology.translate(system, code, target).await?;
                    self.asked.insert(key.clone(), found);
                }
                for found in self.asked.get(&key).into_iter().flatten() {
                    let pair = identity(&found.coding);
                    let known = pair.is_some_and(|(system, code)| {
                        originals
                            .iter()
                            .any(|(held, value)| held == system && value == code)
                    });
                    if !known && !added.iter().any(|(_, held)| identity(&held.coding) == pair) {
                        added.push(((system.clone(), code.clone()), found.clone()));
                    }
                }
            }
        }
        Ok(added)
    }
}

/// Returns every concept of `object` that carries at least one coding with a
/// system and a code and either has no coding whose system `preferred`
/// admits, asked of `targets`, or sits at an element one of `bindings` is on
/// with no coding in its systems, asked of its targets.
fn untranscoded<'t>(
    object: &Object,
    kind: &str,
    preferred: &impl Fn(&str) -> bool,
    targets: &[&'t str],
    bindings: &[Binding],
) -> Result<Vec<Pending<'t>>, TranslationError> {
    let found =
        walk::coded(object, kind, false).map_err(|unwalkable| TranslationError::Unwalkable {
            location: unwalkable.location,
        })?;
    let mut pending = Vec::new();
    for occurrence in found {
        if occurrence.element.starts_with("Meta.") {
            continue;
        }
        let Coded::Concept(concept) = occurrence.value else {
            continue;
        };
        let codings: Vec<&Object> = concept
            .get("coding")
            .and_then(Value::as_array)
            .map_or_default(|codings| codings.iter().filter_map(Value::as_object).collect());
        let carried = |admits: &dyn Fn(&str) -> bool| {
            codings.iter().any(|coding| {
                coding
                    .get("system")
                    .and_then(Value::as_str)
                    .is_some_and(admits)
            })
        };
        let is_preferred = carried(preferred);
        let binding = bindings
            .iter()
            .find(|binding| binding.element == occurrence.element)
            .filter(|binding| !carried(&|system| binding.targets.contains(&system)))
            .copied();
        let verify =
            binding.is_some_and(|binding| carried(&|system| binding.systems.contains(&system)));
        let asked: Vec<&'t str> = if is_preferred {
            Vec::new()
        } else {
            targets.to_vec()
        };
        if asked.is_empty() && binding.is_none() {
            continue;
        }
        let originals: Vec<(String, String)> = codings
            .iter()
            .filter_map(|coding| {
                let system = coding.get("system").and_then(Value::as_str)?;
                let code = coding.get("code").and_then(Value::as_str)?;
                Some((system.to_owned(), code.to_owned()))
            })
            .collect();
        if originals.is_empty() {
            continue;
        }
        pending.push(Pending {
            location: occurrence.location,
            steps: occurrence.steps,
            originals,
            targets: asked,
            preferred: is_preferred,
            binding,
            verify,
        });
    }
    Ok(pending)
}

/// Returns the `coding` array of the concept `steps` reach from `object`.
fn codings_at<'o>(object: &'o mut Object, steps: &[Step]) -> Option<&'o mut Vec<Value>> {
    let Value::Object(concept) = walk::value_at(object, steps)? else {
        return None;
    };
    match concept.get_mut("coding")? {
        Value::Array(codings) => Some(codings),
        _ => None,
    }
}

/// Returns the system and code of `coding`, when it carries both.
fn identity(coding: &Coding) -> Option<(&str, &str)> {
    let system = coding.system.as_ref()?.value.as_deref()?;
    let code = coding.code.as_ref()?.value.as_deref()?;
    Some((system, code))
}
