//! How many times a stream cascades the document it has parsed so far.

use super::*;

/// Feed `html` in `chunk` byte pieces with a checkpoint after every
/// `checkpoint` bytes, and return the stream ready to finish.
fn fed<'r>(
    resources: &'r RenderResources<'static>,
    html: &str,
    chunk: usize,
    checkpoint: usize,
    config: LayoutConfig,
) -> StreamingLayout<'r, 'static, Shared> {
    let mut stream = StreamingLayout::new(
        resources,
        PageDefaults::default(),
        config,
        Shared::default(),
    )
    .checkpoint_bytes(checkpoint);
    for piece in html.as_bytes().chunks(chunk) {
        stream.feed(piece).expect("feed");
    }
    stream
}

#[test]
fn checkpoints_spread_out_as_the_input_grows() {
    let html = long_document();
    let checkpoint = 256;
    let fixed_interval = html.len() / checkpoint;
    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared.clone(),
    )
    .checkpoint_bytes(checkpoint);
    for piece in html.as_bytes().chunks(64) {
        stream.feed(piece).expect("feed");
    }
    let cascades = stream.cascades;
    // The first intervals keep their configured length, the later ones grow
    // by an eighth: far fewer cascades than one per interval.
    assert!(cascades >= CHECKPOINT_GROWTH_DIVISOR as usize, "{cascades}");
    assert!(
        cascades * 4 < fixed_interval,
        "{cascades} of {fixed_interval}"
    );
    // The interval grows from the input cascaded last.
    assert!(stream.checkpoint_interval() > checkpoint);
    assert_eq!(
        stream.checkpoint_interval() as u64,
        stream.cascaded_bytes / CHECKPOINT_GROWTH_DIVISOR
    );
    // Pages still arrive before the input ends, and match a batch layout.
    assert!(!shared.0.borrow().is_empty());
    assert!(matches!(
        stream.finish().expect("finish"),
        StreamStatus::Completed(_)
    ));
    assert_eq!(*shared.0.borrow(), batch_pages(&html));
}

#[test]
fn the_interval_grows_after_eight_intervals() {
    let html = long_document();
    let resources = RenderResources::new();
    // Checkpoints fall at every 1000 bytes; the one at 8000 bytes still
    // keeps the configured interval, the one at 9000 bytes grows it.
    let stream = fed(
        &resources,
        &html[..8000],
        100,
        1000,
        LayoutConfig::default(),
    );
    assert_eq!(stream.cascaded_bytes, 8000);
    assert_eq!(stream.checkpoint_interval(), 1000);
    let stream = fed(
        &resources,
        &html[..9000],
        100,
        1000,
        LayoutConfig::default(),
    );
    assert_eq!(stream.cascaded_bytes, 9000);
    assert_eq!(stream.checkpoint_interval(), 1125);
}

#[test]
fn forward_dependent_selectors_stop_later_checkpoints() {
    let html = long_document().replace("<style>", "<style>p:last-child { color: red } ");
    let resources = RenderResources::new();
    let stream = fed(&resources, &html, 512, 512, LayoutConfig::default());
    // The first checkpoint after the body starts finds the selector; no
    // page can be final after it, so no later checkpoint cascades again.
    assert_eq!(stream.cascades, 1);
    assert!(stream.no_final_pages);
    assert!(matches!(
        stream.finish().expect("finish"),
        StreamStatus::Completed(_)
    ));
}

#[test]
fn a_fired_signal_stops_checkpoints_before_the_cascade() {
    let controller = AbortController::new();
    controller.abort();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let html = long_document();
    let resources = RenderResources::new();
    let stream = fed(&resources, &html, 512, 512, config);
    assert_eq!(stream.cascades, 0);
    assert!(matches!(
        stream.finish().expect("finish"),
        StreamStatus::Aborted
    ));
}

#[test]
fn a_signal_fired_after_checkpoints_stop_ends_the_stream() {
    let controller = AbortController::new();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let html = long_document().replace("<style>", "<style>p:last-child { color: red } ");
    let (head, tail) = html.split_at(html.len() / 2);
    let resources = RenderResources::new();
    let mut stream = fed(&resources, head, 512, 512, config);
    assert!(stream.no_final_pages);
    controller.abort();
    stream.feed(tail.as_bytes()).expect("feed");
    assert!(stream.aborted);
    assert_eq!(stream.cascades, 1);
    assert!(matches!(
        stream.finish().expect("finish"),
        StreamStatus::Aborted
    ));
}

