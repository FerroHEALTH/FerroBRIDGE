// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The book's screenshots of the operator console, taken behind the
//! `FERROBRIDGE_SCREENSHOTS` gate, and the guard that every console route
//! has one.
//!
//! With `FERROBRIDGE_SCREENSHOTS=1` the capture drives the journeys' stack
//! and browser through every shot of [`catalogue::shots`], in the light and the dark
//! theme, at 1440 CSS pixels wide and the full height of the page, and
//! writes each as `<image>.png` and `<image>-dark.png` under [`IMAGES`]; it
//! takes each again at 390 CSS pixels, a phone, under the ignored
//! [`NARROW_IMAGES`], for the visual review the book does not show.
//! Without the gate the capture returns at once, so no CI job takes a
//! screenshot.
//!
//! The capture then writes the release it ran at to [`CAPTURED`] beside the
//! images.
//!
//! The guard runs in the ordinary suite: every route the console's router
//! declares is shown by a shot, every shot has both images on disk, every
//! image is a shot's, every light image is shown by a page of the book, and
//! [`CAPTURED`] names the workspace version, so a release bump fails until the
//! images are taken again.
//! No specification governs the screenshots: our own design.

use std::collections::BTreeSet;
use std::error::Error;
use std::path::{Path, PathBuf};

use ferrobridge_console::server::PREFERENCE_PREFIX;
use serde::Deserialize;
use serde_json::json;
use thirtyfour::{By, Cookie};

use crate::journeys::browser::{Browser, with_browser};
use crate::journeys::editor::{
    MISSING_TEMPLATE, TEMPLATE, context, context_path, draft, press, reload, save,
};
use crate::journeys::playground::{bundle, loaded, to_fhir, to_openehr};
use crate::journeys::screenshots::catalogue::EDIT_CHECKED;
use crate::journeys::screenshots::catalogue::EDIT_CONFIRM;
use crate::journeys::screenshots::catalogue::EDIT_REFUSED;
use crate::journeys::screenshots::catalogue::EDIT_SAVED;
use crate::journeys::screenshots::catalogue::EVENTS_DEGRADED;
use crate::journeys::screenshots::catalogue::MAPPINGS_IMPORTED;
use crate::journeys::screenshots::catalogue::MAPPINGS_RELOADED;
use crate::journeys::screenshots::catalogue::MAPPINGS_REVISIONS;
use crate::journeys::screenshots::catalogue::NOT_FOUND;
use crate::journeys::screenshots::catalogue::OMOP_RUN;
use crate::journeys::screenshots::catalogue::OMOP_RUNS;
use crate::journeys::screenshots::catalogue::PAGES;
use crate::journeys::screenshots::catalogue::PLAYGROUND_ANSWERED;
use crate::journeys::screenshots::catalogue::PLAYGROUND_OFF;
use crate::journeys::screenshots::catalogue::PLAYGROUND_REFUSED;
use crate::journeys::screenshots::catalogue::REVISION;
use crate::journeys::screenshots::catalogue::SIGN_IN;
use crate::journeys::screenshots::catalogue::SIGNED_OUT;
use crate::journeys::screenshots::catalogue::SOURCE;
use crate::journeys::screenshots::catalogue::SOURCE_NEW;
use crate::journeys::screenshots::catalogue::SOURCES;
use crate::journeys::screenshots::catalogue::shots;
use crate::journeys::sign_in::sign_in;
use crate::journeys::stack::{Lanes, Stack};

mod catalogue;

/// The environment variable that opts in to the capture.
const SCREENSHOTS_GATE: &str = "FERROBRIDGE_SCREENSHOTS";

/// The loopback port of the bridge the book's pages are captured from, fixed
/// so the address the pages draw is the same every run.
const BRIDGE_PORT: u16 = 47180;

/// The loopback port of the bridge whose operations lane is off.
const BRIDGE_PORT_OFF: u16 = 47181;

