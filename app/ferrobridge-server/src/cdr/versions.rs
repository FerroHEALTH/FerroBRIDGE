// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions of one template a mapping reads.
//!
//! A CDR keeps a template for good once a record names it, so a template
//! whose content changes gets a new version and the records under the earlier
//! one stay. openEHR AM Identification §4.4.3 calls a change that adds nodes
//! or widens a constraint non-breaking and gives it a minor version; a change
//! that "prevents data created by the previous release of the artefact
//! validating against the new version" is breaking and gets a major one
//! (§4.4.2). So a mapping over one minor version reads the records of every
//! other with the same major version. It names what it does not know in a
//! record under a later one, as it does for any element no mapping reads.

use openehr_its::rest::generated::definition::DefinitionTemplateAdl2ListParams;
use openehr_its::rest::generated::definition::client::DefinitionClient;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl2ListOutcome;

use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;

/// The earlier versions of each shipped OPT 1.4 template, after the present one.
///
/// The id of an OPT 1.4 template is a name without a rule for its versions, so nothing
/// follows from the id of a site's own. A pair stands here only when the present version
/// adds to the earlier one, so a mapping over it reads every record under that. No
/// specification governs this: our own design.
const EARLIER: [(&str, &str); 1] = [(
    "ferrobridge_laboratory_report.v1.1.0",
    "ferrobridge_laboratory_report.v1.0.0",
)];

/// Returns the start every version of the template `id` with its major version
/// shares, `openEHR-EHR-COMPOSITION.report.v1.` for its `v1.1.0`.
///
/// It is `None` for an id that states no version in that form, as an OPT 1.4
/// id may.
#[must_use]
pub fn line(id: &str) -> Option<&str> {
    let (stem, version) = id.rsplit_once(".v")?;
    let mut parts = version.split('.');
    let major = parts.next()?;
    let numbers = [major, parts.next()?, parts.next()?];
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !stem.starts_with("openEHR-") || parts.next().is_some() || !numbers.into_iter().all(numeric)
    {
        return None;
    }
    // The stem, `.v`, the major version and the dot after it.
    let end = stem.len().checked_add(major.len())?.checked_add(3)?;
    id.get(..end)
}

/// Whether a mapping over the template `mapped` reads a record of the
/// template `stored`: the same one, another version of it with the same major
/// version, or an earlier version of a shipped OPT 1.4 template.
#[must_use]
pub fn reads(mapped: &str, stored: &str) -> bool {
    mapped == stored
        || line(mapped).is_some_and(|major| line(stored) == Some(major))
        || EARLIER.contains(&(mapped, stored))
}

/// Whether the template `one` is a later major version of the definition `other`
/// is a version of.
#[must_use]
pub fn succeeds(one: &str, other: &str) -> bool {
    let parts = |id: &str| {
        let (name, major) = line(id)?.strip_suffix('.')?.rsplit_once(".v")?;
        Some((name.to_owned(), major.parse::<u32>().ok()?))
    };
    parts(one)
        .zip(parts(other))
        .is_some_and(|(one, other)| one.0 == other.0 && one.1 > other.1)
}

