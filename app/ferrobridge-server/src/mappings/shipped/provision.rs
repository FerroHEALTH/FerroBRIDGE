// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Putting the shipped templates into the CDR over the published Definition
//! API (openEHR ITS-REST 1.1.0, `definition-codegen.openapi.yaml`).
//!
//! A template the CDR lacks is stored when the operator allows it; one it holds is compared with the
//! shipped one and never replaced. Two templates are the same when their Web
//! Templates have the same tree, which is what a mapping is compiled against
//! and a composition is checked by, so a copy that differs in its description
//! alone is the same template. No specification governs the comparison: our
//! own design.

use openehr_mapping_core::index::WebTemplateIndex;

use crate::cdr::CdrClient;
use crate::cdr::template::UploadOutcome;
use crate::config::Settings;
use crate::mappings::Error;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Template;

/// Checks the templates of the sets `settings` names in `cdr`,
/// when a lane takes its templates from there.
///
/// # Errors
///
/// Returns what [`provision`] returns, and [`Error::Shipped`] when a shipped
/// template does not build.
pub async fn provision_configured(
    settings: &Settings,
    cdr: Option<&CdrClient>,
) -> Result<(), Error> {
    let from_cdr =
        settings.facade.is_some() || (settings.operations.enabled && settings.mappings.is_none());
    let Some(client) = cdr.filter(|_client| from_cdr && !settings.shipped.is_empty()) else {
        return Ok(());
    };
    let library = crate::mappings::shipped::library(&settings.shipped)?;
    provision(&library, client, settings.store_templates).await
}

/// Checks that the CDR `client` reaches serves every template of `library` as
/// shipped, storing one it lacks when `store` allows it.
///
/// # Errors
///
/// Returns [`Error::TemplateMissing`] for a template the CDR lacks when
/// `store` is off, [`Error::TemplateDiffers`] when the CDR holds another template
/// under a shipped identifier, [`Error::TemplateNotStored`] with the CDR's
/// answer when it refuses one, [`Error::TemplateStore`] when the upload
/// reaches no documented answer, and the errors of the fetch.
pub async fn provision(library: &Library, client: &CdrClient, store: bool) -> Result<(), Error> {
    for template in library.iter() {
        let held = match crate::mappings::template_index(client, template.id()).await {
            Err(Error::TemplateNotHeld { .. }) if !store => {
                return Err(Error::TemplateMissing {
                    template: template.id().to_owned(),
                });
            }
            Err(Error::TemplateNotHeld { .. }) => {
                upload(template, client).await?;
                crate::mappings::template_index(client, template.id()).await?
            }
            held => held?,
        };
        if !same(&held, template.index()) {
            return Err(Error::TemplateDiffers {
                template: template.id().to_owned(),
            });
        }
    }
    Ok(())
}

/// Stores `template` in the CDR `client` reaches. A replica that stored it
/// first is no refusal: the caller compares what the CDR holds.
async fn upload(template: &Template, client: &CdrClient) -> Result<(), Error> {
    let outcome = client
        .upload_template(template.form())
        .await
        .map_err(|source| Error::TemplateStore {
            template: template.id().to_owned(),
            source: Box::new(source),
        })?;
    match outcome {
        UploadOutcome::Stored => {
            tracing::info!(
                template = template.id(),
                "stored a shipped template in the CDR"
            );
            Ok(())
        }
        UploadOutcome::AlreadyHeld => Ok(()),
        UploadOutcome::Refused(upstream) => Err(Error::TemplateNotStored {
            template: template.id().to_owned(),
            upstream: Box::new(upstream),
        }),
    }
}

/// Whether `held` and `shipped` have the same Web Template tree.
fn same(held: &WebTemplateIndex, shipped: &WebTemplateIndex) -> bool {
    let tree = |index: &WebTemplateIndex| serde_json::to_string(&index.web_template().tree);
    matches!((tree(held), tree(shipped)), (Ok(held), Ok(shipped)) if held == shipped)
}
