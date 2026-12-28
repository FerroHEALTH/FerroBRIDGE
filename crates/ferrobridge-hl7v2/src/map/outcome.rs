// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Where each outcome of a run was met, whether it loses something, and its name.

use crate::map::Outcome;
use crate::parse::Unplaced;

impl Outcome {
    /// Returns where the outcome was met: the place in the message, or the
    /// element of the resource a resource lost. It carries no value of the
    /// message.
    #[must_use]
    pub fn place(&self) -> String {
        match self {
            Self::Parse(unplaced) => unplaced
                .location()
                .map_or_else(|| String::from("MSH[1]"), ToString::to_string),
            Self::BaseTyped { at, .. }
            | Self::CodeNeeded { at, .. }
            | Self::CodeSystemUnresolved { at, .. }
            | Self::ComponentsDropped { at, .. }
            | Self::DatatypeAmbiguous { at, .. }
            | Self::DatatypeConflict { at, .. }
            | Self::DatatypeHalf { at, .. }
            | Self::DefectiveAssignment { at, .. }
            | Self::DefectiveCondition { at, .. }
            | Self::FacilityEndpoint { at, .. }
            | Self::FinestSibling { at, .. }
            | Self::GroupPath { at, .. }
            | Self::GroupRenamed { at, .. }
            | Self::HourAlone { at, .. }
            | Self::InvalidValue { at, .. }
            | Self::NarrativeCondition { at, .. }
            | Self::NoDatatypeMap { at, .. }
            | Self::NoSegmentMap { at, .. }
            | Self::NoTerminology { at, .. }
            | Self::ReferenceRoot { at, .. }
            | Self::RegistryAmbiguous { at, .. }
            | Self::RepetitionDropped { at, .. }
            | Self::SiblingAmbiguous { at, .. }
            | Self::SiblingUnresolved { at, .. }
            | Self::Superseded { at, .. }
            | Self::Supplemented { at, .. }
            | Self::Unconvertible { at, .. }
            | Self::UnevaluableAssignment { at, .. }
            | Self::UnevaluableCondition { at, .. }
            | Self::UnknownElement { at, .. }
            | Self::UnmappedComponent { at, .. }
            | Self::UnmappedField { at, .. }
            | Self::UnmappedSegment { at, .. }
            | Self::UnplacedInstance { at, .. }
            | Self::Unregistered { at, .. }
            | Self::AuthorityContradicted { at, .. }
            | Self::UnresolvedTable { at, .. }
            | Self::UnsupportedAssignment { at, .. }
            | Self::UnsupportedCondition { at, .. }
            | Self::UnsupportedShape { at, .. }
            | Self::UnsupportedTarget { at, .. }
            | Self::ResourceUncoded { at, .. }
            | Self::Untranslated { at, .. }
            | Self::UntypedTarget { at, .. }
            | Self::Unwritable { at, .. }
            | Self::ValueChild { at, .. }
            | Self::ValueLost { at, .. }
            | Self::VersionTyped { at, .. } => at.to_string(),
            Self::MissingRequired { element, .. } | Self::DanglingReference { element, .. } => {
                element.clone()
            }
            Self::TextRange { full_url } | Self::AmountNotKnown { full_url } => full_url.clone(),
            Self::Undecodable { resource, .. } | Self::EntryUnwritable { resource, .. } => {
                resource.clone()
            }
        }
    }

    /// Returns whether something of the message did not reach the Bundle,
    /// `false` for an outcome that only tells how the run carried it.
    ///
    /// A code without a translation is kept as sent, so what is lost with one
    /// has an outcome of its own ([`Self::CodeNeeded`], [`Self::MissingRequired`]).
    #[must_use]
    pub const fn is_loss(&self) -> bool {
        !matches!(
            self,
            Self::Parse(
                Unplaced::EarlierVersion { .. }
                    | Unplaced::VersionSelected { .. }
                    | Unplaced::MissingRequiredField { .. }
                    | Unplaced::OtherStructure { .. }
                    | Unplaced::WithdrawnStructure { .. }
                    | Unplaced::UnreadPrecision { .. }
            ) | Self::Supplemented { .. }
                | Self::AuthorityContradicted { .. }
                | Self::DatatypeHalf { .. }
                | Self::ReferenceRoot { .. }
                | Self::ValueChild { .. }
                | Self::FinestSibling { .. }
                | Self::FacilityEndpoint { .. }
                | Self::VersionTyped { .. }
                | Self::BaseTyped { .. }
                | Self::GroupPath { .. }
                | Self::GroupRenamed { .. }
                | Self::HourAlone { .. }
                | Self::Untranslated { .. }
                | Self::CodeSystemUnresolved { .. }
                | Self::TextRange { .. }
        )
    }

