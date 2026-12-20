use super::*;
use crate::types::ParseOptions;
use raikiri_traits::DataBlockError;
use std::sync::Mutex;

const CHART: &str = "application/vnd.test.chart+json";

/// Draws `application/vnd.test.chart+json` blocks as a fixed SVG, or fails
/// when the text is `fail`, and records the blocks it was given.
#[derive(Default)]
struct Charts {
    seen: Mutex<Vec<(String, String)>>,
}

impl DataBlockRenderer for Charts {
    fn accepts(&self, mime_type: &str) -> bool {
        mime_type == CHART
    }

    fn render_svg(&self, block: DataBlock<'_>) -> Result<String, DataBlockError> {
        self.seen
            .lock()
            .unwrap()
            .push((block.mime_type.to_owned(), block.text.to_owned()));
        if block.text.trim() == "fail" {
            return Err(DataBlockError::new("bad spec"));
        }
        Ok("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='40' height='20'/></svg>".to_owned())
    }
}

fn parse(body: &str) -> UncascadedDocument {
    let html = format!("<!doctype html><body>{body}</body>");
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    crate::parse(html.as_bytes(), &options).expect("HTML parses")
}

fn elements(document: &UncascadedDocument, tag: &str) -> Vec<usize> {
    (0..document.dom.node_count())
        .filter(|&node| {
            document
                .dom
                .get_node(node)
                .is_some_and(|element| element.tag_name() == Some(tag) && element.is_in_document())
        })
        .collect()
}

fn draw(body: &str, max_bytes: Option<u64>) -> (UncascadedDocument, Charts) {
    let mut document = parse(body);
    let charts = Charts::default();
    draw_data_blocks(&mut document, &charts, max_bytes);
    (document, charts)
}

#[test]
fn an_accepted_block_becomes_an_image_of_its_svg() {
    let (document, charts) = draw(
        r#"<p>a</p><script type=" Application/VND.test.chart+JSON ; charset=utf-8" id=c class="k" style="width:80px" aria-label="Sales" data-x=1>{"a":"<b>&amp;"}</script><p>b</p>"#,
        None,
    );
    assert!(
        elements(&document, "script").is_empty(),
        "the block is gone"
    );
    let [image] = elements(&document, "img")[..] else {
        panic!("one image")
    };
    let dom = &document.dom;
    let src = dom.element_attribute(image, "src").unwrap();
    assert!(src.starts_with("data:image/svg+xml,%3Csvg"), "{src}");
    assert!(src.contains("width='40'"), "{src}");
    assert_eq!(dom.element_attribute(image, "id"), Some("c"));
    assert_eq!(dom.element_attribute(image, "class"), Some("k"));
    assert_eq!(dom.element_attribute(image, "alt"), Some("Sales"));
    assert_eq!(dom.element_attribute(image, "aria-label"), Some("Sales"));
    assert_eq!(dom.element_attribute(image, "data-x"), None);
    assert!(dom.element_inline_style_snapshot(image).is_some());
    // The image stands where the block stood, between the paragraphs.
    let body = dom.parent_of(image).unwrap();
    let siblings: Vec<Option<&str>> = dom
        .get_node(body)
        .unwrap()
        .children
        .iter()
        .map(|&child| dom.get_node(child).unwrap().tag_name())
        .collect();
    assert_eq!(siblings, [Some("p"), Some("img"), Some("p")]);
    // The raw text reaches the renderer unescaped.
    assert_eq!(
        *charts.seen.lock().unwrap(),
        [(CHART.to_owned(), r#"{"a":"<b>&amp;"}"#.to_owned())]
    );
    assert!(document.warnings.is_empty());
}

#[test]
fn other_scripts_are_left_alone() {
    let (document, charts) = draw(
        r#"<script>1</script><script type="text/javascript">2</script><script type="module">3</script><script type="application/ld+json">{}</script><svg><script type="application/vnd.test.chart+json">{}</script></svg>"#,
        None,
    );
    assert_eq!(elements(&document, "script").len(), 5);
    assert!(elements(&document, "img").is_empty());
    assert!(charts.seen.lock().unwrap().is_empty());
}

#[test]
fn a_failed_block_stays_hidden_and_is_reported() {
    let (document, _) = draw(
        r#"<script type="application/vnd.test.chart+json">fail</script>"#,
        None,
    );
    let [script] = elements(&document, "script")[..] else {
        panic!("the block stays")
    };
    assert!(elements(&document, "img").is_empty());
    let [warning] = &document.warnings[..] else {
        panic!("one warning: {:?}", document.warnings)
    };
    assert!(matches!(
        warning.kind,
        WarningKind::ResourceFallback {
            kind: ResourceKind::Image,
            url: None
        }
    ));
    assert_eq!(warning.node_id, Some(NodeId(script as u64)));
    assert!(warning.details.contains("bad spec"), "{}", warning.details);
}

#[test]
fn an_svg_over_the_byte_limit_is_reported() {
    let (document, _) = draw(
        r#"<script type="application/vnd.test.chart+json">{}</script>"#,
        Some(10),
    );
    assert_eq!(elements(&document, "script").len(), 1);
    assert!(elements(&document, "img").is_empty());
    let [warning] = &document.warnings[..] else {
        panic!("one warning: {:?}", document.warnings)
    };
    assert!(matches!(
        warning.kind,
        WarningKind::ResourceLimitExceeded {
            kind: ResourceKind::Image,
            limit: 10,
            ..
        }
    ));
}

#[test]
fn the_data_url_escapes_what_a_url_cannot_hold() {
    assert_eq!(
        svg_data_url("<a b=\"#%\">é</a>"),
        "data:image/svg+xml,%3Ca%20b=%22%23%25%22%3E%C3%A9%3C/a%3E"
    );
}
