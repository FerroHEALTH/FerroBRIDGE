// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The bounds of an evaluation (`eval::limits`) and of a parse
//! (`parse::MAX_NESTING`, `parse::MAX_OPERATORS`). FHIRPath N1 sets no
//! resource limits, so none of this is spec-governed: each case is an
//! expression written to exhaust an engine, shaped after the `hacker` group of
//! the HL7 FHIRPath test suite, and each must end quickly with a typed error.

use std::thread;
use std::time::{Duration, Instant};

use ferrobridge_fhirpath::eval::error::EvalError;
use ferrobridge_fhirpath::eval::limits::{Limit, Limits};
use ferrobridge_fhirpath::eval::{Environment, Focus};
use ferrobridge_fhirpath::expression::Expression;
use ferrobridge_fhirpath::model::r4::R4;
use ferrobridge_fhirpath::parse::{MAX_NESTING, MAX_OPERATORS, ParseError};
use ferrobridge_fhirpath::value::Item;

/// The longest a bounded case may run, generous for an unoptimized build.
const BOUND: Duration = Duration::from_secs(30);

/// `(1|2|...|10)`.
const TEN: &str = "(1|2|3|4|5|6|7|8|9|10)";

/// Evaluates `text` with no context under `limits`, timing it.
fn run(text: &str, limits: Limits) -> (Result<Vec<Item<'static>>, EvalError>, Duration) {
    let expression = Expression::parse(text).expect("parses");
    let environment = Environment::new(&R4).with_limits(limits);
    let started = Instant::now();
    let result = expression.evaluate(&environment, Focus::none());
    (result, started.elapsed())
}

/// Asserts `text` passes the bound `limit` under the default limits, quickly.
fn refused(text: &str, limit: Limit) {
    let (result, elapsed) = run(text, Limits::default());
    match result {
        Err(EvalError::Limit {
            limit: found,
            bound,
        }) => {
            assert_eq!(found, limit, "{text}");
            assert_eq!(bound, limit.bound(&Limits::default()), "{text}");
        }
        other => panic!("{text} should pass the bound {limit}, gave {other:?}"),
    }
    assert!(elapsed < BOUND, "{text} took {elapsed:?}");
}

/// `n` chained `.select(TEN)` calls on `TEN`.
fn selects(n: usize) -> String {
    let mut text = String::from(TEN);
    for _ in 0..n {
        text.push_str(".select(");
        text.push_str(TEN);
        text.push(')');
    }
    text
}

#[test]
fn a_repeat_that_never_ends_passes_the_round_bound() {
    refused("1.repeat($this + 1)", Limit::RepeatRounds);
}

#[test]
fn a_select_that_multiplies_a_collection_passes_the_item_bound() {
    refused(&format!("{}.count()", selects(7)), Limit::Items);
}

#[test]
fn a_repeat_that_doubles_its_collection_passes_a_bound() {
    let (result, elapsed) = run(
        "(1).repeat(iif($this < 100000000, ($this * 2) | ($this * 2 + 1), {})).count()",
        Limits::default(),
    );
    assert!(
        matches!(result, Err(EvalError::Limit { .. })),
        "gave {result:?}"
    );
    assert!(elapsed < BOUND, "took {elapsed:?}");
}

#[test]
fn nested_repeats_pass_the_operation_bound() {
    refused(
        "(1).repeat(iif($this < 1000, $this + 1, {})).select((1).repeat(iif($this < 1000, $this + 1, {})).select((1).repeat(iif($this < 1000, $this + 1, {})).count()))",
        Limit::Operations,
    );
}

#[test]
fn a_string_doubled_each_round_passes_the_string_bound() {
    refused(
        "('aaaaaaaaaa').repeat(iif($this.length() < 2000000000, $this + $this, {})).count()",
        Limit::StringBytes,
    );
    refused(
        "('aaaaaaaaaa').repeat(iif($this.length() < 2000000000, $this & $this, {})).count()",
        Limit::StringBytes,
    );
}

#[test]
fn a_replace_that_multiplies_a_string_passes_the_string_bound() {
    let replace = ".replace('a', 'aaaaaaaaaa')".repeat(9);
    refused(&format!("'aaaaaaaaaa'{replace}"), Limit::StringBytes);
    let matches = ".replaceMatches('a', 'aaaaaaaaaa')".repeat(9);
    refused(&format!("'aaaaaaaaaa'{matches}"), Limit::StringBytes);
}

