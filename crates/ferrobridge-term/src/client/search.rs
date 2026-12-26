// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The searches the client makes beside the operations
//! (<https://hl7.org/fhir/R4/search.html>).

use crate::client::{Call, Client};
use crate::error::Error;
use crate::outcome::ValueSetPage;
use crate::request::ValueSetSearch;
use url::Url;

/// The elements of a `ValueSet` a search asks for with `_elements`
/// (<https://hl7.org/fhir/R4/search.html#elements>).
const VALUE_SET_ELEMENTS: &str = "url,version,name,title,status";

impl Client {
    /// Returns how many `CodeSystem` resources the server holds under the
    /// canonical URL `system`, asked as
    /// `GET [base]/CodeSystem?url=<system>&_summary=count`
    /// (<https://hl7.org/fhir/R4/search.html#summary>).
    ///
    /// A count of `0` says the server does not serve the code system, which
    /// tells an unknown code from an unserved system after a bare `404` from
    /// [`Client::lookup`].
    ///
    /// # Errors
    /// Returns [`Error::Refused`] when the server refused the search, and
    /// [`Error::Body`] when the answer is not a `searchset` `Bundle` stating
    /// its `total`; [`Error`] otherwise when the call did not reach an
    /// answer.
    pub async fn code_system_count(&self, system: &str) -> Result<u32, Error> {
        self.count("CodeSystem", crate::CODE_SYSTEM_SEARCH, system)
            .await
    }

    /// Returns how many `ConceptMap` resources the server holds under the
    /// canonical URL `url`, asked as
    /// `GET [base]/ConceptMap?url=<url>&_summary=count`
    /// (<https://hl7.org/fhir/R4/search.html#summary>).
    ///
    /// A count of `0` says the server cannot translate through the map, which
    /// tells a code the map does not hold from a map nobody loaded.
    ///
    /// # Errors
    /// As [`Client::code_system_count`].
    pub async fn concept_map_count(&self, url: &str) -> Result<u32, Error> {
        self.count("ConceptMap", crate::CONCEPT_MAP_SEARCH, url)
            .await
    }

    /// Returns how many code systems the server registers under the unique id
    /// `value`, an address, an OID or a short name, asked as
    /// `GET [base]/NamingSystem?kind=codesystem&value:exact=<value>&_summary=count`
    /// (<https://hl7.org/fhir/R4/namingsystem.html#search>).
    ///
    /// A registry entry names a system the server need not serve, so a count
    /// above `0` says that the system is a known one and nothing of its codes.
    ///
    /// # Errors
    /// As [`Client::code_system_count`].
    pub async fn registered_code_system_count(&self, value: &str) -> Result<u32, Error> {
        let mut url = self.url("NamingSystem")?;
        url.query_pairs_mut()
            .append_pair("kind", "codesystem")
            .append_pair("value:exact", &escaped(value))
            .append_pair("_summary", "count");
        let answer = self
            .execute(Call {
                operation: crate::CODE_SYSTEM_REGISTRY_SEARCH,
                url,
                body: None,
            })
            .await?;
        crate::decode::search_total(self.config.wire_version, &answer)
    }

    /// Returns how many resources of `kind` the server holds under the
    /// canonical URL `canonical`.
    async fn count(
        &self,
        kind: &str,
        operation: &'static str,
        canonical: &str,
    ) -> Result<u32, Error> {
        let mut url = self.url(kind)?;
        url.query_pairs_mut()
            .append_pair("url", &escaped(canonical))
            .append_pair("_summary", "count");
        let answer = self
            .execute(Call {
                operation,
                url,
                body: None,
            })
            .await?;
        crate::decode::search_total(self.config.wire_version, &answer)
    }