#[test]
fn one_large_feed_spaces_checkpoints_by_the_parsed_input() {
    // The whole document in one feed: each checkpoint counts only the
    // input parsed before it, as with small feeds.
    let html = long_document();
    let resources = RenderResources::new();
    let whole = fed(&resources, &html, html.len(), 256, LayoutConfig::default());
    let pieces = fed(&resources, &html, 64, 256, LayoutConfig::default());
    assert_eq!(whole.cascades, pieces.cascades);
    assert_eq!(whole.cascaded_bytes, pieces.cascaded_bytes);
}

fn block(pages: usize, bytes: usize) -> String {
    let mut s = "<p>Text</p>".repeat(pages);
    s.push_str(&format!("<!--{}-->", "x".repeat(bytes - s.len() - 7)));
    s
}

#[test]
fn dense_resumes_limit_the_next_checkpoint_interval() {
    let base = CHECKPOINT_BYTES as u64;
    let next = next_resume_interval(base, 260, base, 520);
    assert!(next > CHECKPOINT_BYTES && next < 2 * CHECKPOINT_BYTES);
    assert!(next * 260 / CHECKPOINT_BYTES < resume_page_budget(520));
    assert_eq!(next_resume_interval(base, 100, base, 300), 0);
    assert_eq!(next_resume_interval(base, 100, base, 100), 0);
    assert_eq!(next_resume_interval(base, 100, 3 * base, 400), 0);
}

#[test]
fn steady_dense_resumes_skip_a_cascade_and_match_batch_pages() {
    let resources = RenderResources::new();
    let base = CHECKPOINT_BYTES;
    let mut html = String::from("<!doctype html><style>p{margin:0;break-after:page}</style><body>");
    html.push_str(&block(64, base - html.len()));
    html.push_str(&block(64, base));
    html.push_str(&block(64, base));
    let expected = batch_pages(&html);
    for chunk in [html.len(), 1000] {
        let stream = fed(&resources, &html, chunk, base, LayoutConfig::default());
        // The 1 KiB preview is followed by two regular layouts.
        // A steady resume still skips the third full-size checkpoint.
        assert_eq!(stream.cascades, 3);
        assert_eq!(stream.checkpoint_interval(), 2 * base);
        let shared = stream.sink.clone();
        assert!(!shared.0.borrow().is_empty());
        assert!(matches!(
            stream.finish().unwrap(),
            StreamStatus::Completed(_)
        ));
        assert_eq!(*shared.0.borrow(), expected);
    }
}

#[test]
fn only_steady_resumed_delivery_extends_the_next_interval() {
    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared.clone(),
    );
    let base = CHECKPOINT_BYTES;
    let mut html = String::from("<!doctype html><style>p{margin:0;break-after:page}</style><body>");
    html.push_str(&block(10, base - html.len()));
    stream.feed(html.as_bytes()).unwrap();
    assert!(!shared.0.borrow().is_empty());
    assert_eq!(stream.checkpoint_interval(), base);
    for (pages, bytes, next) in [
        (10, base, 2 * base),
        (20, 2 * base, 2 * base),
        (40, 2 * base, base),
        (2, base, base),
    ] {
        let piece = block(pages, bytes);
        html.push_str(&piece);
        stream.feed(piece.as_bytes()).unwrap();
        assert_eq!(stream.checkpoint_interval(), next, "{pages} pages");
    }
    let whole = fed(&resources, &html, html.len(), base, LayoutConfig::default());
    assert_eq!(whole.cascades, stream.cascades);
    assert_eq!(whole.cascaded_bytes, stream.cascaded_bytes);
    assert!(matches!(
        stream.finish().unwrap(),
        StreamStatus::Completed(_)
    ));
    assert_eq!(*shared.0.borrow(), batch_pages(&html));
}

