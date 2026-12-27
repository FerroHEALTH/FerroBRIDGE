- **A vaccination in the wrong record after an undone merge is not stored again from the
  next list.** While it waits to be moved, the sender gets a warning at its RXA. Once it is
  moved, the list is compared with it in the right record. A vaccination that differs from
  the waiting one is not stored and never dropped unseen: the sender is told, the failures
  queue lists it as `vaccination-awaits-move`, and a message that brings nothing else is
  answered `AR`, so that its sender keeps it.
