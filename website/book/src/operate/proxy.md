<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Serving it over HTTPS

A proxy in front of the console ends TLS. The console itself serves plain
HTTP and has no TLS setting of its own. The bridge can end TLS itself
([`[server.tls]`](../reference/configuration.md#servertls)), and behind the
proxy it does not have to. No specification governs the choice of proxy: it
is FerroBRIDGE's own design.

## With Docker: the Caddy overlay

Download `compose.caddy.yaml` and `Caddyfile` from the release beside your
`compose.yaml`, and start the
[quickstart](container.md#running-it-with-compose) with both files:

```sh
docker compose -f compose.yaml -f compose.caddy.yaml --profile console up
```

The console is at `https://localhost/`, and the FHIR facade, once you turn
it on, at `https://localhost/fhir`. Caddy signs for localhost with a CA of
its own, which your browser does not know. Export its certificate to trust
it:

```sh
docker compose -f compose.yaml -f compose.caddy.yaml \
  cp caddy:/data/caddy/pki/authorities/local/root.crt caddy-root.crt
```

For a public name, put these lines in a `.env` file beside the files. Caddy
then obtains the certificate and renews it. The name has to resolve to the
machine, and ports 80 and 443 have to be reachable from the internet.

```sh
FERROBRIDGE_HOST=bridge.example.org
FERROBRIDGE_BIND_HOST=0.0.0.0
FERROBRIDGE_CONSOLE__OIDC__REDIRECT_URI=https://${FERROBRIDGE_HOST}/auth/callback
```

Register that redirect URI at your OpenID Provider, and set the provider's
other variables as [the console profile](container.md#the-console-profile)
describes. Name the same host in the bridge's file, where
`[facade] base_url` is `https://bridge.example.org/fhir`.

What the overlay sets:

- **Ports.** Caddy publishes 80 and 443, and no other service publishes a
  port. The bridge and the console listen on `127.0.0.1` inside Caddy's
  network namespace.
- **What is public.** Caddy sends `/fhir`, `/shl`, `/inbound`, `/pmir/feed`
  and `/.well-known/smart-configuration` to the bridge and every other path
  to the console. The operator API and the health answers are not public:
  the console reads them inside the namespace.
- **Forwarded headers.** Caddy replaces the `X-Forwarded-*` headers a client
  sends with its own. The bridge and the console believe them from
  `127.0.0.1` alone.
- **Cookies.** The console's session cookie is `Secure` and carries the
  `__Host-` prefix.
- **The log.** Caddy writes no access log and no line of a failed request,
  because both name the address of a page.

## With another proxy

An nginx, a load balancer or a Kubernetes ingress has to do the same:

- End TLS, and send `http` on to `https`.
- Pass the `Host` header on unchanged.
- Set `X-Forwarded-For` and `X-Forwarded-Proto`, and drop what the client
  sent under those names. The console reads no other
  forwarded header.
- Be the only way in. Keep the console's port and the bridge's port off
  every network a client can reach, because the hop behind the proxy is
  plain HTTP and carries session cookies and access tokens.
- Keep the address of a request out of its log. It can name a record or
  carry an authorization code.

Then name the proxy in both files, by its address or its network. In the
console's file:

```toml
[server]
trusted_proxies = ["10.0.0.5"]
```

In the bridge's file, with the header the proxy sets:

```toml
[server]
trusted_proxies = ["10.0.0.5"]
forwarded_header = "x-forwarded-for"
```

Both lists are empty by default, and a forwarded header from any other
address is ignored. Without the console's entry the console takes every
request for plain `http`, and a refused form may not go back to its own
page. Never name a network that clients are in: whoever is in the list can
claim any address.

Set `APP_URL` to the console's `https` address, and keep
`[session] secure_cookie` at its default, `true`.
