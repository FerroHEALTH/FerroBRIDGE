// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[mappings]` section.
//!
//! No specification governs the configuration: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The mapping set this deployment runs.
///
/// The sets the server ships, one tree of FHIRconnect mapping files of the site's own and, optionally, one directory of the
/// operational templates the two operations compile against. With no
/// `templates`, the operations take each template a context names from the
/// `[cdr]`, and a `directory` with neither is refused at boot. Everything is
/// read once at boot, so a mapping that does not compile is a refusal to start
/// rather than a failure on the request that first touches it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Mappings {
    /// The directory the FHIRconnect files are read from, recursively.
    pub directory: Option<PathBuf>,
    /// The mapping sets of the server itself this deployment runs, by name:
    /// `annex-x`, `eps`, `euvac`, `hdr`, `hl7v2-allergy`, `hl7v2-document`, `hl7v2-laboratory`,
    /// `hl7v2-vaccination`, `hl7v2-visit`, `imaging`, `laboratory`, `mpd` and
    /// `test-report`.
    ///
    /// Each runs beside the files of `directory`. The start checks that the
    /// `[cdr]` serves the templates of these sets as shipped.
    /// With `[hl7v2]` on and neither this key nor `directory` named, the
    /// `hl7v2-` sets run.
    pub shipped: Vec<String>,
    /// Whether the server stores a template of a shipped set the `[cdr]`
    /// lacks.
    ///
    /// Off, whoever administers the CDR loads them: `ferrobridge mapping
    /// templates` writes them to files. A template the CDR holds is never
    /// replaced.
    pub store_templates: bool,
    /// The directory holding the templates: OPT 1.4 XML, and ADL 2 templates
    /// built against the ADL 1.4 and ADL 2 archetypes beside them.
    ///
    /// When set, it wins over the `[cdr]` for the two operations; the facade
    /// always takes its templates from the CDR.
    pub templates: Option<PathBuf>,
    /// The directory the OMOCL files `etl run` maps with are read from,
    /// recursively.
    pub omocl: Option<PathBuf>,
    /// The OMOCL sets of the server itself `etl run` maps with, by name:
    /// `library`, the published OMOCL library, and `kds-person`.
    ///
    /// They lie below the files of `omocl` and of the console: a file at the
    /// same path takes the place of the shipped one, and so does a file of a
    /// set named later. With `[etl] aql` or `[omop_incremental]` set and
    /// neither this key nor `omocl` named, `library` runs. An empty list turns
    /// that off.
    pub shipped_omocl: Option<Vec<String>>,
    /// The directory holding the patched copy of the HL7 FHIR to OMOP guide
    /// 2.0.0 `etl fhir` maps with: its R4 maps and its logical models, as
    /// `scripts/vendor/apply-patches.sh --into DIR fhir-omop-ig` writes it.
    pub fhir_omop: Option<PathBuf>,
}
