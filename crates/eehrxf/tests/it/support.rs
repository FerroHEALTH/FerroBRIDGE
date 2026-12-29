// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the suites share: the vendored Xt-EHR package, and a writer for
//! synthetic package archives.

use std::error::Error;
use std::io::Read;
use std::io::Write;
use std::path::PathBuf;

use eehrxf::dataset::DatasetModel;
use eehrxf::dataset::ResourceProfile;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

/// The vendored `xtehr.eu.ehds.models` 1.0.0 package, as the registry serves
/// it.
pub(crate) fn xtehr_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-xtehr-models/xtehr.eu.ehds.models-1.0.0.tgz")
}

/// Reads the vendored package into a dataset model.
pub(crate) fn xtehr() -> Result<DatasetModel, Box<dyn Error>> {
    Ok(DatasetModel::read(std::fs::File::open(xtehr_package())?)?)
}

/// The vendored `hl7.fhir.eu.eps` 1.0.0-ballot package, as the registry
/// serves it.
pub(crate) fn eps_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-eps/hl7.fhir.eu.eps-1.0.0-ballot.tgz")
}

/// Reads the profile at `url` from the vendored EPS package.
pub(crate) fn eps(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(eps_package())?,
        url,
    )?)
}

/// The vendored `hl7.fhir.eu.hdr` 1.0.0 package, as the registry serves it.
#[cfg(feature = "discharge")]
pub(crate) fn hdr_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-hdr/hl7.fhir.eu.hdr-1.0.0.tgz")
}

/// Reads the profile at `url` from the vendored HDR package.
#[cfg(feature = "discharge")]
pub(crate) fn hdr(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(hdr_package())?,
        url,
    )?)
}

/// The variable that lets a local run skip the tests that need the profile
/// packages; CI ignores it.
#[cfg(all(
    feature = "fhir-r4",
    any(
        feature = "discharge",
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging"
    )
))]
pub(crate) const SKIP_PROFILE_PACKAGES: &str = "FERROBRIDGE_SKIP_PROFILE_PACKAGES";

/// The package set of R4 core and every profile package
/// `scripts/vendor/profile-packages.sh` fetched, read once per test binary.
///
/// An absent tree is an error naming that script, so a run cannot pass by
/// skipping the validator tests. A local run (no `CI=true`) opts out by
/// setting [`SKIP_PROFILE_PACKAGES`] to `1`, and then gets `None`.
///
/// # Errors
///
/// When the packages are absent without the opt-out, or do not load.
#[cfg(all(
    feature = "fhir-r4",
    any(
        feature = "discharge",
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging"
    )
))]
pub(crate) fn profile_set()
-> Result<Option<&'static ferrobridge_validator::set::PackageSet>, Box<dyn Error>> {
    static SET: std::sync::OnceLock<
        Result<Option<ferrobridge_validator::set::PackageSet>, String>,
    > = std::sync::OnceLock::new();
    SET.get_or_init(|| load_profile_set().map_err(|error| error.to_string()))
        .as_ref()
        .map(Option::as_ref)
        .map_err(|error| error.clone().into())
}

/// Reads the package set [`profile_set`] holds.
#[cfg(all(
    feature = "fhir-r4",
    any(
        feature = "discharge",
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging"
    )
))]
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
fn load_profile_set() -> Result<Option<ferrobridge_validator::set::PackageSet>, Box<dyn Error>> {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = workspace.join("docs/specs/fhir-packages");
    let absent: Vec<String> = std::fs::read_dir(&root)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|path| path.join("PROVENANCE.md").is_file())
        .filter(|path| !path.join("package/package.json").is_file())
        .map(|path| path.display().to_string())
        .collect();
    if !absent.is_empty() {
        let ci = std::env::var("CI").is_ok_and(|value| value == "true");
        if !ci && std::env::var(SKIP_PROFILE_PACKAGES).is_ok_and(|value| value == "1") {
            return Ok(None);
        }
        return Err(format!(
            "{} pinned profile package(s) are not fetched under {}; run scripts/vendor/profile-packages.sh before the tests{}",
            absent.len(),
            root.display(),
            if ci {
                ""
            } else {
                ", or set FERROBRIDGE_SKIP_PROFILE_PACKAGES=1 to skip the tests that need them"
            }
        )
        .into());
    }
    let mut fetched = Vec::new();
    for entry in std::fs::read_dir(&root)? {
        let path = entry?.path();
        if path.join("package/package.json").is_file() {
            fetched.push(path);
        }
    }
    fetched.sort();
    let mut paths = vec![workspace.join("tools/fhir-codegen/vendor/hl7.fhir.r4.core")];
    paths.extend(fetched);
    Ok(Some(ferrobridge_validator::set::PackageSet::load(paths)?))
}

