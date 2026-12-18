// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every `toml` block of the book's operator console page is a configuration
//! the console's loader reads, so a key the book shows is a key the console
//! takes.

use std::collections::BTreeMap;

use app::config::Config;

/// The book's operator console page.
const PAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../website/book/src/operate/operator-console.md"
);

/// Each `toml` block of `text`, with the line its fence opens on.
fn blocks(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for (index, line) in text.lines().enumerate() {
        match open.take() {
            None if line == "```toml" => open = Some((index + 1, String::new())),
            None => {}
            Some(block) if line == "```" => found.push(block),
            Some((at, mut body)) => {
                body.push_str(line);
                body.push('\n');
                open = Some((at, body));
            }
        }
    }
    found
}

#[test]
fn every_toml_block_of_the_console_page_is_a_configuration_the_console_reads() {
    let text = std::fs::read_to_string(PAGE).expect("the book page is read");
    let found = blocks(&text);
    assert!(
        found.len() >= 2,
        "the page holds its two configuration blocks"
    );
    let refused: Vec<String> = found
        .iter()
        .filter_map(|(line, body)| {
            Config::from_sources(Some(body), &BTreeMap::new())
                .err()
                .map(|error| format!("operator-console.md:{line}: {error}"))
        })
        .collect();
    assert!(
        refused.is_empty(),
        "the console refuses these blocks of the book:\n{}",
        refused.join("\n")
    );
}

#[test]
fn a_block_with_a_key_the_console_does_not_take_is_refused() {
    let refused = Config::from_sources(
        Some("[bridge]\nlisten = \"0.0.0.0:3000\"\n"),
        &BTreeMap::new(),
    );
    assert!(refused.is_err(), "an unknown key is refused");
}
