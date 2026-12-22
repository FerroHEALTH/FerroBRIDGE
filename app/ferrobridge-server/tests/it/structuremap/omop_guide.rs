// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The R4 maps and logical models of the HL7 FHIR to OMOP guide 2.0.0
//! (`docs/specs/fhir-omop-ig/`): every map parses from the patched copy
//! `scripts/vendor/apply-patches.sh` writes, and every logical model loads
//! from the verbatim tree.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

use ferrobridge_server::structuremap::model::Known;
use ferrobridge_server::structuremap::parse::parse;
use fhir_types::codec::Value;

/// The repository root.
pub(crate) const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The corpus under `docs/specs/`.
const CORPUS: &str = "fhir-omop-ig";

/// The R4 maps the guide ships.
pub(crate) const MAPS: [&str; 12] = [
    "AllergyV4.fml",
    "BloodPressureVitalSignsMapV4.fml",
    "ConditionMapV4.fml",
    "EncounterVisitV4.fml",
    "ImmunizationMapV4.fml",
    "MeasurementV4.fml",
    "ObservationV4.fml",
    "PersonMapV4.fml",
    "ProcedureV4.fml",
    "RecordSetMapV4.fml",
    "SimpleVitalSignsMapV4.fml",
    "medicationV4.fml",
];

/// Writes the patched copy of the guide under `into` and returns its path.
pub(crate) fn patched(into: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let output = Command::new("bash")
        .arg(format!("{ROOT}/scripts/vendor/apply-patches.sh"))
        .arg("--into")
        .arg(into)
        .arg(CORPUS)
        .output()?;
    assert!(
        output.status.success(),
        "apply-patches.sh failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(into.join(CORPUS))
}

#[test]
fn every_r4_map_of_the_guide_parses_from_the_patched_copy() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = patched(scratch.path())?;
    let mut failed = Vec::new();
    for name in MAPS {
        let text = std::fs::read_to_string(guide.join(name))?;
        if let Err(error) = parse(&text) {
            failed.push(format!("{name}: {error}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

#[test]
fn the_verbatim_maps_write_a_description_r5_refuses() -> Result<(), Box<dyn Error>> {
    // NOTE: FerroBRIDGE #2927, FHIR R5 §7.8.0.3: a metadata value is a
    // FHIRPath literal, so a double-quoted description is refused.
    let mut accepted = Vec::new();
    for name in MAPS {
        let text = std::fs::read_to_string(format!("{ROOT}/docs/specs/{CORPUS}/{name}"))?;
        if parse(&text).is_ok() {
            accepted.push(name);
        }
    }
    assert!(accepted.is_empty(), "accepted verbatim: {accepted:?}");
    Ok(())
}

#[test]
fn every_logical_model_of_the_guide_loads() -> Result<(), Box<dyn Error>> {
    let mut known = Known::default();
    let mut failed = Vec::new();
    let mut loaded = 0_usize;
    for entry in std::fs::read_dir(format!("{ROOT}/docs/specs/{CORPUS}"))? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("StructureDefinition-") {
            continue;
        }
        let definition: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        match known.logical.add(&definition) {
            Ok(()) => loaded += 1,
            Err(error) => failed.push(format!("{name}: {error}")),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert_eq!(loaded, 26, "the guide's 26 logical models");
    Ok(())
}
