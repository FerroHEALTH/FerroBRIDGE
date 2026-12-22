// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIRPath a map embeds, evaluated by `ferrobridge-fhirpath` over the
//! map's variables.
//!
//! A map names its variables bare (`where a.length() <= 20`, FHIR R4
//! §7.8.0.8.1), and FHIRPath names an environment variable with `%`
//! (FHIRPath N1 §2.9.1), so each bare identifier that names a variable and
//! is no member or function name is read as that variable. A logical-model
//! instance carries no FHIR type, so its values are untyped nodes, whose
//! members are read from the JSON.

use ferrobridge_fhirpath::eval::error::EvalError;
use ferrobridge_fhirpath::eval::limits::{Limit, Limits};
use ferrobridge_fhirpath::eval::{Environment, Focus};
use ferrobridge_fhirpath::expression::Expression;
use ferrobridge_fhirpath::model::r4::R4;
use ferrobridge_fhirpath::value::{Collection, Item};
use fhir_types::codec::{Number, Object, Value};

/// Why an embedded expression failed, naming no value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ExpressionError {
    /// The expression does not parse.
    #[error("the FHIRPath expression `{0}` does not parse")]
    Parse(String),
    /// The evaluation failed.
    #[error("the FHIRPath expression `{0}` failed")]
    Evaluate(String),
    /// The result holds an item no JSON value carries.
    #[error("the FHIRPath expression `{0}` answered an item no element holds")]
    Result(String),
    /// A condition answered more than one item.
    #[error("the condition `{0}` answered more than one item")]
    NotSingleton(String),
    /// The evaluation passed one of the bounds of `[fhirpath]`.
    #[error("the FHIRPath expression `{expression}` passed its bound of {bound} {limit}")]
    Limit {
        /// The expression.
        expression: String,
        /// The bound passed.
        limit: Limit,
        /// Its value.
        bound: u64,
    },
}

/// Returns `text` with every bare identifier that is one of `variables`
/// written as `%identifier`.
fn bind(text: &str, variables: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut previous: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        if c == '\'' || c == '`' || c == '"' {
            let length = rest
                .char_indices()
                .skip(1)
                .scan(false, |escaped, (index, current)| {
                    let end = !*escaped && current == c;
                    *escaped = !*escaped && current == '\\';
                    Some((index, end))
                })
                .find(|(_, end)| *end)
                .map_or(rest.len(), |(index, _)| index + c.len_utf8());
            out.push_str(rest.get(..length).unwrap_or(rest));
            previous = Some(c);
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let length = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let word = rest.get(..length).unwrap_or_default();
            let after = rest.get(length..).unwrap_or_default().trim_start();
            let member = matches!(previous, Some('.' | '%' | '$'));
            if !member && !after.starts_with('(') && variables.contains(&word) {
                out.push('%');
            }
            out.push_str(word);
            previous = word.chars().last();
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }
        out.push(c);
        if !c.is_whitespace() {
            previous = Some(c);
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
    out
}

/// A variable an expression reads: its name, its value and, for a value of a
/// FHIR R4 type, that type.
pub type Variable<'a> = (&'a str, &'a Value, Option<&'a str>);

/// Returns whether `type_name` is a FHIR R4 resource, datatype or primitive.
#[must_use]
pub fn is_r4_type(type_name: &str) -> bool {
    let schemas = &fhir_types::r4::schema::SCHEMAS;
    schemas.type_of(type_name).is_some() || schemas.primitive_base_of(type_name).is_some()
}