/// The loopback port of the bridge whose events lane cannot reach its broker.
const BRIDGE_PORT_EVENTS: u16 = 47182;

/// The loopback port of the bridge whose ETL keeps a run history.
const BRIDGE_PORT_ETL: u16 = 47183;

/// The loopback port of the bridge that keeps inbound sources.
const BRIDGE_PORT_SOURCES: u16 = 47184;

/// The document of the inbound source the capture creates.
const SOURCE_DOCUMENT: &str = r#"{"routes": [{"sending_application": "MONITOR", "sending_facility": "WARD-4", "source_cidrs": ["10.20.0.0/16"]}]}"#;

/// The book's folder of console screenshots, from the workspace root.
const IMAGES: &str = "website/book/src/operate/img/console";

/// The file beside the images that names the release they show.
const CAPTURED: &str = "captured-version.txt";

/// The ignored folder of the phone-width screenshots, from the workspace
/// root.
const NARROW_IMAGES: &str = "target/console-screenshots/narrow";

/// A width a screenshot is taken at.
#[derive(Debug, Clone, Copy)]
enum Width {
    /// 1440 CSS pixels, the book's.
    Wide,
    /// 390 CSS pixels, a phone.
    Narrow,
}

impl Width {
    /// The width in CSS pixels.
    const fn pixels(self) -> u32 {
        match self {
            Self::Wide => 1440,
            Self::Narrow => 390,
        }
    }
}

/// The height of the window a page is laid out in before its full height is
/// measured.
const HEIGHT: u32 = 900;

/// The tallest screenshot, so a page that grows without bound stays a file
/// the book can hold.
const TALLEST: u32 = 8000;

/// One screenshot of a console page.
#[derive(Debug)]
struct Shot {
    /// The image's name, without the theme suffix and the extension.
    image: &'static str,
    /// The route the page answers, as `ferrobridge_console::routes::ROUTES`
    /// names it, or `*` for a path the console does not serve.
    route: &'static str,
    /// The path the browser loads.
    url: &'static str,
    /// The `XPath` of an element the page shows once it has loaded.
    ready: &'static str,
    /// Whether the page is drawn in the shell, whose script modules the
    /// capture waits for.
    shell: bool,
}

impl Shot {
    /// A page in the shell, loaded at `url` for `route`.
    const fn page(
        image: &'static str,
        route: &'static str,
        url: &'static str,
        ready: &'static str,
    ) -> Self {
        Self {
            image,
            route,
            url,
            ready,
            shell: true,
        }
    }
}

/// The workspace root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The file of `image` in the theme `theme`.
fn file(image: &str, theme: Theme) -> PathBuf {
    root()
        .join(IMAGES)
        .join(format!("{image}{}.png", theme.suffix()))
}

/// A theme of the console.
#[derive(Debug, Clone, Copy)]
enum Theme {
    /// The light theme.
    Light,
    /// The dark theme.
    Dark,
}

impl Theme {
    /// The word the theme cookie holds.
    fn word(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// What the image's name carries for the theme.
    fn suffix(self) -> &'static str {
        match self {
            Self::Light => "",
            Self::Dark => "-dark",
        }
    }
}

/// The part of the Chrome `DevTools` Protocol's `Page.getLayoutMetrics`
/// answer the capture reads.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LayoutMetrics {
    /// The size of the page's content, in CSS pixels.
    css_content_size: ContentSize,
}

/// A size in CSS pixels.
#[derive(Debug, Deserialize)]
struct ContentSize {
    /// The height.
    height: f64,
}

/// Lays the page out in a window `height` CSS pixels tall at `width`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn window(browser: &Browser, width: Width, height: u32) -> Result<(), Box<dyn Error>> {
    browser
        .driver()
        .cdp()
        .send_raw(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width.pixels(), "height": height, "deviceScaleFactor": 1, "mobile": false }),
        )
        .await?;
    Ok(())
}