/// The vendored `hl7.fhir.eu.imaging` 1.0.0-ballot package, as the registry
/// serves it.
#[cfg(feature = "imaging")]
pub(crate) fn imaging_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-imaging/hl7.fhir.eu.imaging-1.0.0-ballot.tgz")
}

/// Reads the profile at `url` from the vendored Imaging Report package.
#[cfg(feature = "imaging")]
pub(crate) fn imaging(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(imaging_package())?,
        url,
    )?)
}

/// The vendored `hl7.fhir.eu.laboratory` 2.1.0 package, the version the
/// component reads.
#[cfg(feature = "laboratory")]
pub(crate) fn lab_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-laboratory/hl7.fhir.eu.laboratory-2.1.0.tgz")
}

/// Reads the profile at `url` from the vendored Laboratory Report package.
#[cfg(feature = "laboratory")]
pub(crate) fn lab(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(lab_package())?,
        url,
    )?)
}

/// The vendored `hl7.fhir.eu.mpd` 1.0.0 package, as the registry serves it.
#[cfg(any(feature = "prescription", feature = "dispensation"))]
pub(crate) fn mpd_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-mpd/hl7.fhir.eu.mpd-1.0.0.tgz")
}

/// Reads the profile at `url` from the vendored MPD package.
#[cfg(any(feature = "prescription", feature = "dispensation"))]
pub(crate) fn mpd(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(mpd_package())?,
        url,
    )?)
}

/// The vendored `hl7.fhir.eu.base` 2.0.1 package, which holds the EU core
/// profiles the EPS profiles build on and the entries of a section claim.
#[cfg(all(
    feature = "openehr",
    any(feature = "patient-summary", feature = "discharge")
))]
pub(crate) fn eu_base_package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/eu-hl7-base/hl7.fhir.eu.base-2.0.1.tgz")
}

/// Reads the profile at `url` from whichever vendored package holds it, the
/// EPS package or the EU base package, or answers that neither does.
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
pub(crate) fn vendored(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    for package in [eps_package(), eu_base_package()] {
        // NOTE: FHIR NPM packages; a profile one package lacks is legitimately absent there.
        if let Ok(profile) = ResourceProfile::read(std::fs::File::open(package)?, url) {
            return Ok(profile);
        }
    }
    Err(format!("no vendored package holds the profile {url}").into())
}

/// Reads the profile at `url` from the vendored EU base package.
#[cfg(all(feature = "openehr", feature = "discharge"))]
pub(crate) fn vendored_base(url: &str) -> Result<ResourceProfile, Box<dyn Error>> {
    Ok(ResourceProfile::read(
        std::fs::File::open(eu_base_package())?,
        url,
    )?)
}

/// The environment variable naming the directory a suite writes the
/// documents it has held to the vendored profiles to, for a run of HL7's
/// FHIR Validator over them.
#[cfg(any(
    all(
        feature = "openehr",
        any(
            feature = "patient-summary",
            feature = "laboratory",
            all(feature = "prescription", feature = "dispensation"),
            feature = "imaging",
            feature = "discharge"
        )
    ),
    all(
        feature = "fhir-r4",
        any(
            feature = "patient-summary",
            feature = "laboratory",
            feature = "imaging",
            feature = "discharge"
        )
    )
))]
const EMIT_DIR_VARIABLE: &str = "EEHRXF_EMIT_DIR";

