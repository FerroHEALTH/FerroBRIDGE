// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template fetch, one call with two routes behind it, and the upload.
//!
//! `docs/specs/its-rest/computable/OAS/definition-codegen.openapi.yaml` serves
//! both template generations, and a composition names its template by a string
//! with no generation marker, so the bridge tries `adl1.4` first and falls back
//! to `adl2` on a `404` or a `406`. The generated operations answer the body as
//! received, because the request `Accept` selects its form, so the decoding of
//! each form is the bridge's.

use openehr_am::v2_4::aom2::archetype::archetype_hrid::ArchetypeHrid;
use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_its::rest::generated::definition::DefinitionTemplateAdl2GetParams;
use openehr_its::rest::generated::definition::DefinitionTemplateAdl2UploadParams;
use openehr_its::rest::generated::definition::DefinitionTemplateAdl14GetParams;
use openehr_its::rest::generated::definition::DefinitionTemplateAdl14UploadParams;
use openehr_its::rest::generated::definition::client::DefinitionClient;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl2GetOutcome;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl2UploadOutcome;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl14GetOutcome;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl14UploadOutcome;
use openehr_mapping_core::template::TemplateSource;
use serde::Deserialize;

use crate::cdr::CdrClient;
use crate::cdr::error::BodyError;
use crate::cdr::error::CdrError;
use crate::cdr::error::Upstream;
use crate::cdr::ids::entity_tag;

/// The canonical XML media type the ADL 1.4 route answers with.
const CANONICAL_XML: &str = "application/xml";
/// The media type of an ADL 2 artefact as text.
const ADL2_TEXT: &str = "text/plain";
/// The canonical JSON media type the ADL 2 route answers with.
const CANONICAL_JSON: &str = "application/json";
/// The `_type` an AOM2 operational template declares.
const OPERATIONAL_TEMPLATE: &str = "OPERATIONAL_TEMPLATE";

/// What the two-route template fetch answered.
///
/// A found template is the mapping foundation's [`TemplateSource`], in the
/// generation of the route that answered: both generations resolve to the
/// same Web Template downstream, so the generation is decided by which route
/// answered, never by a field of the body.
#[derive(Debug)]
#[non_exhaustive]
pub enum TemplateOutcome {
    /// `200` from one of the two routes.
    Found(TemplateSource),
    /// `404` from both routes: no template with this identifier exists.
    UnknownTemplate,
    /// `400` from the route that was tried.
    BadRequest(Upstream),
}

