// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The codes a mapping keeps out of the element that says what a resource is
//! about.
//!
//! A `fhirCondition` with `not of` over the codings of the element a mapping
//! takes names codes that are no such thing: `no-known-allergies` is no
//! substance (IPS code system `absent-unknown-uv-ips`). The mapping holds the
//! codes, so this module knows none.

use std::collections::BTreeSet;

use fhir_types::codec::Value;

use crate::engine::seam::ReferenceSource;
use crate::model::ast::keyword::ConditionOperator;
use crate::resolve::program::Program;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::target::Attachment;
use crate::resolve::program::target::Target;
use crate::resolve::program::walk_mappings;

/// How the path of the code of each coding of an element ends.
const CODING_CODE: &str = ".coding.code";

/// The codes the mappings of a program keep out of the element each takes, and
/// the resources that hold one.
#[derive(Debug, Default)]
pub(super) struct Excluded<'a> {
    /// The codes.
    codes: BTreeSet<&'a str>,
    /// The literal reference to each contained resource whose `code` holds one,
    /// such as the `Medication` of a statement that no medicine is known.
    contained: BTreeSet<String>,
    /// The literal reference to each resource beyond the document that holds one, such
    /// as the `Device` of a statement that no device is known.
    elsewhere: BTreeSet<String>,
}

impl<'a> Excluded<'a> {
    /// Reads the codes off the conditions of `program`, and which of `contained`
    /// hold one.
    pub(super) fn of(program: &'a Program, contained: &[Value]) -> Self {
        let codes: BTreeSet<&str> = walk_mappings(program.mappings())
            .filter_map(|mapping| mapping.fhir_condition())
            .filter(|condition| {
                condition.operator() == ConditionOperator::NotOf
                    && condition.attachment() == Attachment::Element
                    && condition.attributes().iter().all(|attribute| {
                        matches!(*attribute, Target::Fhir(ref target)
                            if target.expression().as_str().ends_with(CODING_CODE))
                    })
            })
            .flat_map(|condition| condition.criteria().iter().map(String::as_str))
            .collect();
        let contained = contained
            .iter()
            .filter(|resource| resource.get("code").is_some_and(|code| coded(code, &codes)))
            .filter_map(super::local)
            .collect();
        Self {
            codes,
            contained,
            elsewhere: BTreeSet::new(),
        }
    }

    /// Reads which of the resources `document` references beyond itself hold one of
    /// the codes, as `references` answers them for one of the types `entered`.
    pub(super) fn beyond(
        mut self,
        document: &Value,
        (references, entered): (&dyn ReferenceSource, &[&ResourceType]),
    ) -> Self {
        if self.codes.is_empty() {
            return self;
        }
        let mut literals = BTreeSet::new();
        literals_of(document, &mut literals);
        for literal in literals {
            let is_none = entered.iter().any(|kind| {
                // NOTE: no specification governs this: our own design; a reference whose read
                // failed refused the run that reads it, so here one is absent.
                let read = references.fetch(literal, kind).ok().flatten();
                read.is_some_and(|resource| self.names_none(kind, &resource))
            });
            if is_none {
                self.elsewhere.insert(literal.to_owned());
            }
        }
        self
    }

    /// Whether `resource` is of the type `kind` and one of its own elements is a
    /// concept that holds one of the codes.
    fn names_none(&self, kind: &ResourceType, resource: &Value) -> bool {
        let Value::Object(members) = resource else {
            return false;
        };
        resource.get("resourceType").and_then(Value::as_str) == Some(kind.as_str())
            && members.values().any(|value| coded(value, &self.codes))
    }

    /// Whether `value` references a resource beyond the document that holds one of the
    /// codes.
    pub(super) fn is_elsewhere(&self, value: &Value) -> bool {
        value
            .get("reference")
            .and_then(Value::as_str)
            .is_some_and(|literal| self.elsewhere.contains(literal))
    }

    /// Whether `value` is a concept that holds one of the codes, or a reference
    /// to a contained resource that does.
    pub(super) fn holds(&self, value: &Value) -> bool {
        coded(value, &self.codes)
            || value
                .get("reference")
                .and_then(Value::as_str)
                .is_some_and(|literal| self.contained.contains(literal))
    }
}

/// Collects the literal references `value` holds to resources beyond itself.
fn literals_of<'v>(value: &'v Value, found: &mut BTreeSet<&'v str>) {
    match value {
        Value::Object(members) => {
            if let Some(literal) = members.get("reference").and_then(Value::as_str)
                && !literal.starts_with('#')
            {
                found.insert(literal);
            }
            for member in members.values() {
                literals_of(member, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                literals_of(item, found);
            }
        }
        _ => {}
    }
}

/// Whether the concept `value` holds one of `codes`.
fn coded(value: &Value, codes: &BTreeSet<&str>) -> bool {
    value
        .get("coding")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|coding| coding.get("code")?.as_str())
        .any(|code| codes.contains(code))
}
