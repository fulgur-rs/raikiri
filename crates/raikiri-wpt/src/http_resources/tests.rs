use super::*;
use std::collections::HashMap;

use crate::test_http_server::{TestResponse, TestServer};

fn request(url: Url, kind: ResourceKind) -> Request {
    Request::new(url, kind)
}

#[test]
fn stylesheet_provider_rewrites_css_but_preserves_other_resource_bytes() {
    let css = b"p{background:url(image.png)}";
    let server = TestServer::start(HashMap::from([(
        "/styles/sheet.css",
        TestResponse::ok("text/css", css.to_vec()),
    )]));
    let provider = SystemHttpProvider::new();
    let stylesheet_provider = StylesheetUrlProvider {
        provider: &provider,
    };
    for kind in [
        ResourceKind::ExternalStylesheet,
        ResourceKind::StylesheetImport,
    ] {
        let outcome = stylesheet_provider
            .fetch_one_hop(request(server.url("styles/sheet.css"), kind))
            .unwrap();
        let FetchOutcome::Body(resource) = outcome else {
            panic!("expected CSS response body");
        };
        assert_eq!(
            resource.bytes.as_ref(),
            format!(
                "p{{background:url(\"{}\")}}",
                server.url("styles/image.png")
            )
            .as_bytes()
        );
        assert_eq!(resource.final_url, server.url("styles/sheet.css"));
    }
    let FetchOutcome::Body(resource) = stylesheet_provider
        .fetch_one_hop(request(server.url("styles/sheet.css"), ResourceKind::Font))
        .unwrap()
    else {
        panic!("expected unchanged response body");
    };
    assert_eq!(resource.bytes.as_ref(), css);
    assert_eq!(server.finish(), ["/styles/sheet.css"; 3]);
}

#[test]
fn stylesheet_provider_returns_redirect_without_following_it() {
    let server = TestServer::start(HashMap::from([(
        "/styles/redirect.css",
        TestResponse::redirect("../sheet.css"),
    )]));
    let provider = SystemHttpProvider::new();
    let stylesheet_provider = StylesheetUrlProvider {
        provider: &provider,
    };
    let outcome = stylesheet_provider
        .fetch_one_hop(request(
            server.url("styles/redirect.css"),
            ResourceKind::ExternalStylesheet,
        ))
        .unwrap();
    let FetchOutcome::Redirect { location, status } = outcome else {
        panic!("expected one-hop redirect");
    };
    assert_eq!(status, 302);
    assert_eq!(location, server.url("sheet.css"));
    assert_eq!(server.finish(), ["/styles/redirect.css"]);
}

#[test]
fn failed_resource_requests_keep_the_network_error_or_return_no_font() {
    use raikiri_dom::FontFaceLoader;

    let server = TestServer::start(HashMap::<&str, TestResponse>::new());
    let provider = SystemHttpProvider::new();
    let stylesheet_provider = StylesheetUrlProvider {
        provider: &provider,
    };
    assert!(matches!(
        stylesheet_provider.fetch_one_hop(request(
            server.url("missing.css"),
            ResourceKind::StylesheetImport
        )),
        Err(NetworkError::Http(404))
    ));
    let base_url = server.url("index.html");
    let loader = NetworkFontLoader {
        provider: &provider,
        base_url: &base_url,
    };
    assert_eq!(loader.load("missing.ttf"), None);
    assert_eq!(loader.load("http://["), None);
    assert_eq!(server.finish(), ["/missing.css", "/missing.ttf"]);
}

#[test]
fn invalid_background_url_is_left_unchanged_without_a_fetch() {
    let provider = SystemHttpProvider::new();
    let resolver = ImageResolver::new(provider);
    let base = Url::parse("http://web-platform.test/styles/sheet.css").unwrap();
    let mut image = BackgroundImage::Url("http://[".into());
    prepare_background_image(&mut image, &base, &resolver);
    assert_eq!(image, BackgroundImage::Url("http://[".into()));
}

#[test]
fn generated_content_images_are_prefetched_against_the_base_url() {
    struct Recording(std::cell::RefCell<Vec<String>>);
    impl raikiri_traits::ReplacedResolver for Recording {
        fn resolve(
            &self,
            req: ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.0.borrow_mut().push(req.url().to_string());
            Err(raikiri_traits::ResolverError::Decode("not an image".into()))
        }
    }
    let mut doc = raikiri_dom::Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "div::before{content:'a' url(icon.png) url(http://[)}\
         div::after{content:url(https://images.test/after.png)}\
         li::marker{content:url(marker.png)}",
    );
    doc.append_element(Some(0), "div", None::<&str>);
    doc.append_element(Some(0), "li", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let mut cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let resolver = Recording(Default::default());
    let base = Url::parse("http://web-platform.test/css/test.html").unwrap();
    prepare_cascade_images(&doc, &mut cascade, &base, &resolver);
    let mut requested = resolver.0.into_inner();
    requested.sort();
    // `::marker` images are not prefetched here, and an unparsable URL is
    // skipped.
    assert_eq!(
        requested,
        [
            "http://web-platform.test/css/icon.png",
            "https://images.test/after.png"
        ]
    );
    // Without a base URL only absolute URLs are prefetched.
    let resolver = Recording(Default::default());
    prefetch_generated_content_images(&doc, &cascade, None, &resolver);
    assert_eq!(resolver.0.into_inner(), ["https://images.test/after.png"]);
}

