// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The AQL query endpoint and its paging.
//!
//! The `POST` form is the one the bridge uses:
//! `docs/specs/its-rest/computable/OAS/query-codegen.openapi.yaml` recommends
//! it over `GET`, because "Requests based on the `GET` method have URI length
//! restriction".

use futures_core::Stream;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_its::rest::generated::query::QueryExecuteAdhocQueryBodyParams;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_its::rest::generated::query::client::QueryClient;
use openehr_its::rest::generated::query::client::QueryExecuteAdhocQueryBodyOutcome;

use crate::cdr::Answered;
use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;
use crate::cdr::error::Upstream;

/// What went wrong while a page of a paged query was fetched.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum QueryPageError {
    /// The service refused a page with a status the operation documents.
    #[error("the openEHR service refused the AQL query with {0}")]
    Refused(Box<Upstream>),
    /// The call did not reach a documented answer.
    #[error(transparent)]
    Call(#[from] CdrError),
}

/// What ended a keyset-paged query.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeysetError {
    /// A page was not fetched.
    #[error(transparent)]
    Page(#[from] QueryPageError),
    /// A row holds no value in an `ORDER BY` key, so no page can start after
    /// it, and a row without one could fall out of every later page.
    #[error(
        "the row of version `{uid}` holds {found} in its ORDER BY key `{key}`, so the paging cannot go on past it; every ORDER BY key must be a mandatory path"
    )]
    Unpageable {
        /// The alias of the key.
        key: String,
        /// The version uid the row's last `ORDER BY` key holds, or `unknown`.
        uid: String,
        /// What the key holds instead of a value.
        found: &'static str,
    },
}

/// How a page after the first is read: the query with its boundary
/// predicate, and where each `ORDER BY` key of a row sits.
///
/// The query compares each key with the `$` parameter its [`PageKey`] names,
/// and the paging binds the last row's values to them. No specification
/// governs the keyset: our own design over the `fetch` of ITS-REST 1.1.0 and
/// the comparison operators of AQL 1.1.0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyset {
    /// The AQL a later page is read with.
    pub text: String,
    /// The `ORDER BY` keys, in order; the last is the version uid.
    pub keys: Vec<PageKey>,
}

/// One `ORDER BY` key a page boundary is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageKey {
    /// The alias the key is selected under.
    pub alias: String,
    /// The position of the key in a result row.
    pub column: usize,
    /// The query parameter its boundary value binds, without its `$`.
    pub parameter: String,
}

/// How many rows one page of a paged query asks for.
///
/// `fetch` is "the number of rows to fetch (i.e. limit)"
/// (`query-codegen.openapi.yaml`, `components.parameters.fetch`), and the
/// paging needs it to know when a short page ends the result set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSize(u32);

impl PageSize {
    /// Returns the page size `rows` asks for.
    ///
    /// # Errors
    /// Returns [`PageSizeError`] when `rows` is zero, which would page
    /// forever.
    pub const fn new(rows: u32) -> Result<Self, PageSizeError> {
        if rows == 0 {
            return Err(PageSizeError::Zero);
        }
        Ok(Self(rows))
    }

    /// Returns the page size as a count of rows.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Returns the page size as the `fetch` member of the request body.
    #[must_use]
    pub fn rows(self) -> i64 {
        i64::from(self.0)
    }
}

/// A page size that cannot page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PageSizeError {
    /// The page size was zero.
    #[error("a page size of zero would never advance")]
    Zero,
}

/// Where the next page starts and what is left of the current one.
struct Paging<A> {
    /// The request of the next page, whose `fetch` is set per page.
    request: AdhocQueryExecute,
    /// How many rows each page asks for.
    page: PageSize,
    /// Returns the request of the page after a full page of rows.
    advance: A,
    /// The rows of the current page that have not been yielded yet.
    buffer: std::vec::IntoIter<ResultSetRow>,
    /// Whether the service has no more rows to give.
    exhausted: bool,
}

impl CdrClient {
    /// Executes one ad-hoc AQL query (`query-codegen.openapi.yaml`,
    /// `query_execute_adhoc_query_body`).
    ///
    /// The call is a `POST`, so it is never retried.
    ///
    /// # Errors
    /// Returns [`CdrError`] when the call did not reach a documented answer.
    pub async fn query_aql(
        &self,
        request: &AdhocQueryExecute,
    ) -> Result<Answered<QueryExecuteAdhocQueryBodyOutcome>, CdrError> {
        let client = self.call(crate::cdr::representation())?;
        let params = QueryExecuteAdhocQueryBodyParams {
            accept: None,
            content_type: None,
        };
        let answered = QueryClient::new(&client)
            .query_execute_adhoc_query_body(&params, request)
            .await;
        crate::cdr::answered_by(&client, answered)
    }

    /// Executes one ad-hoc AQL query and returns the rows of its result set.
    ///
    /// The `400` and `408` the operation documents
    /// (`query-codegen.openapi.yaml`, `query_execute_adhoc_query_body`) are
    /// its refusal, carrying the answer the service sent.
    ///
    /// # Errors
    /// Returns [`QueryPageError::Refused`] when the service refused the
    /// query, and [`QueryPageError::Call`] when the call did not reach a
    /// documented answer.
    pub async fn query_aql_result(
        &self,
        request: &AdhocQueryExecute,
    ) -> Result<Vec<ResultSetRow>, QueryPageError> {
        let answered = self.query_aql(request).await?;
        match answered.outcome {
            QueryExecuteAdhocQueryBodyOutcome::Ok { body, .. } => Ok(body.rows),
            QueryExecuteAdhocQueryBodyOutcome::BadRequest { .. }
            | QueryExecuteAdhocQueryBodyOutcome::RequestTimeout { .. } => {
                Err(QueryPageError::Refused(Box::new(answered.upstream)))
            }
        }
    }

