- **A message with a line feed after each segment is refused with that reason.** The `AR` names the
  line feed, which HL7 does not have, and what to change. For a sender that cannot leave it out, set
  `line_feed_after_segment` in its source: the bridge then reads its messages without the line feeds.
  The setting is off unless you set it, and a line feed inside a field stays a part of the text.
