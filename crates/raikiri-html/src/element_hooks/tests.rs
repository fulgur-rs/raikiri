use super::*;
use crate::resources::ResourceLimits;
use crate::types::ParseOptions;
use raikiri_traits::ElementHookError;
use raikiri_traits::{ResourcePolicy, ViolationType};
use std::sync::Mutex;
use std::time::Duration;

/// Matches elements with a `data-test-hook` attribute and draws them as a
/// fixed SVG, or fails when the text is `fail`. Records the name of every
/// element it was offered, and the attributes and text of every one it drew.
/// The attributes, text and markup of one drawn element.
type Drawn = (Vec<(String, String)>, String, String);

#[derive(Default)]
struct Hook {
    names: Option<Vec<ElementName>>,
    offered: Mutex<Vec<String>>,
    drawn: Mutex<Vec<Drawn>>,
}

impl ElementHook for Hook {
    fn element_names(&self) -> Option<Vec<ElementName>> {
        self.names.clone()
    }

    fn matches(&self, element: &HookedElement<'_>) -> bool {
        self.offered
            .lock()
            .unwrap()
            .push(format!("{} {}", element.namespace(), element.name()));
        element.attribute("data-test-hook").is_some()
    }

    fn render_svg(
        &self,
        element: &HookedElement<'_>,
        content: &HookedContent<'_>,
    ) -> Result<String, ElementHookError> {
        let attributes = element
            .attributes()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        self.drawn.lock().unwrap().push((
            attributes,
            content.text().to_owned(),
            content.markup().to_owned(),
        ));
        if content.text().trim() == "fail" {
            return Err(ElementHookError::new("bad spec"));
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

fn draw(body: &str, max_bytes: Option<u64>) -> (UncascadedDocument, Hook) {
    let resources =
        RenderResources::new().resource_limits(ResourceLimits::new().max_resource_bytes(max_bytes));
    draw_with(body, &resources, &RenderLimits::default())
}

fn draw_with(
    body: &str,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) -> (UncascadedDocument, Hook) {
    let mut document = parse(body);
    let hook = Hook::default();
    replace_hooked_elements(&mut document, &hook, resources, limits);
    (document, hook)
}

const SCRIPT: &str = r#"<script type="application/x-test" data-test-hook>{}</script>"#;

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
    assert_eq!(elements(document, "script").len(), 1, "the script stays");
    assert!(elements(document, "img").is_empty());
    let [warning] = &document.warnings[..] else {
        panic!("one warning: {:?}", document.warnings)
    };
    warning
}

#[test]
fn a_matched_script_becomes_an_image_of_its_svg() {
    let (document, hook) = draw(
        r#"<p>a</p><script type="application/x-test" data-test-hook id=c class="k" style="width:80px" aria-label="Sales" data-x=1>{"a":"<b>&amp;"}</script><p>b</p>"#,
        None,
    );
    assert!(
        elements(&document, "script").is_empty(),
        "the script is gone"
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
    // The image stands where the script stood, between the paragraphs.
    let body = dom.parent_of(image).unwrap();
    let siblings: Vec<Option<&str>> = dom
        .get_node(body)
        .unwrap()
        .children
        .iter()
        .map(|&child| dom.get_node(child).unwrap().tag_name())
        .collect();
    assert_eq!(siblings, [Some("p"), Some("img"), Some("p")]);
    // The hook sees every attribute and the raw, unescaped text.
    let drawn = hook.drawn.lock().unwrap();
    let [(attributes, text, _)] = &drawn[..] else {
        panic!("one script drawn")
    };
    assert_eq!(text, r#"{"a":"<b>&amp;"}"#);
    let names: Vec<&str> = attributes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "type",
            "data-test-hook",
            "id",
            "class",
            "aria-label",
            "data-x",
            "style"
        ]
    );
    assert!(document.warnings.is_empty());
}

#[test]
fn every_element_is_offered_with_its_namespace() {
    let (document, hook) = draw(
        r#"<script>1</script><svg><g/></svg><math><mi>x</mi></math>"#,
        None,
    );
    assert_eq!(elements(&document, "script").len(), 1);
    assert!(elements(&document, "img").is_empty());
    assert_eq!(
        *hook.offered.lock().unwrap(),
        [
            "http://www.w3.org/1999/xhtml html",
            "http://www.w3.org/1999/xhtml head",
            "http://www.w3.org/1999/xhtml body",
            "http://www.w3.org/1999/xhtml script",
            "http://www.w3.org/2000/svg svg",
            "http://www.w3.org/2000/svg g",
            "http://www.w3.org/1998/Math/MathML math",
            "http://www.w3.org/1998/Math/MathML mi",
        ]
    );
    assert!(hook.drawn.lock().unwrap().is_empty());
}

#[test]
fn a_math_element_is_drawn_from_its_markup() {
    let (document, hook) = draw(
        r#"<p>a <math data-test-hook><mi>x</mi><mo>+</mo></math> b</p>"#,
        None,
    );
    assert_eq!(elements(&document, "img").len(), 1);
    let drawn = hook.drawn.lock().unwrap();
    let [(_, text, markup)] = &drawn[..] else {
        panic!("one element drawn")
    };
    assert_eq!(text, "x+");
    assert_eq!(markup, "<mi>x</mi><mo>+</mo>");
}

#[test]
fn any_element_can_be_drawn_and_nested_matches_go_with_it() {
    let (document, hook) = draw(
        r#"<div data-test-hook id=d>a<span data-test-hook>b</span></div>"#,
        None,
    );
    assert!(elements(&document, "div").is_empty());
    assert!(elements(&document, "span").is_empty());
    let [image] = elements(&document, "img")[..] else {
        panic!("one image")
    };
    assert_eq!(document.dom.element_attribute(image, "id"), Some("d"));
    let drawn = hook.drawn.lock().unwrap();
    let [(_, text, _)] = &drawn[..] else {
        panic!("only the outer element is drawn")
    };
    assert_eq!(text, "ab");
}

#[test]
fn a_failed_script_stays_hidden_and_is_reported() {
    let (document, _) = draw(r#"<script data-test-hook>fail</script>"#, None);
    let [script] = elements(&document, "script")[..] else {
        panic!("the script stays")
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
    let (document, _) = draw(SCRIPT, Some(10));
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
    let (document, _) = draw(r#"<script data-test-hook title="Sales">{}</script>"#, None);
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
fn a_policy_that_denies_svg_images_keeps_the_script() {
    let policy = Policy {
        image_mime_types: vec!["image/png".to_owned()],
        data_scheme: true,
    };
    let resources = RenderResources::new().network_policy(&policy);
    let (document, _) = draw_with(SCRIPT, &resources, &RenderLimits::default());
    assert!(matches!(
        only_warning(&document).kind,
        WarningKind::PolicyWarning { .. }
    ));
}

#[test]
fn a_policy_that_allows_svg_images_draws_the_script() {
    let policy = Policy {
        image_mime_types: vec!["IMAGE/SVG+XML".to_owned()],
        data_scheme: true,
    };
    let resources = RenderResources::new().network_policy(&policy);
    let (document, _) = draw_with(SCRIPT, &resources, &RenderLimits::default());
    assert_eq!(elements(&document, "img").len(), 1);
}

#[test]
fn scripts_share_the_aggregate_image_budget() {
    let resources = RenderResources::new()
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(150)));
    let (document, _) = draw_with(
        &format!("{SCRIPT}{SCRIPT}"),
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
fn the_image_takes_the_node_of_the_element_and_adds_none() {
    let before = parse(SCRIPT);
    let script = elements(&before, "script")[0];
    let mut limits = RenderLimits::default();
    limits.max_dom_nodes = Some(before.dom.node_count() as u64);
    let (document, _) = draw_with(SCRIPT, &RenderResources::new(), &limits);
    assert!(document.warnings.is_empty());
    assert_eq!(document.dom.node_count(), before.dom.node_count());
    assert_eq!(elements(&document, "img"), [script]);
}

#[test]
fn warnings_stop_at_the_parse_warning_cap() {
    let mut limits = RenderLimits::default();
    limits.max_parse_warnings = Some(0);
    let (document, _) = draw_with(
        r#"<script data-test-hook>fail</script>"#,
        &RenderResources::new(),
        &limits,
    );
    assert_eq!(elements(&document, "script").len(), 1);
    assert!(document.warnings.is_empty());
}

#[test]
fn a_policy_that_denies_data_urls_keeps_the_script_and_its_budget() {
    let policy = Policy {
        image_mime_types: Vec::new(),
        data_scheme: false,
    };
    let resources = RenderResources::new()
        .network_policy(&policy)
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(150)));
    let (document, _) = draw_with(SCRIPT, &resources, &RenderLimits::default());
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

#[test]
fn a_registered_hook_runs_when_the_document_is_parsed() {
    let hook = Hook::default();
    let resources = RenderResources::new().element_hook(&hook);
    assert!(format!("{resources:?}").contains("has_element_hook: true"));
    let html = format!("<!doctype html><body>{SCRIPT}<script data-test-hook>fail</script>");
    let (document, _) = crate::parse_html_with_resources(html.as_bytes(), &resources)
        .expect("HTML parses")
        .into_parts();
    assert_eq!(elements(&document, "img").len(), 1);
    assert_eq!(document.warnings.len(), 1);
}

#[test]
fn siblings_are_replaced_in_place_in_one_pass() {
    let (document, _) = draw(
        r#"<p>a</p><i data-test-hook id=x></i><p>b</p><i data-test-hook id=y></i><i data-test-hook id=z></i>"#,
        None,
    );
    let dom = &document.dom;
    let body = elements(&document, "body")[0];
    let siblings: Vec<String> = dom
        .get_node(body)
        .unwrap()
        .children
        .iter()
        .map(|&child| {
            let tag = dom.get_node(child).unwrap().tag_name().unwrap_or("#text");
            let id = dom.element_attribute(child, "id").unwrap_or("");
            format!("{tag}{id}")
        })
        .collect();
    assert_eq!(siblings, ["p", "imgx", "p", "imgy", "imgz"]);
    assert!(elements(&document, "i").is_empty());
}

#[test]
fn template_contents_are_not_offered() {
    let (document, hook) = draw(r#"<template><i data-test-hook>x</i></template>"#, None);
    assert!(elements(&document, "img").is_empty());
    assert!(
        !hook
            .offered
            .lock()
            .unwrap()
            .iter()
            .any(|name| name.ends_with(" i"))
    );
}

fn offered_with_names(body: &str, names: Vec<ElementName>) -> (UncascadedDocument, Vec<String>) {
    let mut document = parse(body);
    let hook = Hook {
        names: Some(names),
        ..Hook::default()
    };
    replace_hooked_elements(
        &mut document,
        &hook,
        &RenderResources::new(),
        &RenderLimits::default(),
    );
    let offered = hook.offered.into_inner().unwrap();
    (document, offered)
}

#[test]
fn a_hook_that_names_its_elements_is_asked_only_about_those() {
    let (document, offered) = offered_with_names(
        &format!("<p>text</p>{SCRIPT}<div data-test-hook></div><math><mi>script</mi></math>"),
        vec![
            ElementName::html("script"),
            ElementName::new(raikiri_traits::element_hook::MATHML_NAMESPACE, "mi"),
        ],
    );
    assert_eq!(
        offered,
        [
            format!("{HTML_NAMESPACE} script"),
            format!("{} mi", raikiri_traits::element_hook::MATHML_NAMESPACE),
        ]
    );
    // The script is drawn; the div with the attribute is never asked about.
    assert!(elements(&document, "script").is_empty());
    assert_eq!(elements(&document, "div").len(), 1);
}

#[test]
fn a_name_in_another_namespace_is_not_offered() {
    let (_, offered) = offered_with_names(
        "<svg><script></script></svg>",
        vec![ElementName::html("script")],
    );
    assert!(offered.is_empty());
}

#[test]
fn a_hook_that_names_no_element_is_never_asked() {
    let (document, offered) = offered_with_names(SCRIPT, Vec::new());
    assert!(offered.is_empty());
    assert_eq!(elements(&document, "script").len(), 1);
}

#[test]
fn an_open_element_waits_and_a_drawn_one_is_not_drawn_again() {
    let hook = Hook::default();
    let resources = RenderResources::new();
    let limits = RenderLimits::default();
    let mut drawn = DrawnElements::default();
    let body = format!("{SCRIPT}<script type='application/x-test' data-test-hook>fail</script>");

    let mut first = parse(&body);
    let scripts = elements(&first, "script");
    let open: HashSet<usize> = scripts.iter().copied().collect();
    assert!(!draw_hooked_elements(
        &mut first, &hook, &resources, &limits, &open, &mut drawn
    ));
    assert_eq!(elements(&first, "script"), scripts);
    assert!(hook.drawn.lock().unwrap().is_empty());

    for _ in 0..2 {
        let mut copy = parse(&body);
        let closed = HashSet::new();
        assert!(draw_hooked_elements(
            &mut copy, &hook, &resources, &limits, &closed, &mut drawn
        ));
        assert_eq!(elements(&copy, "img"), [scripts[0]]);
        assert_eq!(elements(&copy, "script"), [scripts[1]]);
        // The failure is reported by every copy, from what was kept.
        let [warning] = &copy.warnings[..] else {
            panic!("one warning: {:?}", copy.warnings)
        };
        assert_eq!(warning.node_id, Some(NodeId(scripts[1] as u64)));
    }
    assert_eq!(hook.drawn.lock().unwrap().len(), 2);
}
