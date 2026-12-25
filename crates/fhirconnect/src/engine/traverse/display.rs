// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The display of a code a FHIR coding carries none for, resolved through
//! the terminology seam going into openEHR.
//!
//! "We recommend to resolve the code display using a terminology server when
//! mapping to openEHR, since the value is mandatory in openEHR. Alternatively
//! the coding.code can be used if a term server is not an option"
//! (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/data-type/DV_CODED_TEXT.adoc`).
//! So a `DV_CODED_TEXT` whose value the cell filled from the code asks the
//! server for the display, and so does a `DV_TEXT` whose rubric fell back to
//! the code of a `Coding` or a `CodeableConcept`'s first: a found display becomes the value; a code the
//! server does not know refuses the unit unless the deployment chose the
//! code; a failed call refuses the unit; and with no server configured the
//! code stands, as the page's alternative.

use fhir_types::r4::coding::Coding;

use crate::engine::cell::Produced;
use crate::engine::fhir::FhirValue;
use crate::engine::lens::Fallback;
use crate::engine::lens::coded_text::CODEABLE_CONCEPT_CELL;
use crate::engine::lens::coded_text::CODING_CELL;
use crate::engine::lens::text;
use crate::engine::outcome::Loss;
use crate::engine::rm::RmValue;
use crate::engine::terminology;
use crate::engine::terminology::TerminologyError;
use crate::resolve::program::mapping::Mapping;
use crate::tree::element::Table;

use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;

/// The attribute the code fallback of a coded text fills.
const VALUE: &str = "DV_TEXT.value";

/// The terminology of the archetype's own codes, which no terminology server
/// addresses, so its code stands as the page's alternative (no specification
/// governs this: our own design).
const LOCAL: &str = "local";

/// The openEHR terminology, whose rubrics the `openehr-term` bundle carries.
const OPENEHR: &str = "openehr";

/// The warning a [`Loss::DisplayWarned`] names for a `warning` the server sent
/// with no text, so the loss still fires (no specification governs this: our
/// own design).
const UNTEXTED_WARNING: &str = "the terminology server sent a warning with no text";