/// Evaluates `text` on `focus` with `variables` bound by name, within
/// `limits`, and returns its result as JSON values.
///
/// A value of a FHIR R4 type is read with its R4 definition, so a choice
/// element is named by its stem (FHIR R4 §2.9.1.1); any other value is an
/// untyped node.
///
/// # Errors
/// Returns [`ExpressionError`] when the expression does not parse, fails,
/// or answers an item no JSON value carries.
pub fn evaluate(
    text: &str,
    focus: Option<(&Value, Option<&str>)>,
    variables: &[Variable<'_>],
    limits: Limits,
) -> Result<Vec<Value>, ExpressionError> {
    let names: Vec<&str> = variables.iter().map(|(name, _, _)| *name).collect();
    let expression = Expression::parse(&bind(text, &names))
        .map_err(|_parse| ExpressionError::Parse(text.to_owned()))?;
    let member =
        Expression::parse("v").map_err(|_parse| ExpressionError::Parse(text.to_owned()))?;
    let this =
        Expression::parse("$this").map_err(|_parse| ExpressionError::Parse(text.to_owned()))?;
    let wrap = |value: &Value| {
        let mut object = Object::new();
        object.insert(String::from("v"), value.clone());
        Value::Object(object)
    };
    let holders: Vec<(&str, Value)> = variables
        .iter()
        .map(|(name, value, _)| (*name, wrap(value)))
        .collect();
    let focus_holder = focus.map(|(value, _)| wrap(value));
    let mut environment = Environment::new(&R4).with_limits(limits);
    for ((name, holder), (_, value, typed)) in holders.iter().zip(variables) {
        let collection = match typed {
            Some(type_name) => typed_items(&this, value, type_name, text)?,
            None => items(&member, holder, text)?,
        };
        environment = environment.with_variable(*name, collection);
    }
    let context = match (focus, &focus_holder) {
        (Some((value, Some(type_name))), _) => {
            Focus::items(typed_items(&this, value, type_name, text)?, None)
        }
        (_, Some(holder)) => Focus::items(items(&member, holder, text)?, None),
        (_, None) => Focus::none(),
    };
    let result = expression
        .evaluate(&environment, context)
        .map_err(|failed| match failed {
            EvalError::Limit { limit, bound } => ExpressionError::Limit {
                expression: text.to_owned(),
                limit,
                bound,
            },
            _ => ExpressionError::Evaluate(text.to_owned()),
        })?;
    result
        .iter()
        .map(|item| to_value(item).ok_or_else(|| ExpressionError::Result(text.to_owned())))
        .collect()
}

/// Returns the items the member `v` of `holder` reads.
fn items<'a>(
    member: &Expression,
    holder: &'a Value,
    text: &str,
) -> Result<Collection<'a>, ExpressionError> {
    member
        .evaluate(&Environment::new(&R4), Focus::resource(holder))
        .map_err(|_failed| ExpressionError::Evaluate(text.to_owned()))
}

/// Returns `value` as one item of the FHIR R4 type `type_name`: a resource
/// as itself (its `resourceType` names it), any other value as an element.
fn typed_items<'a>(
    this: &Expression,
    value: &'a Value,
    type_name: &str,
    text: &str,
) -> Result<Collection<'a>, ExpressionError> {
    let focus = if value.get("resourceType").is_some() {
        Focus::resource(value)
    } else {
        Focus::element(value, type_name, value)
    };
    this.evaluate(&Environment::new(&R4), focus)
        .map_err(|_failed| ExpressionError::Evaluate(text.to_owned()))
}

/// Returns `item` as a JSON value.
fn to_value(item: &Item<'_>) -> Option<Value> {
    Some(match item {
        Item::Boolean(flag) => Value::Bool(*flag),
        Item::String(text) => Value::String(text.clone()),
        Item::Integer(number) => Value::Number(Number::from(*number)),
        Item::Decimal(number) => Value::Number(number.to_string().parse().ok()?),
        Item::Date(date) => Value::String(date.to_string()),
        Item::DateTime(instant) => Value::String(instant.to_string()),
        Item::Time(time) => Value::String(time.to_string()),
        Item::Node(node) => node.json()?.clone(),
        _ => return None,
    })
}

/// Returns whether `values`, the result of the condition `text`, holds.
///
/// An empty result does not, a single boolean is itself, and a single item
/// of any other type is true (FHIRPath N1 §4.5, singleton evaluation of
/// collections).
///
/// # Errors
/// Returns [`ExpressionError::NotSingleton`] for more than one item, which
/// N1 §4.5 makes an error.
pub fn holds(text: &str, values: &[Value]) -> Result<bool, ExpressionError> {
    match values {
        [] => Ok(false),
        [Value::Bool(flag)] => Ok(*flag),
        [_] => Ok(true),
        _ => Err(ExpressionError::NotSingleton(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::bind;

    #[test]
    fn a_bare_variable_becomes_an_environment_variable() {
        assert_eq!(
            "%a.length() <= 20 and %b = 'a' and length()",
            bind(
                "a.length() <= 20 and b = 'a' and length()",
                &["a", "b", "length"]
            )
        );
        assert_eq!("x.a = 'a b'", bind("x.a = 'a b'", &["a"]));
        assert_eq!("%m < 2", bind("m < 2", &["m"]));
    }
}
