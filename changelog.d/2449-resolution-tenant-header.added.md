- A webhook source's resolution call header value may name `{tenant}`,
  which the call replaces by the item's tenant. The Nedap Ons template sends
  the customer code in `X-Customer-Code` on both calls, so its tenants can
  present a connector or global certificate as well as an environment
  certificate.
