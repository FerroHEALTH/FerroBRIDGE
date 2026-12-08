# ferrobridge-fhirpath

The FHIRPath evaluator, hand-written over the lexical document model and the
generated element table of `fhir-types`. The oracles are FHIRPath Normative
Release 2.0.0 (<https://hl7.org/fhirpath/N1/>, never the unversioned URL,
which serves 3.0.0) with its ANTLR grammar as the source of truth for syntax,
and the FHIR R4 FHIRPath page (<https://hl7.org/fhir/R4/fhirpath.html>
§2.9.1 to §2.9.3) for the variables, the functions and the `~` changes FHIR
adds. Other FHIRPath engines are prior art only.

## The document model is `fhir_types::codec::Value`

Every document this crate reads is the lexical `Value` of `fhir-types`, so a
decimal keeps the text it was written in and becomes a `rust_decimal` value
without passing through a float. A decimal that value cannot hold with its
stated precision, such as `1e999999999`, becomes a `value::scaled::Scaled`
in its exponent form: it compares exactly, every computation on it is empty
(N1 §6.6), and `toString()` refuses one too long to write out. Never
introduce a second JSON model.

## The element table is the type source, behind `model::Model`

What an element is, which types a choice admits and where a content reference
lands come from `fhir_types::schema::Schemas`; `model::r4::R4` is the R4
table, and another version plugs in by implementing `Model` over its own.
`Model::base` reads each type's base from the table (`Schemas::base_of`), so
`is`, `as` and `ofType` see `Age` as a `Quantity` and `Patient` as a
`DomainResource` and a `Resource`, the abstract types included; a gap in the
table is a generator change, never a constant here. A FHIR primitive maps
onto the system types by the table of R4 §2.9.1.2: `date` is a
`System.DateTime`, and no FHIR primitive is of a system type for `is`.
`is` walks a primitive up the base the table names for it
(`Schemas::primitive_base_of`, `model::specializes`), so `code` is a
`string` and an `Element` (N1 §6.3.1); `ofType()` and `as` keep every
primitive an independent type (`model::is_a`, R4 §2.9.1.5).

## Strict, and an error is never an empty result

A member no type of the input defines, a leading type name that is not the
context's, a function N1 and R4 do not define, an unresolvable type
specifier and every singleton breach of N1 §4.5 are typed errors. A function
of a later FHIRPath release (`lowBoundary()`, `sort()`, `trim()`) is not
defined by default: N1 is the version R4 cites. The thirteen FHIRPath 3.0.0
STU functions are admitted only behind
`Environment::with_fhirpath_stu3_functions` (`docs/architecture.md` §15).
A `System.Quantity` answers `value` (a Decimal) and `unit` (a String: the
UCUM code, or the calendar keyword as its string form writes it), and any
other member of one is `EvalError::UnknownElement`, since N1 §4.1.8 gives
it those two and no more. Navigation over the other system values, untyped
nodes and the results of `children()`, `descendants()` and `resolve()`
stays lenient, as N1 §11 says a compiler cannot type them.
`Environment::with_strict_ordering` refuses `first()`, `last()`, `tail()`,
`skip()`, `take()` and the indexer over a collection derived from
`children()` or `descendants()` (`EvalError::Unordered`, N1 §3.1); it is off
by default, and `eval::order` decides from the syntax tree which input is
unordered.

A choice element is typed by every type it admits (R4 §2.9.1.1). The static
check of a path from a choice element, or of an expression whose context is
one (`Expression::check_any` over `model::path_types`), accepts a member any
admitted type defines. On an occurrence of a choice element, reached through
it or named with `Focus::defined_by`, a member another admitted type defines
and its own type lacks navigates to empty (N1 §3.2 "all kinds of value", §4.4);
a member no admitted type defines stays the N1 §3 error.

`Expression::check` is the static half: it follows the reachable FHIR types
and refuses what the model refuses, and passes anything it cannot type. A type
test of the focus narrows it for the operand of `and`, `or`, `implies` and
the branch of `iif()` whose outcome the test fixes, and for the output of
`where()`; a branch no type reaches refuses nothing.

## Every evaluation is bounded

N1 sets no resource limits, so the bounds are our own design. `parse`
refuses brackets nested past `MAX_NESTING` and more than `MAX_OPERATORS`
operators, invocations and brackets, which bounds the syntax tree. Every
evaluation runs within the `eval::limits::Limits` its `Environment` carries:
`Engine::eval` counts each node as an operation and a level of nesting and
refuses an oversized result, and a function that can build far past a bound
from bounded inputs (`select()`, `repeat()`, `replace()`,
`replaceMatches()`, `split()`, `toChars()`, `join()`) checks before or while
it builds. A comparison a collection function makes counts as an operation
(`subsetOf()`, `intersect()`, `exclude()`, `repeat()`, `~`). Passing a bound is
`EvalError::Limit`, never a partial or empty result. Recursion over the tree
(`Engine::eval`, `check`) runs through `eval::limits::grow`, which grows the
stack on the heap, because an overflow aborts the process.

## What an evaluation calls out to is a seam

`seam` holds the traits the caller supplies; `Environment::with_*` installs
them. With no seam, the function is `EvalError::NoSeam`; a seam's failure is
`EvalError::Seam` with the failure as its source. `htmlChecks()` and
`checkModifiers()` need no seam.

## Settled decisions are `// NOTE:` comments at their site

Comparison across precisions walks the components as N1 §6.1.1's equality
does; a datetime with an offset and one without compare as unknown; the
fixed-length UCUM time units count as calendar durations in date arithmetic
while `'mo'` and `'a'` are refused; a quoted calendar keyword is a calendar
unit (N1 §4.1.8); transcendental results keep 8 decimal places; `now()` reads
UTC; `trace()` logs shapes, never values; `iif()` keeps the surrounding
`$index` and `$total`. Change one only with a citation.

## Tests

`tests/it/conformance.rs` runs the vendored HL7 FHIRPath test suite
(`docs/specs/fhirpath-tests/`) as two corpora, never special-casing a test
by name: `fhirpath-r4` in the default N1 environment, and `fhirpath-r4-stu3`
for the cases that use a 3.0.0 STU function, routed by function name and run
with the opt-in. A group the suite marks `mode="custom"` (`documentFunctions`)
is in neither corpus. `tests/it/constraints.rs` parses every invariant of the vendored
packages and checks the R4 core ones against their elements; an invariant a
package publishes with a defect is an expected refusal with the evidence.
The same sweep checks the STU3 core invariants against `model::stu3::Stu3`.
Fixtures are synthetic.
