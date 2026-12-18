- The operator console is a Laravel for Rust app whose pages are React
  components drawn with `@ferrohealth/ui` 0.9.0, on the approved design:
  the frame with the Bridge, Mapping and Operations groups and the bridge's
  status pill, the sign-in, signed-out, expired and sign-in-stopped pages,
  and the Overview with what needs the operator, the mappings running, the
  connections up and each lane. The console's configuration has `[site]`,
  `[bridge]`, `[oidc]` and `[session]`; `APP_KEY`, `APP_URL` and
  `SERVER_PORT` set the app, and the image's health check asks `GET /up`.
  The release tarball carries the binary with the pages' bundle and root
  view.
