use super::*;

#[derive(Default)]
struct Headers(Vec<String>);

impl PageSink for &mut Headers {
    type Output = StreamSummary;

    fn page(&mut self, page: StreamPage<'_>, _: Vec<ConsumerPropertyEvent>) -> std::io::Result<()> {
        assert_eq!(page.index() as usize, self.0.len());
        self.0
            .push(page.page().margin_boxes()[0].content.to_string());
        Ok(())
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

fn check_assignment(rule: &str, hold: bool, expected: Option<&str>) {
    let mut html = format!(
        "<!doctype html><style>@page{{size:300px 120px;margin:20px;@top-left{{content:'V:' string(ch)}}}}body,p,h2{{margin:0;font:10px/20px serif}}{rule}</style><body><section><h2>A</h2>{}<!--",
        "<p>x</p>".repeat(24)
    );
    html.push_str(&".".repeat(EARLY_HTML_BYTES - html.len()));
    html.push_str("--><p>Z</p></section></body>");
    let mut headers = Headers::default();
    let resources = RenderResources::new();
    let mut input = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut headers,
    );
    input.feed(&html.as_bytes()[..EARLY_HTML_BYTES]).unwrap();
    assert_eq!(input.progress.delivered == 0, hold, "{rule}");
    input.feed(&html.as_bytes()[EARLY_HTML_BYTES..]).unwrap();
    let summary = completed(input.finish().unwrap());
    let batch: Vec<_> = batch_layout(&html)
        .pages()
        .map(|page| page.margin_boxes()[0].content.to_string())
        .collect();
    assert_eq!(summary.page_count, 7);
    assert_eq!(headers.0, batch, "{rule}");
    if let Some(expected) = expected {
        assert!(
            batch.iter().all(|value| value == expected),
            "{rule}: {batch:?}"
        );
    }
}

#[test]
fn open_string_source_waits_for_descendant_text() {
    check_assignment(
        "section{string-set:ch content(text)}",
        true,
        Some(&format!("V:A{}Z", "x".repeat(24))),
    );
}

#[test]
fn closed_or_literal_string_sources_allow_early_delivery() {
    check_assignment("h2{string-set:ch content()}", false, Some("V:A"));
    check_assignment("section{string-set:ch 'fixed'}", false, Some("V:fixed"));
}

#[test]
fn all_content_sources_used_by_the_string_evaluator_wait_for_closure() {
    for part in ["before", "after", "first-letter"] {
        check_assignment(
            &format!("section{{string-set:ch content({part})}}"),
            true,
            None,
        );
    }
}

#[test]
fn only_the_open_chapter_waits_and_closing_it_releases_pages_before_eof() {
    let resources = RenderResources::new();
    let mut headers = Headers::default();
    let mut input = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut headers,
    )
    .checkpoint_bytes(8192);
    let rows = "<p>x</p>".repeat(24);
    let prefix = format!(
        "<!doctype html><style>@page{{size:300px 120px;margin:20px;@top-left{{content:'V:' string(ch)}}}}body,p{{margin:0;font:10px/20px serif}}section{{string-set:ch content()}}head{{display:block;string-set:other content()}}</style><body>{rows}<section>{rows}"
    );
    input.feed(prefix.as_bytes()).unwrap();
    input.flush_pages().unwrap();
    let early = input.progress.delivered;
    assert!((1..=6).contains(&early), "{early}");
    let suffix = format!("<p>Z</p></section><article>{rows}");
    input.feed(suffix.as_bytes()).unwrap();
    input.flush_pages().unwrap();
    assert!(
        input.progress.delivered > 6,
        "{early} {}",
        input.progress.delivered
    );
    completed(input.finish().unwrap());
    let batch: Vec<_> = batch_layout(&(prefix + &suffix))
        .pages()
        .map(|p| p.margin_boxes()[0].content.to_string())
        .collect();
    assert_eq!(headers.0, batch);
}
