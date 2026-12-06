// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `_file` secrets and the credentials sections.

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::error::Error;
use ferrohealth_smart::config::ConfigError;
use secrecy::ExposeSecret;
use std::collections::BTreeMap;
use std::io::Write;

#[test]
fn a_secret_file_sibling_is_read_at_boot() -> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "synthetic-password")?;
    let text = format!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n[cdr.endpoint.credentials]\nuser = \"bridge\"\npassword_file = {:?}\n",
        file.path()
    );

    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let cdr = settings.cdr.as_ref().ok_or("the CDR lane is on")?;
    match cdr.credentials.as_ref() {
        Some(ferrobridge_server::cdr::config::CdrCredentials::Basic { password, .. }) => {
            assert_eq!(
                "synthetic-password",
                password.expose_secret(),
                "the trailing newline of the file is not part of the secret"
            );
        }
        other => return Err(format!("expected basic authentication, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_cdm_url_file_sibling_is_read_at_boot() -> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "postgres://bridge@127.0.0.1:1/cdm?sslmode=disable")?;
    let text = format!("[cdm]\nurl_file = {:?}\n", file.path());

    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    assert_eq!(
        Some("postgres://bridge@127.0.0.1:1/cdm?sslmode=disable"),
        settings.cdm.as_ref().map(|cdm| cdm.url.expose_secret())
    );
    Ok(())
}

#[test]
fn a_cdm_root_certificate_is_read_from_the_url_its_environment_name_sets()
-> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "not a certificate")?;
    let environment = BTreeMap::from([(
        String::from("FERROBRIDGE__CDM__URL"),
        format!(
            "postgres://bridge@db.invalid/cdm?sslmode=verify-full&sslrootcert={}",
            file.path().display()
        ),
    )]);

    let error = Config::from_sources(None, &environment)?
        .resolve(Process::Server)
        .expect_err("the file holds no certificate");
    assert!(
        matches!(&error, Error::CdmConnection { key, .. } if key == "cdm.url"),
        "the refusal names the key the variable sets: {error:?}"
    );
    Ok(())
}

#[test]
fn a_value_and_its_file_sibling_together_refuse_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials]\nuser = \"bridge\"\npassword = \"inline\"\npassword_file = \"/run/secrets/password\"\n",
    );

    let error = Config::from_sources(Some(text), &BTreeMap::new())?
        .resolve(Process::Server)
        .expect_err("a secret set twice is a boot error");
    match &error {
        Error::Credentials { section, source }
            if let ConfigError::Secret { key } = source.as_ref() =>
        {
            assert_eq!("cdr.endpoint.credentials", section);
            assert_eq!(&"credentials.password", key);
        }
        other => return Err(format!("expected a conflict, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_secret_file_that_cannot_be_read_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials]\nuser = \"bridge\"\npassword_file = \"/nonexistent/password\"\n",
    );

    let error = Config::from_sources(Some(text), &BTreeMap::new())?
        .resolve(Process::Server)
        .expect_err("an unreadable secret is a boot error");
    match &error {
        Error::Credentials { section, source }
            if let ConfigError::SecretFile { path, .. } = source.as_ref() =>
        {
            assert_eq!("cdr.endpoint.credentials", section);
            assert_eq!(std::path::Path::new("/nonexistent/password"), path);
            assert!(
                std::error::Error::source(&error).is_some(),
                "the refusal keeps the file system's own cause"
            );
        }
        other => return Err(format!("expected a secret error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_user_without_a_password_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials]\nuser = \"bridge\"\n",
    );

    let error = Config::from_sources(Some(text), &BTreeMap::new())?
        .resolve(Process::Server)
        .expect_err("basic authentication needs both halves");
    match &error {
        Error::Credentials { section, source }
            if let ConfigError::Secret { key } = source.as_ref() =>
        {
            assert_eq!("cdr.endpoint.credentials", section);
            assert_eq!(&"credentials.password", key);
        }
        other => return Err(format!("expected a missing password, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_user_file_sibling_is_an_unknown_key() {
    // NOTE: no specification governs this: our own design, the shared
    // credentials table reads the user-id inline, since it is no secret.
    for credentials in [
        "user_file = \"/run/secrets/user\"\npassword = \"p\"\n",
        "user = \"bridge\"\nuser_file = \"/run/secrets/user\"\npassword = \"p\"\n",
    ] {
        let text = format!(
            "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n[cdr.endpoint.credentials]\n{credentials}"
        );
        let error = Config::from_sources(Some(&text), &BTreeMap::new())
            .expect_err("user_file is no key of the table");
        assert!(matches!(error, Error::Parse { .. }), "{error:?}");
        assert!(
            format!("{:?}", std::error::Error::source(&error)).contains("user_file"),
            "the refusal names the key: {error:?}"
        );
    }
}

#[test]
fn a_password_without_a_user_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials]\npassword = \"p\"\n",
    );
    let error = Config::from_sources(Some(text), &BTreeMap::new())?
        .resolve(Process::Server)
        .expect_err("basic authentication needs both halves");
    assert!(
        matches!(
            &error,
            Error::Credentials { source, .. }
                if matches!(
                    source.as_ref(),
                    ConfigError::Missing {
                        key: "credentials.user"
                    }
                )
        ),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn no_inline_secret_reaches_the_debug_rendering_of_the_tree_or_the_settings()
-> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials]\nuser = \"bridge\"\npassword = \"synthetic-cdr-password\"\n\n",
        "[terminology]\nendpoint.url = \"http://tx.invalid/fhir\"\n\n",
        "[terminology.endpoint.credentials]\nuser = \"bridge\"\npassword = \"synthetic-tx-password\"\n\n",
        "[cdm]\nurl = \"postgres://bridge:synthetic-db-password@127.0.0.1:1/cdm?sslmode=disable\"\n",
    );
    let config = Config::from_sources(Some(text), &BTreeMap::new())?;
    let tree = format!("{config:?}");
    let settings = format!("{:?}", config.resolve(Process::Server)?);
    for rendered in [&tree, &settings] {
        for secret in [
            "synthetic-cdr-password",
            "synthetic-tx-password",
            "synthetic-db-password",
        ] {
            assert!(
                !rendered.contains(secret),
                "a secret reached the Debug rendering"
            );
        }
    }
    Ok(())
}

#[test]
fn no_inline_client_secret_reaches_the_debug_rendering_of_the_tree()
-> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n",
        "[cdr.endpoint.credentials.oauth]\ntoken_endpoint = \"https://idp.invalid/token\"\n",
        "client_id = \"bridge\"\nclient_secret = \"synthetic-client-secret\"\n",
    );
    let config = Config::from_sources(Some(text), &BTreeMap::new())?;
    let tree = format!("{config:?}");
    let settings = format!("{:?}", config.resolve(Process::Server)?);
    assert!(
        !tree.contains("synthetic-client-secret"),
        "the client secret reached the Debug rendering of the tree"
    );
    assert!(
        !settings.contains("synthetic-client-secret"),
        "the client secret reached the Debug rendering of the settings"
    );
    Ok(())
}