/// Writes `text` to `<dir>/<name>.json` when [`EMIT_DIR_VARIABLE`] names a
/// directory, and does nothing when it is unset.
#[cfg(any(
    all(
        feature = "openehr",
        any(
            feature = "patient-summary",
            feature = "laboratory",
            all(feature = "prescription", feature = "dispensation"),
            feature = "imaging",
            feature = "discharge"
        )
    ),
    all(
        feature = "fhir-r4",
        any(
            feature = "patient-summary",
            feature = "laboratory",
            feature = "imaging",
            feature = "discharge"
        )
    )
))]
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
pub(crate) fn emit(name: &str, text: &str) -> Result<(), Box<dyn Error>> {
    let Some(dir) = std::env::var_os(EMIT_DIR_VARIABLE) else {
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{name}.json")), text)?;
    Ok(())
}

/// One archive member: its path and its bytes.
pub(crate) type Member = (String, Vec<u8>);

/// Returns every regular member of the vendored package, in archive order.
pub(crate) fn xtehr_members() -> Result<Vec<Member>, Box<dyn Error>> {
    let mut archive = tar::Archive::new(GzDecoder::new(std::fs::File::open(xtehr_package())?));
    let mut members = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?.to_string_lossy().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        members.push((path, bytes));
    }
    Ok(members)
}

/// Writes `members` as a gzip-compressed tarball, in the order given.
pub(crate) fn archive<P: AsRef<str>, B: AsRef<[u8]>>(
    members: &[(P, B)],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, bytes) in members {
        let bytes = bytes.as_ref();
        let mut header = tar::Header::new_gnu();
        header.set_size(u64::try_from(bytes.len())?);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, path.as_ref(), bytes)?;
    }
    let mut encoder = builder.into_inner()?;
    encoder.flush()?;
    Ok(encoder.finish()?)
}

/// The manifest of a synthetic package.
pub(crate) const MANIFEST: &str = r#"{"name":"example.synthetic.models","version":"0.0.1"}"#;

/// The canonical URL of the synthetic logical model.
pub(crate) const MODEL: &str = "http://example.org/fhir/StructureDefinition/ExampleModel";

/// The canonical URL of the synthetic obligations profile.
pub(crate) const PROFILE: &str =
    "http://example.org/fhir/StructureDefinition/ExampleModelObligations";

/// A synthetic logical model with one required item and one optional note.
pub(crate) fn model() -> String {
    model_with(
        r#"{"id":"ExampleModel.note","path":"ExampleModel.note","min":0,"max":"1","type":[{"code":"string"}]}"#,
    )
}

/// The synthetic logical model with `last` as its final element.
pub(crate) fn model_with(last: &str) -> String {
    format!(
        r#"{{"resourceType":"StructureDefinition","url":"{MODEL}","name":"ExampleModel","kind":"logical","derivation":"specialization","snapshot":{{"element":[{{"id":"ExampleModel","path":"ExampleModel","min":0,"max":"*"}},{{"id":"ExampleModel.item","path":"ExampleModel.item","min":1,"max":"1","type":[{{"code":"string"}}],"short":"A synthetic item"}},{last}]}}}}"#
    )
}

/// A producer obligation with `code`.
pub(crate) fn obligation(code: &str) -> String {
    format!(
        r#"{{"url":"http://hl7.org/fhir/StructureDefinition/obligation","extension":[{{"url":"code","valueCode":"{code}"}},{{"url":"actor","valueCanonical":"https://www.xt-ehr.eu/specifications/fhir/actor-producer"}}]}}"#
    )
}

/// A synthetic obligations profile over `base` that puts `extensions` on the
/// element `path`.
///
/// Its snapshot holds the three elements of the synthetic model and, when
/// `path` is none of them, `path` as a fourth.
pub(crate) fn profile(base: &str, path: &str, extensions: &str) -> String {
    let mut elements = Vec::new();
    for id in ["ExampleModel", "ExampleModel.item", "ExampleModel.note"] {
        elements.push(profile_element(
            id,
            if id == path { extensions } else { "" },
        ));
    }
    if !["ExampleModel", "ExampleModel.item", "ExampleModel.note"].contains(&path) {
        elements.push(profile_element(path, extensions));
    }
    profile_of(base, &elements.join(","))
}

/// A synthetic obligations profile over `base` with the snapshot `elements`.
pub(crate) fn profile_of(base: &str, elements: &str) -> String {
    format!(
        r#"{{"resourceType":"StructureDefinition","url":"{PROFILE}","name":"ExampleModelObligations","kind":"logical","derivation":"constraint","baseDefinition":"{base}","snapshot":{{"element":[{elements}]}}}}"#
    )
}

