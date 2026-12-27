// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One version of a composition as the CDR holds it: its content with its
//! lifecycle state and its commit time.
//!
//! ITS-REST 1.1.0 `composition_get` answers the content alone. The routes
//! below `versioned_composition` answer the whole `VERSION` (openEHR RM
//! Common, `VERSION`), so one call says what the version holds and whether its
//! author finished it.

use http::Method;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::client::ErrorBody;
use openehr_its::rest::client::Request;
use openehr_its::rest::client::path_segment;
use openehr_rm::v1_2::common::change_control::version::Version;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::CdrClient;
use crate::cdr::answered_by;
use crate::cdr::error::CdrError;
use crate::cdr::ids::EhrId;
use crate::cdr::representation;

/// One version of a composition with content.
#[derive(Clone)]
pub struct Stored {
    /// The version.
    pub uid: ObjectVersionId,
    /// Its lifecycle state.
    pub state: VersionLifecycleState,
    /// Its commit audit.
    pub audit: AuditDetails,
    /// Its content.
    pub composition: Composition,
}

// The content is clinical, so the rendering names the version and its state.
impl std::fmt::Debug for Stored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("uid", &self.uid.value())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// What the CDR holds as one version of a composition.
#[derive(Debug, Clone)]
pub enum Held {
    /// A version with content.
    Extant(Box<Stored>),
    /// A deletion, whose data is Void (openEHR RM Common, §Logical Deletion).
    Deleted,
    /// No such EHR, composition or version (`404`), with the body as received.
    Unknown(ErrorBody),
}

impl CdrClient {
    /// Returns the version `version` of the composition `container`, or its
    /// latest version when none is named (`ehr-codegen.openapi.yaml`,
    /// `versioned_composition_version_get_by_id` and
    /// `versioned_composition_version_get_at_time`).
    ///
    /// # Errors
    ///
    /// Returns [`CdrError::Client`] when the call reached no documented answer
    /// or the answer is no `VERSION`, and [`CdrError::Lifecycle`] when its state
    /// is no code of the openEHR `version_lifecycle_state` group.
    pub async fn composition_version(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
        version: Option<&ObjectVersionId>,
    ) -> Result<Held, CdrError> {
        let client = self.call(representation())?;
        let mut path = format!(
            "/ehr/{}/versioned_composition/{}/version",
            path_segment(&ehr_id.as_str()),
            path_segment(&container.value())
        );
        if let Some(version) = version {
            path.push('/');
            path.push_str(&path_segment(&version.value()));
        }
        let answered = client.execute(Request::new(Method::GET, path)).await;
        // NOTE: openEHR RM Common `VERSION.data` is 0..1, Void for a deletion; the generated
        // client reads the OpenAPI schema, whose `data` is mandatory, so the RM type is read here.
        let answered = answered.and_then(|answer| match answer.status() {
            StatusCode::OK => answer.json::<Version<Composition>>().map(Ok),
            StatusCode::NOT_FOUND => Ok(Err(answer.error_body())),
            _ => Err(answer.into_undocumented()),
        });
        let version = match answered_by(&client, answered)?.outcome {
            Ok(version) => version,
            Err(body) => return Ok(Held::Unknown(body)),
        };
        let code = version.lifecycle_state().defining_code.code_string.as_str();
        let state = VersionLifecycleState::from_code(code).ok_or_else(|| CdrError::Lifecycle {
            code: code.to_owned(),
        })?;
        let audit = match &version {
            Version::OriginalVersion(own) => &own.commit_audit,
            Version::ImportedVersion(own) => &own.commit_audit,
        };
        Ok(match version.data() {
            Some(composition) if state != VersionLifecycleState::Deleted => {
                Held::Extant(Box::new(Stored {
                    uid: version.uid().clone(),
                    state,
                    audit: (**audit).clone(),
                    composition: composition.clone(),
                }))
            }
            _ => Held::Deleted,
        })
    }
}