#[test]
fn early_html_checkpoint_delivers_without_eof_and_keeps_the_regular_schedule() {
    let resources = RenderResources::new();
    let html = format!(
        "{PAGED}<!--{}--><div>tail</div>",
        "x".repeat(CHECKPOINT_BYTES)
    );
    for chunk in [1, 1024] {
        let shared = Shared::default();
        let mut stream = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            shared.clone(),
        );
        let (prefix, tail) = html.as_bytes().split_at(1024);
        for part in prefix.chunks(chunk) {
            stream.feed(part).unwrap();
        }
        assert!(!shared.0.borrow().is_empty());
        assert!(stream.table_prefix.is_none());
        stream.feed(&tail[..CHECKPOINT_BYTES - 1024]).unwrap();
        assert_eq!(stream.unchecked_bytes, 0);
        stream.feed(&tail[CHECKPOINT_BYTES - 1024..]).unwrap();
        completed(stream.finish().unwrap());
        assert_eq!(*shared.0.borrow(), batch_pages(&html));
    }
}

#[test]
fn early_html_checkpoint_leaves_a_possible_table_for_the_regular_probe() {
    let resources = RenderResources::new();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        Shared::default(),
    );
    let html = format!(
        "{PAGED}<TaBlE><tr><td>{}</td></tr></table>",
        "a".repeat(1024)
    );
    for part in html.as_bytes().chunks(37) {
        stream.feed(part).unwrap();
    }
    stream.flush_pages().unwrap();
    assert_eq!(stream.cascades, 0);
    assert_eq!(stream.table_prefix.as_deref(), Some(html.as_bytes()));
    let shared = stream.sink.clone();
    completed(stream.finish().unwrap());
    assert_eq!(*shared.0.borrow(), batch_pages(&html));
}

#[test]
fn explicit_flush_delivers_short_html_once_without_consuming_the_tail() {
    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared.clone(),
    );
    stream.flush_pages().unwrap();
    assert!(PAGED.len() < EARLY_HTML_BYTES);
    stream.feed(PAGED.as_bytes()).unwrap();
    assert!(shared.0.borrow().is_empty());
    stream.flush_pages().unwrap();
    assert!(!shared.0.borrow().is_empty());
    assert!(stream.table_prefix.is_none());
    let calls = stream.cascades;
    stream.flush_pages().unwrap();
    assert_eq!(stream.cascades, calls);
    assert_eq!(stream.unchecked_bytes, PAGED.len());
    let tail = format!("<!--{}--><div>tail</div>", "x".repeat(CHECKPOINT_BYTES));
    stream.feed(tail.as_bytes()).unwrap();
    completed(stream.finish().unwrap());
    assert_eq!(*shared.0.borrow(), batch_pages(&format!("{PAGED}{tail}")));
}

#[test]
fn explicit_flush_reports_sink_failure() {
    let resources = RenderResources::new();
    let mut record = Record {
        fail_on_page: Some(0),
        ..Default::default()
    };
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut record,
    );
    stream.feed(PAGED.as_bytes()).unwrap();
    assert!(matches!(stream.flush_pages(), Err(RenderError::Io(_))));
    assert!(stream.flush_pages().is_err());
    assert!(stream.feed(b"more").is_err());
    assert!(stream.finish().is_err());
    assert!(!record.finished);
}

#[test]
fn uniform_resume_beyond_512_pages_takes_one_pass() {
    let head = "<!doctype html><style>@page{size:200px 100px;margin:0}body,p{margin:0;font:12px/20px serif}</style><body><main>";
    let row = "<p>Text</p>";
    let mut html = format!("{head}{}", row.repeat(12));
    html.push_str(&" ".repeat(EARLY_HTML_BYTES - html.len()));
    html.push_str(&row.repeat(2988));
    html.push_str("</main><!--");
    html.push_str(&"x".repeat(CHECKPOINT_BYTES - html.len()));
    html.push_str("-->");

    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared.clone(),
    );
    stream.feed(&html.as_bytes()[..EARLY_HTML_BYTES]).unwrap();
    assert_eq!(stream.progress.delivered, 2);
    let passes = &crate::render::continuation::SCHEDULE_PASSES;
    passes.set(0);
    stream.feed(&html.as_bytes()[EARLY_HTML_BYTES..]).unwrap();
    assert_eq!(stream.settings.resumed.get(), 1);
    assert_eq!(passes.get(), 1);
    completed(stream.finish().unwrap());
    assert_eq!(*shared.0.borrow(), batch_pages(&html));
}