    /// Returns the rows of `request`, one page at a time.
    ///
    /// Each page is one `POST /query/aql` with `offset` advanced by `page`,
    /// the paging ITS-REST 1.1.0 defines for `offset` and `fetch`. The stream
    /// ends when a page comes back shorter than `page`, and a refusal of any
    /// page ends it with [`QueryPageError`] instead of an empty tail. The
    /// `offset` of `request` is where the first page starts.
    pub fn query_aql_rows(
        &self,
        mut request: AdhocQueryExecute,
        page: PageSize,
    ) -> impl Stream<Item = Result<ResultSetRow, QueryPageError>> + '_ {
        // TODO(#2509): page the facade's reads by keyset and remove this offset pager.
        request.offset = Some(request.offset.unwrap_or_default());
        let advance = move |current: &AdhocQueryExecute, rows: &[ResultSetRow]| {
            let fetched = i64::try_from(rows.len()).unwrap_or(i64::MAX);
            let mut next = current.clone();
            next.offset = Some(current.offset.unwrap_or_default().saturating_add(fetched));
            Ok(next)
        };
        self.paged(request, page, advance)
    }

    /// Returns the rows of `request`, one page at a time, each page after the
    /// first starting after the last row read.
    ///
    /// Each page is one `POST /query/aql` asking `page` rows with `fetch`
    /// (ITS-REST 1.1.0, `components.parameters.fetch`). The first page runs
    /// `request` as given, from its `offset`; each later page runs the
    /// `keyset` query with the last row's `ORDER BY` values bound beside the
    /// parameters of `request`, so it starts after that row whatever was
    /// deleted before it. The stream ends when a page comes back shorter than
    /// `page`, and a refusal of any page, or a row with no value in an
    /// `ORDER BY` key, ends it with [`KeysetError`] instead of an empty tail.
    pub fn query_aql_keyset_rows<'a>(
        &'a self,
        request: AdhocQueryExecute,
        keyset: &'a Keyset,
        page: PageSize,
    ) -> impl Stream<Item = Result<ResultSetRow, KeysetError>> + 'a {
        let base = request.clone();
        let advance = move |_current: &AdhocQueryExecute, rows: &[ResultSetRow]| {
            let mut boundary = Vec::new();
            for row in rows {
                boundary = boundary_of(keyset, row)?;
            }
            let mut parameters = base.query_parameters.clone().unwrap_or_default();
            parameters.extend(boundary);
            Ok(AdhocQueryExecute {
                q: keyset.text.clone(),
                offset: None,
                fetch: None,
                query_parameters: Some(parameters),
                additional_properties: base.additional_properties.clone(),
            })
        };
        self.paged(request, page, advance)
    }

    /// Returns the rows of `request` page by page, asking `page` rows a page
    /// and reading the page after a full one with the request `advance`
    /// returns for it.
    fn paged<'a, A, E>(
        &'a self,
        request: AdhocQueryExecute,
        page: PageSize,
        advance: A,
    ) -> impl Stream<Item = Result<ResultSetRow, E>> + 'a
    where
        A: FnMut(&AdhocQueryExecute, &[ResultSetRow]) -> Result<AdhocQueryExecute, E> + 'a,
        E: From<QueryPageError> + 'a,
    {
        let state = Paging {
            request,
            page,
            advance,
            buffer: Vec::new().into_iter(),
            exhausted: false,
        };
        futures_util::stream::try_unfold(state, move |mut state| async move {
            loop {
                if let Some(row) = state.buffer.next() {
                    return Ok(Some((row, state)));
                }
                if state.exhausted {
                    return Ok(None);
                }
                let mut request = state.request.clone();
                request.fetch = Some(state.page.rows());
                let rows = self.query_aql_result(&request).await?;
                let fetched = i64::try_from(rows.len()).unwrap_or(i64::MAX);
                if rows.is_empty() {
                    return Ok(None);
                }
                state.request = (state.advance)(&state.request, &rows)?;
                state.exhausted = fetched < state.page.rows();
                state.buffer = rows.into_iter();
            }
        })
    }
}

/// Returns the value of each `ORDER BY` key of `row`, by the parameter it
/// binds.
///
/// Every row is read, not only the last of a page: a row with no value in a
/// key would compare as neither before nor past a boundary, so it is refused
/// where it is seen.
fn boundary_of(
    keyset: &Keyset,
    row: &ResultSetRow,
) -> Result<Vec<(String, serde_json::Value)>, KeysetError> {
    let mut values = Vec::with_capacity(keyset.keys.len());
    for key in &keyset.keys {
        let value = row.get(key.column).unwrap_or(&serde_json::Value::Null);
        let found = match value {
            serde_json::Value::Null => Some("no value"),
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
                Some("a structured value")
            }
            serde_json::Value::Bool(_)
            | serde_json::Value::Number(_)
            | serde_json::Value::String(_) => None,
        };
        if let Some(found) = found {
            let uid = keyset
                .keys
                .last()
                .and_then(|last| row.get(last.column))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown");
            return Err(KeysetError::Unpageable {
                key: key.alias.clone(),
                uid: uid.to_owned(),
                found,
            });
        }
        values.push((key.parameter.clone(), value.clone()));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::panic_in_result_fn, reason = "test assertions")]

    use super::{PageSize, PageSizeError};

    #[test]
    fn a_page_size_of_zero_is_refused() {
        assert_eq!(Err(PageSizeError::Zero), PageSize::new(0));
    }

    #[test]
    fn a_page_size_renders_as_the_fetch_member() -> Result<(), PageSizeError> {
        assert_eq!(25, PageSize::new(25)?.rows());
        Ok(())
    }
}
