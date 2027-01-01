//! Compare work on the same input. Stdout is the observable output trace,
//! stderr is diagnostic data. Arguments: fixture, page target, feed size.
use raikiri_html::{
    ConsumerPropertyEvent, ConsumerPropertyRegistration, FontCollectionBuilder, LayoutConfig,
    LayoutOptions, LayoutStatus, Page, PageDefaults, PageSink, RenderResources, StreamPage,
    StreamStatus, StreamSummary, StreamingLayout, layout, parse_html_with_resources,
};
use std::cell::Cell;
use std::fmt::Write as _;

fn fixture(kind: &str, pages: usize) -> String {
    let mut html = String::from(
        "<!doctype html><style>@page{size:200px 200px;margin:0}body,p{margin:0;font:10px/20px Ahem}p{bookmark-level:1}table{border-spacing:0}td{padding:0}",
    );
    if kind == "alternate" {
        html.push_str("@page:left{size:160px 200px}");
    }
    html.push_str("</style><body>");
    if kind == "table" {
        html.push_str("<table>");
    }
    for n in 0..pages * 10 {
        if kind == "table" {
            write!(html, "<tr><td>row {n:06}</td></tr>").unwrap();
        } else {
            write!(html, "<p>text {n:06}</p>").unwrap();
        }
    }
    match kind {
        "table" => html.push_str("</table>"),
        "late" => html.push_str("<div style='position:fixed;top:0'>late</div>"),
        "paragraphs" | "alternate" => (),
        _ => panic!("unknown fixture"),
    }
    html
}

#[derive(Default)]
struct Output {
    pages: Vec<String>,
    events: Vec<ConsumerPropertyEvent>,
}

impl Output {
    fn push(&mut self, page: Page<'_>) {
        assert_eq!(page.index() as usize, self.pages.len());
        let mut content = format!("{:?} {:?}", page.name(), page.geometry());
        for run in page.text_runs() {
            write!(content, " {:?} {:?} {:?}", run.origin, run.text, run.glyphs).unwrap();
        }
        println!("page {} {content}", page.index());
        self.pages.push(content);
    }
}

struct Sink<'a> {
    fed: &'a Cell<Option<usize>>,
    output: Output,
}

impl PageSink for Sink<'_> {
    type Output = Output;
    fn page(
        &mut self,
        page: StreamPage<'_>,
        events: Vec<ConsumerPropertyEvent>,
    ) -> std::io::Result<()> {
        println!("feed {:?} events {events:?}", self.fed.get());
        self.output.events.extend(events);
        self.output.push(page.page());
        Ok(())
    }
    fn finish(self, summary: StreamSummary) -> std::io::Result<Output> {
        assert_eq!(self.output.pages.len(), summary.page_count as usize);
        println!(
            "completed {} {:?} {:?}",
            summary.page_count, summary.warnings, summary.unplaced_events
        );
        #[cfg(feature = "rendering-diagnostics")]
        eprintln!("stream {:?}", summary.diagnostics);
        Ok(self.output)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let kind = args.next().unwrap_or_else(|| "paragraphs".into());
    let pages = args.next().map_or(1000, |n| n.parse().unwrap());
    let chunk = args.next().map_or(65536, |n| n.parse().unwrap());
    let html = fixture(&kind, pages);
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let registrations = [ConsumerPropertyRegistration::integer("bookmark-level")];
    let batch = || {
        let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
        let mut out = Output::default();
        let mut observe = |event| {
            out.events.push(event);
            Ok(())
        };
        let LayoutStatus::Completed(result) = layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new()
                .resources(&resources)
                .consumer_properties(&registrations, &mut observe),
        )
        .unwrap() else {
            panic!("batch aborted")
        };
        for page in result.pages() {
            out.push(page);
        }
        println!(
            "completed {} {:?} {:?}",
            result.page_count(),
            result.warnings(),
            out.events
        );
        out
    };
    let stream = || {
        let fed = Cell::new(None);
        let mut input = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            Sink {
                fed: &fed,
                output: Output::default(),
            },
        )
        .consumer_properties(&registrations);
        for (index, bytes) in html.as_bytes().chunks(chunk).enumerate() {
            fed.set(Some(index * chunk + bytes.len()));
            input.feed(bytes).unwrap();
        }
        fed.set(None);
        let StreamStatus::Completed(out) = input.finish().unwrap() else {
            panic!("stream aborted")
        };
        out
    };
    #[cfg(feature = "rendering-diagnostics")]
    use raikiri_html::rendering_diagnostics::measure;
    #[cfg(feature = "rendering-diagnostics")]
    let ((expected, b), (actual, s)) = (measure(batch), measure(stream));
    #[cfg(not(feature = "rendering-diagnostics"))]
    let (expected, actual) = (batch(), stream());
    eprintln!(
        "{kind} bytes={} pages={} chunk={chunk}",
        html.len(),
        actual.pages.len()
    );
    if kind != "late" {
        assert_eq!(actual.pages.len(), expected.pages.len());
        for (a, b) in actual.pages.iter().zip(&expected.pages) {
            assert_eq!(a, b);
        }
        assert_eq!(actual.events, expected.events);
        #[cfg(feature = "rendering-diagnostics")]
        for (name, base, total) in [
            ("cascade_nodes", b.cascade.nodes, s.cascade.nodes),
            (
                "selector_tests",
                b.cascade.selector_tests,
                s.cascade.selector_tests,
            ),
            ("layout_nodes", b.layout.node_visits, s.layout.node_visits),
            ("shaped_chars", b.layout.shaped_chars, s.layout.shaped_chars),
            (
                "line_calls",
                b.layout.line_calls + b.layout.prebreak_calls,
                s.layout.line_calls + s.layout.prebreak_calls,
            ),
        ] {
            if base > 0 {
                eprintln!("{name} {total}/{base} = {:.3}x", total as f64 / base as f64);
            }
        }
    }
    #[cfg(feature = "rendering-diagnostics")]
    {
        eprintln!(
            "retries batch={} stream={} initial={:?}",
            b.retry_count(),
            s.retry_count(),
            s.resume_accuracy()
        );
        eprintln!("batch {b:?}\nstream {s:?}");
    }
}