/// One element of a synthetic profile snapshot, with `extensions`.
pub(crate) fn profile_element(id: &str, extensions: &str) -> String {
    format!(r#"{{"id":"{id}","path":"{id}","min":0,"max":"1","extension":[{extensions}]}}"#)
}

/// A well-formed synthetic package: the manifest, the model and a profile
/// with a producer obligation on the item.
pub(crate) fn synthetic() -> Vec<(&'static str, String)> {
    vec![
        ("package/package.json", MANIFEST.to_owned()),
        ("package/StructureDefinition-ExampleModel.json", model()),
        (
            "package/StructureDefinition-ExampleModelObligations.json",
            profile(
                MODEL,
                "ExampleModel.item",
                &obligation("SHALL:able-to-populate"),
            ),
        ),
    ]
}

/// The Annex III document metadata of a synthetic document of the LOINC
/// document class `code`, at version `1` (draft `EEHRxF` Annex III Table 1,
/// `version` and `documentCategory`).
#[cfg(all(
    feature = "openehr",
    any(
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging",
        feature = "discharge"
    )
))]
pub(crate) fn annex_iii(code: &str) -> eehrxf::document::metadata::DocumentMetadata {
    eehrxf::document::metadata::DocumentMetadata::new(
        String::from("1"),
        fhir_types::r4::codeable_concept::CodeableConcept {
            coding: vec![fhir_types::r4::coding::Coding {
                system: Some("http://loinc.org".into()),
                code: Some(code.into()),
                ..fhir_types::r4::coding::Coding::default()
            }],
            ..fhir_types::r4::codeable_concept::CodeableConcept::default()
        },
        priority(code),
    )
}

/// The Art 14(1) priority category whose annex names the LOINC document
/// category `code` ([`eehrxf::category::Category::document_category_examples`]),
/// none for a document outside them.
#[cfg(all(
    feature = "openehr",
    any(
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging",
        feature = "discharge"
    )
))]
fn priority(code: &str) -> Option<eehrxf::category::Category> {
    eehrxf::category::Category::ENABLED
        .iter()
        .copied()
        .find(|category| category.document_category_examples().contains(&code))
}

/// The FHIRPath of each line below the lead of the comment `text` of a composition, which says
/// first what the element is in words: `a medicine: Euthyrox [Bundle.entry[7]]`.
#[cfg(all(
    feature = "openehr",
    any(feature = "laboratory", feature = "imaging", feature = "discharge")
))]
pub(crate) fn named_in(text: &str) -> Result<Vec<&str>, Box<dyn Error>> {
    let (_, list) = text
        .split_once(eehrxf::receive::openehr::COMMENT_LEAD)
        .ok_or("the lead of the comment")?;
    list.trim_start_matches('\n')
        .split('\n')
        .map(|line| {
            let (words, path) = line.rsplit_once(" [").ok_or("the path of a line")?;
            if words.is_empty() {
                return Err(format!("{path} is named without words").into());
            }
            path.strip_suffix(']').ok_or_else(|| line.into())
        })
        .collect()
}

/// `paths` without what a composition holds of no document: the elements of `header`, the title
/// and the code of each section and the language of each resource.
///
/// An element of `header` that is not among `paths` fails, so each list asserted with it is exact.
#[cfg(all(
    feature = "openehr",
    any(feature = "laboratory", feature = "imaging", feature = "discharge")
))]
pub(crate) fn beside_the_header<'p>(
    paths: impl IntoIterator<Item = &'p str>,
    header: &[&str],
) -> Result<Vec<&'p str>, Box<dyn Error>> {
    let paths: Vec<&str> = paths.into_iter().collect();
    if let Some(missing) = header.iter().find(|one| !paths.contains(one)) {
        return Err(format!("{missing} is not told: {paths:#?}").into());
    }
    let is_of_a_section = |path: &str| {
        path.strip_prefix("Composition.section[")
            .is_some_and(|rest| rest.ends_with("].title") || rest.ends_with("].code"))
    };
    Ok((paths.into_iter())
        .filter(|path| {
            !header.contains(path) && !is_of_a_section(path) && !path.ends_with(".language")
        })
        .collect())
}
