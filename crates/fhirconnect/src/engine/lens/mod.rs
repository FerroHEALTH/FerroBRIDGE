// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The data-type converters, written once and run both ways.
//!
//! FHIRconnect declares its mappings bidirectional, so a converter written
//! twice is two chances to disagree. Each cell of the specification's
//! data-type chapter
//! (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/data-type/`)
//! is one [`Lens`] instead: [`Lens::get`] reads the openEHR value into the
//! FHIR element and [`Lens::put`] writes the FHIR element back, and the two
//! are tested against each other as the well-behaved-lens laws (`GetPut` and
//! `PutGet`, Weber and Ho, J Healthc Inform Res 2020,
//! <https://doi.org/10.1007/s41666-019-00065-0>).
//!
//! # What a lens may drop and what it must refuse
//!
//! Every data-type table marks some attributes `-` on one side: the other
//! model has no counterpart for them. Two things follow, and they are
//! different.
//!
//! An attribute the table declares to have no counterpart is **carried, not
//! refused**. [`Lens::put`] takes the openEHR value the target already holds,
//! so the attributes FHIR cannot express survive the round trip through the
//! composition. The CDR is the system of record
//! (`docs/architecture.md` §4.6), and `DV_TEXT.language` is not an element
//! the program failed to map: it is an attribute the cell declares FHIR does
//! not have.
//!
//! A value whose meaning the target would **falsify** is refused with a typed
//! [`LensError`]. This is the strict-coercion rule of `docs/architecture.md`
//! §4.4, and the line between the two cases is FerroBRIDGE's own: no
//! specification governs it.
//!
//! A `TERM_MAPPING` whose `match` is not `=` sits between the two. Its page
//! calls the other operators "not mappable to FHIR", so [`Lens::get`] writes
//! no `Coding` for it, which would assert an equivalence the data denies, and
//! [`Lens::withheld`] names it so the engine declares the loss; the rest of
//! the value converts, and [`Lens::put`] carries the mapping back from the
//! value the target holds.

pub mod boolean;
pub mod code_phrase;
pub mod coded_text;
pub mod count;
pub mod date;
pub mod date_time;
pub mod duration;
pub mod encapsulated;
pub mod interval;
pub mod null_flavour;
pub mod number;
pub mod ordinal;
pub mod party;
pub mod party_ref;
pub mod proportion;
pub mod quantity;
pub mod range;
pub mod scalar;
pub mod string;
pub mod term_mapping;
pub mod text;
pub mod time;
pub mod uid;
pub mod uri;

use core::fmt;

use crate::engine::lens::date_time::InstantShortfall;
use crate::engine::lens::term_mapping::Withheld;
use crate::model::ast::keyword::Direction;

/// Builds a `DV_QUANTIFIED` descendant of the given fields, taking the
/// reference-range attributes no data-type table maps from the held value.
///
/// `normal_status`, `normal_range`, `other_reference_ranges` and
/// `magnitude_status` are `-` in every quantified table, so the fields
/// passed are the ones the cell writes and `accuracy`, whose type differs by
/// RM class.
macro_rules! quantified {
    ($kind:ident, $existing:expr, { $($field:ident $(: $value:expr)?),+ $(,)? }) => {{
        let existing = $existing;
        $kind {
            normal_status: existing.and_then(|held| held.normal_status.clone()),
            normal_range: existing.and_then(|held| held.normal_range.clone()),
            other_reference_ranges: existing.and_then(|held| held.other_reference_ranges.clone()),
            magnitude_status: existing.and_then(|held| held.magnitude_status.clone()),
            $($field $(: $value)?),+
        }
    }};
}

pub(crate) use quantified;

/// One data-type cell of the specification's chapter, run both ways.
///
/// `O` is the openEHR reference-model value and `F` the FHIR element. One
/// type may carry several cells, which is why the two sides are parameters
/// rather than associated types: `DV_TEXT` has a `string` cell, a `Coding`
/// cell and a `CodeableConcept` cell, and the same lens implements all three.
pub trait Lens<O, F> {
    /// Names the cell, for a diagnostic and for the recorded fallbacks.
    fn cell(&self) -> &'static str;

    /// Reads the openEHR value into the FHIR element.
    ///
    /// # Errors
    ///
    /// Returns [`LensError`] when the value cannot be carried into the FHIR
    /// element without falsifying it.
    fn get(&self, source: &O) -> Result<F, LensError>;

    /// Writes the FHIR element back into an openEHR value.
    ///
    /// `existing` is the value the target already holds, when the mapping
    /// overwrites one. The attributes the cell declares FHIR has no
    /// counterpart for are taken from it, which is what makes the round trip
    /// through a composition lossless.
    ///
    /// # Errors
    ///
    /// Returns [`LensError`] when the element does not carry what the openEHR
    /// value requires, or when the cell is not defined in this direction.
    fn put(&self, view: &F, existing: Option<&O>) -> Result<O, LensError>;

    /// The one-way fallbacks [`Lens::put`] takes for this element.
    ///
    /// A fallback is a rule the specification writes for one direction only,
    /// so the value it produces does not return through [`Lens::get`]. The
    /// engine records each one in its outcome rather than leaving the loss
    /// silent (`docs/architecture.md` §4.4).
    fn fallbacks(&self, view: &F) -> Vec<Fallback>;