#[test]
fn generated_content_prefetch_stops_at_the_layout_image_limit() {
    struct Counting(std::cell::Cell<usize>);
    impl raikiri_traits::ReplacedResolver for Counting {
        fn resolve(
            &self,
            _: ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.0.set(self.0.get() + 1);
            Err(raikiri_traits::ResolverError::Decode("not an image".into()))
        }
    }
    let limit = raikiri_dom::generated_content::MAX_GENERATED_IMAGES;
    let content: String = (0..limit + 8)
        .map(|index| format!(" url(i{index}.png)"))
        .collect();
    let mut doc = raikiri_dom::Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(style, format!("div::before{{content:{content}}}"));
    doc.append_element(Some(0), "div", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let mut cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let resolver = Counting(Default::default());
    let base = Url::parse("http://web-platform.test/css/test.html").unwrap();
    prepare_cascade_images(&doc, &mut cascade, &base, &resolver);
    assert_eq!(resolver.0.get(), limit);
}

#[test]
fn generated_content_images_that_layout_cannot_place_are_not_prefetched() {
    struct Recording(std::cell::RefCell<Vec<String>>);
    impl raikiri_traits::ReplacedResolver for Recording {
        fn resolve(
            &self,
            req: ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.0.borrow_mut().push(req.url().to_string());
            Err(raikiri_traits::ResolverError::Decode("not an image".into()))
        }
    }
    let mut doc = raikiri_dom::Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "p::before{content:url(shown.png)}\
         .gone::before{content:url(gone.png)}\
         .hidden::before{content:url(hidden.png)}\
         .floated::before{content:url(floated.png);float:left}",
    );
    let hidden = doc.append_element(Some(0), "div", Some("display:none"));
    let inner = doc.append_element(Some(hidden), "div", None::<&str>);
    let in_hidden = doc.append_element(Some(inner), "p", None::<&str>);
    doc.set_element_attribute(in_hidden, "class", "hidden".to_string())
        .unwrap();
    let gone = doc.append_element(Some(0), "p", Some("display:none"));
    doc.set_element_attribute(gone, "class", "gone".to_string())
        .unwrap();
    // Columns place their content by the source tree, which has no box for
    // a floated `::before` or `::after`.
    let columns = doc.append_element(Some(0), "div", Some("column-count:2"));
    let floated = doc.append_element(Some(columns), "p", None::<&str>);
    doc.set_element_attribute(floated, "class", "floated".to_string())
        .unwrap();
    doc.append_element(Some(0), "p", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let mut cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let resolver = Recording(Default::default());
    let base = Url::parse("http://web-platform.test/css/test.html").unwrap();
    prepare_cascade_images(&doc, &mut cascade, &base, &resolver);
    assert_eq!(
        resolver.0.into_inner(),
        ["http://web-platform.test/css/shown.png"]
    );
}

#[test]
fn margin_box_content_images_are_prefetched_against_the_base_url() {
    struct Recording(std::cell::RefCell<Vec<String>>);
    impl raikiri_traits::ReplacedResolver for Recording {
        fn resolve(
            &self,
            req: ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.0.borrow_mut().push(req.url().to_string());
            Err(raikiri_traits::ResolverError::Decode("not an image".into()))
        }
    }
    let mut doc = raikiri_dom::Document::new();
    let style = doc.append_element(Some(0), "style", None::<&str>);
    doc.append_text(
        style,
        "@page { @top-left { content: 'a' url(/images/green.png) url(http://[) } \
                 @bottom-right { content: url(https://images.test/b.png) } \
                 @bottom-left { content: 'no image' } }",
    );
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let resolver = Recording(Default::default());
    let base = Url::parse("http://web-platform.test/css/test.html").unwrap();
    let mut page = cascade.page.clone();
    prepare_page_images(&mut page, &base, &resolver);
    let mut requested = resolver.0.into_inner();
    requested.sort();
    // An unparsable URL is skipped.
    assert_eq!(
        requested,
        [
            "http://web-platform.test/images/green.png",
            "https://images.test/b.png"
        ]
    );
}

#[test]
fn mask_images_are_resolved_against_the_base_and_prefetched() {
    struct Recording(std::cell::RefCell<Vec<String>>);
    impl raikiri_traits::ReplacedResolver for Recording {
        fn resolve(
            &self,
            req: ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            self.0.borrow_mut().push(req.url().to_string());
            Err(raikiri_traits::ResolverError::Decode("not an image".into()))
        }
    }
    let mut doc = raikiri_dom::Document::new();
    doc.append_element(
        Some(0),
        "div",
        Some("mask-image: url(m.png), url(#m), linear-gradient(black, black)"),
    );
    doc.append_element(Some(0), "p", None::<&str>);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let mut cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    let resolver = Recording(Default::default());
    let base = Url::parse("http://web-platform.test/css/test.html").unwrap();
    prepare_cascade_images(&doc, &mut cascade, &base, &resolver);
    // A document-local mask must keep its fragment and cause no fetch.
    assert!(cascade.computed.iter().any(|computed| {
        computed
            .mask_images()
            .any(|image| image.url().is_some_and(|url| url == "#m"))
    }));
    assert_eq!(
        resolver.0.into_inner(),
        ["http://web-platform.test/css/m.png"]
    );
    assert!(cascade.computed.iter().any(|computed| {
        computed.mask_images().any(|image| {
            image.url().map(|url| url.as_str()) == Some("http://web-platform.test/css/m.png")
        })
    }));
}
