// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIRPath a map embeds runs within the `[fhirpath]` bounds, and an
//! expression that passes one is refused with the bound it passed.

use ferrobridge_fhirpath::eval::limits::{Limit, Limits};
use ferrobridge_server::structuremap::expression::{ExpressionError, evaluate};
use fhir_types::codec::{Number, Value};

#[test]
fn an_expression_past_a_bound_is_refused_with_that_bound() {
    let refused = evaluate("1.repeat($this + 1)", None, &[], Limits::default());
    assert_eq!(
        refused,
        Err(ExpressionError::Limit {
            expression: String::from("1.repeat($this + 1)"),
            limit: Limit::RepeatRounds,
            bound: 1_000,
        })
    );
}

#[test]
fn the_engine_evaluates_within_the_bounds_it_is_given() {
    let tight = Limits {
        items: 5,
        ..Limits::default()
    };
    let text = "(1|2|3).select(1|2|3).count()";
    assert_eq!(
        evaluate(text, None, &[], Limits::default()),
        Ok(vec![Value::Number(Number::from(9_i64))])
    );
    assert!(matches!(
        evaluate(text, None, &[], tight),
        Err(ExpressionError::Limit {
            limit: Limit::Items,
            bound: 5,
            ..
        })
    ));
}
