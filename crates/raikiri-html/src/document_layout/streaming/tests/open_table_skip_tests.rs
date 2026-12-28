use super::*;

/// Table rows of a few hundred bytes each.
fn rows(from: usize, count: usize) -> String {
    (from..from + count)
        .map(|row| format!("<tr><td>row {row}</td><td>cell {row}</td></tr>"))
        .collect()
}

/// A stream with a checkpoint every 500 bytes.
fn small_checkpoints<'r>(
    resources: &'r RenderResources<'r>,
    shared: Shared,
) -> StreamingLayout<'r, 'r, Shared> {
    StreamingLayout::new(
        resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared,
    )
    .checkpoint_bytes(500)
}

/// Feed `html` in 100-byte pieces.
fn feed(stream: &mut StreamingLayout<'_, '_, Shared>, html: &str) {
    for piece in html.as_bytes().chunks(100) {
        stream.feed(piece).expect("feed");
    }
}

fn snapshots(stream: &StreamingLayout<'_, '_, Shared>) -> usize {
    stream.input.sink().snapshot_calls.get()
}

#[test]
fn checkpoints_are_skipped_while_only_an_open_table_grows() {
    let open = format!("<table>{}", rows(0, 300));
    let html = format!("{open}</table>{}", paragraphs(60));
    let expected = batch_pages(&html);

    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = small_checkpoints(&resources, shared.clone());
    feed(&mut stream, &open);
    // The first checkpoint lays the table out and finds no final page; the
    // dozens after it only add rows to the table.
    assert!(open.len() / 500 > 20);
    assert_eq!(snapshots(&stream), 1);
    assert!(shared.0.borrow().is_empty());

    feed(&mut stream, &html[open.len()..]);
    assert!(
        !shared.0.borrow().is_empty(),
        "pages arrive again once the table closes"
    );
    completed(stream.finish().expect("finish"));
    assert_eq!(*shared.0.borrow(), expected);
}

#[test]
fn content_fostered_before_an_open_table_lays_out_again() {
    // A paragraph inside a table is inserted before the table, into content
    // that the skipped checkpoints would take for final.
    let first = format!("<table>{}", rows(0, 40));
    let fostered = "<p>fostered</p>";
    let rest = format!("{}</table>{}", rows(40, 40), paragraphs(20));
    let html = format!("{first}{fostered}{rest}");
    let expected = batch_pages(&html);

    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = small_checkpoints(&resources, shared.clone());
    feed(&mut stream, &first);
    let before = snapshots(&stream);
    assert!(before >= 1);
    feed(&mut stream, fostered);
    stream.checkpoint().expect("checkpoint");
    assert_eq!(snapshots(&stream), before + 1);
    feed(&mut stream, &rest);
    completed(stream.finish().expect("finish"));
    assert_eq!(*shared.0.borrow(), expected);
}

#[test]
fn attributes_merged_into_body_lay_out_again() {
    // A repeated `<body>` tag inside the table adds its attributes to the
    // body element, before the table.
    let first = format!("<body><table>{}", rows(0, 40));
    let merged = "<body style='margin: 40px'>";
    let rest = format!("{}</table>{}", rows(40, 40), paragraphs(20));
    let html = format!("{first}{merged}{rest}");
    let expected = batch_pages(&html);

    let resources = RenderResources::new();
    let shared = Shared::default();
    let mut stream = small_checkpoints(&resources, shared.clone());
    feed(&mut stream, &first);
    let before = snapshots(&stream);
    assert!(before >= 1);
    feed(&mut stream, merged);
    stream.checkpoint().expect("checkpoint");
    assert_eq!(snapshots(&stream), before + 1);
    feed(&mut stream, &rest);
    completed(stream.finish().expect("finish"));
    assert_eq!(*shared.0.borrow(), expected);
}