    /// Returns a short name of the outcome's kind, for a count.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Parse(unplaced) => unplaced.kind(),
            Self::Supplemented { .. } => "supplemented",
            Self::UnmappedSegment { .. } => "unmapped-segment",
            Self::UnmappedField { .. } => "unmapped-field",
            Self::UnmappedComponent { .. } => "unmapped-component",
            Self::NarrativeCondition { .. } => "narrative-condition",
            Self::UnsupportedCondition { .. } => "unsupported-condition",
            Self::DefectiveCondition { .. } => "defective-condition",
            Self::UnevaluableCondition { .. } => "unevaluable-condition",
            Self::UnsupportedTarget { .. } => "unsupported-target",
            Self::UnsupportedShape { .. } => "unsupported-shape",
            Self::UnsupportedAssignment { .. } => "unsupported-assignment",
            Self::DefectiveAssignment { .. } => "defective-assignment",
            Self::UnevaluableAssignment { .. } => "unevaluable-assignment",
            Self::NoSegmentMap { .. } => "no-segment-map",
            Self::NoDatatypeMap { .. } => "no-datatype-map",
            Self::DatatypeConflict { .. } => "datatype-conflict",
            Self::DatatypeAmbiguous { .. } => "datatype-ambiguous",
            Self::DatatypeHalf { .. } => "datatype-half",
            Self::ReferenceRoot { .. } => "reference-root",
            Self::ValueChild { .. } => "value-child",
            Self::UnresolvedTable { .. } => "unresolved-table",
            Self::NoTerminology { .. } => "no-terminology",
            Self::Untranslated { .. } => "untranslated",
            Self::CodeNeeded { .. } => "code-needed",
            Self::ResourceUncoded { .. } => "resource-uncoded",
            Self::Unconvertible { .. } => "unconvertible",
            Self::HourAlone { .. } => "hour-alone",
            Self::UntypedTarget { .. } => "untyped-target",
            Self::RepetitionDropped { .. } => "repetition-dropped",
            Self::UnplacedInstance { .. } => "unplaced-instance",
            Self::FinestSibling { .. } => "finest-sibling",
            Self::SiblingUnresolved { .. } => "sibling-unresolved",
            Self::SiblingAmbiguous { .. } => "sibling-ambiguous",
            Self::ComponentsDropped { .. } => "components-dropped",
            Self::UnknownElement { .. } => "unknown-element",
            Self::Unwritable { .. } => "unwritable",
            Self::Superseded { .. } => "superseded",
            Self::FacilityEndpoint { .. } => "facility-endpoint",
            Self::VersionTyped { .. } => "version-typed",
            Self::BaseTyped { .. } => "base-typed",
            Self::GroupPath { .. } => "group-path",
            Self::GroupRenamed { .. } => "group-renamed",
            Self::InvalidValue { .. } => "invalid-value",
            Self::MissingRequired { .. } => "missing-required",
            Self::Undecodable { .. } => "undecodable",
            Self::DanglingReference { .. } => "dangling-reference",
            Self::ValueLost { .. } => "value-lost",
            Self::TextRange { .. } => "text-range",
            Self::AmountNotKnown { .. } => "amount-not-known",
            Self::EntryUnwritable { .. } => "entry-unwritable",
            Self::Unregistered { .. } => "unregistered",
            Self::RegistryAmbiguous { .. } => "registry-ambiguous",
            Self::AuthorityContradicted { .. } => "authority-contradicted",
            Self::CodeSystemUnresolved { .. } => "code-system-unresolved",
        }
    }
}
