// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test OpenID Provider as a program, which signs every browser in at
//! once, for the compose lane that runs the console behind Caddy
//! (`scripts/quickstart/caddy.sh`).
//!
//! Its issuer is [`ISSUER`] on the loopback of the network namespace it runs
//! in, where the console reaches it. A published container port arrives on
//! another interface, so [`PUBLISHED`] forwards to it.
#![expect(
    clippy::print_stderr,
    reason = "an example reports why it could not start on its standard error"
)]

use std::process::ExitCode;

use ferrobridge_testkit::oidc::Provider;
use tokio::net::{TcpListener, TcpStream};

/// The console's client id at the provider.
const CLIENT_ID: &str = "ferrobridge-console";

/// Where the provider listens and what its issuer names.
const ISSUER: &str = "127.0.0.1:8180";

/// Where a published port reaches the provider.
const PUBLISHED: &str = "0.0.0.0:8181";

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let provider = Provider::start_on(std::net::TcpListener::bind(ISSUER)?).await?;
    provider
        .approve(CLIENT_ID, "synthetic-operator-access-token")
        .await;
    let published = TcpListener::bind(PUBLISHED).await?;
    loop {
        let (mut browser, _) = published.accept().await?;
        tokio::spawn(async move {
            let relayed = async {
                let mut issuer = TcpStream::connect(ISSUER).await?;
                tokio::io::copy_bidirectional(&mut browser, &mut issuer).await
            };
            if let Err(error) = relayed.await {
                eprintln!("a connection ended early: {error}");
            }
        });
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match serve().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("the provider could not run: {error}");
            ExitCode::FAILURE
        }
    }
}
