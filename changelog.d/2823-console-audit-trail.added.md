- The console's Audit trail lists every change an operator made and every sign-in, newest first,
  with who, the action in words, its object and the reason, filtered by a range of days, an actor and an
  action, paged, and exported as CSV. The console reports each sign-in to the bridge through
  `POST /operator/audit/sign-in` once its session is established.
