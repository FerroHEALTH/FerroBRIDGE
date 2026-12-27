// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals to boot on an unknown key, a wrong type or a bad value.

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::error::Error;
use std::collections::BTreeMap;

#[test]
fn an_unknown_key_refuses_to_boot_and_the_message_names_it()
-> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(Some("[server]\nlisten_port = 8080\n"), &BTreeMap::new())
        .expect_err("an unknown key is a boot error");
    let Error::Parse { source } = &error else {
        return Err(format!("expected a parse error, got {error:?}").into());
    };
    assert!(
        source.to_string().contains("listen_port"),
        "the refusal names the key: {source}"
    );
    Ok(())
}

#[test]
fn an_unknown_section_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(Some("[cache]\nsize = 1\n"), &BTreeMap::new())
        .expect_err("an unknown section is a boot error");
    let Error::Parse { source } = &error else {
        return Err(format!("expected a parse error, got {error:?}").into());
    };
    assert!(source.to_string().contains("cache"), "{source}");
    Ok(())
}

#[test]
fn a_value_of_the_wrong_type_refuses_to_boot_and_the_message_names_its_key()
-> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(
        Some("[server]\nrequest_timeout_ms = \"thirty seconds\"\n"),
        &BTreeMap::new(),
    )
    .expect_err("a string is not a millisecond count");
    let Error::Parse { source } = &error else {
        return Err(format!("expected a parse error, got {error:?}").into());
    };
    assert!(
        source.to_string().contains("request_timeout_ms"),
        "the refusal names the key: {source}"
    );
    Ok(())
}

#[test]
fn an_unknown_log_format_refuses_to_boot_and_names_its_key()
-> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(Some("[telemetry]\nformat = \"xml\"\n"), &BTreeMap::new())
        .expect_err("xml is not a rendering");
    let Error::Parse { source } = &error else {
        return Err(format!("expected a parse error, got {error:?}").into());
    };
    let rendered = source.to_string();
    assert!(rendered.contains("format"), "{rendered}");
    assert!(rendered.contains("xml"), "{rendered}");
    Ok(())
}

#[test]
fn a_bad_listen_address_a_bad_url_and_a_bad_release_each_name_their_key()
-> Result<(), Box<dyn std::error::Error>> {
    let listen = Config::from_sources(Some("[server]\nlisten = \"nowhere\"\n"), &BTreeMap::new())
        .expect_err("nowhere is not a socket address");
    match &listen {
        Error::Parse { source } => assert!(
            source.to_string().contains("server.listen"),
            "the refusal names the key: {source}"
        ),
        other => return Err(format!("expected a refusal of the key, got {other:?}").into()),
    }

    let url = Config::from_sources(
        Some("[cdr]\nendpoint.url = \"not a url\"\n"),
        &BTreeMap::new(),
    )?
    .resolve(Process::Server)
    .expect_err("that is not a URL");
    match &url {
        Error::Url { key, .. } => assert_eq!("cdr.endpoint.url", key),
        other => return Err(format!("expected a URL error, got {other:?}").into()),
    }

    let release = Config::from_sources(
        Some("[terminology]\nendpoint.url = \"http://tx.invalid/r5\"\nwire_version = \"r5\"\n"),
        &BTreeMap::new(),
    )?
    .resolve(Process::Server)
    .expect_err("this client does not speak R5");
    match &release {
        Error::WireVersion { key, value } => {
            assert_eq!("terminology.wire_version", key);
            assert_eq!("r5", value);
            assert!(
                release.to_string().contains("stu3, r4 and r4b"),
                "the refusal lists every release: {release}"
            );
        }
        other => return Err(format!("expected a release error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_section_that_is_present_and_names_no_url_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(Some("[cdr]\nendpoint.timeout = \"1s\"\n"), &BTreeMap::new())?
        .resolve(Process::Server)
        .expect_err("a CDR lane with no base URL cannot start");
    match &error {
        Error::Missing { key } => assert_eq!("cdr.endpoint.url", key),
        other => return Err(format!("expected a missing key, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_caller_rate_refuses_to_boot_because_the_bridge_limits_no_caller()
-> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(
        Some("[server.caller_rate]\nrequests_per_second = 5\nburst = 10\n"),
        &BTreeMap::new(),
    )?
    .resolve(Process::Server)
    .expect_err("no caller rate is applied");
    assert!(matches!(error, Error::CallerRate), "{error:?}");
    Ok(())
}

/// A commit has to be over before what its message holds is given up.
#[test]
fn a_cdr_timeout_above_two_minutes_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let with = |timeout: &str| {
        let cdr = format!(
            "{}[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\nendpoint.timeout = \"{timeout}\"\n",
            crate::support::IDENTITY_SOURCE
        );
        Config::from_sources(Some(&cdr), &BTreeMap::new())?.resolve(Process::Job)
    };
    with("120s")?;
    let error = with("121s").err().ok_or("a longer one is refused")?;
    assert!(matches!(error, Error::CdrTimeout { .. }), "{error:?}");
    assert!(
        error.to_string().contains("cdr.endpoint.timeout"),
        "{error}"
    );
    Ok(())
}
