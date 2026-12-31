// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An address no server answers on, for the cases that need an unreachable
//! upstream, and a port held for one server ([`HeldPort`]).
//!
//! Dropping a `wiremock::MockServer` does not free its address: wiremock pools
//! released servers and they keep answering, `404` by default, and a released
//! port can be handed to another test's server before the test connects. A
//! fixed low port (`127.0.0.1:1`) is closed on most hosts and promised on none.
//! On Linux [`closed_port`] keeps a socket bound to the port without a listen,
//! so a connect is refused at once and no other bind can take the port while
//! the returned [`ClosedPort`] is held. Such a socket leaves a connect to time
//! out on macOS, so there the port is released at once, as before. No
//! specification governs this: our own design.

use core::fmt;
use core::ops::Deref;
use std::net::{Ipv4Addr, SocketAddr};

/// Why no closed port could be found.
#[derive(Debug, thiserror::Error)]
#[error("cannot find a closed loopback port")]
pub struct ClosedPortError {
    /// What the socket layer reported.
    #[source]
    source: std::io::Error,
}

/// A loopback address nothing listens on, kept closed while this is held.
#[derive(Debug)]
pub struct ClosedPort {
    address: SocketAddr,
    #[cfg(target_os = "linux")]
    _reservation: socket2::Socket,
}

impl ClosedPort {
    /// Returns the address.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }
}

impl fmt::Display for ClosedPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.address.fmt(f)
    }
}

/// `http://` and a closed loopback address, with no trailing slash, kept
/// closed while this is held.
#[derive(Debug)]
pub struct ClosedUrl {
    url: String,
    _port: ClosedPort,
}

impl Deref for ClosedUrl {
    type Target = str;

    fn deref(&self) -> &str {
        &self.url
    }
}

impl fmt::Display for ClosedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.url)
    }
}

/// Returns a loopback address nothing listens on.
///
/// # Errors
/// Returns [`ClosedPortError`] when no loopback port can be bound.
#[cfg(target_os = "linux")]
pub fn closed_port() -> Result<ClosedPort, ClosedPortError> {
    use socket2::{Domain, Socket, Type};
    let error = |source| ClosedPortError { source };
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).map_err(error)?;
    socket
        .bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())
        .map_err(error)?;
    let address = socket
        .local_addr()
        .map_err(error)?
        .as_socket()
        .ok_or_else(|| {
            error(std::io::Error::other(
                "the bound address is not an IP address",
            ))
        })?;
    Ok(ClosedPort {
        address,
        _reservation: socket,
    })
}

/// Returns a loopback address nothing listens on.
///
/// # Errors
/// Returns [`ClosedPortError`] when no loopback port can be bound.
#[cfg(not(target_os = "linux"))]
pub fn closed_port() -> Result<ClosedPort, ClosedPortError> {
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|source| ClosedPortError { source })?;
    let address = listener
        .local_addr()
        .map_err(|source| ClosedPortError { source })?;
    Ok(ClosedPort { address })
}

/// Returns `http://` and a loopback address nothing listens on, with no
/// trailing slash.
///
/// # Errors
/// Returns [`ClosedPortError`] when no loopback port can be bound.
pub fn closed_http_url() -> Result<ClosedUrl, ClosedPortError> {
    let port = closed_port()?;
    Ok(ClosedUrl {
        url: format!("http://{port}"),
        _port: port,
    })
}

/// The loopback address a server runs on beside the port held for it.
const BESIDE: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

/// A port that is one test's alone, for a server that has to be told its port
/// before it starts.
///
/// The system gives the port and this value listens on it on `127.0.0.1`
/// until it is dropped, so the system gives it to nobody else and no server
/// can take it on every address. The server listens on the same port of
/// [`HeldPort::beside`], another address of the loopback network. Linux
/// answers on the whole of `127.0.0.0/8`; other systems do not. No
/// specification governs this: our own design.
#[derive(Debug)]
pub struct HeldPort {
    listener: tokio::net::TcpListener,
    port: u16,
}