/// Where the image of `image` in `theme` at `width` is written: the book's
/// folder for the wide one, the ignored folder for the narrow one.
fn output(image: &str, theme: Theme, width: Width) -> PathBuf {
    match width {
        Width::Wide => file(image, theme),
        Width::Narrow => root()
            .join(NARROW_IMAGES)
            .join(format!("{image}{}.png", theme.suffix())),
    }
}

/// Has the browser report `theme` as the system's colour scheme, so the
/// form controls the browser draws match the page, and ask for reduced
/// motion, so a control the last action left under the pointer or in focus
/// is drawn at rest and never midway through its transition.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn scheme(browser: &Browser, theme: Theme) -> Result<(), Box<dyn Error>> {
    browser
        .driver()
        .cdp()
        .send_raw(
            "Emulation.setEmulatedMedia",
            json!({ "features": [
                { "name": "prefers-color-scheme", "value": theme.word() },
                { "name": "prefers-reduced-motion", "value": "reduce" }
            ] }),
        )
        .await?;
    Ok(())
}

/// The height of the page's content once its layout has settled, in whole
/// CSS pixels from [`HEIGHT`] to [`TALLEST`].
///
/// A panel the page fills after its ready element shows, such as a code view
/// laying out an answer, still grows for a frame or two, so the height is
/// read after the fonts load and two animation frames pass, again until two
/// readings agree, at most [`SETTLE_READINGS`] times.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn content_height(browser: &Browser) -> Result<u32, Box<dyn Error>> {
    let mut last = None;
    for _ in 0..SETTLE_READINGS {
        settle(browser).await?;
        let metrics = browser
            .driver()
            .cdp()
            .send_raw("Page.getLayoutMetrics", json!({}))
            .await?;
        let metrics: LayoutMetrics = serde_json::from_value(metrics)?;
        let content = metrics.css_content_size.height;
        let tall = (HEIGHT..=TALLEST)
            .find(|tall| f64::from(*tall) >= content)
            .unwrap_or(TALLEST);
        if last == Some(tall) {
            return Ok(tall);
        }
        last = Some(tall);
    }
    Err(format!("the page's height did not settle in {SETTLE_READINGS} readings").into())
}

/// How many times [`content_height`] reads the height before it gives up.
const SETTLE_READINGS: usize = 20;

/// The largest difference on one channel of one pixel that a new capture
/// may show against the image on disk and still leave that image in place.
///
/// Two captures of an unchanged page differ by at most 2 of 255 along the
/// border of a form control (Chrome 155 on macOS), while a changed glyph,
/// colour or layout moves pixels by far more (no specification governs this:
/// our own design).
const ANTIALIASING: u8 = 2;

/// Writes `png` to `path` unless the image already there shows the same page:
/// the same size and colour type, and no channel of any pixel more than
/// [`ANTIALIASING`] apart.
fn keep_or_write(path: &Path, png: &[u8]) -> Result<(), Box<dyn Error>> {
    if let Ok(held) = std::fs::read(path)
        && same_page(&held, png)
    {
        return Ok(());
    }
    std::fs::write(path, png)?;
    Ok(())
}

/// Whether two PNG images show the same page within [`ANTIALIASING`].
fn same_page(held: &[u8], fresh: &[u8]) -> bool {
    let (Some(held), Some(fresh)) = (pixels(held), pixels(fresh)) else {
        return false;
    };
    held.0 == fresh.0
        && held.1.len() == fresh.1.len()
        && held
            .1
            .iter()
            .zip(&fresh.1)
            .all(|(one, other)| one.abs_diff(*other) <= ANTIALIASING)
}

/// A decoded PNG: its size and colour type, and its samples.
type Decoded = ((u32, u32, png::ColorType), Vec<u8>);

/// Returns the decoded image, or `None` when `bytes` is no PNG this reads.
fn pixels(bytes: &[u8]) -> Option<Decoded> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(info.buffer_size());
    Some(((info.width, info.height, info.color_type), buffer))
}

