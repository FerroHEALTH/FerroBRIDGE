- `GET /operator/audit` and `GET /operator/audit.csv` read the operator
  action record: every change an operator made through the operator API
  and every console sign-in, newest first, with the actor, the action, what
  it acted on, the reason and the status, filtered by date range, actor and
  action and paged. `POST /operator/audit/sign-in` records a sign-in. The
  record lives in the state store and carries no clinical value or token.
