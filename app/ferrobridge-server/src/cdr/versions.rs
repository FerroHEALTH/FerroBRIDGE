// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions of the templates a CDR holds that a mapping reads.

use fhirconnect::resolve::versions::{earlier, line, reads};
use openehr_its::rest::generated::definition::DefinitionTemplateAdl2ListParams;
use openehr_its::rest::generated::definition::client::DefinitionClient;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl2ListOutcome;

use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;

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
            versions.extend(earlier(mapped).map(String::from));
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
    use super::succeeds;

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
}
