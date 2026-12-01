- `etl run --resume` reads the watermarks of a page of compositions in one
  query, the identifiers bound as one parameter, where it sent one query per
  composition; a resumed run over three compositions now sends one watermark
  query where it sent three. The rows it skips and commits are the same.