impl HeldPort {
    /// Takes a port the system gives.
    ///
    /// # Errors
    /// Returns the I/O error of a system that gives none.
    pub async fn take() -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    /// Returns the address the server listens on.
    #[must_use]
    pub fn beside(&self) -> SocketAddr {
        SocketAddr::from((BESIDE, self.port))
    }

    /// Returns the held address itself, which answers once it is
    /// [relayed](HeldPort::relayed).
    #[must_use]
    pub fn held(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))
    }

    /// Passes each connection to the held address on to the server beside it,
    /// for a server whose clients take plain `http` from `127.0.0.1` alone.
    ///
    /// The relay ends, and the port is free again, when the returned set is
    /// dropped.
    #[must_use]
    pub fn relayed(self) -> tokio::task::JoinSet<()> {
        let server = self.beside();
        let mut relay = tokio::task::JoinSet::new();
        relay.spawn(async move {
            let mut passing = tokio::task::JoinSet::new();
            while let Ok((mut client, _)) = self.listener.accept().await {
                while passing.try_join_next().is_some() {}
                passing.spawn(async move {
                    if let Ok(mut server) = tokio::net::TcpStream::connect(server).await {
                        // A side that goes away ends the connection, as it does without a relay.
                        drop(tokio::io::copy_bidirectional(&mut client, &mut server).await);
                    }
                });
            }
        });
        relay
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::HeldPort;
    use super::closed_port;

    #[test]
    #[expect(clippy::panic_in_result_fn, reason = "test assertions")]
    fn a_connect_to_a_closed_port_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let port = closed_port()?;
        let error = std::net::TcpStream::connect(port.address())
            .err()
            .ok_or("nothing listens on a closed port")?;
        assert_eq!(std::io::ErrorKind::ConnectionRefused, error.kind());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[expect(clippy::panic_in_result_fn, reason = "test assertions")]
    fn a_held_closed_port_cannot_be_bound_by_another_listener()
    -> Result<(), Box<dyn std::error::Error>> {
        let port = closed_port()?;
        let error = std::net::TcpListener::bind(port.address())
            .err()
            .ok_or("a held closed port was bound again")?;
        assert_eq!(std::io::ErrorKind::AddrInUse, error.kind());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[expect(clippy::panic_in_result_fn, reason = "test assertions")]
    async fn a_held_port_is_free_beside_it_and_taken_everywhere_else()
    -> Result<(), Box<dyn std::error::Error>> {
        let held = HeldPort::take().await?;
        let everywhere = std::net::SocketAddr::from(([0, 0, 0, 0], held.held().port()));
        for address in [held.held(), everywhere] {
            let error = std::net::TcpListener::bind(address)
                .err()
                .ok_or("a held port was bound again")?;
            assert_eq!(std::io::ErrorKind::AddrInUse, error.kind(), "{address}");
        }
        assert!(std::net::TcpListener::bind(held.beside()).is_ok());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[expect(clippy::panic_in_result_fn, reason = "test assertions")]
    async fn a_relayed_port_reaches_the_server_beside_it() -> Result<(), Box<dyn std::error::Error>>
    {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let held = HeldPort::take().await?;
        let address = held.held();
        let server = tokio::net::TcpListener::bind(held.beside()).await?;
        let _relay = held.relayed();
        let mut client = tokio::net::TcpStream::connect(address).await?;
        client.write_all(b"ping").await?;
        let (mut accepted, _) = server.accept().await?;
        let mut asked = [0_u8; 4];
        accepted.read_exact(&mut asked).await?;
        accepted.write_all(b"pong").await?;
        let mut answered = [0_u8; 4];
        client.read_exact(&mut answered).await?;
        assert_eq!((b"ping", b"pong"), (&asked, &answered));
        Ok(())
    }
}