// More than 128 complete rows in the selection prefix. The extra wrapper
// rules out table windows, so the original HTML is replayed at EOF.
fn wrapped_table() -> String {
    let mut html = String::from(
        "<!doctype html><style>@page { size: 300px 200px; margin: 0 }
        body,td { margin: 0; padding: 0; font: 12px/20px serif }
        table { border-collapse: collapse; width: 100%; bookmark-level: 2 }
        td { height: 20px }</style><body><main><table>",
    );
    for row in 0..160 {
        html.push_str(&format!("<tr><td>row {row:03}{:400}</td></tr>", ""));
    }
    html.push_str("</table></main>");
    assert!(html.len() > CHECKPOINT_BYTES);
    html
}

#[test]
fn replayed_rows_match_the_full_table_without_delivering_a_probe() {
    let html = wrapped_table();
    let resources = RenderResources::new();
    let reference = batch_layout(&html);
    assert_eq!(reference.page_count(), 16);
    let long_head = html.replace("</style>", &format!("{} </style>", " ".repeat(3500)));
    for (html, chunk) in [(&html, 997), (&long_head, long_head.len())] {
        let mut record = Record {
            expected_document: Some(
                crate::parse_html_with_resources(html.as_bytes(), &resources).unwrap(),
            ),
            ..Record::default()
        };
        let summary = completed(stream(html, chunk, &mut record, LayoutConfig::default()).unwrap());
        assert_eq!(summary.page_count, 16);
        assert_eq!(record.pages.len(), 16);
        assert_eq!(record.offered_table_pages, 0);
        assert_eq!(record.events[0].len(), 1);
        assert_eq!(record.events.iter().flatten().count(), 1);
        for (i, page) in reference.pages().enumerate() {
            assert_eq!(record.pages[i].0 as usize, i);
            assert_eq!(
                record.pages[i].1,
                page.fragments()
                    .map(|fragment| fragment.node())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                record.fragment_rects[i],
                page.fragments()
                    .map(|fragment| fragment.rect())
                    .collect::<Vec<_>>()
            );
            assert_eq!(record.paint_lines[i], painted_line_roots(page));
        }
        #[cfg(feature = "streaming-diagnostics")]
        {
            let stats = summary.diagnostics;
            assert_eq!(stats.table_inputs, 1);
            assert_eq!(stats.table_structures, 0);
            assert_eq!(stats.snapshot_calls, 1);
            assert!(stats.snapshot_copied_nodes < stats.parser_nodes / 4);
        }
    }
}

#[test]
fn a_table_selected_only_at_eof_does_not_probe_the_replay() {
    let html = format!(
        "<!doctype html><style>@page {{ size: 300px 200px; margin: 0 }}
        body,td {{ margin: 0; padding: 0; font: 12px/20px serif }}
        table {{ border-collapse: collapse; width: 100% }}</style>
        <main><table>{}</table></main>",
        rows(0, 520)
    );
    assert!(html.len() < CHECKPOINT_BYTES);
    let mut record = Record::default();
    let summary = completed(stream(&html, 997, &mut record, LayoutConfig::default()).unwrap());
    assert_eq!(summary.page_count, 52);
    assert_eq!(record.pages.len(), 52);
    assert_eq!(record.offered_table_pages, 0);
    #[cfg(feature = "streaming-diagnostics")]
    {
        assert_eq!(summary.diagnostics.table_inputs, 1);
        assert_eq!(summary.diagnostics.snapshot_calls, 0);
    }
}

#[test]
fn replaying_a_wrapped_table_propagates_limits_cancellation_and_sink_errors() {
    let html = wrapped_table();
    let mut record = Record::default();
    let config = LayoutConfig::builder()
        .limits(RenderLimits::builder().max_document_pages(Some(3)).build())
        .build();
    assert!(matches!(
        stream(&html, 1019, &mut record, config),
        Err(RenderError::LimitExceeded {
            kind: LimitKind::Pages,
            ..
        })
    ));
    assert!(record.pages.is_empty());
    assert!(!record.finished);
    let controller = AbortController::new();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let mut record = Record {
        abort_on_page: Some((0, controller)),
        ..Record::default()
    };
    assert!(matches!(
        stream(&html, 1019, &mut record, config),
        Ok(StreamStatus::Aborted)
    ));
    assert_eq!(record.pages.len(), 1);
    assert!(!record.finished);
    let mut record = Record {
        fail_on_page: Some(1),
        ..Record::default()
    };
    assert!(matches!(
        stream(&html, 1019, &mut record, LayoutConfig::default()),
        Err(RenderError::Io(_))
    ));
    assert_eq!(record.pages.len(), 1);
    assert!(!record.finished);
}

