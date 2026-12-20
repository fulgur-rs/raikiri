use super::*;
use crate::resources::ResourceLimits;
use crate::types::ParseOptions;
use raikiri_traits::DataBlockError;
use raikiri_traits::{ResourcePolicy, ViolationType};
use std::sync::Mutex;
use std::time::Duration;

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
    let resources =
        RenderResources::new().resource_limits(ResourceLimits::new().max_resource_bytes(max_bytes));
    draw_with(body, &resources, &RenderLimits::default())
}

fn draw_with(
    body: &str,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) -> (UncascadedDocument, Charts) {
    let mut document = parse(body);
    let charts = Charts::default();
    draw_data_blocks(&mut document, &charts, resources, limits);
    (document, charts)
}

const BLOCK: &str = r#"<script type="application/vnd.test.chart+json">{}</script>"#;

/// A policy that allows everything, with its own image MIME types.
struct Policy {
    image_mime_types: Vec<String>,
    data_scheme: bool,
}

impl ResourcePolicy for Policy {
    fn is_scheme_allowed(&self, scheme: &str, _kind: ResourceKind) -> bool {
        self.data_scheme || scheme != "data"
    }
    fn is_host_allowed(&self, _host: &str, _kind: ResourceKind) -> bool {
        true
    }
    fn allow_redirect(&self, _from: &Url, _to: &Url, _hop: u32) -> bool {
        true
    }
    fn max_redirect_hops(&self, _kind: ResourceKind) -> u32 {
        10
    }
    fn max_fetch_bytes(&self, _kind: ResourceKind) -> Option<u64> {
        None
    }
    fn max_decoded_bytes(&self, _kind: ResourceKind) -> Option<u64> {
        None
    }
    fn fetch_timeout(&self, _kind: ResourceKind) -> Duration {
        Duration::from_secs(10)
    }
    fn decode_timeout(&self, _kind: ResourceKind) -> Duration {
        Duration::from_secs(10)
    }
    fn allowed_mime_types(&self, _kind: ResourceKind) -> Vec<String> {
        self.image_mime_types.clone()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

fn only_warning(document: &UncascadedDocument) -> &RenderWarning {
    assert_eq!(elements(document, "script").len(), 1, "the block stays");
    assert!(elements(document, "img").is_empty());
    let [warning] = &document.warnings[..] else {
        panic!("one warning: {:?}", document.warnings)
    };
    warning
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
    let (document, _) = draw(BLOCK, Some(10));
    let warning = only_warning(&document);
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

#[test]
fn the_title_names_the_image_without_an_aria_label() {
    let (document, _) = draw(
        r#"<script type="application/vnd.test.chart+json" title="Sales">{}</script>"#,
        None,
    );
    let [image] = elements(&document, "img")[..] else {
        panic!("one image")
    };
    assert_eq!(document.dom.element_attribute(image, "alt"), Some("Sales"));
    assert_eq!(
        document.dom.element_attribute(image, "title"),
        Some("Sales")
    );
}

#[test]
fn a_policy_that_denies_svg_images_keeps_the_block() {
    let policy = Policy {
        image_mime_types: vec!["image/png".to_owned()],
        data_scheme: true,
    };
    let resources = RenderResources::new().network_policy(&policy);
    let (document, _) = draw_with(BLOCK, &resources, &RenderLimits::default());
    assert!(matches!(
        only_warning(&document).kind,
        WarningKind::PolicyWarning { .. }
    ));
}

#[test]
fn a_policy_that_allows_svg_images_draws_the_block() {
    let policy = Policy {
        image_mime_types: vec!["IMAGE/SVG+XML".to_owned()],
        data_scheme: true,
    };
    let resources = RenderResources::new().network_policy(&policy);
    let (document, _) = draw_with(BLOCK, &resources, &RenderLimits::default());
    assert_eq!(elements(&document, "img").len(), 1);
}

#[test]
fn blocks_share_the_aggregate_image_budget() {
    let resources = RenderResources::new()
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(150)));
    let (document, _) = draw_with(
        &format!("{BLOCK}{BLOCK}"),
        &resources,
        &RenderLimits::default(),
    );
    assert_eq!(elements(&document, "img").len(), 1);
    assert_eq!(elements(&document, "script").len(), 1);
    let [warning] = &document.warnings[..] else {
        panic!("one warning: {:?}", document.warnings)
    };
    assert!(matches!(
        warning.kind,
        WarningKind::ResourceLimitExceeded { limit: 150, .. }
    ));
}

#[test]
fn a_full_dom_keeps_the_block() {
    let document = parse(BLOCK);
    let mut limits = RenderLimits::default();
    limits.max_dom_nodes = Some(document.dom.node_count() as u64);
    let (document, _) = draw_with(BLOCK, &RenderResources::new(), &limits);
    assert!(matches!(
        only_warning(&document).kind,
        WarningKind::ResourceLimitExceeded { .. }
    ));
}

#[test]
fn warnings_stop_at_the_parse_warning_cap() {
    let mut limits = RenderLimits::default();
    limits.max_parse_warnings = Some(0);
    let (document, _) = draw_with(
        r#"<script type="application/vnd.test.chart+json">fail</script>"#,
        &RenderResources::new(),
        &limits,
    );
    assert_eq!(elements(&document, "script").len(), 1);
    assert!(document.warnings.is_empty());
}

#[test]
fn a_policy_that_denies_data_urls_keeps_the_block_and_its_budget() {
    let policy = Policy {
        image_mime_types: Vec::new(),
        data_scheme: false,
    };
    let resources = RenderResources::new()
        .network_policy(&policy)
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(150)));
    let (document, _) = draw_with(BLOCK, &resources, &RenderLimits::default());
    let WarningKind::PolicyWarning { violation } = &only_warning(&document).kind else {
        panic!("a policy warning")
    };
    assert!(matches!(
        violation.violation_type,
        ViolationType::SchemeNotAllowed
    ));
    // Nothing was charged: the whole aggregate budget is still free.
    let url = Url::parse("https://example.com/a.svg").unwrap();
    assert!(
        resources
            .admit_generated_image(&url, SVG_MIME_TYPE, 150)
            .is_ok()
    );
}