#[test]
fn an_aggregate_that_doubles_a_string_passes_the_string_bound() {
    let thirty = (1..=30)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("|");
    refused(
        &format!("({thirty}).aggregate(iif($total.empty(), 'a', $total + $total))"),
        Limit::StringBytes,
    );
}

#[test]
fn a_quadratic_subset_test_passes_the_operation_bound() {
    let million = format!("{}.select($index)", selects(5));
    refused(&format!("{million}.subsetOf({million})"), Limit::Operations);
}

#[test]
fn a_million_distinct_items_are_counted_within_the_bounds() {
    let (result, elapsed) = run(
        &format!("{}.select($index).distinct().count()", selects(5)),
        Limits::default(),
    );
    assert_eq!(result.expect("evaluates"), vec![Item::Integer(1_000_000)]);
    assert!(elapsed < BOUND, "took {elapsed:?}");
}

#[test]
fn a_caller_sets_its_own_bounds() {
    let tight = Limits {
        operations: 50,
        ..Limits::default()
    };
    let (result, _) = run(&format!("{TEN}.select({TEN}).count()"), tight);
    assert!(
        matches!(
            result,
            Err(EvalError::Limit {
                limit: Limit::Operations,
                bound: 50
            })
        ),
        "gave {result:?}"
    );
    let (result, _) = run(&format!("{TEN}.count()"), Limits::default());
    assert_eq!(result.expect("evaluates"), vec![Item::Integer(10)]);
}

#[test]
fn brackets_nested_past_the_bound_are_refused_at_parse() {
    let text = format!(
        "{}1{}",
        "(".repeat(MAX_NESTING + 1),
        ")".repeat(MAX_NESTING + 1)
    );
    assert!(
        matches!(
            Expression::parse(&text),
            Err(ParseError::Nesting {
                limit: MAX_NESTING,
                ..
            })
        ),
        "nested parentheses"
    );
    let calls = format!("{}true{}", "iif(".repeat(5_000), ", 1, 2)".repeat(5_000));
    assert!(matches!(
        Expression::parse(&calls),
        Err(ParseError::Nesting { .. })
    ));
    let within = format!("{}1{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
    assert!(Expression::parse(&within).is_ok());
}

#[test]
fn a_chain_past_the_operator_bound_is_refused_at_parse() {
    let nots = format!("true{}", ".not()".repeat(10_000));
    assert!(matches!(
        Expression::parse(&nots),
        Err(ParseError::Operators {
            limit: MAX_OPERATORS,
            ..
        })
    ));
    let sum = format!("1{}", " + 1".repeat(20_000));
    assert!(matches!(
        Expression::parse(&sum),
        Err(ParseError::Operators { .. })
    ));
}

#[test]
fn the_deepest_expression_the_parser_admits_runs_on_a_small_stack() {
    // A chain at the operator bound is the deepest syntax tree a parse can build; it is
    // parsed, evaluated and dropped on a thread with a 2 MiB stack, the size a test or a
    // runtime worker thread gets.
    let handle = thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let sum = format!("1{}", " + 1".repeat(MAX_OPERATORS));
            let expression = Expression::parse(&sum).expect("parses at the bound");
            let result = expression.evaluate(&Environment::new(&R4), Focus::none());
            let total = i64::try_from(MAX_OPERATORS + 1).expect("fits");
            assert_eq!(result.expect("evaluates"), vec![Item::Integer(total)]);
            let shallow = Limits {
                depth: 100,
                ..Limits::default()
            };
            let result =
                expression.evaluate(&Environment::new(&R4).with_limits(shallow), Focus::none());
            assert!(
                matches!(
                    result,
                    Err(EvalError::Limit {
                        limit: Limit::Depth,
                        bound: 100
                    })
                ),
                "gave {result:?}"
            );
            let nots = format!("true{}", ".not()".repeat(MAX_OPERATORS.div_euclid(2)));
            let expression = Expression::parse(&nots).expect("parses at the bound");
            let result = expression.evaluate(&Environment::new(&R4), Focus::none());
            assert_eq!(result.expect("evaluates"), vec![Item::Boolean(true)]);
        })
        .expect("spawns");
    handle.join().expect("stays within its stack");
}
