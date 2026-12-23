// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The routes the console may ask FerroBRIDGE for, and the guard that holds a stub
//! server to them.
//!
//! `served/console-routes.txt` names each route once. The server's suite asks
//! its own router for each one.
//! [`guard`] refuses any other call of the console, so no stub can answer at an
//! address FerroBRIDGE does not serve and hide a page that never works. No
//! specification governs this: our own test design.

use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// The routes, one to a line: the method and the path template.
const LIST: &str = include_str!("../served/console-routes.txt");

/// One route: its method and its path template in `axum`'s syntax.
#[derive(Debug, Clone, Copy)]
pub struct Route {
    /// The method.
    pub method: &'static str,
    /// The path template.
    pub path: &'static str,
}

impl Route {
    /// Whether the route takes `method` on `path`. A parameter takes any one
    /// segment that is not empty, and a wildcard the rest of the path.
    fn takes(&self, method: &str, path: &str) -> bool {
        if self.method != method {
            return false;
        }
        let mut asked = path.split('/');
        for own in self.path.split('/') {
            let Some(segment) = asked.next() else {
                return false;
            };
            if own.starts_with("{*") {
                return !segment.is_empty();
            }
            let fits = if own.starts_with('{') {
                !segment.is_empty()
            } else {
                own == segment
            };
            if !fits {
                return false;
            }
        }
        asked.next().is_none()
    }
}

/// The routes the console may ask for.
pub fn routes() -> impl Iterator<Item = Route> {
    LIST.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .map(|(method, path)| Route { method, path })
}

/// Whether the console may ask for `method` on `path`.
#[must_use]
pub fn serves(method: &str, path: &str) -> bool {
    routes().any(|route| route.takes(method, path))
}

/// Refuses each call of `server` for a route the list does not name with
/// `500`, before every other mock, and fails the case that made one when
/// `server` is dropped.
pub async fn guard(server: &MockServer) {
    Mock::given(|request: &Request| !serves(request.method.as_str(), request.url.path()))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .expect(0)
        .named("a call to a route FerroBRIDGE does not serve")
        .mount(server)
        .await;
}

#[cfg(test)]
mod tests {
    use super::serves;

    #[test]
    fn a_route_is_served_at_its_own_address_and_method_alone() {
        assert!(serves("GET", "/operator/etl/runs"));
        assert!(!serves("GET", "/etl/runs"));
        assert!(!serves("DELETE", "/operator/etl/runs"));
    }

    #[test]
    fn a_parameter_takes_one_segment_and_never_none() {
        assert!(serves("GET", "/operator/etl/runs/a"));
        assert!(!serves("GET", "/operator/etl/runs/"));
        assert!(!serves("GET", "/operator/etl/runs/a/b"));
    }

    #[test]
    fn a_wildcard_takes_the_rest_of_the_path_and_never_none() {
        assert!(serves("PUT", "/operator/mappings/fhirconnect/a.yml"));
        assert!(!serves("PUT", "/operator/mappings/"));
        assert!(!serves("PUT", "/operator/mappings"));
    }
}