/// Moves the pointer to the page's top left corner, over no control.
///
/// The pointer stays where the last click left it, and Chrome works out what
/// lies under it again only some time after a layout change, such as the
/// resize to the page's height, so a control there could be captured hovered
/// in one run and at rest in the next.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn rest_pointer(browser: &Browser) -> Result<(), Box<dyn Error>> {
    browser
        .driver()
        .cdp()
        .send_raw(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": 1, "y": 1 }),
        )
        .await?;
    Ok(())
}

/// Waits until the page's fonts have loaded and two animation frames have
/// been drawn, so a layout the last change started has been painted.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn settle(browser: &Browser) -> Result<(), Box<dyn Error>> {
    browser
        .driver()
        .cdp()
        .send_raw(
            "Runtime.evaluate",
            json!({
                "expression": "document.fonts.ready.then(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(true)))))",
                "awaitPromise": true,
            }),
        )
        .await?;
    Ok(())
}

/// The part of a Chrome `DevTools` Protocol answer that names a DOM node.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    /// The node, `0` when none matched.
    node_id: u64,
}

/// The document a `DOM.getDocument` answer names.
#[derive(Debug, Deserialize)]
struct Document {
    /// The document's root node.
    root: Found,
}

/// Scrolls the page back to its top, where the lockup or the sign-in card
/// sits: an answer takes the focus and scrolls the page to it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn to_top(browser: &Browser) -> Result<(), Box<dyn Error>> {
    let cdp = browser.driver().cdp();
    let document: Document =
        serde_json::from_value(cdp.send_raw("DOM.getDocument", json!({})).await?)?;
    let top: Found = serde_json::from_value(
        cdp.send_raw(
            "DOM.querySelector",
            json!({ "nodeId": document.root.node_id, "selector": "body > div" }),
        )
        .await?,
    )?;
    if top.node_id != 0 {
        cdp.send_raw(
            "DOM.scrollIntoViewIfNeeded",
            json!({ "nodeId": top.node_id, "rect": { "x": 0, "y": 0, "width": 1, "height": 1 } }),
        )
        .await?;
    }
    Ok(())
}