impl CdrClient {
    /// Returns the versions of the template `mapped` a mapping over it reads,
    /// `mapped` first and then the others the CDR holds, in order.
    ///
    /// The CDR is asked for the ids that start with the major version
    /// (ITS-REST 1.1.0 `definition_template_adl2_list`, `template_id`), so a
    /// version stored a moment ago counts. Without `version` it lists the
    /// latest of each template alone (`filter_version.yaml`). An id with no
    /// such version is answered with no call, with its earlier versions when it is a
    /// shipped OPT 1.4 template that has some.
    ///
    /// # Errors
    ///
    /// Returns [`CdrError`] when the CDR does not answer its list, so a record
    /// under another version is never left out in silence.
    pub async fn versions(&self, mapped: &str) -> Result<Vec<String>, CdrError> {
        let mut versions = vec![mapped.to_owned()];
        let Some(major) = line(mapped) else {
            let earlier = EARLIER.iter().filter(|(present, _)| *present == mapped);
            versions.extend(earlier.map(|(_, earlier)| String::from(*earlier)));
            return Ok(versions);
        };
        let client = self.call(crate::cdr::representation())?;
        let params = DefinitionTemplateAdl2ListParams {
            accept: None,
            template_id: Some(format!("{major}*")),
            concept: None,
            version: Some(String::from("*")),
            offset: None,
            fetch: None,
        };
        let answered = DefinitionClient::new(&client)
            .definition_template_adl2_list(&params)
            .await;
        let answered = crate::cdr::answered_by(&client, answered)?;
        let DefinitionTemplateAdl2ListOutcome::Ok { body, .. } = answered.outcome;
        let mut others: Vec<String> = body
            .into_iter()
            .map(|template| template.template_id)
            .filter(|held| held != mapped && reads(mapped, held))
            .collect();
        others.sort_unstable();
        others.dedup();
        versions.extend(others);
        Ok(versions)
    }
}

#[cfg(test)]
mod tests {
    use super::{line, reads, succeeds};

    const SUMMARY: &str = "openEHR-EHR-COMPOSITION.summary.v1.1.0";

    #[test]
    fn a_mapping_reads_every_version_with_its_major_version() {
        assert_eq!(Some("openEHR-EHR-COMPOSITION.summary.v1."), line(SUMMARY));
        assert!(reads(SUMMARY, SUMMARY));
        for held in [
            "openEHR-EHR-COMPOSITION.summary.v1.0.0",
            "openEHR-EHR-COMPOSITION.summary.v1.2.0",
        ] {
            assert!(reads(SUMMARY, held), "{held}");
        }
        for other in [
            "openEHR-EHR-COMPOSITION.summary.v2.0.0",
            "openEHR-EHR-COMPOSITION.summary.v11.0.0",
            "openEHR-EHR-COMPOSITION.summary_long.v1.0.0",
        ] {
            assert!(!reads(SUMMARY, other), "{other}");
        }
    }

    #[test]
    fn a_shipped_opt14_template_reads_the_records_of_its_earlier_version_and_not_the_reverse() {
        let (earlier, present) = (
            "ferrobridge_laboratory_report.v1.0.0",
            "ferrobridge_laboratory_report.v1.1.0",
        );
        assert!(reads(present, earlier));
        assert!(!reads(earlier, present));
        assert!(!reads(present, "ferrobridge_laboratory_report.v2.0.0"));
    }

    #[test]
    fn a_later_major_version_succeeds_an_earlier_one_of_the_same_definition() {
        let patient = |version: &str| format!("openEHR-DEMOGRAPHIC-PERSON.patient.{version}");
        assert!(succeeds(&patient("v3.0.0"), &patient("v1.0.0")));
        assert!(succeeds(&patient("v10.0.0"), &patient("v9.1.0")));
        for (one, other) in [
            (patient("v1.0.0"), patient("v3.0.0")),
            (patient("v3.1.0"), patient("v3.0.0")),
            (
                patient("v3.0.0"),
                "openEHR-DEMOGRAPHIC-PERSON.contact.v1.0.0".to_owned(),
            ),
            (
                "ferrobridge.person.v2".to_owned(),
                "ferrobridge.person.v1".to_owned(),
            ),
        ] {
            assert!(!succeeds(&one, &other), "{one} and {other}");
        }
    }

    #[test]
    fn an_id_with_no_such_version_is_read_as_it_stands() {
        for id in [
            "KDS_Laborbericht",
            "ferrobridge_laborbericht.v1.0.0",
            "openEHR-EHR-COMPOSITION.summary.v1",
            "openEHR-EHR-COMPOSITION.summary.v1.0.0-rc.1",
        ] {
            assert_eq!(None, line(id), "{id}");
            assert!(reads(id, id), "{id}");
        }
        assert!(!reads(
            "ferrobridge_laborbericht.v1.0.0",
            "ferrobridge_laborbericht.v1.1.0"
        ));
    }
}
