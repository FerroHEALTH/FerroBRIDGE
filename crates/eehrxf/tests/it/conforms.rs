// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether a composition holds what its template asks for, as a CDR that takes the template
//! checks it.
//!
//! ADL 1.4 leaves out the occurrences of a node that stands once (ADL 1.4 `master05`
//! §Occurrences), so the archetypes are read in their ADL 2 form, which states them. Read as they
//! are written, a missing mandatory node is passed over.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use openehr_adl::adl14::convert::ConvertConfig;
use openehr_adl::adl14::convert::parse_and_convert;
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::parse::Dialect;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use serde_json::Value;

/// Refuses `composition` when it lacks what the ADL 2 `template` over the ADL 1.4 `archetypes`,
/// each with its file, asks for.
pub(crate) fn conforms<'a>(
    composition: &Value,
    template: &str,
    archetypes: impl IntoIterator<Item = &'a (&'a str, &'a str)>,
) -> Result<(), Box<dyn Error>> {
    let mut repository = ArchetypeRepository::default();
    for (file, source) in archetypes {
        let converted = parse_and_convert(
            source,
            &ConvertConfig::default(),
            &mut ConversionLog::default(),
        )
        .map_err(|error| format!("{file}: {error:?}"))?;
        repository.insert(converted);
    }
    let template = openehr_adl::assemble::parse_artefact(template, Dialect::Adl2)
        .map_err(|errors| format!("the template: {errors:?}"))?;
    let raw = openehr_adl::opt::create_opt(&template, &repository)
        .map_err(|errors| format!("the operational template: {errors:?}"))?;
    let template = build_web_template_v2_4(&raw.template, &raw.prohibited_attributes)?;
    let broken = validate_archetype_conformance(composition, &template);
    if broken.is_empty() {
        return Ok(());
    }
    Err(format!("the composition does not fit its template: {broken:?}").into())
}