/// Waits for `shot` to show in `theme`, and writes it at the page's full
/// height.
async fn capture(
    browser: &Browser,
    shot: &Shot,
    theme: Theme,
    width: Width,
) -> Result<(), Box<dyn Error>> {
    browser.element(By::XPath(shot.ready)).await?;
    browser
        .element(By::Css(format!(r#"html[data-theme="{}"]"#, theme.word())))
        .await?;
    if shot.shell {
        loaded(browser).await?;
    }
    if PINNED_INSTANTS.contains(&shot.image) {
        pin_instants(browser).await?;
    }
    rest_pointer(browser).await?;
    let height = content_height(browser).await?;
    window(browser, width, height).await?;
    to_top(browser).await?;
    settle(browser).await?;
    let png = browser.driver().screenshot_as_png().await?;
    window(browser, width, HEIGHT).await?;
    keep_or_write(&output(shot.image, theme, width), &png)?;
    if shot.route != NOT_FOUND.route {
        return browser.console_clean(shot.image).await;
    }
    // The fallback answers 404, which the browser logs as an error: that
    // answer is the page shown, so it is the one entry allowed.
    let errors = browser.console_errors().await?;
    match errors.as_slice() {
        [error] if error.contains(shot.url) && error.contains("404") => Ok(()),
        _ => Err(format!("the page of an unknown path logged {errors:?}, not its one 404").into()),
    }
}

/// The shots that draw an instant the bridge read from its clock: when it
/// started, or when it recorded a revision.
const PINNED_INSTANTS: [&str; 5] = [
    "hl7v2-concept-maps",
    "mappings-revisions",
    "revision",
    "source",
    "sources",
];

/// The instant [`pin_instants`] draws in place of the clock's.
const PINNED: &str = "2026-11-03T09:00:00Z";

/// Draws [`PINNED`] in place of every instant the page shows in a code span,
/// so the image is the same at every capture (no specification governs this:
/// our own design).
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn pin_instants(browser: &Browser) -> Result<(), Box<dyn Error>> {
    let expression = format!(
        r"for (const node of document.querySelectorAll('code')) {{ if (/^\d{{4}}-\d{{2}}-\d{{2}}T\d{{2}}:\d{{2}}:\d{{2}}(\.\d+)?Z$/.test(node.textContent.trim())) {{ node.textContent = '{PINNED}'; }} }} true"
    );
    browser
        .driver()
        .cdp()
        .send_raw("Runtime.evaluate", json!({ "expression": expression }))
        .await?;
    Ok(())
}

/// Loads `shot` and captures it in `theme`.
async fn visit(
    browser: &Browser,
    stack: &Stack,
    shot: &Shot,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    browser.goto(&stack.url(shot.url)).await?;
    capture(browser, shot, theme, width).await
}

/// Puts the theme cookie for `theme` in the browser, which must be at the
/// console.
async fn choose(browser: &Browser, theme: Theme) -> Result<(), Box<dyn Error>> {
    let mut cookie = Cookie::new(format!("{PREFERENCE_PREFIX}theme"), theme.word());
    cookie.set_path("/");
    browser.driver().add_cookie(cookie).await?;
    scheme(browser, theme).await
}

/// Signs in to `stack` afresh in `theme`.
async fn enter(browser: &Browser, stack: &Stack, theme: Theme) -> Result<(), Box<dyn Error>> {
    browser.driver().delete_all_cookies().await?;
    browser.goto(&stack.url("/")).await?;
    choose(browser, theme).await?;
    browser.goto(&stack.url("/")).await
}

/// Runs the playground's answers, the editor's outcomes and a reload, and
/// captures each in `theme`.
async fn answers(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    browser.goto(&stack.url("/playground/toopenehr")).await?;
    loaded(browser).await?;
    to_openehr(browser, &bundle()?).await?;
    capture(browser, &PLAYGROUND_ANSWERED, theme, width).await?;
    browser.goto(&stack.url("/playground")).await?;
    loaded(browser).await?;
    to_fhir(browser, "{}").await?;
    capture(browser, &PLAYGROUND_REFUSED, theme, width).await?;

    let slug = "second";
    let path = context_path(slug);
    let invalid = context(slug, MISSING_TEMPLATE);
    draft(browser, stack, &path, &invalid).await?;
    press(browser, "check").await?;
    capture(browser, &EDIT_CHECKED, theme, width).await?;
    draft(browser, stack, &path, &invalid).await?;
    browser
        .element(By::Id("editor-reason"))
        .await?
        .send_keys("a context over a template the bridge lacks")
        .await?;
    press(browser, "save").await?;
    capture(browser, &EDIT_CONFIRM, theme, width).await?;
    press(browser, "confirm").await?;
    capture(browser, &EDIT_REFUSED, theme, width).await?;
    draft(browser, stack, &path, &context(slug, TEMPLATE)).await?;
    save(browser, "a second profile over the diagnosis").await?;
    capture(browser, &EDIT_SAVED, theme, width).await?;
    reload(browser, stack).await?;
    capture(browser, &MAPPINGS_RELOADED, theme, width).await?;
    visit(browser, stack, &MAPPINGS_REVISIONS, (theme, width)).await?;
    visit(browser, stack, &REVISION, (theme, width)).await?;
    let files = tempfile::tempdir()?;
    let zipped = crate::journeys::archive::archive(files.path(), "regional")?;
    crate::journeys::archive::import(
        browser,
        stack,
        &zipped,
        "a context from the regional repository",
    )
    .await?;
    capture(browser, &MAPPINGS_IMPORTED, theme, width).await
}

/// Captures every shot of the full stack in `theme`.
async fn every_page(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    enter(browser, stack, theme).await?;
    visit(browser, stack, &SIGN_IN, (theme, width)).await?;
    sign_in(browser, stack).await?;
    for shot in &PAGES {
        visit(browser, stack, shot, (theme, width)).await?;
    }
    answers(browser, stack, (theme, width)).await?;
    visit(browser, stack, &NOT_FOUND, (theme, width)).await?;
    visit(browser, stack, &SIGNED_OUT, (theme, width)).await
}

/// Captures the Events page of a bridge whose events lane cannot reach its
/// broker in `theme`, once its consumer has stalled.
async fn events_degraded(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    enter(browser, stack, theme).await?;
    sign_in(browser, stack).await?;
    visit(browser, stack, &EVENTS_DEGRADED, (theme, width)).await
}

/// Captures the OMOP ETL's runs and the report of one in `theme`, on a
/// bridge whose ETL keeps a run history.
async fn etl_runs(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    enter(browser, stack, theme).await?;
    sign_in(browser, stack).await?;
    visit(browser, stack, &OMOP_RUNS, (theme, width)).await?;
    visit(browser, stack, &OMOP_RUN, (theme, width)).await
}

/// Runs `script` in the page the browser shows.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn submit(browser: &Browser, script: &str) -> Result<(), Box<dyn Error>> {
    browser
        .driver()
        .cdp()
        .send_raw("Runtime.evaluate", json!({ "expression": script }))
        .await?;
    Ok(())
}

/// Captures the inbound sources in `theme`: the form of a new source, the
/// source the form creates once disabled, and the list.
async fn inbound_sources(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    enter(browser, stack, theme).await?;
    sign_in(browser, stack).await?;
    visit(browser, stack, &SOURCE_NEW, (theme, width)).await?;
    // NOTE: no specification governs this: our own design; the form is filled and posted in
    // one script, so no element a WebDriver call found goes stale while the page settles.
    submit(
        browser,
        &format!(
            "const f = document.querySelector('form[action=\"/sources/new\"]'); \
             f.elements['name'].value = 'ward-monitors'; f.elements['kind'].value = 'mllp'; \
             f.elements['document'].value = {}; \
             f.requestSubmit(f.querySelector('button[value=\"save\"]')); true",
            serde_json::to_string(SOURCE_DOCUMENT)?
        ),
    )
    .await?;
    browser
        .titled(&format!(
            "ward-monitors · {}",
            ferrobridge_console::app::PRODUCT
        ))
        .await?;
    submit(
        browser,
        "const f = document.querySelector('form[method=\"post\"] input[name=\"etag\"]').form; \
         f.elements['enabled'].checked = false; \
         f.requestSubmit(f.querySelector('button[value=\"save\"]')); true",
    )
    .await?;
    capture(browser, &SOURCE, theme, width).await?;
    visit(browser, stack, &SOURCES, (theme, width)).await
}

/// Captures the playground of a bridge whose operations lane is off in
/// `theme`.
async fn lane_off(
    browser: &Browser,
    stack: &Stack,
    (theme, width): (Theme, Width),
) -> Result<(), Box<dyn Error>> {
    enter(browser, stack, theme).await?;
    sign_in(browser, stack).await?;
    visit(browser, stack, &PLAYGROUND_OFF, (theme, width)).await
}

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
async fn the_book_shows_every_console_page_in_light_and_dark() -> Result<(), Box<dyn Error>> {
    if !std::env::var(SCREENSHOTS_GATE).is_ok_and(|value| value == "1") {
        return Ok(());
    }
    std::fs::create_dir_all(root().join(IMAGES))?;
    std::fs::create_dir_all(root().join(NARROW_IMAGES))?;
    // Each theme and width runs on a stack of its own, so a save one pass
    // made is not on another pass's pages.
    for width in [Width::Wide, Width::Narrow] {
        for theme in [Theme::Light, Theme::Dark] {
            let stack = Stack::capture(Lanes::All, BRIDGE_PORT).await?;
            let off = Stack::capture(Lanes::WithoutOperations, BRIDGE_PORT_OFF).await?;
            let events = Stack::capture(Lanes::WithEvents, BRIDGE_PORT_EVENTS).await?;
            let etl = Stack::capture(Lanes::WithEtl, BRIDGE_PORT_ETL).await?;
            let sources = Stack::capture(Lanes::All, BRIDGE_PORT_SOURCES).await?;
            with_browser(async |browser| {
                window(browser, width, HEIGHT).await?;
                every_page(browser, &stack, (theme, width)).await?;
                lane_off(browser, &off, (theme, width)).await?;
                events_degraded(browser, &events, (theme, width)).await?;
                etl_runs(browser, &etl, (theme, width)).await?;
                inbound_sources(browser, &sources, (theme, width)).await
            })
            .await?;
            stack.stop().await?;
            off.stop().await?;
            events.stop().await?;
            etl.stop().await?;
            sources.stop().await?;
        }
    }
    std::fs::write(
        root().join(IMAGES).join(CAPTURED),
        format!("{}\n", env!("CARGO_PKG_VERSION")),
    )?;
    Ok(())
}

/// The routes the console draws a page for, and `*`, the page for a path
/// it does not serve.
fn routes() -> Result<BTreeSet<String>, Box<dyn Error>> {
    let mut routes: BTreeSet<String> = ferrobridge_console::routes::ROUTES
        .iter()
        .map(|route| (*route).to_owned())
        .collect();
    if routes.is_empty() {
        return Err("the console declares no route".into());
    }
    routes.insert(String::from("*"));
    Ok(routes)
}

/// The text of every page of the book.
fn book() -> Result<String, Box<dyn Error>> {
    let mut text = String::new();
    let mut folders = vec![root().join("website/book/src")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?.path();
            if entry.is_dir() {
                folders.push(entry);
            } else if entry.extension().is_some_and(|extension| extension == "md") {
                text.push_str(&std::fs::read_to_string(&entry)?);
            }
        }
    }
    Ok(text)
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
fn every_console_route_has_a_screenshot_in_light_and_dark() -> Result<(), Box<dyn Error>> {
    // NOTE: no specification governs this: our own design; a capture run rewrites the files
    // this guard reads, so the guard holds them in every run but the capture's own.
    if std::env::var(SCREENSHOTS_GATE).is_ok_and(|value| value == "1") {
        return Ok(());
    }
    let shown: BTreeSet<&str> = shots().map(|shot| shot.route).collect();
    for route in routes()? {
        assert!(
            shown.contains(route.as_str()),
            "the console route {route} has no screenshot: add a shot for it to journeys::screenshots and run the capture"
        );
    }
    let mut images = BTreeSet::new();
    for shot in shots() {
        for theme in [Theme::Light, Theme::Dark] {
            let image = file(shot.image, theme);
            assert!(
                image.is_file(),
                "{} is missing: run the capture with {SCREENSHOTS_GATE}=1",
                image.display()
            );
            images.insert(image);
        }
    }
    let captured = root().join(IMAGES).join(CAPTURED);
    images.insert(captured.clone());
    let version = std::fs::read_to_string(&captured).map_err(|error| {
        format!(
            "{} cannot be read ({error}): run the capture with {SCREENSHOTS_GATE}=1",
            captured.display()
        )
    })?;
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        version.trim_end(),
        "the console screenshots were taken at another release: run the capture with {SCREENSHOTS_GATE}=1"
    );
    for entry in std::fs::read_dir(root().join(IMAGES))? {
        let entry = root().join(IMAGES).join(entry?.file_name());
        assert!(
            images.contains(&entry),
            "{} is no shot's image: remove it",
            entry.display()
        );
    }
    let book = book()?;
    for shot in shots() {
        let light = format!("img/console/{}.png", shot.image);
        let dark = format!("img/console/{}-dark.png", shot.image);
        assert!(book.contains(&light), "no page of the book shows {light}");
        assert!(book.contains(&dark), "no page of the book links {dark}");
    }
    Ok(())
}