#[test]
fn replay_shares_stylesheet_fetches_with_the_final_table() {
    let provider = SheetProvider::default();
    let resources = sheet_budget_resources(&provider, 0);
    let html = wrapped_table().replace("<style>", "<link rel=stylesheet href=main.css><style>");
    let mut record = Record::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut record,
    );
    stream.feed(html.as_bytes()).unwrap();
    assert!(stream.table_input.is_some());
    let summary = completed(stream.finish().unwrap());
    assert_eq!(summary.page_count, 16);
    assert_eq!(over_budget(&summary.warnings), 0);
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["/main.css", "/nested.css"]
    );
}

#[test]
fn only_an_open_print_table_on_the_first_page_starts_a_watch() {
    let resources = RenderResources::new();
    let original = wrapped_table();
    for (style, before, expected) in [
        ("", "", true),
        ("@media screen {table {display:block}}", "", true),
        ("@media print {table {display:block}}", "", false),
        ("table {display:contents}", "", false),
        ("table {display:none}", "", false),
        ("main {padding-top:500px}", "", false),
        (
            "main::before {display:block;content:'x';height:500px}",
            "",
            false,
        ),
        ("", "<p style='height:500px'>before</p>", false),
        ("tr:last-child {color:red}", "", false),
    ] {
        let html = original
            .replace("</style>", &format!("{style}</style>"))
            .replace("<table>", &format!("{before}<table>"));
        let shared = Shared::default();
        let mut stream = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            shared.clone(),
        );
        stream.feed_unchecked(&html.as_bytes()[..8192]).unwrap();
        stream.watch_replayed_table();
        assert_eq!(
            stream.input.sink().only_watched_subtree_changed().is_some(),
            expected,
            "{style} {before}"
        );
        assert!(shared.0.borrow().is_empty());
        assert!(stream.progress.resume.is_none());
        assert!(stream.progress.late_nodes_from.is_none());
        assert!(stream.progress.page_names.is_empty());
    }
}

#[test]
fn fostered_text_before_a_table_cancels_an_early_replay_watch() {
    let resources = RenderResources::new();
    let first = format!("<main><table>{}", rows(0, 5));
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        Shared::default(),
    );
    stream.feed_unchecked(first.as_bytes()).unwrap();
    stream.watch_replayed_table();
    assert!(stream.input.sink().only_watched_subtree_changed().is_some());
    stream.feed_unchecked(b"<p>before</p>").unwrap();
    assert!(stream.input.sink().only_watched_subtree_changed().is_none());
    stream.checkpoint().unwrap();
    assert_eq!(stream.cascades, 1);
}

#[test]
fn only_an_active_replay_with_an_open_table_can_be_watched() {
    let resources = RenderResources::new();
    let controller = AbortController::new();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        config,
        Shared::default(),
    );
    stream.feed_unchecked(b"<body><p>before table</p>").unwrap();
    stream.watch_replayed_table();
    assert!(stream.input.sink().only_watched_subtree_changed().is_none());
    stream.feed_unchecked(b"<table><tr><td>one").unwrap();
    controller.abort();
    stream.watch_replayed_table();
    assert!(stream.input.sink().only_watched_subtree_changed().is_none());
}

#[test]
fn a_failed_prefix_cascade_cannot_hide_the_regular_checkpoint_error() {
    let limits = RenderLimits::builder()
        .max_cascade_candidates_per_element(Some(0))
        .build();
    let resources = RenderResources::new().render_limits(limits);
    let mut record = Record::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut record,
    );
    stream.feed(wrapped_table().as_bytes()).unwrap();
    assert!(stream.table_input.is_some());
    assert!(matches!(
        stream.finish(),
        Err(RenderError::LimitExceeded {
            kind: LimitKind::CascadeCandidatesPerElement,
            limit: 0,
            actual: 1..,
        })
    ));
    assert!(record.pages.is_empty());
    assert!(!record.finished);
}
