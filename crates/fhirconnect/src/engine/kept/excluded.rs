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

use crate::model::ast::keyword::ConditionOperator;
use crate::resolve::program::Program;
use crate::resolve::program::target::Attachment;
use crate::resolve::program::target::Target;
use crate::resolve::program::walk_mappings;

/// How the path of the code of each coding of an element ends.
const CODING_CODE: &str = ".coding.code";

/// The codes the mappings of a program keep out of the element each takes, and
/// the contained resources that hold one.
#[derive(Debug, Default)]
pub(super) struct Excluded<'a> {
    /// The codes.
    codes: BTreeSet<&'a str>,
    /// The literal reference to each contained resource whose `code` holds one,
    /// such as the `Medication` of a statement that no medicine is known.
    contained: BTreeSet<String>,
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
        Self { codes, contained }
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