    /// Returns the identifier systems the server registers under the unique
    /// id `value`, asked as
    /// `GET [base]/NamingSystem?kind=identifier&value=<value>`
    /// (<https://hl7.org/fhir/R4/namingsystem.html#search>).
    ///
    /// Each is the `uri` unique id of a `NamingSystem` that is not retired
    /// and holds a unique id equal to `value`, the preferred one first, so an
    /// empty list says the server registers no identifier system under it.
    /// The `value` search parameter is a `string`, which matches by prefix
    /// without regard to case (<https://hl7.org/fhir/R4/search.html#string>),
    /// so the equality is checked on the answer.
    ///
    /// # Errors
    /// Returns [`Error::Refused`] when the server refused the search, and
    /// [`Error::Body`] when the answer is not a `searchset` `Bundle`;
    /// [`Error`] otherwise when the call did not reach an answer.
    pub async fn identifier_systems(&self, value: &str) -> Result<Vec<String>, Error> {
        self.registered(
            (crate::NAMING_SYSTEM_SEARCH, "identifier"),
            value,
            crate::wire::systems,
        )
        .await
    }

    /// Returns the code systems the server registers under the unique id
    /// `value`, asked as
    /// `GET [base]/NamingSystem?kind=codesystem&value=<value>`
    /// (<https://hl7.org/fhir/R4/namingsystem.html#search>).
    ///
    /// The unique id is an OID, a URI, or the short name a message gives a
    /// code system, as HL7 Terminology registers `I10` for ICD-10. Each
    /// answer is the `uri` of a `NamingSystem`, chosen as
    /// [`Client::identifier_systems`] chooses it.
    ///
    /// # Errors
    /// Returns [`Error`] as [`Client::identifier_systems`].
    pub async fn code_systems(&self, value: &str) -> Result<Vec<String>, Error> {
        self.registered(
            (crate::CODE_SYSTEM_NAME_SEARCH, "codesystem"),
            value,
            crate::wire::systems,
        )
        .await
    }

    /// Returns the names the server registers for the code system of the
    /// address `uri`, asked as [`Client::code_systems`] asks for a name.
    ///
    /// Each is a unique id other than a `uri`, an OID or a short name, of a
    /// `NamingSystem` that is not retired and holds `uri`. The entry may prefer
    /// another address, and another entry may hold the same name, so
    /// [`Client::code_systems`] says which address a name stands for.
    ///
    /// # Errors
    /// Returns [`Error`] as [`Client::identifier_systems`].
    pub async fn code_system_names(&self, uri: &str) -> Result<Vec<String>, Error> {
        self.registered(
            (crate::CODE_SYSTEM_NAME_SEARCH, "codesystem"),
            uri,
            crate::wire::names,
        )
        .await
    }

