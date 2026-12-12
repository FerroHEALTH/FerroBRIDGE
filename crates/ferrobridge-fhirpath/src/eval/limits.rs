// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The bounds one evaluation runs within.
//!
//! FHIRPath N1 sets no resource limits, so no specification governs these:
//! they are our own design. An expression can ask for unbounded work
//! (`1.repeat($this + 1)`) or a result too large to hold (a `select()` that
//! multiplies a collection ten times over, seven times). The bridge evaluates
//! expressions it did not write: profile invariants from packages, search
//! declarations and structure-map rules. Every evaluation therefore runs
//! within a [`Limits`], and passing one ends it with
//! [`crate::eval::error::EvalError::Limit`]. That is the execution error the
//! HL7 FHIRPath test suite marks `invalid="execution"`.

use std::fmt;

/// The bounds of one evaluation.
///
/// [`Limits::default`] admits a collection of a million items and a string
/// of ten million bytes, so the realistic expressions of profiles and
/// mappings never meet a bound, while the adversarial cases of the HL7 test
/// suite end within seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The operations one evaluation may perform: every node of the syntax
    /// tree evaluated, and every comparison a collection function makes,
    /// counts one.
    pub operations: u64,
    /// The items one collection may hold.
    pub items: usize,
    /// The bytes one string may hold, in UTF-8.
    pub string_bytes: usize,
    /// The rounds one `repeat()` may run (N1 §5.2.3).
    pub repeat_rounds: usize,
    /// How deep evaluations may nest: one level per node of the syntax tree
    /// on the path being evaluated. The default admits every tree the parser
    /// builds, which is at most [`crate::parse::MAX_OPERATORS`] levels deep
    /// plus its leaf.
    pub depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            operations: 10_000_000,
            items: 1_000_000,
            string_bytes: 10_000_000,
            repeat_rounds: 1_000,
            depth: 1_024,
        }
    }
}

/// The bound an evaluation passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// [`Limits::operations`].
    Operations,
    /// [`Limits::items`].
    Items,
    /// [`Limits::string_bytes`].
    StringBytes,
    /// [`Limits::repeat_rounds`].
    RepeatRounds,
    /// [`Limits::depth`].
    Depth,
}

impl Limit {
    /// The bound `limits` sets for this kind.
    #[must_use]
    pub fn bound(self, limits: &Limits) -> u64 {
        let size = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
        match self {
            Self::Operations => limits.operations,
            Self::Items => size(limits.items),
            Self::StringBytes => size(limits.string_bytes),
            Self::RepeatRounds => size(limits.repeat_rounds),
            Self::Depth => size(limits.depth),
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Operations => "operations",
            Self::Items => "items in a collection",
            Self::StringBytes => "bytes in a string",
            Self::RepeatRounds => "rounds of repeat()",
            Self::Depth => "nested evaluations",
        })
    }
}

/// Runs `step` of a recursion over the syntax tree on a stack with room for
/// it, growing the stack on the heap when less than the red zone is left.
///
/// The parser bounds the tree (`crate::parse::MAX_OPERATORS`), and the stack
/// a frame of the evaluator takes in an unoptimized build would still
/// overflow a 2 MiB thread stack a few hundred levels down; an overflow
/// aborts the process, which no caller can recover from.
pub(crate) fn grow<R>(step: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, step)
}
