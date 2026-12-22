use super::*;
use raikiri_traits::{ElementHook, ElementHookError, HookedContent, HookedElement};

/// Draws each `<script type=text/x-chart>`, counting the drawings.
#[derive(Default)]
struct Chart(std::sync::atomic::AtomicUsize);

impl ElementHook for Chart {
    fn matches(&self, element: &HookedElement<'_>) -> bool {
        element.name() == "script" && element.attribute("type") == Some("text/x-chart")
    }

    fn render_svg(
        &self,
        _element: &HookedElement<'_>,
        content: &HookedContent<'_>,
    ) -> Result<String, ElementHookError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'><desc>{}</desc></svg>",
            content.text().len()
        ))
    }
}

/// A document of paragraphs with charts between them; each chart is as
/// tall as its `height`, so where it lands moves the pages after it.
fn charted_document() -> String {
    let mut html = String::from("<!doctype html><body>");
    for section in 0..8 {
        for paragraph in 0..4 {
            html.push_str("<p>");
            for word in 0..40 {
                html.push_str(&format!("word{section}x{paragraph}x{word} "));
            }
            html.push_str("</p>\n");
        }
        html.push_str(&format!(
            "<script type='text/x-chart' width='300' height='{}'>{{\"data\": [{}]}}</script>",
            200 + 50 * section,
            "1, ".repeat(40)
        ));
    }
    html.push_str("</body>");
    html
}

fn batch_with(html: &str, resources: &RenderResources<'_>) -> PageLog {
    let doc = crate::parse_html_with_resources(html.as_bytes(), resources).expect("parse");
    let LayoutStatus::Completed(laid_out) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(resources),
    )
    .expect("layout") else {
        panic!("aborted");
    };
    laid_out
        .pages()
        .map(|page| (page.index(), page.fragments().map(|f| f.node()).collect()))
        .collect()
}

fn stream_with(
    html: &str,
    resources: &RenderResources<'_>,
    chunk: usize,
    checkpoint: usize,
) -> (PageLog, usize) {
    let shared = Shared::default();
    let mut stream = StreamingLayout::new(
        resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        shared.clone(),
    )
    .checkpoint_bytes(checkpoint.max(chunk));
    for piece in html.as_bytes().chunks(chunk) {
        stream.feed(piece).expect("feed");
    }
    let early = shared.0.borrow().len();
    completed(stream.finish().expect("finish"));
    let pages = shared.0.borrow().clone();
    (pages, early)
}

#[test]
fn streamed_charts_land_where_the_batch_layout_puts_them() {
    let html = charted_document();
    let chart = Chart::default();
    let resources = RenderResources::new().element_hook(&chart);
    let expected = batch_with(&html, &resources);
    let without = batch_with(&html, &RenderResources::new());
    assert!(expected.len() > without.len(), "the charts take room");
    for (chunk, checkpoint) in [(64, 1), (300, 1), (2048, 4096)] {
        let before = chart.0.load(std::sync::atomic::Ordering::SeqCst);
        let (pages, early) = stream_with(&html, &resources, chunk, checkpoint);
        assert_eq!(pages, expected, "chunk {chunk}, checkpoint {checkpoint}");
        assert!(
            early > 0,
            "chunk {chunk}: pages arrive before the input ends"
        );
        // Each chart is drawn once, however many copies lay it out.
        let drawn = chart.0.load(std::sync::atomic::Ordering::SeqCst) - before;
        assert_eq!(drawn, 8, "chunk {chunk}, checkpoint {checkpoint}");
    }
}