    /// Returns what `read` takes from the `NamingSystem`s of `kind` that hold
    /// the unique id `value`, asked as `operation`.
    async fn registered(
        &self,
        (operation, kind): (&'static str, &str),
        value: &str,
        read: crate::decode::Registered,
    ) -> Result<Vec<String>, Error> {
        let mut url = self.url("NamingSystem")?;
        url.query_pairs_mut()
            .append_pair("kind", kind)
            .append_pair("value", &escaped(value));
        let answer = self
            .execute(Call {
                operation,
                url,
                body: None,
            })
            .await?;
        crate::decode::registered(
            self.config.wire_version,
            &answer,
            (operation, kind),
            value,
            read,
        )
    }

    /// Returns the first page of the value sets `search` matches, asked as
    /// `GET [base]/ValueSet` with the `title`, `url` and `_count` it sets
    /// (<https://hl7.org/fhir/R4/valueset.html#search>).
    ///
    /// `_elements` asks for the elements a
    /// [`ValueSetSummary`](crate::outcome::ValueSetSummary) carries. The
    /// server decides how many matches a page holds, `_count` being the most
    /// it may answer, and [`ValueSetPage::next`] says whether there are more.
    ///
    /// # Errors
    /// Returns [`Error::Refused`] when the server refused the search, a
    /// parameter it does not answer among the reasons, and [`Error::Body`]
    /// when the answer is not a `searchset` `Bundle`; [`Error`] otherwise
    /// when the call did not reach an answer.
    pub async fn value_sets(&self, search: &ValueSetSearch) -> Result<ValueSetPage, Error> {
        let mut url = self.url("ValueSet")?;
        {
            let mut query = url.query_pairs_mut();
            if let Some(title) = &search.title {
                query.append_pair("title", &escaped(title));
            }
            if let Some(canonical) = &search.url {
                query.append_pair("url", &escaped(canonical));
            }
            if let Some(count) = search.count {
                query.append_pair("_count", &count.to_string());
            }
            query.append_pair("_elements", VALUE_SET_ELEMENTS);
        }
        self.value_set_page(url).await
    }

    /// Returns the page of value sets at `next`, the [`ValueSetPage::next`]
    /// of the page before it.
    ///
    /// The link is the server's own and is followed as it stands
    /// (<https://hl7.org/fhir/R4/http.html#paging>). No specification governs
    /// the check on it: our own design. The request carries the client's
    /// credentials, so a link outside the configured base is refused.
    ///
    /// # Errors
    /// Returns [`Error::ForeignLink`] when `next` is not below the configured
    /// base, and then nothing is sent; and as [`Client::value_sets`]
    /// otherwise.
    pub async fn value_sets_at(&self, next: &Url) -> Result<ValueSetPage, Error> {
        if !is_below(&self.config.base_url, next) {
            return Err(Error::ForeignLink {
                base: self.config.base_url.clone(),
            });
        }
        self.value_set_page(next.clone()).await
    }

    /// Returns the page of value sets the server answers at `url`.
    async fn value_set_page(&self, url: Url) -> Result<ValueSetPage, Error> {
        let answer = self
            .execute(Call {
                operation: crate::VALUE_SET_SEARCH,
                url,
                body: None,
            })
            .await?;
        crate::decode::value_set_page(self.config.wire_version, &answer)
    }
}

/// Returns `value` as one search parameter value: `\`, `,`, `$` and `|`
/// separate the parts of a value, so each is escaped with a `\`
/// (<https://hl7.org/fhir/R4/search.html#escaping>).
fn escaped(value: &str) -> String {
    let mut written = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\\' | ',' | '$' | '|') {
            written.push('\\');
        }
        written.push(character);
    }
    written
}

/// Returns whether `url` is `base` or lies below it: the same scheme, host
/// and port, no user of its own, and a path that opens with the base's
/// segments.
fn is_below(base: &Url, url: &Url) -> bool {
    let path = base.path().trim_end_matches('/');
    base.scheme() == url.scheme()
        && base.host() == url.host()
        && base.port_or_known_default() == url.port_or_known_default()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .path()
            .strip_prefix(path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::{escaped, is_below};

    fn below(base: &str, url: &str) -> bool {
        is_below(
            &base.parse().expect("a valid base"),
            &url.parse().expect("a valid URL"),
        )
    }

    #[test]
    fn a_link_below_the_base_is_the_servers_own() {
        for base in ["http://tx.invalid/r4", "http://tx.invalid/r4/"] {
            assert!(below(base, "http://tx.invalid/r4?_getpages=a"));
            assert!(below(base, "http://tx.invalid/r4/ValueSet?_page=2"));
            assert!(below(base, "http://tx.invalid:80/r4/ValueSet"));
        }
        assert!(below("http://tx.invalid", "http://tx.invalid/ValueSet"));
    }

    #[test]
    fn a_link_elsewhere_is_foreign() {
        for url in [
            "https://tx.invalid/r4/ValueSet",
            "http://other.invalid/r4/ValueSet",
            "http://tx.invalid:8080/r4/ValueSet",
            "http://tx.invalid/r4b/ValueSet",
            "http://tx.invalid/ValueSet",
            "http://tx.invalid/r4/%2e%2e/admin",
            "http://someone@tx.invalid/r4/ValueSet",
        ] {
            assert!(!below("http://tx.invalid/r4", url), "{url}");
        }
    }

    #[test]
    fn a_search_value_escapes_the_separators() {
        assert_eq!("Alpha & more", escaped("Alpha & more"));
        assert_eq!(r"a\,b\|c\$d\\e", escaped(r"a,b|c$d\e"));
    }
}
