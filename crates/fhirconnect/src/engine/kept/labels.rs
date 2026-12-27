// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The security labels of a resource, which no composition holds.
//!
//! `meta.security` says how a resource is to be handled, such as who may read it
//! (<https://hl7.org/fhir/R4/security-labels.html>). openEHR keeps access outside
//! the content: `EHR_ACCESS` (RM Release 1.1.0, EHR IM §EHR Access) holds the
//! settings of a whole EHR, and neither a `COMPOSITION` nor an `ENTRY` has an
//! attribute for one. A label kept as a text would protect nothing, so each is
//! named here, for whatever mapping stores the resource. No specification governs
//! that: our own design.

use fhir_types::codec::Value;

use super::contained;

/// The code system of the levels of confidentiality.
const CONFIDENTIALITY: &str = "http://terminology.hl7.org/CodeSystem/v3-Confidentiality";

/// The levels that ask for no more care than "normal", which a resource without a
/// label is read at: unrestricted, low, moderate and normal itself.
// NOTE: HL7 v3 Confidentiality orders its levels U, L, M, N, R and V, each above the one before.
const USUAL: [&str; 4] = ["U", "L", "M", "N"];

/// One security label of a resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    path: String,
    restricts: bool,
}

impl Label {
    /// Returns its FHIRPath, below the type of the resource that carries it.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns whether the resource reads as another one without it, which holds
    /// for every label but a level of confidentiality up to normal.
    #[must_use]
    pub const fn restricts(&self) -> bool {
        self.restricts
    }
}

/// Returns every security label of `document` and of the resources it contains.
#[must_use]
pub fn of(document: &Value) -> Vec<Label> {
    let Some(kind) = document.get("resourceType").and_then(Value::as_str) else {
        return Vec::new();
    };
    let inner = contained(document)
        .iter()
        .enumerate()
        .map(|(index, held)| (format!("{kind}.contained[{index}]"), held));
    core::iter::once((String::from(kind), document))
        .chain(inner)
        .flat_map(|(at, resource)| {
            let labels = resource
                .get("meta")
                .and_then(|meta| meta.get("security")?.as_array())
                .unwrap_or_default();
            labels.iter().enumerate().map(move |(index, label)| Label {
                path: format!("{at}.meta.security[{index}]"),
                restricts: !is_usual(label),
            })
        })
        .collect()
}

/// Whether `label` is a level of confidentiality up to normal.
fn is_usual(label: &Value) -> bool {
    let member = |name: &str| label.get(name).and_then(Value::as_str);
    member("system") == Some(CONFIDENTIALITY)
        && member("code").is_some_and(|code| USUAL.contains(&code))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::CONFIDENTIALITY;
    use super::of;

    fn labels(document: &str) -> Vec<(String, bool)> {
        let document: Value = serde_json::from_str(document).expect("the document parses");
        of(&document)
            .iter()
            .map(|label| (label.path().to_owned(), label.restricts()))
            .collect()
    }

    #[test]
    fn every_label_but_a_level_up_to_normal_restricts_its_resource() {
        let found = labels(
            r#"{"resourceType":"Flag","meta":{"security":[
                {"system":"http://terminology.hl7.org/CodeSystem/v3-Confidentiality","code":"V"},
                {"system":"http://terminology.hl7.org/CodeSystem/v3-Confidentiality","code":"N"},
                {"system":"https://example.org/labels","code":"N"}]},
                "contained":[{"resourceType":"Device","meta":{"security":[{"code":"R"}]}}]}"#,
        );
        assert_eq!(
            vec![
                (String::from("Flag.meta.security[0]"), true),
                (String::from("Flag.meta.security[1]"), false),
                (String::from("Flag.meta.security[2]"), true),
                (String::from("Flag.contained[0].meta.security[0]"), true),
            ],
            found
        );
    }

    #[test]
    fn the_levels_up_to_normal_restrict_nothing() {
        for (code, restricts) in [
            ("U", false),
            ("L", false),
            ("M", false),
            ("N", false),
            ("R", true),
            ("V", true),
        ] {
            let found = labels(&format!(
                r#"{{"resourceType":"Bundle","meta":{{"security":[
                    {{"system":"{CONFIDENTIALITY}","code":"{code}"}}]}}}}"#
            ));
            assert_eq!(
                vec![(String::from("Bundle.meta.security[0]"), restricts)],
                found,
                "{code}"
            );
        }
    }

    #[test]
    fn a_resource_without_a_label_has_none() {
        assert_eq!(
            Vec::<(String, bool)>::new(),
            labels(r#"{"resourceType":"Flag","meta":{"profile":["x"]}}"#)
        );
    }
}