    /// The term mappings [`Lens::get`] leaves out of the FHIR element.
    ///
    /// A `TERM_MAPPING` whose `match` is not `=` is "not mappable to FHIR"
    /// (`types-of-mappings/data-type/TERM_MAPPING.adoc`), so a cell that
    /// carries `mappings` writes no `Coding` for it and names it here; the
    /// engine records each one as a declared loss. A cell that carries no
    /// `mappings` answers none.
    fn withheld(&self, _source: &O) -> Vec<Withheld> {
        Vec::new()
    }
}

/// One rule a lens applied that runs in one direction only.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fallback {
    cell: &'static str,
    field: &'static str,
}

impl Fallback {
    /// Records a fallback taken in `cell`, filling `field`.
    #[must_use]
    pub const fn new(cell: &'static str, field: &'static str) -> Self {
        Self { cell, field }
    }

    /// Returns the cell the fallback belongs to.
    #[must_use]
    pub const fn cell(&self) -> &'static str {
        self.cell
    }

    /// Returns the attribute the fallback filled.
    #[must_use]
    pub const fn field(&self) -> &'static str {
        self.field
    }
}

impl fmt::Display for Fallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} filled {}", self.cell, self.field)
    }
}

/// Returns what a sender does about an element without `attribute`.
fn to_send(attribute: &str) -> &'static str {
    if attribute == "DV_CODED_TEXT.defining_code" {
        "the record takes a code here and words alone are not enough, so send the element with a \
         `coding` that has a code and its system"
    } else {
        "send the element with it"
    }
}

/// Why a data-type cell refused a value.
///
/// Every variant names the cell and the attribute, so a diagnostic points at
/// the row of the specification table that governs it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LensError {
    /// The source carries nothing for an attribute the target requires.
    #[error(
        "{cell} going {direction} needs {attribute}, which the source does not carry: {}",
        to_send(attribute)
    )]
    Missing {
        /// The cell that refused.
        cell: &'static str,
        /// The attribute of the target that has no source.
        attribute: &'static str,
        /// The direction the cell was run in.
        direction: Direction,
    },
    /// The source carries a shape the target cannot hold.
    #[error("{cell} going {direction} cannot carry {attribute} {found}: {reason}")]
    Shape {
        /// The cell that refused.
        cell: &'static str,
        /// The attribute whose value refused.
        attribute: &'static str,
        /// The value as the diagnostic renders it.
        found: String,
        /// Why the target cannot hold it.
        reason: &'static str,
        /// The direction the cell was run in.
        direction: Direction,
    },
    /// The specification defines the cell in one direction only.
    #[error("{cell} is defined going {defined} only, and was run going {direction}")]
    OneWay {
        /// The cell that refused.
        cell: &'static str,
        /// The direction the specification defines.
        defined: Direction,
        /// The direction the engine ran.
        direction: Direction,
    },
    /// The specification leaves the cell undefined for this input.
    #[error("{cell} going {direction} is not defined for {situation}: {reason}")]
    Undefined {
        /// The cell that refused.
        cell: &'static str,
        /// The input the specification does not resolve.
        situation: &'static str,
        /// What the specification says, and what it leaves open.
        reason: &'static str,
        /// The direction the cell was run in.
        direction: Direction,
    },
    /// The data-type chapter has no row for the pair a mapping names.
    #[error("no data-type cell pairs {rm_type} with {kind} going {direction}")]
    NoCell {
        /// The openEHR class the Web Template node carries.
        rm_type: String,
        /// The FHIR element the mapping names.
        kind: &'static str,
        /// The direction the engine ran.
        direction: Direction,
    },
    /// A `DV_DATE_TIME` going out as an `instant` lacks a part the `instant`
    /// requires.
    #[error("DV_DATE_TIME against instant going openEHR->FHIR needs {shortfall}")]
    NotAnInstant {
        /// What the value lacks.
        shortfall: InstantShortfall,
    },
    /// A `DV_PROPORTION` that is not a percentage, with no named carrier.
    ///
    /// FHIR `Quantity` has no denominator, so only `pk_percent` has a
    /// faithful representation (`docs/architecture.md` §4.4). The engine
    /// never writes the reference engine's `proportion-denominator` and
    /// `proportion-kind` extension URLs, which no specification defines.
    #[error(
        "a DV_PROPORTION of kind {kind} has no faithful FHIR Quantity; \
         name a carrier that holds a denominator"
    )]
    UnrepresentableProportion {
        /// The `PROPORTION_KIND` the value carries.
        kind: i32,
    },
}

impl LensError {
    /// Whether the cell refused what the value says, which another value of its class may not.
    ///
    /// Every other refusal is one of the mapping or of a value that is not whole.
    #[must_use]
    pub const fn is_of_the_value(&self) -> bool {
        match *self {
            Self::Shape { .. }
            | Self::NoCell { .. }
            | Self::NotAnInstant { .. }
            | Self::UnrepresentableProportion { .. } => true,
            Self::Missing { .. } | Self::OneWay { .. } | Self::Undefined { .. } => false,
        }
    }

    /// Returns why the cell refused without the value it refused, for a reader who may not
    /// see that.
    #[must_use]
    pub fn without_value(&self) -> String {
        match *self {
            Self::Shape {
                attribute, reason, ..
            } => format!("{attribute}: {reason}"),
            Self::Missing { .. }
            | Self::OneWay { .. }
            | Self::Undefined { .. }
            | Self::NoCell { .. }
            | Self::NotAnInstant { .. }
            | Self::UnrepresentableProportion { .. } => self.to_string(),
        }
    }
}