impl<T: Table + ?Sized> Run<'_, T> {
    /// Resolves the display of a coded text, or of a text, whose value the
    /// cell filled from a code, and returns the loss the run declares when
    /// the server answered the display with a `warning`.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::DisplayLookup`] when the server failed, and
    /// [`EngineError::UnknownDisplay`] when it does not know the code and the
    /// deployment did not choose the code as the display.
    pub(super) fn resolve_display(
        &self,
        mapping: &Mapping,
        view: &FhirValue,
        produced: &mut Produced<RmValue>,
    ) -> Result<Option<Loss>, EngineError> {
        let found = match produced.value {
            RmValue::CodedText(ref mut coded) => {
                let system = String::from(coded.defining_code.terminology_id.name());
                let version = String::from(coded.defining_code.terminology_id.version_id());
                let code = coded.defining_code.code_string.clone();
                let from_code = coding_of(view, &system, &code).is_some_and(undisplayed)
                    && filled_from_code(&produced.fallbacks, &[CODING_CELL, CODEABLE_CONCEPT_CELL]);
                if !from_code || coded.value != code || system == LOCAL {
                    return Ok(None);
                }
                let display = if system == OPENEHR {
                    self.openehr_rubric(&code).map(Answered::plain)
                } else {
                    let version = (!version.is_empty()).then_some(version.as_str());
                    self.looked_up(mapping, system, code, version)?
                };
                if let Some(ref answered) = display {
                    coded.value.clone_from(&answered.display);
                }
                display
            }
            // NOTE: text.rs `rubric_of` reads DV_TEXT.adoc by DV_CODED_TEXT.adoc, whose
            // code fallback comes with the advice to resolve the display through a server.
            RmValue::Text(ref mut rubric) => {
                let Some(coding) = first_coding(view) else {
                    return Ok(None);
                };
                let (Some(system), Some(code)) = (
                    coding.system.as_ref().and_then(|uri| uri.value.as_deref()),
                    coding.code.as_ref().and_then(|held| held.value.as_deref()),
                ) else {
                    return Ok(None);
                };
                let from_code = undisplayed(coding)
                    && filled_from_code(
                        &produced.fallbacks,
                        &[text::CODING_CELL, text::CODEABLE_CONCEPT_CELL],
                    );
                if !from_code || rubric.value != code {
                    return Ok(None);
                }
                let version = coding
                    .version
                    .as_ref()
                    .and_then(|held| held.value.as_deref())
                    .filter(|held| !held.is_empty());
                let display =
                    self.looked_up(mapping, String::from(system), String::from(code), version)?;
                if let Some(ref answered) = display {
                    rubric.value.clone_from(&answered.display);
                }
                display
            }
            _ => return Ok(None),
        };
        let Some(answered) = found else {
            return Ok(None);
        };
        produced.fallbacks.retain(|taken| taken.field() != VALUE);
        Ok(answered.loss)
    }

    /// Returns the rubric of the openEHR terminology concept `code` in the
    /// template's default language, from the `openehr-term` bundle (openEHR
    /// Terminology); `None` leaves the code standing, as the page's
    /// alternative, for a language or a code the bundle does not carry.
    fn openehr_rubric(&self, code: &str) -> Option<String> {
        let language = self.index.web_template().default_language.as_str();
        openehr_term::bundle::openehr()
            .concept_rubric(code, language)
            .map(String::from)
    }

    /// Asks the terminology seam for the display of `code` in `system`, with
    /// the loss its `warning` outputs declare.
    ///
    /// Returns `None` when the code stands as the value: no server is
    /// configured, or the server does not know the code and the deployment
    /// chose the code as the display.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::DisplayLookup`] when the server failed, and
    /// [`EngineError::UnknownDisplay`] when it does not know the code and the
    /// deployment did not choose the code as the display.
    fn looked_up(
        &self,
        mapping: &Mapping,
        system: String,
        code: String,
        version: Option<&str>,
    ) -> Result<Option<Answered>, EngineError> {
        let request = terminology::lookup_request(&system, &code, version);
        let seam = self.seams.terminology();
        let found = match seam.lookup(&request) {
            Ok(found) => found,
            // NOTE: DV_CODED_TEXT.adoc, "the coding.code can be used if a term server
            // is not an option", so with no server the code fallback stands.
            Err(TerminologyError::NotConfigured) => return Ok(None),
            Err(source) => {
                return Err(EngineError::DisplayLookup {
                    mapping: String::from(mapping.name()),
                    system,
                    code,
                    source: Box::new(source),
                });
            }
        };
        let display = found
            .as_ref()
            .and_then(|answer| answer.display.value.as_deref())
            .filter(|display| !display.is_empty());
        let warnings: Vec<String> = found
            .iter()
            .flat_map(|answer| answer.warning.iter())
            .map(|text| {
                text.value
                    .clone()
                    .unwrap_or_else(|| String::from(UNTEXTED_WARNING))
            })
            .collect();
        match display {
            Some(display) => Ok(Some(Answered {
                display: String::from(display),
                loss: (!warnings.is_empty()).then(|| Loss::DisplayWarned {
                    mapping: String::from(mapping.name()),
                    system,
                    code,
                    warnings,
                }),
            })),
            None if seam.display_fallback() => Ok(None),
            None => Err(EngineError::UnknownDisplay {
                mapping: String::from(mapping.name()),
                system,
                code,
            }),
        }
    }
}

/// A display the run took, with the loss the server's `warning` declares.
struct Answered {
    /// The display that becomes the value.
    display: String,
    /// The loss the answer's `warning` outputs declare, if it carried any.
    loss: Option<Loss>,
}

impl Answered {
    /// Returns a display that carries no warning.
    const fn plain(display: String) -> Self {
        Self {
            display,
            loss: None,
        }
    }
}

/// Whether `coding` carries no display.
fn undisplayed(coding: &Coding) -> bool {
    coding
        .display
        .as_ref()
        .and_then(|display| display.value.as_deref())
        .is_none_or(str::is_empty)
}

/// Whether one of `cells` filled the value from a code.
fn filled_from_code(fallbacks: &[Fallback], cells: &[&str]) -> bool {
    fallbacks
        .iter()
        .any(|taken| taken.field() == VALUE && cells.contains(&taken.cell()))
}

/// Returns a `Coding` view, or the first coding of a `CodeableConcept` one: the
/// one a text's rubric falls back to.
fn first_coding(view: &FhirValue) -> Option<&Coding> {
    match *view {
        FhirValue::Coding(ref coding) => Some(coding.as_ref()),
        FhirValue::CodeableConcept(ref concept) => concept.coding.first(),
        _ => None,
    }
}

/// Returns the coding in `view` that names `code` in `system`.
fn coding_of<'view>(view: &'view FhirValue, system: &str, code: &str) -> Option<&'view Coding> {
    let names = |coding: &&Coding| {
        coding.system.as_ref().and_then(|uri| uri.value.as_deref()) == Some(system)
            && coding.code.as_ref().and_then(|held| held.value.as_deref()) == Some(code)
    };
    match *view {
        FhirValue::Coding(ref coding) => Some(coding.as_ref()).filter(names),
        FhirValue::CodeableConcept(ref concept) => concept.coding.iter().find(names),
        _ => None,
    }
}
