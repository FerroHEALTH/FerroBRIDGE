// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What PostgreSQL reported, without a value of the row it refused.

use std::fmt;

/// A failed statement, by what names it and never by what it wrote.
///
/// `tokio_postgres` prints PostgreSQL's DETAIL, which holds the whole refused
/// row or the key of it, and its message can quote a value, so a refusal keeps
/// the SQLSTATE and the names of the objects (PostgreSQL 18 documentation,
/// §54.8, Error and Notice Message Fields).
#[derive(Debug)]
#[non_exhaustive]
pub enum DatabaseError {
    /// PostgreSQL refused the statement.
    Refused(Box<RefusedStatement>),
    /// The client failed: the connection broke, or a value did not convert.
    Client(tokio_postgres::Error),
}

/// What names a statement PostgreSQL refused.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RefusedStatement {
    /// The SQLSTATE.
    pub code: String,
    /// The table the refusal names.
    pub table: Option<String>,
    /// The column the refusal names.
    pub column: Option<String>,
    /// The constraint the refusal names.
    pub constraint: Option<String>,
}

impl From<tokio_postgres::Error> for DatabaseError {
    fn from(error: tokio_postgres::Error) -> Self {
        match error.as_db_error() {
            Some(refused) => Self::Refused(Box::new(RefusedStatement {
                code: refused.code().code().to_owned(),
                table: refused.table().map(str::to_owned),
                column: refused.column().map(str::to_owned),
                constraint: refused.constraint().map(str::to_owned),
            })),
            None => Self::Client(error),
        }
    }
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refused) => {
                write!(f, "SQLSTATE {}", refused.code)?;
                if let Some(condition) = condition(&refused.code) {
                    write!(f, " ({condition})")?;
                }
                for (kind, name) in [
                    ("table", &refused.table),
                    ("column", &refused.column),
                    ("constraint", &refused.constraint),
                ] {
                    if let Some(name) = name {
                        write!(f, ", {kind} `{name}`")?;
                    }
                }
                Ok(())
            }
            Self::Client(error) => error.fmt(f),
        }
    }
}

/// The condition name of `code` where PostgreSQL names no object beside it: a
/// refusal of a right or of an unknown object leaves the table fields empty
/// (PostgreSQL 18 documentation, Appendix A).
fn condition(code: &str) -> Option<&'static str> {
    match code {
        "42501" => Some("insufficient privilege"),
        "42P01" => Some("undefined table"),
        "42703" => Some("undefined column"),
        "3F000" => Some("invalid schema name"),
        _ => None,
    }
}

impl std::error::Error for DatabaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Refused(_) => None,
            Self::Client(error) => error.source(),
        }
    }
}