/// One template in the form its upload route takes.
#[derive(Debug, Clone, Copy)]
pub enum TemplateForm<'a> {
    /// An OPT 1.4 in canonical XML, for the `adl1.4` route.
    Opt14(&'a str),
    /// An ADL 2 artefact as text, for the `adl2` route.
    Adl2(&'a str),
}

/// What a template upload answered.
#[derive(Debug)]
pub enum UploadOutcome {
    /// `201` or `204`: the CDR stored the template.
    Stored,
    /// `409`: the CDR holds a template with this identifier.
    AlreadyHeld,
    /// `400`: the CDR refused the template.
    Refused(Upstream),
}

/// The `_type` discriminator of a canonical JSON body.
#[derive(Debug, Deserialize)]
struct TypeProbe {
    /// The `_type` the body declares, when it declares one.
    #[serde(rename = "_type")]
    type_name: Option<String>,
}

impl CdrClient {
    /// Retrieves the operational template `template_id` names.
    ///
    /// The `adl1.4` route is asked first, with `Accept: application/xml` for
    /// the canonical OPT. A `404` or a `406` from it means the template is not
    /// an ADL 1.4 one, so the `adl2` route is asked with
    /// `Accept: application/json` for the AOM2 canonical JSON. The ADL 2
    /// request never offers `text/plain`, whose body is ADL 2 source, and
    /// never offers `application/xml` alone.
    ///
    /// # Errors
    /// Returns [`CdrError::NotOperationalTemplate`] when the `adl2` body is
    /// not an AOM2 operational template, [`CdrError::Body`] when a body cannot
    /// be decoded, and [`CdrError`] otherwise when a route reached no
    /// documented answer.
    pub async fn template(&self, template_id: &TemplateId) -> Result<TemplateOutcome, CdrError> {
        let client = self.call(crate::cdr::representation())?;
        let params = DefinitionTemplateAdl14GetParams {
            template_id: template_id.value.clone(),
            accept: Some(String::from(CANONICAL_XML)),
        };
        let answered = DefinitionClient::new(&client)
            .definition_template_adl1_4_get(&params)
            .await;
        let answered = crate::cdr::answered_by(&client, answered)?;
        match answered.outcome {
            DefinitionTemplateAdl14GetOutcome::Ok { body, .. } => {
                let text = String::from_utf8_lossy(&body);
                let template =
                    openehr_its::opt14::from_xml(&text).map_err(|source| CdrError::Body {
                        operation: "definition_template_adl1.4_get",
                        source: Box::new(BodyError::Xml(source)),
                    })?;
                Ok(TemplateOutcome::Found(TemplateSource::Opt14(Box::new(
                    template,
                ))))
            }
            DefinitionTemplateAdl14GetOutcome::BadRequest { .. } => {
                Ok(TemplateOutcome::BadRequest(answered.upstream))
            }
            DefinitionTemplateAdl14GetOutcome::NotFound { .. }
            | DefinitionTemplateAdl14GetOutcome::NotAcceptable { .. } => {
                self.template_adl2(template_id).await
            }
        }
    }

    /// Retrieves the ADL 2 operational template `template_id` names.
    async fn template_adl2(&self, template_id: &TemplateId) -> Result<TemplateOutcome, CdrError> {
        let client = self.call(crate::cdr::representation())?;
        let params = DefinitionTemplateAdl2GetParams {
            template_id: template_id.value.clone(),
            accept: Some(String::from(CANONICAL_JSON)),
        };
        let answered = DefinitionClient::new(&client)
            .definition_template_adl2_get(&params)
            .await;
        let answered = crate::cdr::answered_by(&client, answered)?;
        match answered.outcome {
            DefinitionTemplateAdl2GetOutcome::Ok { body, .. } => {
                let body_error = |source: BodyError| CdrError::Body {
                    operation: "definition_template_adl2_get",
                    source: Box::new(source),
                };
                let probe = serde_json::from_slice::<TypeProbe>(&body)
                    .map_err(|source| body_error(BodyError::Json(source)))?;
                if probe.type_name.as_deref() != Some(OPERATIONAL_TEMPLATE) {
                    return Err(CdrError::NotOperationalTemplate {
                        found: probe.type_name,
                    });
                }
                let text = String::from_utf8_lossy(&body);
                let template = openehr_its::json::from_canonical_json::<OperationalTemplate>(&text)
                    .map_err(|source| body_error(BodyError::CanonicalJson(source)))?;
                let resolved_id = resolved_id(&answered.upstream, &template).physical_id();
                Ok(TemplateOutcome::Found(TemplateSource::Opt2 {
                    template: Box::new(template),
                    resolved_id,
                    // NOTE: ITS-REST 1.1.0 `definition` serves the OPT2 alone, so the attributes its
                    // template removed are not known here and the Web Template is built with none.
                    prohibited_attributes: Vec::new(),
                }))
            }
            DefinitionTemplateAdl2GetOutcome::BadRequest { .. } => {
                Ok(TemplateOutcome::BadRequest(answered.upstream))
            }
            DefinitionTemplateAdl2GetOutcome::NotFound { .. } => {
                Ok(TemplateOutcome::UnknownTemplate)
            }
        }
    }

    /// Returns the ADL 2 text the CDR stored under `template_id`, `None` when the
    /// `adl2` route answers none.
    ///
    /// The route answers the operational template as JSON and the artefact as
    /// `text/plain` (ITS-REST 1.1.0 `definition_template_adl2_get`).
    ///
    /// # Errors
    /// Returns [`CdrError`] when the route reached no documented answer.
    pub async fn template_text(
        &self,
        template_id: &TemplateId,
    ) -> Result<Option<Vec<u8>>, CdrError> {
        let client = self.call(crate::cdr::representation())?;
        let params = DefinitionTemplateAdl2GetParams {
            template_id: template_id.value.clone(),
            accept: Some(String::from(ADL2_TEXT)),
        };
        let answered = DefinitionClient::new(&client)
            .definition_template_adl2_get(&params)
            .await;
        let answered = crate::cdr::answered_by(&client, answered)?;
        Ok(match answered.outcome {
            DefinitionTemplateAdl2GetOutcome::Ok { body, .. } => Some(body.to_vec()),
            DefinitionTemplateAdl2GetOutcome::BadRequest { .. }
            | DefinitionTemplateAdl2GetOutcome::NotFound { .. } => None,
        })
    }

    /// Stores the template `form` holds, on the route of its generation
    /// (`definition_template_adl1.4_upload`, `definition_template_adl2_upload`).
    ///
    /// # Errors
    /// Returns [`CdrError`] when the route reached no documented answer, a
    /// refused credential included.
    pub async fn upload_template(&self, form: TemplateForm<'_>) -> Result<UploadOutcome, CdrError> {
        let client = self.call(crate::cdr::representation())?;
        let definitions = DefinitionClient::new(&client);
        match form {
            TemplateForm::Opt14(xml) => {
                let params = DefinitionTemplateAdl14UploadParams {
                    prefer: None,
                    accept: Some(String::from(CANONICAL_XML)),
                    content_type: None,
                };
                let answered = definitions
                    .definition_template_adl1_4_upload(&params, xml)
                    .await;
                let answered = crate::cdr::answered_by(&client, answered)?;
                Ok(match answered.outcome {
                    DefinitionTemplateAdl14UploadOutcome::Created { .. }
                    | DefinitionTemplateAdl14UploadOutcome::NoContent { .. } => {
                        UploadOutcome::Stored
                    }
                    DefinitionTemplateAdl14UploadOutcome::Conflict { .. } => {
                        UploadOutcome::AlreadyHeld
                    }
                    DefinitionTemplateAdl14UploadOutcome::BadRequest { .. } => {
                        UploadOutcome::Refused(answered.upstream)
                    }
                })
            }
            TemplateForm::Adl2(adl) => {
                let params = DefinitionTemplateAdl2UploadParams {
                    version: None,
                    prefer: None,
                    accept: Some(String::from(ADL2_TEXT)),
                    content_type: None,
                };
                let answered = definitions
                    .definition_template_adl2_upload(&params, adl)
                    .await;
                let answered = crate::cdr::answered_by(&client, answered)?;
                Ok(match answered.outcome {
                    DefinitionTemplateAdl2UploadOutcome::Created { .. }
                    | DefinitionTemplateAdl2UploadOutcome::NoContent { .. } => {
                        UploadOutcome::Stored
                    }
                    DefinitionTemplateAdl2UploadOutcome::Conflict { .. } => {
                        UploadOutcome::AlreadyHeld
                    }
                    DefinitionTemplateAdl2UploadOutcome::BadRequest { .. } => {
                        UploadOutcome::Refused(answered.upstream)
                    }
                })
            }
        }
    }
}

/// Returns the full HRID the `adl2` answer resolved a partial request to.
///
/// The `ETag` is "an identifier of Template"
/// (`definition-codegen.openapi.yaml`,
/// `components.headers.ETag_Template_adl2`), so it is read as the resolved
/// HRID when it is one; otherwise the template's own `archetype_id`, which
/// AM 2.4 §Identification defines as the artefact's physical identifier,
/// answers instead. The generated `200` headers of the `adl2` route do not
/// carry the `ETag`, so it is read from the answer itself.
fn resolved_id(upstream: &Upstream, template: &OperationalTemplate) -> ArchetypeHrid {
    upstream
        .header("etag")
        .as_deref()
        .and_then(hrid_from_etag)
        .unwrap_or_else(|| template.archetype_id.clone())
}

/// Returns the archetype HRID an `ETag` value carries, when it carries one.
fn hrid_from_etag(etag: &str) -> Option<ArchetypeHrid> {
    // NOTE: the OAS example for ETag_Template_adl2 is a UUID, so an entity
    // tag that is not an HRID is legitimately not of this form.
    entity_tag(etag).parse().ok()
}

#[cfg(test)]
mod tests {
    use super::hrid_from_etag;

    #[test]
    fn an_hrid_accepts_the_namespaced_three_part_version() {
        let hrid = "org.highmed::openEHR-EHR-COMPOSITION.t_vital_signs.v1.0.0";
        assert_eq!(
            Some(hrid.to_owned()),
            hrid_from_etag(&format!("W/\"{hrid}\"")).map(|parsed| parsed.physical_id())
        );
    }

    #[test]
    fn an_hrid_accepts_a_partial_version_and_a_release_candidate() {
        assert!(hrid_from_etag("openEHR-EHR-COMPOSITION.t_vital_signs.v1").is_some());
        assert!(hrid_from_etag("openEHR-EHR-COMPOSITION.t_vital_signs.v1.8.2-rc.4").is_some());
    }

    #[test]
    fn an_hrid_refuses_a_missing_version_marker() {
        assert!(hrid_from_etag("openEHR-EHR-COMPOSITION.t_vital_signs.1.0.0").is_none());
    }

    #[test]
    fn an_hrid_refuses_a_two_part_root() {
        assert!(hrid_from_etag("openEHR-COMPOSITION.t_vital_signs.v1.0.0").is_none());
    }

    #[test]
    fn a_uuid_entity_tag_is_no_hrid() {
        assert!(hrid_from_etag("W/\"8849182c-82ad-4088-a07f-48ead4180515\"").is_none());
    }
}
