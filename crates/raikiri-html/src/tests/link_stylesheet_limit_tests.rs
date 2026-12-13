//! How many `<link rel=stylesheet>` requests one document sends, and how
//! much of their text it keeps.

use std::sync::Mutex;

use raikiri_traits::{
    FetchOutcome, FetchedResource, NetworkError, NetworkProvider, Request, ResourceKind,
    WarningKind,
};

use super::*;
use crate::parse::{MAX_LINK_STYLESHEET_BYTES, MAX_LINK_STYLESHEET_FETCHES};

/// Answers every request with `size` bytes of CSS, or fails the URLs whose
/// path starts with `/missing`, and records what was asked for.
struct SizedSheets {
    size: usize,
    requests: Mutex<Vec<String>>,
}

impl SizedSheets {
    fn new(size: usize) -> Self {
        Self {
            size,
            requests: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl NetworkProvider for SizedSheets {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        self.requests.lock().unwrap().push(request.url.to_string());
        if request.url.path().starts_with("/missing") {
            return Err(NetworkError::Other("not found".to_owned()));
        }
        if request.url.path() == "/media.css" {
            // A tiny import guarded by a media list of `size` bytes.
            let media = format!("screen{}", ", print".repeat(self.size / 7));
            let css = format!("@import \"tiny.css\" {media};");
            return Ok(FetchOutcome::Body(
                FetchedResource::new(bytes::Bytes::from(css), request.url)
                    .content_type(Some("text/css".to_owned())),
            ));
        }
        if request.url.path() == "/tiny.css" {
            return Ok(FetchOutcome::Body(
                FetchedResource::new(bytes::Bytes::from("p{}"), request.url)
                    .content_type(Some("text/css".to_owned())),
            ));
        }
        let mut css = String::from("p{color:red}");
        css.push_str(&" ".repeat(self.size.saturating_sub(css.len())));
        Ok(FetchOutcome::Body(
            FetchedResource::new(bytes::Bytes::from(css), request.url)
                .content_type(Some("text/css".to_owned())),
        ))
    }
}

fn parse_links(provider: &SizedSheets, links: &str) -> UncascadedDocument {
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: Some(provider as &dyn NetworkProvider),
        base_url: Some(url::Url::parse("https://page.example/index.html").unwrap()),
    };
    let html = format!("<!doctype html><head>{links}</head><body></body>");
    parse(html.as_bytes(), &options).expect("the document parses")
}

fn link(href: &str) -> String {
    format!("<link rel=stylesheet href=\"{href}\">")
}

fn limit_warnings(doc: &UncascadedDocument) -> usize {
    doc.warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.kind,
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::ExternalStylesheet,
                    ..
                }
            )
        })
        .count()
}

#[test]
fn links_to_one_url_share_one_request_whatever_their_fragment() {
    let provider = SizedSheets::new(16);
    let links = format!(
        "{}<link rel=stylesheet href=a.css#print media=print>{}",
        link("a.css"),
        link("a.css#again")
    );
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests(), ["https://page.example/a.css"]);
    let media: Vec<_> = doc
        .stylesheet_sources
        .iter()
        .map(|sheet| sheet.media.clone())
        .collect();
    assert_eq!(media, [None, Some("print".to_owned()), None]);
    assert_eq!(limit_warnings(&doc), 0);
}

#[test]
fn a_failed_url_is_requested_and_reported_once() {
    let provider = SizedSheets::new(16);
    let links = format!("{}{}", link("missing.css"), link("missing.css"));
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests().len(), 1);
    assert!(doc.stylesheet_sources.is_empty());
    let failures = doc
        .warnings
        .iter()
        .filter(|warning| matches!(warning.kind, WarningKind::NetworkFallback { .. }))
        .count();
    assert_eq!(failures, 1);
}

#[test]
fn a_document_requests_a_bounded_number_of_stylesheet_urls() {
    let provider = SizedSheets::new(16);
    let links: String = (0..MAX_LINK_STYLESHEET_FETCHES + 44)
        .map(|at| link(&format!("s{at}.css")))
        .collect();
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests().len(), MAX_LINK_STYLESHEET_FETCHES);
    assert_eq!(doc.stylesheet_sources.len(), MAX_LINK_STYLESHEET_FETCHES);
    assert_eq!(limit_warnings(&doc), 1, "the limit is reported once");
}

#[test]
fn a_document_keeps_a_bounded_amount_of_linked_stylesheet_text() {
    // Each copy of a shared response counts.
    let provider = SizedSheets::new(MAX_LINK_STYLESHEET_BYTES / 4);
    let links: String = (0..10).map(|_| link("big.css")).collect();
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests().len(), 1);
    assert_eq!(doc.stylesheet_sources.len(), 4);
    assert_eq!(limit_warnings(&doc), 1);

    // Once the text that would be kept is over the limit, no more requests
    // are sent.
    let provider = SizedSheets::new(MAX_LINK_STYLESHEET_BYTES / 3 + 1);
    let links: String = (0..10).map(|at| link(&format!("s{at}.css"))).collect();
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests().len(), 3);
    assert_eq!(doc.stylesheet_sources.len(), 2);
    assert_eq!(limit_warnings(&doc), 1);
}

#[test]
fn the_media_lists_of_imports_count_toward_the_kept_text() {
    let provider = SizedSheets::new(MAX_LINK_STYLESHEET_BYTES / 4);
    let links: String = (0..10).map(|_| link("media.css")).collect();
    let doc = parse_links(&provider, &links);
    assert_eq!(provider.requests().len(), 2, "the sheet and its import");
    assert!(
        doc.stylesheet_sources.len() < 4,
        "{}",
        doc.stylesheet_sources.len()
    );
    assert_eq!(limit_warnings(&doc), 1);
}
