// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! String manipulation (N1 §5.6). Positions and lengths count characters,
//! never bytes.

use regex::{Regex, RegexBuilder};

use super::Call;
use crate::eval::convert::{integer, string};
use crate::eval::error::EvalError;
use crate::value::{Collection, Item};

/// The names this module defines, with their admitted argument counts.
const FUNCTIONS: [(&str, usize, usize, &str); 12] = [
    ("indexOf", 1, 1, "1"),
    ("substring", 1, 2, "1 or 2"),
    ("startsWith", 1, 1, "1"),
    ("endsWith", 1, 1, "1"),
    ("contains", 1, 1, "1"),
    ("upper", 0, 0, "no"),
    ("lower", 0, 0, "no"),
    ("replace", 2, 2, "2"),
    ("matches", 1, 1, "1"),
    ("replaceMatches", 2, 2, "2"),
    ("length", 0, 0, "no"),
    ("toChars", 0, 0, "no"),
];

/// Compiles a pattern in the single-line, case-sensitive mode N1 §5.6.9
/// asks for.
fn compile(pattern: &str) -> Result<Regex, EvalError> {
    RegexBuilder::new(pattern)
        .dot_matches_new_line(true)
        .build()
        .map_err(|source| EvalError::Regex {
            pattern: String::from(pattern),
            source,
        })
}

/// Calls the function when this module defines it.
pub(super) fn call<'a>(call: &Call<'_, '_, 'a>) -> Result<Option<Collection<'a>>, EvalError> {
    let Some((_, min, max, expected)) = FUNCTIONS.iter().find(|(name, ..)| *name == call.name)
    else {
        return Ok(None);
    };
    call.arity(*min, *max, expected)?;
    let model = call.model();
    let Some(text) = string(model, &call.input, call.name)? else {
        return Ok(Some(Vec::new()));
    };
    let text_arg = |index: usize| -> Result<Option<String>, EvalError> {
        string(model, &call.arg_or_empty(index)?, call.name)
    };
    let some = |item: Item<'a>| Ok(Some(vec![item]));
    let none = || Ok(Some(Vec::new()));
    match call.name {
        "indexOf" => {
            let Some(part) = text_arg(0)? else {
                return none();
            };
            let index = text.find(&part).map_or(-1, |byte| {
                super::length(text.get(..byte).map_or(0, |head| head.chars().count()))
            });
            some(Item::Integer(index))
        }
        "substring" => {
            let Some(start) = integer(model, &call.arg_or_empty(0)?, call.name)? else {
                return none();
            };
            let length = integer(model, &call.arg_or_empty(1)?, call.name)?;
            let count = text.chars().count();
            let Ok(start) = usize::try_from(start) else {
                return none();
            };
            if start >= count {
                return none();
            }
            let taken: String = match length {
                Some(length) => text
                    .chars()
                    .skip(start)
                    .take(usize::try_from(length.max(0)).unwrap_or(0))
                    .collect(),
                None => text.chars().skip(start).collect(),
            };
            some(Item::String(taken))
        }
        "startsWith" | "endsWith" | "contains" => {
            let Some(part) = text_arg(0)? else {
                return none();
            };
            some(Item::Boolean(match call.name {
                "startsWith" => text.starts_with(&part),
                "endsWith" => text.ends_with(&part),
                _ => text.contains(&part),
            }))
        }
        "upper" => some(Item::String(text.to_uppercase())),
        "lower" => some(Item::String(text.to_lowercase())),
        "replace" => {
            let (Some(pattern), Some(substitution)) = (text_arg(0)?, text_arg(1)?) else {
                return none();
            };
            some(Item::String(replace(call, &text, &pattern, &substitution)?))
        }
        "matches" => {
            let Some(pattern) = text_arg(0)? else {
                return none();
            };
            some(Item::Boolean(compile(&pattern)?.is_match(&text)))
        }
        "replaceMatches" => {
            let (Some(pattern), Some(substitution)) = (text_arg(0)?, text_arg(1)?) else {
                return none();
            };
            // NOTE: N1 §5.6.10 is silent on an empty pattern; no specification governs
            // this: our own design, the input comes back unchanged as the HL7 test suite expects.
            if pattern.is_empty() {
                return some(Item::String(text));
            }
            some(Item::String(replace_matches(
                call,
                &compile(&pattern)?,
                &text,
                &substitution,
            )?))
        }
        "length" => some(Item::Integer(super::length(text.chars().count()))),
        _ => {
            call.engine.admit_count(text.chars().count())?;
            Ok(Some(
                text.chars().map(|c| Item::String(c.to_string())).collect(),
            ))
        }
    }
}

/// `text` with every occurrence of `pattern` replaced by `substitution`
/// (N1 §5.6.8), refused before it is built when it would pass
/// [`crate::eval::limits::Limits::string_bytes`].
fn replace(
    call: &Call<'_, '_, '_>,
    text: &str,
    pattern: &str,
    substitution: &str,
) -> Result<String, EvalError> {
    let found = if pattern.is_empty() {
        text.chars().count().saturating_add(1)
    } else {
        text.matches(pattern).count()
    };
    call.engine.admit_string(
        text.len()
            .saturating_sub(found.saturating_mul(pattern.len()))
            .saturating_add(found.saturating_mul(substitution.len())),
    )?;
    Ok(text.replace(pattern, substitution))
}

/// `text` with every match of `pattern` replaced by `substitution`, its
/// group references expanded, refused as soon as it passes
/// [`crate::eval::limits::Limits::string_bytes`].
fn replace_matches(
    call: &Call<'_, '_, '_>,
    pattern: &Regex,
    text: &str,
    substitution: &str,
) -> Result<String, EvalError> {
    let mut out = String::new();
    let mut last = 0;
    for captures in pattern.captures_iter(text) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        out.push_str(text.get(last..whole.start()).unwrap_or_default());
        captures.expand(substitution, &mut out);
        call.engine.admit_string(out.len())?;
        last = whole.end();
    }
    out.push_str(text.get(last..).unwrap_or_default());
    call.engine.admit_string(out.len())?;
    Ok(out)
}
