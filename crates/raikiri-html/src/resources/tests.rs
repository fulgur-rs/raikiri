use super::image_cache::{
    PROCESS_MAX_CONCURRENT_IMAGE_DECODES, PROCESS_MAX_RETAINED_DECODED_BYTES,
};
use super::*;
use raikiri_traits::{
    FetchOutcome, FetchedResource, ImagePixelSource, ImageRasterSize, NetworkError,
    NetworkProvider, Request, ResourceKind,
};
use std::sync::Mutex;

struct BoundedRedirectProbe {
    requests: Mutex<Vec<Url>>,
    redirects: Option<usize>,
    self_loop: bool,
}

impl NetworkProvider for BoundedRedirectProbe {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(request.url.clone());
        let index = requests.len() - 1;
        // Keep the regression finite even before the adapter is fixed.
        if index >= 32 {
            return Err(NetworkError::Other("probe safety stop".to_owned()));
        }
        if self.redirects == Some(index) {
            return Ok(FetchOutcome::Body(FetchedResource::new(
                b"body".as_slice().into(),
                request.url,
            )));
        }
        let location = if self.self_loop {
            request.url
        } else {
            Url::parse(&format!("https://redirect.test/{}", index + 1)).unwrap()
        };
        Ok(FetchOutcome::Redirect {
            location,
            status: 302,
        })
    }
}

fn fetch_redirect_probe(
    provider: &BoundedRedirectProbe,
    policy: Option<&dyn ResourcePolicy>,
    kind: ResourceKind,
) -> Result<FetchedResource, NetworkError> {
    ResourceNetworkProvider {
        inner: provider,
        policy,
        limits: ResourceLimits::default(),
        budget: Arc::new(Mutex::new(0)),
    }
    .fetch(Request::new(
        Url::parse("https://redirect.test/0").unwrap(),
        kind,
    ))
}

#[test]
fn policyless_redirects_bound_cycles_and_unique_url_chains() {
    for kind in [
        ResourceKind::ExternalStylesheet,
        ResourceKind::StylesheetImport,
        ResourceKind::Font,
        ResourceKind::Image,
    ] {
        for self_loop in [false, true] {
            let provider = BoundedRedirectProbe {
                requests: Mutex::new(Vec::new()),
                redirects: None,
                self_loop,
            };
            let error = fetch_redirect_probe(&provider, None, kind).unwrap_err();
            assert!(
                matches!(error, NetworkError::Other(message) if message == "too many redirects")
            );
            assert_eq!(provider.requests.lock().unwrap().len(), 11);
        }
    }
}

#[test]
fn policyless_redirects_preserve_zero_and_exact_limit_success() {
    for redirects in [0, 10] {
        let provider = BoundedRedirectProbe {
            requests: Mutex::new(Vec::new()),
            redirects: Some(redirects),
            self_loop: false,
        };
        let fetched = fetch_redirect_probe(&provider, None, ResourceKind::Font).unwrap();
        assert_eq!(fetched.bytes.as_ref(), b"body");
        assert_eq!(fetched.final_url.path(), format!("/{redirects}"));
        assert_eq!(provider.requests.lock().unwrap().len(), redirects + 1);
    }
}

struct RedirectProbePolicy {
    limit: u32,
    seen: Mutex<Vec<u32>>,
}

impl ResourcePolicy for RedirectProbePolicy {
    fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
        true
    }
    fn is_host_allowed(&self, _host: &str, _kind: ResourceKind) -> bool {
        true
    }
    fn allow_redirect(&self, _from: &Url, _to: &Url, hop: u32) -> bool {
        self.seen.lock().unwrap().push(hop);
        true
    }
    fn max_redirect_hops(&self, _kind: ResourceKind) -> u32 {
        self.limit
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
        Vec::new()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

#[test]
fn explicit_redirect_policy_preserves_limits_and_callback_hop_numbers() {
    for (limit, redirects, succeeds) in [
        (0, 1, false),
        (2, 3, false),
        (12, 12, true),
        (u32::MAX, 12, true),
    ] {
        let provider = BoundedRedirectProbe {
            requests: Mutex::new(Vec::new()),
            redirects: Some(redirects),
            self_loop: false,
        };
        let policy = RedirectProbePolicy {
            limit,
            seen: Mutex::new(Vec::new()),
        };
        let result = fetch_redirect_probe(&provider, Some(&policy), ResourceKind::Font);
        let taken = if succeeds {
            assert!(result.is_ok());
            redirects as u32
        } else {
            let NetworkError::PolicyViolation(violation) = result.unwrap_err() else {
                panic!("expected policy rejection");
            };
            assert!(matches!(
                violation.violation_type,
                ViolationType::RedirectDenied
            ));
            assert_eq!(violation.url.path(), format!("/{}", limit + 1));
            limit
        };
        assert_eq!(
            *policy.seen.lock().unwrap(),
            (1..=taken).collect::<Vec<_>>()
        );
        assert_eq!(provider.requests.lock().unwrap().len(), taken as usize + 1);
    }
}

/// Redirects the first request to `location` with `status` and answers the
/// second with a body, keeping the requests it was sent.
struct CredentialRedirectProbe {
    location: &'static str,
    status: u16,
    requests: Mutex<Vec<Request>>,
}

impl CredentialRedirectProbe {
    fn new(location: &'static str, status: u16) -> Self {
        Self {
            location,
            status,
            requests: Mutex::new(Vec::new()),
        }
    }
}

impl NetworkProvider for CredentialRedirectProbe {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(request.clone());
        if requests.len() == 1 {
            return Ok(FetchOutcome::Redirect {
                location: Url::parse(self.location).unwrap(),
                status: self.status,
            });
        }
        Ok(FetchOutcome::Body(FetchedResource::new(
            b"body".as_slice().into(),
            request.url,
        )))
    }
}

fn credentialed_request() -> Request {
    Request::new(
        Url::parse("https://origin.test/style.css").unwrap(),
        ResourceKind::ExternalStylesheet,
    )
    .headers(vec![
        ("Authorization".to_owned(), "Bearer secret".to_owned()),
        ("Cookie".to_owned(), "session=1".to_owned()),
        ("Accept".to_owned(), "text/css".to_owned()),
    ])
}

fn fetch_with_credentials(
    provider: &CredentialRedirectProbe,
    policy: Option<&dyn ResourcePolicy>,
    request: Request,
) -> Result<FetchedResource, NetworkError> {
    ResourceNetworkProvider {
        inner: provider,
        policy,
        limits: ResourceLimits::default(),
        budget: Arc::new(Mutex::new(0)),
    }
    .fetch(request)
}

#[test]
fn a_redirect_to_another_origin_does_not_carry_the_credentials_of_the_request() {
    let provider = CredentialRedirectProbe::new("https://elsewhere.test/style.css", 302);
    fetch_with_credentials(&provider, None, credentialed_request()).unwrap();
    let requests = provider.requests.lock().unwrap();
    let names = |request: &Request| -> Vec<String> {
        request
            .headers
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    };
    assert_eq!(names(&requests[0]), ["Authorization", "Cookie", "Accept"]);
    assert_eq!(names(&requests[1]), ["Accept"]);
}

#[test]
fn a_redirect_within_the_origin_keeps_the_credentials_of_the_request() {
    let provider = CredentialRedirectProbe::new("https://origin.test/other.css", 302);
    fetch_with_credentials(&provider, None, credentialed_request()).unwrap();
    assert_eq!(provider.requests.lock().unwrap()[1].headers.len(), 3);
}

/// Runs a redirect that the fetch loop must refuse and returns the violation
/// it raised, after checking that nothing was requested past the first hop and
/// that `policy` was never asked about the refused target.
fn refused_redirect(
    location: &'static str,
    status: u16,
    request: Request,
) -> (Box<raikiri_traits::PolicyViolation>, Vec<u32>) {
    let provider = CredentialRedirectProbe::new(location, status);
    let policy = RedirectProbePolicy {
        limit: 10,
        seen: Mutex::new(Vec::new()),
    };
    let error = fetch_with_credentials(&provider, Some(&policy), request).unwrap_err();
    let NetworkError::PolicyViolation(violation) = error else {
        panic!("expected a policy violation, got {error:?}");
    };
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
    let seen = policy.seen.lock().unwrap().clone();
    (violation, seen)
}

#[test]
fn a_redirect_that_downgrades_https_is_refused_before_it_is_requested() {
    let (violation, asked) =
        refused_redirect("http://origin.test/style.css", 302, credentialed_request());
    assert!(matches!(
        violation.violation_type,
        ViolationType::RedirectDenied
    ));
    assert_eq!(violation.url.as_str(), "http://origin.test/style.css");
    assert!(
        violation.details.contains("downgrades https to http"),
        "{}",
        violation.details
    );
    assert!(asked.is_empty(), "the policy was asked about {asked:?}");
}

#[test]
fn a_request_body_is_not_replayed_to_another_origin() {
    let post = credentialed_request()
        .method(raikiri_traits::Method::Post)
        .body(raikiri_traits::Body::Bytes(b"a=1".as_slice().into()));
    let (violation, asked) = refused_redirect("https://elsewhere.test/style.css", 307, post);
    assert!(matches!(
        violation.violation_type,
        ViolationType::RedirectDenied
    ));
    assert!(
        violation.details.contains("replay a request body"),
        "{}",
        violation.details
    );
    assert!(asked.is_empty(), "the policy was asked about {asked:?}");
}

#[test]
fn a_policy_less_refusal_is_a_redirect_denial_too() {
    let provider = CredentialRedirectProbe::new("http://origin.test/style.css", 301);
    let error = fetch_with_credentials(&provider, None, credentialed_request()).unwrap_err();
    assert!(matches!(
        error,
        NetworkError::PolicyViolation(violation)
            if matches!(violation.violation_type, ViolationType::RedirectDenied)
    ));
}

const TWO_COLOR_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1" viewBox="0 0 2 1"><rect width="1" height="1" fill="#ff0000"/><rect x="1" width="1" height="1" fill="#00ff00"/></svg>"##;

#[derive(Default)]
struct SvgNetworkProvider {
    requests: Mutex<Vec<(Url, ResourceKind)>>,
}

impl NetworkProvider for SvgNetworkProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let final_url = request.url.clone();
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((request.url, request.kind));
        Ok(FetchOutcome::Body(
            FetchedResource::new(TWO_COLOR_SVG.into(), final_url)
                .content_type(Some("image/svg+xml".into())),
        ))
    }
}

#[test]
fn inside_marker_fetch_is_independent_of_background_preloading() {
    let provider = SvgNetworkProvider::default();
    let base = Url::parse("https://images.test/assets/document.html").unwrap();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .base_url(base.clone());
    let doc = crate::parse_html_with_resources(
        br#"<!doctype html><li style="list-style:inside url(marker.svg);background-image:url(unwanted.svg)">one</li>"#.as_slice(),
        &resources,
    ).unwrap();
    let crate::render::PipelineRun::Completed(output) = crate::render::run_pipeline(
        &doc,
        raikiri_traits::PageDefaults::default(),
        &raikiri_traits::LayoutConfig::default(),
        crate::render::PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: false,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("complete pipeline");
    };
    assert_eq!(
        *provider.requests.lock().unwrap(),
        [(base.join("marker.svg").unwrap(), ResourceKind::Image)]
    );
    let item = output
        .cascade
        .computed
        .iter()
        .position(|cv| cv.display == DisplayValue::ListItem)
        .unwrap();
    assert!(output.document.list_marker_image(item).is_some());
}

#[test]
fn relative_background_urls_preload_against_the_document_base() {
    let provider = SvgNetworkProvider::default();
    let base = Url::parse("https://images.test/assets/document.html").unwrap();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .base_url(base.clone());
    let doc = crate::parse_html_with_resources(
        br#"<!doctype html><style>@page { background-image:url(page.svg) }</style><div style="background-image:url(img/element.svg)">one</div><p style="background-image:url(#frag)">two</p><p style="background-image:url('')">three</p>"#.as_slice(),
        &resources,
    ).unwrap();
    let crate::render::PipelineRun::Completed(_) = crate::render::run_pipeline(
        &doc,
        raikiri_traits::PageDefaults::default(),
        &raikiri_traits::LayoutConfig::default(),
        crate::render::PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("complete pipeline");
    };
    let element = base.join("img/element.svg").unwrap();
    let page = base.join("page.svg").unwrap();
    assert_eq!(
        *provider.requests.lock().unwrap(),
        [
            (element.clone(), ResourceKind::Image),
            (page.clone(), ResourceKind::Image)
        ]
    );
    assert!(resources.intrinsic_size(&element).is_some());
    assert!(resources.intrinsic_size(&page).is_some());
}

/// Serves one stylesheet and an SVG for every other URL.
#[derive(Default)]
struct StylesheetAndSvgProvider {
    requests: Mutex<Vec<Url>>,
}

impl NetworkProvider for StylesheetAndSvgProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let final_url = request.url.clone();
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.url.clone());
        let (bytes, content_type) = if request.url.path().ends_with(".css") {
            (
                b"div { background-image: url(img/bg.svg) }".to_vec(),
                "text/css",
            )
        } else {
            (TWO_COLOR_SVG.to_vec(), "image/svg+xml")
        };
        Ok(FetchOutcome::Body(
            FetchedResource::new(bytes.into(), final_url).content_type(Some(content_type.into())),
        ))
    }
}

#[test]
fn stylesheet_background_urls_resolve_against_the_stylesheet() {
    let provider = StylesheetAndSvgProvider::default();
    let base = Url::parse("https://images.test/doc/index.html").unwrap();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .base_url(base.clone());
    let doc = crate::parse_html_with_resources(
        br#"<!doctype html><link rel=stylesheet href="../css/print.css"><div>one</div>"#.as_slice(),
        &resources,
    )
    .unwrap();
    let crate::render::PipelineRun::Completed(_) = crate::render::run_pipeline(
        &doc,
        raikiri_traits::PageDefaults::default(),
        &raikiri_traits::LayoutConfig::default(),
        crate::render::PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("complete pipeline");
    };
    let image = Url::parse("https://images.test/css/img/bg.svg").unwrap();
    assert!(provider.requests.lock().unwrap().contains(&image));
    assert!(resources.intrinsic_size(&image).is_some());
}

#[test]
fn suppressed_marker_images_preserve_the_shared_background_request_budget() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let mut html = String::from(
        r#"<!doctype html><style>
        li { list-style-position:inside }
        .hidden { display:none }
        .none::marker { content:none }
        .text::marker { content:'custom' }
        .empty::marker { content:'' }
        div { background-image:url(https://images.test/element.svg) }
        @page { background-image:url(https://images.test/page.svg) }
        </style>"#,
    );
    let classes = ["hidden", "none", "text", "empty"];
    for index in 0..MAX_BACKGROUND_IMAGE_ATTEMPTS {
        html.push_str(&format!(
            r#"<li class="{}" style="list-style-image:url(https://images.test/suppressed-{index}.svg)"></li>"#,
            classes[index % classes.len()]
        ));
    }
    html.push_str(
        r#"<li style="list-style-image:url(https://images.test/marker.svg)"></li><div></div>"#,
    );
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_bytes(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_list_marker_images(&cascade, None, &warnings, &mut preloads, None);
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    assert_eq!(preloads.attempts(), 3);
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["marker.svg", "element.svg", "page.svg"].map(|name| (
            Url::parse(&format!("https://images.test/{name}")).unwrap(),
            ResourceKind::Image
        ))
    );
    assert!(warnings.lock().unwrap().is_empty());
}

#[test]
fn background_preload_skips_layers_below_the_painted_ones() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let layers = |prefix: &str| {
        (0..MAX_PAINTED_BACKGROUND_LAYERS + 6)
            .map(|index| format!("url(https://images.test/{prefix}-{index}.svg)"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let html = format!(
        r#"<!doctype html><style>
        div {{ background-image:{}; border-image-source:url(https://images.test/border.svg) }}
        @page {{ background-image:{}; @top-left {{ content:'x'; background-image:{} }} }}
        </style><div></div>"#,
        layers("element"),
        layers("page"),
        layers("margin"),
    );
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_bytes(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    let requests: Vec<String> = provider
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(url, _)| url.path().trim_start_matches('/').to_owned())
        .collect();
    for prefix in ["element", "page", "margin"] {
        let fetched = requests
            .iter()
            .filter(|path| path.starts_with(&format!("{prefix}-")))
            .count();
        assert_eq!(fetched, MAX_PAINTED_BACKGROUND_LAYERS, "{prefix}");
        assert!(
            !requests.contains(&format!("{prefix}-{MAX_PAINTED_BACKGROUND_LAYERS}.svg")),
            "{prefix}"
        );
    }
    // The border image after the painted layers is still reached.
    assert!(requests.contains(&"border.svg".to_owned()));
}

#[test]
fn margin_box_background_preload_takes_the_cascaded_winner() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    // The important declaration wins although it comes first, and a
    // variable reaches the margin box from the page context.
    let html = br#"<!doctype html><style>
        @page { @top-left { content:'x'; background-image:var(--image) !important } }
        @page { --image:url(https://images.test/variable.svg);
                @top-left { background-image:url(https://images.test/later.svg) } }
        </style><div></div>"#;
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_slice(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    let requests: Vec<String> = provider
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(url, _)| url.path().trim_start_matches('/').to_owned())
        .collect();
    assert_eq!(requests, ["variable.svg"]);
}

#[test]
fn marker_display_does_not_suppress_or_duplicate_image_requests() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>
        li { list-style:inside url(https://images.test/marker.svg) }
        li::marker { display:none }
        .outside { list-style-position:outside }
        .none { list-style-image:url(https://images.test/suppressed.svg) }
        .none::marker { content:none }
        .owner { display:none;list-style-image:url(https://images.test/hidden.svg) }
        </style><li>X</li><li class="outside">Y</li>
        <li class="none">Z</li><li class="owner">H</li>"#;
    let doc = crate::parse_html_with_resources(html.as_slice(), &resources).unwrap();
    let crate::render::PipelineRun::Completed(_) = crate::render::run_pipeline(
        &doc,
        raikiri_traits::PageDefaults::default(),
        &raikiri_traits::LayoutConfig::default(),
        crate::render::PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("complete pipeline");
    };
    assert_eq!(
        *provider.requests.lock().unwrap(),
        [(
            Url::parse("https://images.test/marker.svg").unwrap(),
            ResourceKind::Image
        )]
    );
}

#[test]
fn render_preloads_only_effective_marker_images() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>
        li { list-style:inside url(https://images.test/unused.svg) }
        .hidden { display:none }
        .none::marker { content:none }
        .text::marker { content:'custom' }
        .empty::marker { content:'' }
        .visible { list-style-image:url(https://images.test/marker.svg) }
        div { background-image:url(https://images.test/element.svg) }
        @page { background-image:url(https://images.test/page.svg) }
        </style><li class="hidden"></li><li class="none"></li>
        <li class="text"></li><li class="empty"></li><li class="visible"></li><div></div>"#;
    let doc = crate::parse_html_with_resources(html.as_slice(), &resources).unwrap();
    let crate::render::PipelineRun::Completed(_) = crate::render::run_pipeline(
        &doc,
        raikiri_traits::PageDefaults::default(),
        &raikiri_traits::LayoutConfig::default(),
        crate::render::PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("complete pipeline");
    };
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["marker.svg", "element.svg", "page.svg"].map(|name| (
            Url::parse(&format!("https://images.test/{name}")).unwrap(),
            ResourceKind::Image
        ))
    );
}

#[test]
fn relative_inside_and_outside_marker_images_are_fetched_once_before_layout() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let base = Url::parse("https://images.test/assets/document.html").unwrap();
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: Some(base.clone()),
    };
    let html = br#"<!doctype html><style>li {list-style:inside url(marker.svg)}</style><li>one</li><li>two</li><li style="list-style-image:none">text</li><li style="list-style-position:outside;list-style-image:url(outside.svg)">outside</li>"#;
    let mut uncascaded = crate::parse(&html[..], &options).expect("HTML parses");
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.preload_list_marker_images(
        &cascade,
        Some(&base),
        &warnings,
        &mut Default::default(),
        None,
    );
    uncascaded
        .dom
        .prepare_list_marker_images(&cascade, &resources, Some(&base));
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["marker.svg", "outside.svg"].map(|name| (base.join(name).unwrap(), ResourceKind::Image))
    );
    let item = cascade
        .computed
        .iter()
        .position(|cv| cv.display == DisplayValue::ListItem)
        .unwrap();
    let image = uncascaded
        .dom
        .list_marker_image(item)
        .expect("prepared image");
    assert_eq!((image.width, image.height), (2, 1));
    let outside = cascade
        .computed
        .iter()
        .enumerate()
        .find(|(_, cv)| {
            cv.display == DisplayValue::ListItem
                && cv.list_style_position == raikiri_style::ListStylePosition::Outside
        })
        .unwrap()
        .0;
    assert_eq!(
        uncascaded.dom.list_marker_image_url(outside),
        Some(&base.join("outside.svg").unwrap())
    );
    assert!(uncascaded.dom.list_marker_image(outside).is_some());
}

#[test]
fn viewbox_only_svg_inside_marker_uses_one_em_default_size() {
    let resources = RenderResources::new();
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let html = br#"<!doctype html><li style="font-size:16px;list-style:inside url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 viewBox=%220 0 10 10%22%3E%3Crect width=%2210%22 height=%2210%22 fill=%22green%22/%3E%3C/svg%3E')">one</li>"#;
    let mut uncascaded = crate::parse(&html[..], &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    resources.preload_list_marker_images(
        &cascade,
        None,
        &Arc::new(Mutex::new(Vec::new())),
        &mut Default::default(),
        None,
    );
    uncascaded
        .dom
        .prepare_list_marker_images(&cascade, &resources, None);
    let item = cascade
        .computed
        .iter()
        .position(|cv| cv.display == DisplayValue::ListItem)
        .unwrap();
    let image = uncascaded
        .dom
        .list_marker_image(item)
        .expect("rasterized SVG marker");
    assert_eq!((image.width, image.height), (16, 16));
    assert_eq!(
        uncascaded.dom.list_marker_image_size(item),
        Some(ImageRasterSize {
            width: 16.0,
            height: 16.0
        })
    );
}

#[test]
fn preloads_an_absolute_svg_background_once_and_rasterizes_on_demand() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let html = br#"<!doctype html><style>div { background-image: url("https://images.test/two-color.svg"); }</style><body><div></div><div></div></body>"#;
    let uncascaded = crate::parse(&html[..], &options).expect("HTML parses");
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();

    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);

    let url = Url::parse("https://images.test/two-color.svg").unwrap();
    let intrinsic = resources
        .intrinsic_size(&url)
        .expect("preloaded SVG retains natural metadata");
    let image = resources
        .get_decoded_at_size(
            &url,
            ImageRasterSize {
                width: 4.0,
                height: 2.0,
            },
            None,
        )
        .expect("preloaded SVG rasterizes at the concrete background size");
    let requests = provider
        .requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    assert_eq!(requests.len(), 1, "duplicate background URLs fetch once");
    assert_eq!(requests[0].0, url);
    assert_eq!(requests[0].1, ResourceKind::Image);
    assert_eq!(intrinsic.width, Some(2.0));
    assert_eq!(intrinsic.height, Some(1.0));
    assert_eq!(intrinsic.aspect_ratio, Some(2.0));
    assert_eq!((image.width, image.height), (4, 2));
    assert_eq!(&image.rgba[..4], &[255, 0, 0, 255]);
    assert_eq!(&image.rgba[8..12], &[0, 255, 0, 255]);
    assert!(
        warnings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );

    // Painting at another size keeps the first raster.
    let small = ImageRasterSize {
        width: 2.0,
        height: 1.0,
    };
    let small_image = resources.get_decoded_at_size(&url, small, None).unwrap();
    assert_eq!(resources.decoded_byte_len(&url), Some(8));
    let again = resources
        .get_decoded_at_size(
            &url,
            ImageRasterSize {
                width: 4.0,
                height: 2.0,
            },
            None,
        )
        .unwrap();
    assert!(Arc::ptr_eq(&image, &again));
    assert!(Arc::ptr_eq(
        &small_image,
        &resources.get_decoded_at_size(&url, small, None).unwrap()
    ));
}

#[test]
fn data_svg_background_is_available_from_the_combined_source_without_network() {
    let resources = RenderResources::new();
    let source = resources
        .image_pixel_source_ref()
        .expect("the combined source exposes its internal cache before preload");
    let data_url = "data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='1'%20height='1'%3E%3Crect%20width='1'%20height='1'%20fill='red'/%3E%3C/svg%3E";
    let html = format!(
        "<!doctype html><style>div{{background-image:url(\"{data_url}\")}}</style><body><div></div></body>"
    );
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_bytes(), &options).expect("HTML parses");
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();

    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    let url = Url::parse(data_url).expect("data URL parses");
    let image = source
        .get_decoded_at_size(
            &url,
            ImageRasterSize {
                width: 1.0,
                height: 1.0,
            },
            None,
        )
        .expect("the combined source reads the preloaded data URL");

    assert_eq!(&image.rgba, &[255, 0, 0, 255]);
}

struct AllowAllPolicy;

impl raikiri_traits::ResourcePolicy for AllowAllPolicy {
    fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
        true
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
    fn fetch_timeout(&self, _kind: ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(10)
    }
    fn decode_timeout(&self, _kind: ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(10)
    }
    fn allowed_mime_types(&self, _kind: ResourceKind) -> Vec<String> {
        Vec::new()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

#[test]
fn resource_limits_builders_pin_defaults_and_opt_out() {
    let defaults = ResourceLimits::new();
    assert_eq!(defaults, ResourceLimits::default());
    assert!(defaults.max_resource_bytes.is_some());
    assert!(defaults.max_aggregate_resource_bytes.is_some());

    let disabled = ResourceLimits::new()
        .max_resource_bytes(None)
        .max_aggregate_resource_bytes(None);
    assert_eq!(disabled.max_resource_bytes, None);
    assert_eq!(disabled.max_aggregate_resource_bytes, None);

    let custom = ResourceLimits::new()
        .max_resource_bytes(Some(1024))
        .max_aggregate_resource_bytes(Some(4096));
    assert_eq!(custom.max_resource_bytes, Some(1024));
    assert_eq!(custom.max_aggregate_resource_bytes, Some(4096));
}

#[test]
fn render_resources_builder_chain_surfaces_in_debug() {
    let provider = SvgNetworkProvider::default();
    let policy = AllowAllPolicy;
    let resources = RenderResources::new()
        .stylesheet("p { color: red; }")
        .stylesheet("div { color: blue; }")
        .network_provider(&provider)
        .network_policy(&policy)
        .base_url(Url::parse("https://example.com/base/").unwrap())
        .render_limits(
            raikiri_traits::RenderLimitsBuilder::default()
                .max_document_pages(Some(5))
                .build(),
        )
        .resource_limits(ResourceLimits::new().max_resource_bytes(Some(1024)));
    let debug = format!("{resources:?}");
    assert!(debug.contains("extra_stylesheet_count: 2"), "{debug}");
    assert!(debug.contains("has_network_provider: true"), "{debug}");
    assert!(debug.contains("has_network_policy: true"), "{debug}");
    assert!(debug.contains("example.com"), "{debug}");
}

#[test]
fn render_resources_default_matches_new() {
    let debug_new = format!("{:?}", RenderResources::new());
    let debug_default = format!("{:?}", RenderResources::default());
    assert_eq!(debug_new, debug_default);
}

#[test]
fn render_resources_border_width_device_scale_reaches_the_parse_cascade() {
    let html = "<div id=bordered style='border-top-width:49.75px;border-top-style:solid'></div>";
    let find_border = |document: &crate::HtmlDocument| {
        let dom = document.dom();
        let element = (0..dom.node_count())
            .find(|&index| {
                dom.get_node(index).and_then(|node| node.attribute("id")) == Some("bordered")
            })
            .expect("bordered element");
        document.cascade().computed[element].border.top.width()
    };

    let fractional = crate::parse_html_with_resources(html.as_bytes(), &RenderResources::new())
        .expect("parse without output scale");
    assert_eq!(find_border(&fractional).0, 49.75);

    let snapped = crate::parse_html_with_resources(
        html.as_bytes(),
        &RenderResources::new().border_width_device_scale(Some(1.5)),
    )
    .expect("parse with 1.5x output scale");
    assert_eq!(find_border(&snapped).0, 74.0 / 1.5);
}

struct StubImageProvider;

impl raikiri_traits::ReplacedResolver for StubImageProvider {
    fn resolve(
        &self,
        _req: raikiri_traits::ResolverRequest<'_>,
    ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
        Ok(raikiri_traits::ResolvedIntrinsic::new(
            raikiri_traits::IntrinsicBox::new(2.0, 1.0),
            raikiri_traits::ResolveDisposition::Ok,
        ))
    }
}

impl raikiri_traits::ImagePixelSource for StubImageProvider {
    fn get_decoded(&self, _url: &Url) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
        None
    }
}

#[test]
fn replaced_resolver_builder_retains_resolver_only() {
    let provider = StubImageProvider;
    let resources = RenderResources::new().replaced_resolver(&provider);
    let debug = format!("{resources:?}");
    assert!(debug.contains("has_replaced_resolver: true"), "{debug}");
    assert!(debug.contains("has_image_pixel_source: false"), "{debug}");
}

#[test]
fn replaced_resource_provider_retains_both_roles() {
    let provider = StubImageProvider;
    let resources = RenderResources::new().replaced_resource_provider(&provider);
    let debug = format!("{resources:?}");
    assert!(debug.contains("has_replaced_resolver: true"), "{debug}");
    assert!(debug.contains("has_image_pixel_source: true"), "{debug}");
}

#[test]
fn image_pixel_source_builder_and_font_collection_ref() {
    let provider = StubImageProvider;
    let resources = RenderResources::new().image_pixel_source(&provider);
    let debug = format!("{resources:?}");
    assert!(debug.contains("has_image_pixel_source: true"), "{debug}");
    assert!(resources.font_collection_ref().is_none());
    let resources = resources.fonts(ahem_fonts(false));
    assert!(resources.font_collection_ref().is_some());
}

use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use raikiri_traits::{AbortController, DecodedImage};

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = image::DynamicImage::new_rgba8(width, height);
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    image
        .write_to(&mut cursor, image::ImageFormat::Png)
        .expect("PNG encodes");
    out
}

struct CountingPngProvider {
    calls: AtomicUsize,
    delay: Duration,
    bytes: Vec<u8>,
    seen_signals: Mutex<Vec<bool>>,
}

impl CountingPngProvider {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            delay: Duration::from_millis(0),
            bytes,
            seen_signals: Mutex::new(Vec::new()),
        }
    }

    fn with_delay(bytes: Vec<u8>, delay: Duration) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            delay,
            bytes,
            seen_signals: Mutex::new(Vec::new()),
        }
    }
}

impl NetworkProvider for CountingPngProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen_signals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.signal.is_some());
        if request
            .signal
            .as_ref()
            .is_some_and(|signal| signal.is_aborted())
        {
            return Err(NetworkError::Aborted);
        }
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        if request
            .signal
            .as_ref()
            .is_some_and(|signal| signal.is_aborted())
        {
            return Err(NetworkError::Aborted);
        }
        let final_url = request.url.clone();
        Ok(FetchOutcome::Body(
            FetchedResource::new(self.bytes.clone().into(), final_url)
                .content_type(Some("image/png".into())),
        ))
    }
}

struct ZeroDecodeTimeoutPolicy;

impl raikiri_traits::ResourcePolicy for ZeroDecodeTimeoutPolicy {
    fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
        true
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
        Duration::from_secs(0)
    }
    fn allowed_mime_types(&self, _kind: ResourceKind) -> Vec<String> {
        Vec::new()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

struct TinyDecodedPolicy {
    limit: u64,
}

impl raikiri_traits::ResourcePolicy for TinyDecodedPolicy {
    fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
        true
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
    fn max_decoded_bytes(&self, kind: ResourceKind) -> Option<u64> {
        if kind == ResourceKind::Image {
            Some(self.limit)
        } else {
            None
        }
    }
    fn fetch_timeout(&self, _kind: ResourceKind) -> Duration {
        Duration::from_secs(10)
    }
    fn decode_timeout(&self, _kind: ResourceKind) -> Duration {
        Duration::from_secs(10)
    }
    fn allowed_mime_types(&self, _kind: ResourceKind) -> Vec<String> {
        Vec::new()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

#[test]
fn process_budget_try_acquire_bounds_concurrency() {
    let budget = Arc::new(ProcessImageBudget::new(1024, 2));
    assert_eq!(budget.max_retained(), 1024);
    assert_eq!(budget.retained(), 0);
    let first = budget.try_acquire().expect("first permit available");
    let second = budget.try_acquire().expect("second permit available");
    assert!(
        budget.try_acquire().is_none(),
        "third blocks when both held"
    );
    drop(first);
    assert!(budget.try_acquire().is_some(), "release frees one slot");
    drop(second);
}

#[test]
fn process_budget_blocking_acquire_waits_for_release() {
    let budget = Arc::new(ProcessImageBudget::new(1024, 1));
    let held = budget.try_acquire().expect("single slot available");
    let waiting = Arc::clone(&budget);
    let done = Arc::new(AtomicUsize::new(0));
    let done_clone = Arc::clone(&done);
    let handle = std::thread::spawn(move || {
        let _permit = waiting.acquire();
        done_clone.fetch_add(1, Ordering::SeqCst);
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(done.load(Ordering::SeqCst), 0, "blocked while slot held");
    drop(held);
    handle.join().expect("waiter proceeds after release");
    assert_eq!(done.load(Ordering::SeqCst), 1);
}

#[test]
fn same_url_concurrent_fetches_share_one_provider_request() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::with_delay(bytes, Duration::from_millis(150));
    let resources = RenderResources::new().network_provider(&provider);
    let url = Url::parse("https://images.test/shared.png").unwrap();
    let barrier = Arc::new(Barrier::new(4));
    let resources_ref = &resources;
    let warning_counts = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..4 {
            let barrier = Arc::clone(&barrier);
            let url = url.clone();
            handles.push(scope.spawn(move || {
                barrier.wait();
                let warnings = Arc::new(Mutex::new(Vec::new()));
                resources_ref.fetch_background_image(url, &warnings, None);
                warnings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .len()
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().expect("fetch thread joins"))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        1,
        "concurrent same-URL renders share one provider request"
    );
    assert!(
        warning_counts.iter().all(|count| *count == 0),
        "shared success reports no warnings, got {warning_counts:?}"
    );
    assert!(
        resources
            .cached_background_image(&url_without_fragment(&url))
            .is_some(),
        "shared URL is cached once"
    );
}

/// A fresh process budget with the production limits. Tests that hold or
/// inspect decoder slots use their own budget: the process-wide one is shared
/// by every test running in parallel in this binary, so another test's decode
/// could otherwise hold a slot these tests expect to be free.
fn isolated_process_budget() -> Arc<ProcessImageBudget> {
    Arc::new(ProcessImageBudget::new(
        PROCESS_MAX_RETAINED_DECODED_BYTES,
        PROCESS_MAX_CONCURRENT_IMAGE_DECODES,
    ))
}

#[test]
fn unrelated_urls_proceed_without_global_serialization() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::new(bytes);
    let resources = RenderResources::new()
        .network_provider(&provider)
        .with_test_process_budget(isolated_process_budget());
    let held: Vec<_> = (0..3)
        .map(|_| resources.process_budget.try_acquire().expect("slot free"))
        .collect();
    let url_a = Url::parse("https://images.test/a.png").unwrap();
    let url_b = Url::parse("https://images.test/b.png").unwrap();
    let warnings_a = Arc::new(Mutex::new(Vec::new()));
    let warnings_b = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url_a.clone(), &warnings_a, None);
    resources.fetch_background_image(url_b.clone(), &warnings_b, None);
    drop(held);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert!(
        warnings_a
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    assert!(
        warnings_b
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    assert!(resources.cached_background_image(&url_a).is_some());
    assert!(resources.cached_background_image(&url_b).is_some());
}

#[test]
fn process_retained_bound_spans_independent_contexts() {
    let small = png_bytes(1, 1);
    let large = png_bytes(32, 32);
    let provider_small = CountingPngProvider::new(small);
    let provider_large = CountingPngProvider::new(large);
    let first_url = Url::parse("https://images.test/first.png").unwrap();
    let second_url = Url::parse("https://images.test/second.png").unwrap();
    // Room for the 1x1 image and not for the 32x32 one beside it.
    let room = image_cache::raster_entry_bytes(&first_url, 4) + 200;
    let shared = Arc::new(ProcessImageBudget::new(room, 4));
    let first = RenderResources::new()
        .network_provider(&provider_small)
        .with_test_process_budget(Arc::clone(&shared));
    let second = RenderResources::new()
        .network_provider(&provider_large)
        .with_test_process_budget(Arc::clone(&shared));
    let warnings = Arc::new(Mutex::new(Vec::new()));
    first.fetch_background_image(first_url.clone(), &warnings, None);
    assert!(first.cached_background_image(&first_url).is_some());
    let retained_after_first = shared.retained();
    assert!(
        retained_after_first > 0,
        "first insert retains process bytes"
    );
    let warnings_second = Arc::new(Mutex::new(Vec::new()));
    second.fetch_background_image(second_url.clone(), &warnings_second, None);
    assert!(
        second.cached_background_image(&second_url).is_none(),
        "process cap rejects the second independent context"
    );
    let denied = warnings_second
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        denied.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceLimitExceeded {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "process-wide denial surfaces as a limit warning, got {denied:?}"
    );
    assert_eq!(shared.retained(), retained_after_first);
}

#[test]
fn cache_insert_paths_cover_per_context_and_replace_branches() {
    let budget = Arc::new(ProcessImageBudget::new(1024 * 1024, 4));
    let mut cache = DecodedImageCache::new(Arc::clone(&budget));
    let url = Url::parse("https://images.test/cache.png").unwrap();
    assert_eq!(cache.prior_bytes(&url), 0);
    assert_eq!(cache.remaining_for(&url), 128 * 1024 * 1024);
    let small = Arc::new(DecodedImage::new(1, 1, vec![0, 0, 0, 0]));
    cache
        .insert_raster(
            url.clone(),
            CachedBackgroundSource::Raster(Arc::clone(&small)),
            ImageRasterSize {
                width: 1.0,
                height: 1.0,
            },
            Arc::clone(&small),
        )
        .expect("small insert fits");
    assert_eq!(cache.prior_bytes(&url), 4);
    let charged = image_cache::raster_entry_bytes(&url, 4);
    assert_eq!(budget.retained(), charged);
    let tiny = Arc::new(DecodedImage::new(1, 1, vec![1, 2, 3, 4]));
    cache
        .insert_raster(
            url.clone(),
            CachedBackgroundSource::Raster(Arc::clone(&tiny)),
            ImageRasterSize {
                width: 1.0,
                height: 1.0,
            },
            Arc::clone(&tiny),
        )
        .expect("same-size replace succeeds");
    assert_eq!(budget.retained(), charged);
    cache
        .insert_source(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::new(
                SvgDocument::parse(TWO_COLOR_SVG).expect("fixture SVG parses"),
            )),
        )
        .unwrap();
    assert_eq!(cache.prior_bytes(&url), 0);
    assert_eq!(budget.retained(), cache.decoded_bytes);
    assert!(cache.decoded_bytes > 0);
    cache
        .insert_source(
            Url::parse("https://images.test/fresh.svg").unwrap(),
            CachedBackgroundSource::Svg(Arc::new(
                SvgDocument::parse(TWO_COLOR_SVG).expect("fixture SVG parses"),
            )),
        )
        .unwrap();
    assert_eq!(budget.retained(), cache.decoded_bytes);
    assert!(cache.decoded_bytes > 0);
    let mut tight = DecodedImageCache::new(Arc::new(ProcessImageBudget::new(1024 * 1024, 4)));
    tight.max_bytes = 10;
    let big = Arc::new(DecodedImage::new(4, 4, vec![0; 64]));
    assert!(
        tight
            .insert_raster(
                url,
                CachedBackgroundSource::Raster(Arc::clone(&big)),
                ImageRasterSize {
                    width: 4.0,
                    height: 4.0,
                },
                big,
            )
            .is_err(),
        "per-context cap rejects an oversized raster"
    );
}

#[test]
fn reconfigured_clones_keep_cache_and_policy_isolation() {
    let bytes = png_bytes(1, 1);
    let provider_a = CountingPngProvider::new(bytes.clone());
    let provider_b = CountingPngProvider::new(bytes);
    let base = RenderResources::new().network_provider(&provider_a);
    let url = Url::parse("https://images.test/isolated.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    base.fetch_background_image(url.clone(), &warnings, None);
    assert_eq!(provider_a.calls.load(Ordering::SeqCst), 1);
    let reconfigured = base.clone().network_provider(&provider_b);
    let warnings_b = Arc::new(Mutex::new(Vec::new()));
    reconfigured.fetch_background_image(url.clone(), &warnings_b, None);
    assert_eq!(
        provider_b.calls.load(Ordering::SeqCst),
        1,
        "reconfigured clone does not reuse the prior cache"
    );
    assert_eq!(provider_a.calls.load(Ordering::SeqCst), 1);
    assert!(base.cached_background_image(&url).is_some());
    assert!(reconfigured.cached_background_image(&url).is_some());
    struct DenyPolicy;
    impl raikiri_traits::ResourcePolicy for DenyPolicy {
        fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
            false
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
            Vec::new()
        }
        fn max_import_depth(&self) -> u32 {
            10
        }
        fn max_svg_recursion_depth(&self) -> u32 {
            10
        }
    }
    let deny = DenyPolicy;
    let denied = base.clone().network_policy(&deny);
    let denied_url = Url::parse("https://images.test/policy.png").unwrap();
    let denied_warnings = Arc::new(Mutex::new(Vec::new()));
    denied.fetch_background_image(denied_url.clone(), &denied_warnings, None);
    assert!(denied.cached_background_image(&denied_url).is_none());
    assert!(
        denied_warnings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|warning| matches!(warning.kind, WarningKind::PolicyWarning { .. }))
    );
}

#[test]
fn decode_timeout_zero_discards_and_reports_policy_timeout() {
    let bytes = png_bytes(2, 2);
    let provider = CountingPngProvider::new(bytes);
    let policy = ZeroDecodeTimeoutPolicy;
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy)
        .with_test_process_budget(isolated_process_budget());
    let url = Url::parse("https://images.test/timeout.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            &warning.kind,
            WarningKind::PolicyWarning { violation }
                if matches!(violation.violation_type, ViolationType::Timeout)
        )),
        "zero decode timeout surfaces as a Timeout policy warning, got {seen:?}"
    );
    assert!(
        resources.process_budget.try_acquire().is_some(),
        "timed-out work releases its decoder slot"
    );
}

#[test]
fn tiny_decoded_policy_reports_decoded_too_large() {
    let bytes = png_bytes(8, 8);
    let provider = CountingPngProvider::new(bytes);
    let policy = TinyDecodedPolicy { limit: 10 };
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let url = Url::parse("https://images.test/too-large.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceLimitExceeded {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "policy decoded cap surfaces as a limit warning, got {seen:?}"
    );
}

#[test]
fn invalid_raster_bytes_report_fallback_without_timeout() {
    let provider = CountingPngProvider::new(b"not an image".to_vec());
    let resources = RenderResources::new().network_provider(&provider);
    let url = Url::parse("https://images.test/broken.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "undecodable bytes surface as a fallback, got {seen:?}"
    );
}

#[test]
fn svg_input_limit_and_parse_failure_report_warnings() {
    let oversized = vec![b'a'; 33 * 1024 * 1024];
    let provider = CountingPngProvider::new(oversized);
    let resources = RenderResources::new()
        .network_provider(&provider)
        .resource_limits(
            ResourceLimits::new()
                .max_resource_bytes(None)
                .max_aggregate_resource_bytes(None),
        );
    let big_url = Url::parse("https://images.test/big.svg").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(big_url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&big_url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceLimitExceeded {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "oversized SVG input surfaces as a limit, got {seen:?}"
    );
    let broken_provider = CountingPngProvider::new(b"not svg".to_vec());
    let broken_resources = RenderResources::new().network_provider(&broken_provider);
    let broken_url = Url::parse("https://images.test/broken.svg").unwrap();
    let broken_warnings = Arc::new(Mutex::new(Vec::new()));
    broken_resources.fetch_background_image(broken_url.clone(), &broken_warnings, None);
    assert!(
        broken_resources
            .cached_background_image(&broken_url)
            .is_none()
    );
    let broken_seen = broken_warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        broken_seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "unparsable SVG surfaces as a fallback, got {broken_seen:?}"
    );
}

#[test]
fn svg_zero_timeout_reports_timeout_after_parse() {
    let provider = SvgNetworkProvider::default();
    let policy = ZeroDecodeTimeoutPolicy;
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let url = Url::parse("https://images.test/timeout.svg").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            &warning.kind,
            WarningKind::PolicyWarning { violation }
                if matches!(violation.violation_type, ViolationType::Timeout)
        )),
        "SVG parse exceeding zero timeout reports Timeout, got {seen:?}"
    );
}

#[test]
fn aborted_signal_skips_provider_and_reports_fallback() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::new(bytes);
    let resources = RenderResources::new().network_provider(&provider);
    let controller = AbortController::new();
    controller.abort();
    let url = Url::parse("https://images.test/aborted.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, Some(&controller.signal));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "aborted fetch surfaces as a fallback, got {seen:?}"
    );
}

#[test]
fn abort_during_fetch_reports_abort_without_caching() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::with_delay(bytes, Duration::from_millis(200));
    let resources = RenderResources::new().network_provider(&provider);
    let controller = AbortController::new();
    let url = Url::parse("https://images.test/abort-mid.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            resources.fetch_background_image(url.clone(), &warnings, Some(&controller.signal));
        });
        std::thread::sleep(Duration::from_millis(50));
        controller.abort();
        handle.join().expect("aborted fetch joins");
    });
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        !seen.is_empty(),
        "mid-fetch abort still records a warning, got {seen:?}"
    );
}

#[test]
fn abort_during_decode_wait_reports_abort() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::with_delay(bytes, Duration::from_millis(50));
    let resources = RenderResources::new()
        .network_provider(&provider)
        .with_test_process_budget(isolated_process_budget());
    let held = resources.process_budget.try_acquire().expect("slot free");
    let held2 = resources.process_budget.try_acquire().expect("slot free");
    let held3 = resources.process_budget.try_acquire().expect("slot free");
    let held4 = resources.process_budget.try_acquire().expect("slot free");
    let controller = AbortController::new();
    let signal = controller.signal.clone();
    let url = Url::parse("https://images.test/abort-wait.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            resources.fetch_background_image(url.clone(), &warnings, Some(&signal));
        });
        std::thread::sleep(Duration::from_millis(20));
        controller.abort();
        drop(held);
        drop(held2);
        drop(held3);
        drop(held4);
    });
    assert!(resources.cached_background_image(&url).is_none());
}

#[test]
fn signal_is_forwarded_to_provider() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::new(bytes);
    let resources = RenderResources::new().network_provider(&provider);
    let controller = AbortController::new();
    let url = Url::parse("https://images.test/signal.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, Some(&controller.signal));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let seen = provider
        .seen_signals
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(
        seen,
        vec![true],
        "background requests carry the abort signal"
    );
    assert!(resources.cached_background_image(&url).is_some());
}

#[test]
fn svg_raster_timeout_returns_none_without_caching_raster() {
    let provider = SvgNetworkProvider::default();
    let policy = ZeroDecodeTimeoutPolicy;
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let url = Url::parse("https://images.test/raster-timeout.svg").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let html = br#"<!doctype html><style>div { background-image: url("https://images.test/raster-timeout.svg"); }</style><body><div></div></body>"#;
    let uncascaded = crate::parse(&html[..], &options).expect("HTML parses");
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    assert!(resources.cached_background_image(&url).is_none());
    let direct_provider = SvgNetworkProvider::default();
    let direct = RenderResources::new().network_provider(&direct_provider);
    let direct_warnings = Arc::new(Mutex::new(Vec::new()));
    let mut direct_preloads = crate::resources::ImagePreloads::default();
    direct.preload_background_images(&cascade, &direct_warnings, &mut direct_preloads, None);
    let raster = direct.get_decoded_at_size(
        &url,
        ImageRasterSize {
            width: 4.0,
            height: 2.0,
        },
        None,
    );
    assert!(raster.is_some(), "without a zero timeout SVG rasterizes");
    let timed = resources.get_decoded_at_size(
        &url,
        ImageRasterSize {
            width: 4.0,
            height: 2.0,
        },
        None,
    );
    assert!(
        timed.is_none(),
        "zero decode timeout refuses the paint-time raster"
    );
}

#[test]
fn preload_abort_breaks_without_provider_calls() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::new(bytes);
    let resources = RenderResources::new().network_provider(&provider);
    let options = crate::types::ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let html = br#"<!doctype html><style>div { background-image: url("https://images.test/preload-abort.png"); }</style><body><div></div></body>"#;
    let uncascaded = crate::parse(&html[..], &options).expect("HTML parses");
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let controller = AbortController::new();
    controller.abort();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(
        &cascade,
        &warnings,
        &mut preloads,
        Some(&controller.signal),
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn missing_provider_reports_network_fallback() {
    let resources = RenderResources::new();
    let url = Url::parse("https://images.test/no-provider.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter()
            .any(|warning| matches!(warning.kind, WarningKind::NetworkFallback { .. })),
        "missing provider surfaces as NetworkFallback, got {seen:?}"
    );
}

#[test]
fn fetch_policy_denial_replicates_to_waiters() {
    struct DenyFetchPolicy;
    impl raikiri_traits::ResourcePolicy for DenyFetchPolicy {
        fn is_scheme_allowed(&self, _scheme: &str, _kind: ResourceKind) -> bool {
            true
        }
        fn is_host_allowed(&self, _host: &str, _kind: ResourceKind) -> bool {
            true
        }
        fn allow_redirect(&self, _from: &Url, _to: &Url, _hop: u32) -> bool {
            false
        }
        fn max_redirect_hops(&self, _kind: ResourceKind) -> u32 {
            0
        }
        fn max_fetch_bytes(&self, _kind: ResourceKind) -> Option<u64> {
            Some(1)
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
            Vec::new()
        }
        fn max_import_depth(&self) -> u32 {
            10
        }
        fn max_svg_recursion_depth(&self) -> u32 {
            10
        }
    }
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::with_delay(bytes, Duration::from_millis(100));
    let policy = DenyFetchPolicy;
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let url = Url::parse("https://images.test/denied.png").unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let resources_ref = &resources;
    let all = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let barrier = Arc::clone(&barrier);
            let url = url.clone();
            handles.push(scope.spawn(move || {
                barrier.wait();
                let warnings = Arc::new(Mutex::new(Vec::new()));
                resources_ref.fetch_background_image(url, &warnings, None);
                warnings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone()
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().expect("denied fetch joins"))
            .collect::<Vec<_>>()
    });
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    for warnings in &all {
        assert!(
            warnings.iter().any(|warning| matches!(
                warning.kind,
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    ..
                }
            )),
            "both owner and waiter report the limit, got {warnings:?}"
        );
    }
}

struct FailingProvider;

impl NetworkProvider for FailingProvider {
    fn fetch_one_hop(&self, _request: Request) -> Result<FetchOutcome, NetworkError> {
        Err(NetworkError::Other("boom".to_owned()))
    }
}

#[test]
fn failing_provider_reports_network_fallback() {
    let provider = FailingProvider;
    let resources = RenderResources::new().network_provider(&provider);
    let url = Url::parse("https://images.test/failing.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter()
            .any(|warning| matches!(warning.kind, WarningKind::NetworkFallback { .. })),
        "failing provider surfaces as NetworkFallback, got {seen:?}"
    );
}

#[test]
fn sequential_second_fetch_hits_fast_path_without_provider_call() {
    let bytes = png_bytes(1, 1);
    let provider = CountingPngProvider::new(bytes);
    let resources = RenderResources::new().network_provider(&provider);
    let url = Url::parse("https://images.test/sequential.png").unwrap();
    let first_warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &first_warnings, None);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let second_warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &second_warnings, None);
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        1,
        "cached second fetch issues no provider request"
    );
    assert!(
        second_warnings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
}

#[test]
fn data_abort_before_decode_reports_fallback() {
    let resources = RenderResources::new();
    let controller = AbortController::new();
    controller.abort();
    let data_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let url = Url::parse(data_url).expect("data URL parses");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, Some(&controller.signal));
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            warning.kind,
            WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                ..
            }
        )),
        "aborted data decode surfaces as a fallback, got {seen:?}"
    );
}

#[test]
fn cache_smaller_replace_releases_process_bytes() {
    let budget = Arc::new(ProcessImageBudget::new(1024 * 1024, 4));
    let mut cache = DecodedImageCache::new(Arc::clone(&budget));
    let url = Url::parse("https://images.test/shrink.png").unwrap();
    let big = Arc::new(DecodedImage::new(4, 4, vec![0; 64]));
    cache
        .insert_raster(
            url.clone(),
            CachedBackgroundSource::Raster(Arc::clone(&big)),
            ImageRasterSize {
                width: 4.0,
                height: 4.0,
            },
            Arc::clone(&big),
        )
        .expect("big insert fits");
    assert_eq!(budget.retained(), image_cache::raster_entry_bytes(&url, 64));
    let small = Arc::new(DecodedImage::new(1, 1, vec![0; 4]));
    cache
        .insert_raster(
            url.clone(),
            CachedBackgroundSource::Raster(Arc::clone(&small)),
            ImageRasterSize {
                width: 1.0,
                height: 1.0,
            },
            small,
        )
        .expect("smaller replace fits");
    assert_eq!(budget.retained(), image_cache::raster_entry_bytes(&url, 4));
    assert_eq!(cache.prior_bytes(&url), 4);
}

#[test]
fn concurrent_inserts_bound_process_retained_at_insert() {
    // Room for one 4x4 image and not for two.
    let cap = image_cache::raster_entry_bytes(
        &Url::parse("https://images.test/concurrent-a.png").unwrap(),
        64,
    ) + 32;
    let shared = Arc::new(ProcessImageBudget::new(cap, 4));
    let first_bytes = png_bytes(4, 4);
    let second_bytes = png_bytes(4, 4);
    let first_provider = CountingPngProvider::with_delay(first_bytes, Duration::from_millis(80));
    let second_provider = CountingPngProvider::with_delay(second_bytes, Duration::from_millis(80));
    let first = RenderResources::new()
        .network_provider(&first_provider)
        .with_test_process_budget(Arc::clone(&shared));
    let second = RenderResources::new()
        .network_provider(&second_provider)
        .with_test_process_budget(Arc::clone(&shared));
    let first_url = Url::parse("https://images.test/concurrent-a.png").unwrap();
    let second_url = Url::parse("https://images.test/concurrent-b.png").unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let first_ref = &first;
    let second_ref = &second;
    std::thread::scope(|scope| {
        let barrier_a = Arc::clone(&barrier);
        let handle_a = scope.spawn(move || {
            barrier_a.wait();
            let warnings = Arc::new(Mutex::new(Vec::new()));
            first_ref.fetch_background_image(first_url, &warnings, None);
            warnings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        });
        let barrier_b = Arc::clone(&barrier);
        let handle_b = scope.spawn(move || {
            barrier_b.wait();
            let warnings = Arc::new(Mutex::new(Vec::new()));
            second_ref.fetch_background_image(second_url, &warnings, None);
            warnings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        });
        let first_warnings = handle_a.join().expect("first concurrent joins");
        let second_warnings = handle_b.join().expect("second concurrent joins");
        let total_cached = usize::from(
            first
                .cached_background_image(
                    &Url::parse("https://images.test/concurrent-a.png").unwrap(),
                )
                .is_some(),
        ) + usize::from(
            second
                .cached_background_image(
                    &Url::parse("https://images.test/concurrent-b.png").unwrap(),
                )
                .is_some(),
        );
        assert!(
            total_cached >= 1,
            "at least one concurrent insert retains, got {total_cached}"
        );
        let _ = (first_warnings, second_warnings);
    });
    assert!(
        shared.retained() <= cap,
        "process retained never exceeds the cap, got {}",
        shared.retained()
    );
}

#[test]
fn invalid_bytes_with_zero_timeout_reports_timeout() {
    let provider = CountingPngProvider::new(b"not an image".to_vec());
    let policy = ZeroDecodeTimeoutPolicy;
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let url = Url::parse("https://images.test/timeout-decode.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        seen.iter().any(|warning| matches!(
            &warning.kind,
            WarningKind::PolicyWarning { violation }
                if matches!(violation.violation_type, ViolationType::Timeout)
        )),
        "decode failure under zero timeout reports Timeout, got {seen:?}"
    );
}

#[test]
fn svg_raster_zero_timeout_via_direct_cache_returns_none() {
    let policy = ZeroDecodeTimeoutPolicy;
    let resources = RenderResources::new().network_policy(&policy);
    let url = Url::parse("https://images.test/direct-timeout.svg").unwrap();
    resources
        .cache_image_source(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::new(
                SvgDocument::parse(TWO_COLOR_SVG).expect("fixture SVG parses"),
            )),
        )
        .unwrap();
    let raster = resources.get_decoded_at_size(
        &url,
        ImageRasterSize {
            width: 4.0,
            height: 2.0,
        },
        None,
    );
    assert!(
        raster.is_none(),
        "zero timeout refuses the paint-time SVG raster"
    );
    let allow = AllowAllPolicy;
    let allowed = RenderResources::new().network_policy(&allow);
    allowed
        .cache_image_source(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::new(
                SvgDocument::parse(TWO_COLOR_SVG).expect("fixture SVG parses"),
            )),
        )
        .unwrap();
    let ok = allowed.get_decoded_at_size(
        &url,
        ImageRasterSize {
            width: 4.0,
            height: 2.0,
        },
        None,
    );
    assert!(ok.is_some(), "without a zero timeout SVG rasterizes");
}

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));

fn ahem_fonts(system_fonts: bool) -> crate::RenderFonts {
    crate::FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .system_fonts(system_fonts)
        .build()
        .expect("fonts")
}

#[test]
fn the_default_resources_use_the_system_layer_for_the_inline_engine() {
    let resources = RenderResources::new();
    let layer = resources.inline_engine_fonts();
    assert_eq!(
        layer.layer_handle().id(),
        raikiri_dom::system_font_collection().layer_handle().id()
    );
}

#[test]
fn a_font_set_is_the_layer_of_the_inline_engine() {
    let fonts = ahem_fonts(false);
    let expected = fonts.collection().layer_handle().id();
    let resources = RenderResources::new().fonts(fonts);
    assert_eq!(
        resources.inline_engine_fonts().layer_handle().id(),
        expected
    );
    assert_eq!(
        resources
            .font_collection_ref()
            .map(|layer| layer.layer_handle().id()),
        Some(expected)
    );
}

#[test]
fn border_images_of_elements_and_pseudo_elements_are_preloaded() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>
        div { border-image:url(https://images.test/element.svg) 1 }
        div::before { content:''; border-image-source:url(https://images.test/before.svg) }
        </style><div></div>"#;
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_slice(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["element.svg", "before.svg"].map(|name| (
            Url::parse(&format!("https://images.test/{name}")).unwrap(),
            ResourceKind::Image
        ))
    );
}

#[test]
fn mask_images_are_preloaded_but_not_mask_element_references() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>
        div { mask-image:url(https://images.test/mask.svg) }
        p { mask-image:url(#mask) }
        section { visibility:hidden; background-image:url(https://images.test/hidden.svg);
            mask-image:url(https://images.test/hidden-mask.svg) }
        </style><div></div><p></p><section><span style="visibility:visible">shown</span></section>"#;
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_slice(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    // A hidden box paints no background, but its mask still applies to its
    // visible descendants.
    assert_eq!(
        *provider.requests.lock().unwrap(),
        ["mask.svg", "hidden-mask.svg"].map(|name| (
            Url::parse(&format!("https://images.test/{name}")).unwrap(),
            ResourceKind::Image
        ))
    );
}

#[test]
fn images_of_pseudo_elements_without_a_box_are_not_preloaded() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>
        p::before { content:none; background-image:url(https://images.test/none.svg) }
        p::after { content:normal; border-image:url(https://images.test/normal.svg) 1 }
        p::marker { background-image:url(https://images.test/marker.svg) }
        li::before { content:''; background-image:url(https://images.test/empty.svg) }
        li::marker { background-image:url(https://images.test/item.svg) }
        </style><p></p><ul><li></li></ul>"#;
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_slice(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_images(&cascade, &warnings, &mut preloads, None);
    let mut requested: Vec<_> = provider
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(url, _)| url.path().to_owned())
        .collect();
    requested.sort();
    assert_eq!(requested, ["/empty.svg", "/item.svg"]);
    assert_eq!(preloads.attempts(), 2);
}

#[test]
fn cache_keeps_svg_rasters_of_several_sizes_within_the_budget() {
    let budget = Arc::new(ProcessImageBudget::new(1024 * 1024, 4));
    let mut cache = DecodedImageCache::new(Arc::clone(&budget));
    let url = Url::parse("https://images.test/icon.svg").unwrap();
    let document = Arc::new(SvgDocument::parse(TWO_COLOR_SVG).expect("fixture SVG parses"));
    cache
        .insert_source(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::clone(&document)),
        )
        .unwrap();
    let source_bytes = cache.decoded_bytes;
    let raster = |side: u32| {
        (
            ImageRasterSize {
                width: side as f32,
                height: side as f32,
            },
            Arc::new(DecodedImage::new(
                side,
                side,
                vec![0; (side * side * 4) as usize],
            )),
        )
    };
    let insert = |cache: &mut DecodedImageCache, side: u32| {
        let (size, image) = raster(side);
        cache.insert_raster(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::clone(&document)),
            size,
            image,
        )
    };
    insert(&mut cache, 1).unwrap();
    insert(&mut cache, 2).unwrap();
    let entry = cache.entries[&url].clone();
    assert!(entry.raster(raster(1).0).is_some());
    assert!(entry.raster(raster(2).0).is_some());
    assert_eq!(budget.retained(), source_bytes + 4 + 16);

    // Past the size limit the oldest raster goes.
    for side in 3..=5 {
        insert(&mut cache, side).unwrap();
    }
    let entry = cache.entries[&url].clone();
    assert!(entry.raster(raster(1).0).is_none());
    assert_eq!(cache.prior_bytes(&url), (4 + 9 + 16 + 25) * 4);
    assert_eq!(budget.retained(), source_bytes + (4 + 9 + 16 + 25) * 4);

    // A raster that only fits without the older ones evicts them.
    cache.max_bytes = source_bytes + 29 * 29 * 4 + 10;
    insert(&mut cache, 29).unwrap();
    let entry = cache.entries[&url].clone();
    assert_eq!(entry.rasters.len(), 1);
    assert_eq!(budget.retained(), source_bytes + 29 * 29 * 4);
    assert!(insert(&mut cache, 31).is_err());
    assert!(cache.entries[&url].raster(raster(29).0).is_some());
}

#[test]
fn cache_evicts_svg_rasters_for_the_process_budget() {
    let source = Arc::new(SvgDocument::parse(TWO_COLOR_SVG).unwrap()).into_source_only();
    let source_url = Url::parse("https://images.test/process.svg").unwrap();
    let mut probe = DecodedImageCache::new(Arc::new(ProcessImageBudget::new(u64::MAX, 4)));
    probe
        .insert_source(source_url, CachedBackgroundSource::Svg(Arc::clone(&source)))
        .unwrap();
    let source_bytes = probe.decoded_bytes;
    let budget = Arc::new(ProcessImageBudget::new(source_bytes + 100, 4));
    let mut cache = DecodedImageCache::new(Arc::clone(&budget));
    let url = Url::parse("https://images.test/process.svg").unwrap();
    let document = source;
    let insert = |cache: &mut DecodedImageCache, side: u32| {
        cache.insert_raster(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::clone(&document)),
            ImageRasterSize {
                width: side as f32,
                height: side as f32,
            },
            Arc::new(DecodedImage::new(
                side,
                side,
                vec![0; (side * side * 4) as usize],
            )),
        )
    };
    insert(&mut cache, 3).unwrap();
    insert(&mut cache, 4).unwrap();
    assert_eq!(budget.retained(), source_bytes + 36 + 64);
    // 4x4 alone fits the process budget once the 3x3 raster goes.
    insert(&mut cache, 4).unwrap();
    insert(&mut cache, 2).unwrap();
    assert_eq!(budget.retained(), source_bytes + 64 + 16);
    insert(&mut cache, 5).unwrap();
    assert_eq!(cache.entries[&url].rasters.len(), 1);
    assert_eq!(budget.retained(), source_bytes + 100);
    // Too large even alone: the process budget is reported, nothing changes.
    assert_eq!(insert(&mut cache, 6), Err((100, 144)));
    assert_eq!(budget.retained(), source_bytes + 100);
    // Replacing the only raster with a smaller one releases the difference.
    let small = |cache: &mut DecodedImageCache| {
        let image = Arc::new(DecodedImage::new(1, 1, vec![0; 4]));
        cache.insert_raster(
            url.clone(),
            CachedBackgroundSource::Svg(Arc::clone(&document)),
            ImageRasterSize {
                width: 5.0,
                height: 5.0,
            },
            image,
        )
    };
    small(&mut cache).unwrap();
    assert_eq!(budget.retained(), source_bytes + 4);
}

/// Policy that denies one host and one scheme for images and restricts the
/// MIME types of every response.
struct ScopedPolicy {
    denied_host: &'static str,
    denied_scheme: &'static str,
    mime_types: Vec<String>,
}

impl ScopedPolicy {
    fn new() -> Self {
        Self {
            denied_host: "denied.test",
            denied_scheme: "data",
            mime_types: Vec::new(),
        }
    }
}

impl raikiri_traits::ResourcePolicy for ScopedPolicy {
    fn is_scheme_allowed(&self, scheme: &str, _kind: ResourceKind) -> bool {
        scheme != self.denied_scheme
    }
    fn is_host_allowed(&self, host: &str, _kind: ResourceKind) -> bool {
        host != self.denied_host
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
        self.mime_types.clone()
    }
    fn max_import_depth(&self) -> u32 {
        10
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        10
    }
}

fn warnings_of(warnings: &SharedRenderWarnings) -> Vec<RenderWarning> {
    warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

#[test]
fn background_urls_denied_by_policy_warn_without_fetching() {
    let provider = CountingPngProvider::new(png_bytes(1, 1));
    let policy = ScopedPolicy::new();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let mut preloads = crate::resources::ImagePreloads::default();
    resources.preload_background_urls(
        [
            "relative.png",
            "mailto:someone@example.test",
            "https://user:pw@denied.test/a.png?token=secret",
            "data:image/png;base64,AAAA",
        ],
        None,
        &warnings,
        &mut preloads,
        None,
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    let seen = warnings_of(&warnings);
    let violations: Vec<_> = seen
        .iter()
        .map(|warning| match &warning.kind {
            WarningKind::PolicyWarning { violation } => (
                violation.url.as_str(),
                matches!(violation.violation_type, ViolationType::SchemeNotAllowed),
            ),
            other => panic!("expected a policy warning, got {other:?}"),
        })
        .collect();
    assert_eq!(
        violations,
        vec![
            ("https://denied.test/a.png", false),
            ("data:image/png;base64,AAAA", true),
        ]
    );
}

#[test]
fn inline_background_images_denied_by_policy_warn_once() {
    let policy = ScopedPolicy::new();
    let resources = RenderResources::new().network_policy(&policy);
    let url = Url::parse("data:image/png;base64,AAAA").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings_of(&warnings);
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert!(matches!(
        &seen[0].kind,
        WarningKind::PolicyWarning { violation }
            if matches!(violation.violation_type, ViolationType::SchemeNotAllowed)
    ));
}

#[test]
fn cached_raster_backgrounds_answer_the_pixel_source_queries() {
    let provider = CountingPngProvider::new(png_bytes(4, 2));
    let resources = RenderResources::new().network_provider(&provider);
    let url = Url::parse("https://images.test/wide.png").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(warnings_of(&warnings).is_empty());

    let with_fragment = Url::parse("https://images.test/wide.png#part").unwrap();
    let decoded = resources
        .get_decoded(&with_fragment)
        .expect("cached raster");
    assert_eq!((decoded.width, decoded.height), (4, 2));
    assert_eq!(
        resources.intrinsic_size(&url),
        Some(ImageIntrinsicSize::new(Some(4.0), Some(2.0), Some(2.0)))
    );
    assert_eq!(resources.decoded_byte_len(&url), Some(4 * 2 * 4));
    let size = ImageRasterSize {
        width: 8.0,
        height: 4.0,
    };
    assert!(resources.get_decoded_at_size(&url, size, None).is_some());
    assert!(
        resources
            .get_decoded_at_size(&url, size, Some(32))
            .is_some()
    );
    assert!(
        resources
            .get_decoded_at_size(&url, size, Some(31))
            .is_none()
    );
}

#[test]
fn pixel_source_queries_for_denied_urls_answer_nothing() {
    let policy = ScopedPolicy::new();
    let resources = RenderResources::new().network_policy(&policy);
    let url = Url::parse("https://denied.test/a.png").unwrap();
    assert!(resources.get_decoded(&url).is_none());
    assert!(resources.intrinsic_size(&url).is_none());
    assert!(resources.decoded_byte_len(&url).is_none());
    let size = ImageRasterSize {
        width: 1.0,
        height: 1.0,
    };
    assert!(resources.get_decoded_at_size(&url, size, None).is_none());
}

#[test]
fn default_background_raster_size_fills_missing_dimensions() {
    use super::decode::default_background_raster_size;

    let size = |width: Option<f32>, height: Option<f32>, aspect_ratio: Option<f32>| {
        let size =
            default_background_raster_size(ImageIntrinsicSize::new(width, height, aspect_ratio));
        (size.width, size.height)
    };
    assert_eq!(size(Some(10.0), Some(20.0), Some(4.0)), (10.0, 20.0));
    assert_eq!(size(Some(10.0), None, Some(2.0)), (10.0, 5.0));
    assert_eq!(size(None, Some(10.0), Some(2.0)), (20.0, 10.0));
    // A ratio alone fits the 300x150 default box.
    assert_eq!(size(None, None, Some(4.0)), (300.0, 75.0));
    assert_eq!(size(None, None, Some(1.0)), (150.0, 150.0));
    // Without a usable ratio, the missing dimension takes its default.
    assert_eq!(size(Some(10.0), None, Some(0.0)), (10.0, 150.0));
    assert_eq!(size(None, Some(10.0), None), (300.0, 10.0));
    assert_eq!(size(None, None, None), (300.0, 150.0));
}

#[test]
fn image_warning_helpers_redact_urls() {
    use super::decode::{push_image_fallback_warning, push_image_limit_warning};

    let warnings = Arc::new(Mutex::new(Vec::new()));
    push_image_limit_warning(&warnings, 4, 8, "too large");
    let url = Url::parse("https://user:pw@images.test/a.png?token=secret#frag").unwrap();
    push_image_fallback_warning(&warnings, &url, "skipped");
    let seen = warnings_of(&warnings);
    assert!(matches!(
        seen[0].kind,
        WarningKind::ResourceLimitExceeded {
            kind: ResourceKind::Image,
            limit: 4,
            actual: 8,
        }
    ));
    assert_eq!(seen[0].details, "too large");
    assert!(matches!(
        &seen[1].kind,
        WarningKind::ResourceFallback {
            kind: ResourceKind::Image,
            url: Some(url),
        } if url.as_str() == "https://images.test/a.png"
    ));
    assert_eq!(seen[1].details, "skipped");
}

/// Provider answering every request with fixed CSS and `content_type`.
struct TypedProvider {
    content_type: Option<&'static str>,
}

impl NetworkProvider for TypedProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        Ok(FetchOutcome::Body(
            FetchedResource::new(bytes::Bytes::from_static(b"p {}"), request.url)
                .content_type(self.content_type.map(str::to_owned)),
        ))
    }
}

fn adapter_fetch(
    content_type: Option<&'static str>,
) -> Result<raikiri_traits::FetchedResource, NetworkError> {
    let provider = TypedProvider { content_type };
    let mut policy = ScopedPolicy::new();
    policy.mime_types = vec!["text/css".to_owned()];
    let resources = RenderResources::new()
        .network_provider(&provider)
        .network_policy(&policy);
    let adapter = resources.network_adapter().expect("provider configured");
    let url = Url::parse("https://styles.test/a.css").unwrap();
    adapter.fetch(crate::fetch::get_request(
        url,
        ResourceKind::ExternalStylesheet,
        None,
    ))
}

#[test]
fn the_network_adapter_enforces_the_policy_mime_types() {
    let fetched = adapter_fetch(Some("Text/CSS; charset=utf-8")).expect("allowed MIME type");
    assert_eq!(&fetched.bytes[..], b"p {}");
    for (content_type, mime) in [(None, "<missing>"), (Some("text/plain"), "text/plain")] {
        let Err(NetworkError::PolicyViolation(violation)) = adapter_fetch(content_type) else {
            panic!("{content_type:?} must be denied");
        };
        assert!(
            matches!(&violation.violation_type, ViolationType::MimeNotAllowed { mime: denied } if denied == mime),
            "got {:?}",
            violation.violation_type
        );
    }
}

#[test]
fn font_loader_failures_warn_and_successes_are_reused() {
    use raikiri_dom::FontFaceLoader;

    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader = NetworkFontFaceLoader::new(None, None, Arc::clone(&warnings));
    assert!(loader.load("relative.woff2").is_none());
    assert!(loader.load("relative.woff2").is_none());
    assert!(
        loader
            .load("https://fonts.test/a.woff2?key=secret")
            .is_none()
    );
    let seen = warnings_of(&warnings);
    // One warning for each source, however often it is read.
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(matches!(
        seen[0].kind,
        WarningKind::ResourceFallback {
            kind: ResourceKind::Font,
            url: None,
        }
    ));
    assert!(matches!(
        &seen[1].kind,
        WarningKind::ResourceFallback {
            kind: ResourceKind::Font,
            url: Some(url),
        } if url.as_str() == "https://fonts.test/a.woff2"
    ));

    let failing = FailingProvider;
    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader = NetworkFontFaceLoader::new(Some(&failing), None, Arc::clone(&warnings));
    assert!(loader.load("https://fonts.test/b.woff2").is_none());
    assert!(matches!(
        &warnings_of(&warnings)[0].kind,
        WarningKind::NetworkFallback { url } if url.as_str() == "https://fonts.test/b.woff2"
    ));

    let provider = CountingPngProvider::new(b"font".to_vec());
    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader = NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings));
    let url = "https://fonts.test/c.woff2";
    assert_eq!(loader.load(url).as_deref(), Some(&b"font"[..]));
    assert_eq!(loader.load(url).as_deref(), Some(&b"font"[..]));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert!(warnings_of(&warnings).is_empty());
}

#[test]
fn font_loaders_sharing_sources_fetch_once_and_each_warn_once() {
    use raikiri_dom::FontFaceLoader;

    /// Fails every request, counting them.
    #[derive(Default)]
    struct CountingFailures(AtomicUsize);
    impl NetworkProvider for CountingFailures {
        fn fetch_one_hop(&self, _request: Request) -> Result<FetchOutcome, NetworkError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(NetworkError::Other("unreachable".to_owned()))
        }
    }

    let failing = CountingFailures::default();
    let sources = crate::resources::SharedFetches::default();
    let url = "https://fonts.test/d.woff2";
    for _ in 0..3 {
        let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
        let loader = NetworkFontFaceLoader::new(Some(&failing), None, Arc::clone(&warnings))
            .sharing(&sources);
        assert!(loader.load(url).is_none());
        assert!(loader.load(url).is_none());
        let seen = warnings_of(&warnings);
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(matches!(
            &seen[0].kind,
            WarningKind::NetworkFallback { url: warned } if warned.as_str() == url
        ));
    }
    assert_eq!(failing.0.load(Ordering::SeqCst), 1);
}

#[test]
fn font_sources_past_the_request_limit_are_not_fetched() {
    use raikiri_dom::FontFaceLoader;

    let provider = CountingPngProvider::new(b"font".to_vec());
    let sources = crate::resources::SharedFetches::default();
    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader =
        NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings)).sharing(&sources);
    let url = |index: usize| format!("https://fonts.test/{index}.woff2");
    for index in 0..super::network::MAX_FONT_SOURCE_FETCHES {
        assert!(loader.load(&url(index)).is_some());
    }
    assert!(loader.load(&url(10_000)).is_none());
    assert!(loader.load(&url(10_001)).is_none());
    // A source fetched before the limit is still served.
    assert!(loader.load(&url(0)).is_some());
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        super::network::MAX_FONT_SOURCE_FETCHES
    );
    let seen = warnings_of(&warnings);
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(matches!(
        seen[0].kind,
        WarningKind::ResourceLimitExceeded {
            kind: ResourceKind::Font,
            limit: 256,
            actual: 257,
        }
    ));

    // The limit holds across loaders sharing the sources.
    let next =
        NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings)).sharing(&sources);
    assert!(next.load(&url(10_002)).is_none());
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        super::network::MAX_FONT_SOURCE_FETCHES
    );
}

#[test]
fn an_aborted_render_fetches_no_font_source_and_keeps_no_outcome() {
    use raikiri_dom::FontFaceLoader;

    /// Records whether each request carried an abort signal.
    #[derive(Default)]
    struct SignalRecorder(Mutex<Vec<bool>>);
    impl NetworkProvider for SignalRecorder {
        fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
            self.0.lock().unwrap().push(request.signal.is_some());
            Err(NetworkError::Other("unreachable".to_owned()))
        }
    }

    let provider = SignalRecorder::default();
    let sources = crate::resources::SharedFetches::default();
    let controller = raikiri_traits::AbortController::new();
    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader = NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings))
        .sharing(&sources)
        .abort_signal(Some(&controller.signal));
    assert!(loader.load("https://fonts.test/a.woff2").is_none());
    // The request carries the render's signal, so the provider can stop it.
    assert_eq!(*provider.0.lock().unwrap(), [true]);

    controller.abort();
    assert!(loader.load("https://fonts.test/b.woff2").is_none());
    assert_eq!(provider.0.lock().unwrap().len(), 1);

    // The source skipped by the abort is fetched by a later render.
    let later =
        NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings)).sharing(&sources);
    assert!(later.load("https://fonts.test/b.woff2").is_none());
    assert_eq!(*provider.0.lock().unwrap(), [true, false]);
}

#[test]
fn a_font_fetch_aborted_in_flight_is_not_kept() {
    use raikiri_dom::FontFaceLoader;

    /// Aborts the render while the first request is in flight; serves the
    /// font afterwards.
    struct AbortingOnce {
        controller: raikiri_traits::AbortController,
        calls: AtomicUsize,
    }
    impl NetworkProvider for AbortingOnce {
        fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                self.controller.abort();
                return Err(NetworkError::Aborted);
            }
            Ok(FetchOutcome::Body(FetchedResource::new(
                b"font".as_slice().into(),
                request.url,
            )))
        }
    }

    let provider = AbortingOnce {
        controller: raikiri_traits::AbortController::new(),
        calls: AtomicUsize::new(0),
    };
    let sources = crate::resources::SharedFetches::default();
    let warnings: SharedRenderWarnings = Arc::new(Mutex::new(Vec::new()));
    let loader = NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings))
        .sharing(&sources)
        .abort_signal(Some(&provider.controller.signal));
    let url = "https://fonts.test/a.woff2";
    assert!(loader.load(url).is_none());
    assert!(warnings_of(&warnings).is_empty());

    let later =
        NetworkFontFaceLoader::new(Some(&provider), None, Arc::clone(&warnings)).sharing(&sources);
    assert_eq!(later.load(url).as_deref(), Some(&b"font"[..]));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn malformed_inline_background_images_report_a_fallback() {
    let resources = RenderResources::new();
    let url = Url::parse("data:image/png;base64").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    let seen = warnings_of(&warnings);
    assert_eq!(
        seen[0].details,
        "inline CSS background image data URL was malformed"
    );
}

/// Fetch the inline background image `raw` and return the warnings it
/// raised; the image must not have been cached.
fn fetch_inline_background(resources: &RenderResources<'_>, raw: &str) -> Vec<RenderWarning> {
    let url = Url::parse(raw).unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.fetch_background_image(url.clone(), &warnings, None);
    assert!(resources.cached_background_image(&url).is_none());
    warnings_of(&warnings)
}

#[test]
fn inline_background_images_whose_comma_is_in_the_fragment_report_an_invalid_url() {
    let seen = fetch_inline_background(&RenderResources::new(), "data:image/png;base64#,AAAA");
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(
        seen[0].details,
        "inline CSS background image data URL was invalid"
    );
}

#[test]
fn inline_background_images_with_a_bad_base64_payload_report_a_fallback() {
    let seen = fetch_inline_background(&RenderResources::new(), "data:image/png;base64,*");
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(
        seen[0].details,
        "inline CSS background image data URL payload was invalid"
    );
}

#[test]
fn inline_background_images_over_the_response_limit_are_skipped() {
    let resources =
        RenderResources::new().resource_limits(ResourceLimits::new().max_resource_bytes(Some(2)));
    let seen = fetch_inline_background(&resources, "data:image/png;base64,AAAA");
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert!(matches!(
        seen[0].kind,
        WarningKind::ResourceLimitExceeded {
            kind: ResourceKind::Image,
            limit: 2,
            actual: 3,
        }
    ));
    assert_eq!(
        seen[0].details,
        "inline CSS background image exceeded its response byte limit"
    );
}

#[test]
fn inline_background_images_with_a_mime_type_the_policy_denies_are_skipped() {
    let policy = ScopedPolicy {
        denied_scheme: "none",
        mime_types: vec!["image/svg+xml".to_owned()],
        ..ScopedPolicy::new()
    };
    let resources = RenderResources::new().network_policy(&policy);
    let seen = fetch_inline_background(&resources, "data:image/png;base64,AAAA");
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert!(matches!(
        &seen[0].kind,
        WarningKind::PolicyWarning { violation }
            if matches!(
                &violation.violation_type,
                ViolationType::MimeNotAllowed { mime } if mime == "image/png"
            )
    ));
    assert_eq!(
        seen[0].details,
        "CSS background image MIME type was denied by the resource policy"
    );
}

#[test]
fn inline_background_images_over_the_aggregate_budget_are_skipped() {
    let resources = RenderResources::new()
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(5)));
    // Each payload is three bytes; the first fits the budget (and then fails
    // to decode), the second would bring the total to six.
    let first = fetch_inline_background(&resources, "data:image/png;base64,AAAA");
    assert_eq!(first.len(), 1, "got {first:?}");
    assert_eq!(
        first[0].details,
        "CSS background image could not be decoded; the image was skipped"
    );
    let second = fetch_inline_background(&resources, "data:image/png;base64,AAAB");
    assert_eq!(second.len(), 1, "got {second:?}");
    assert!(matches!(
        second[0].kind,
        WarningKind::ResourceLimitExceeded {
            kind: ResourceKind::Image,
            limit: 5,
            actual: 6,
        }
    ));
    assert_eq!(
        second[0].details,
        "aggregate image responses exceeded their byte limit"
    );
}

#[test]
fn background_raster_decodes_a_png_whose_chunk_crc_is_wrong() {
    let mut corrupt = png_bytes(3, 2);
    let idat = corrupt
        .windows(4)
        .position(|window| window == b"IDAT")
        .expect("PNG has an IDAT chunk");
    let length = u32::from_be_bytes(corrupt[idat - 4..idat].try_into().unwrap()) as usize;
    corrupt[idat + 4 + length] ^= 0xFF;
    let decoded = decode_background_raster(&corrupt, 1024).expect("decodes like a browser");
    assert_eq!((decoded.width, decoded.height), (3, 2));
}

/// A 3x2 PNG, red-green-blue over cyan-magenta-yellow, tagged with the EXIF
/// orientation `orientation`.
fn exif_tagged_png(orientation: u16) -> Vec<u8> {
    use image::ImageEncoder as _;
    // Little-endian TIFF header, then one IFD entry: Orientation (0x0112),
    // type SHORT, one value.
    let mut exif = b"II*\0\x08\0\0\0".to_vec();
    exif.extend_from_slice(&1u16.to_le_bytes());
    exif.extend_from_slice(&0x0112u16.to_le_bytes());
    exif.extend_from_slice(&3u16.to_le_bytes());
    exif.extend_from_slice(&1u32.to_le_bytes());
    exif.extend_from_slice(&orientation.to_le_bytes());
    exif.extend_from_slice(&[0, 0]);
    exif.extend_from_slice(&0u32.to_le_bytes());
    let mut encoded = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut encoded);
    encoder.set_exif_metadata(exif).unwrap();
    encoder
        .write_image(
            &[
                255, 0, 0, 0, 255, 0, 0, 0, 255, // red, green, blue
                0, 255, 255, 255, 0, 255, 255, 255, 0, // cyan, magenta, yellow
            ],
            3,
            2,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    encoded
}

#[test]
fn background_raster_turns_an_image_by_its_exif_orientation() {
    let pixels = |image: &DecodedImage| -> Vec<[u8; 4]> {
        image
            .rgba
            .chunks_exact(4)
            .map(|pixel| pixel.try_into().unwrap())
            .collect()
    };
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let (cyan, magenta, yellow) = ([0, 255, 255, 255], [255, 0, 255, 255], [255, 255, 0, 255]);
    let upright = decode_background_raster(&exif_tagged_png(1), 1024).unwrap();
    assert_eq!((upright.width, upright.height), (3, 2));
    assert_eq!(pixels(&upright), [red, green, blue, cyan, magenta, yellow]);
    // A quarter turn clockwise swaps the sides, and the used size follows.
    let turned = decode_background_raster(&exif_tagged_png(6), 1024).unwrap();
    assert_eq!((turned.width, turned.height), (2, 3));
    assert_eq!(pixels(&turned), [cyan, red, magenta, green, yellow, blue]);
}

/// A PNG with 16-bit RGBA channels of `width` x `height` opaque pixels,
/// each given by its high bytes `pixels`, tagged with the EXIF orientation
/// `orientation` when there is one.
fn rgba16_png(width: u32, height: u32, pixels: &[[u8; 3]], orientation: Option<u16>) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut encoded = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut encoded);
    if let Some(orientation) = orientation {
        let mut exif = b"II*\0\x08\0\0\0".to_vec();
        exif.extend_from_slice(&1u16.to_le_bytes());
        exif.extend_from_slice(&0x0112u16.to_le_bytes());
        exif.extend_from_slice(&3u16.to_le_bytes());
        exif.extend_from_slice(&1u32.to_le_bytes());
        exif.extend_from_slice(&orientation.to_le_bytes());
        exif.extend_from_slice(&[0, 0]);
        exif.extend_from_slice(&0u32.to_le_bytes());
        encoder.set_exif_metadata(exif).unwrap();
    }
    // Native-endian 16-bit samples whose two bytes are equal read the same
    // either way round.
    let samples: Vec<u8> = pixels
        .iter()
        .flat_map(|&[r, g, b]| [r, r, g, g, b, b, 0xFF, 0xFF])
        .collect();
    encoder
        .write_image(&samples, width, height, image::ExtendedColorType::Rgba16)
        .unwrap();
    encoded
}

#[test]
fn background_raster_counts_a_wide_native_buffer_and_its_conversion() {
    // 16x16 pixels are 1024 bytes as RGBA8 but 2048 as stored, and the
    // decode holds both while it converts them: 3072 bytes, more than twice
    // a 1024-byte limit, though the result itself would fit.
    let red = rgba16_png(16, 16, &[[0xFF, 0, 0]; 256], None);
    let error = decode_background_raster(&red, 1024).unwrap_err();
    assert!(matches!(
        error,
        BackgroundImageDecodeError::DecodedTooLarge {
            limit: 2048,
            actual: 3072,
        }
    ));
    // Twice a 1536-byte limit leaves room for both buffers.
    let decoded = decode_background_raster(&red, 1536).unwrap();
    assert_eq!((decoded.width, decoded.height), (16, 16));
    assert_eq!(&decoded.rgba[..4], [255, 0, 0, 255]);
}

#[test]
fn background_raster_turns_a_wide_image_after_converting_it() {
    let pixels = |image: &DecodedImage| -> Vec<[u8; 4]> {
        image
            .rgba
            .chunks_exact(4)
            .map(|pixel| pixel.try_into().unwrap())
            .collect()
    };
    let (red, green, blue) = ([0xFF, 0, 0], [0, 0xFF, 0], [0, 0, 0xFF]);
    let (cyan, magenta, yellow) = ([0, 0xFF, 0xFF], [0xFF, 0, 0xFF], [0xFF, 0xFF, 0]);
    let png = rgba16_png(3, 2, &[red, green, blue, cyan, magenta, yellow], Some(6));
    // 24 bytes as RGBA8 and 48 as stored: the quarter turn copies the 24
    // converted bytes, so 72 bytes at most are held at once.
    let turned = decode_background_raster(&png, 36).unwrap();
    assert_eq!((turned.width, turned.height), (2, 3));
    let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 0xFF];
    assert_eq!(
        pixels(&turned),
        [cyan, red, magenta, green, yellow, blue].map(opaque)
    );
    assert!(matches!(
        decode_background_raster(&png, 35).unwrap_err(),
        BackgroundImageDecodeError::DecodedTooLarge {
            limit: 70,
            actual: 72,
        }
    ));
}

#[test]
fn decode_working_bytes_counts_the_buffers_held_together() {
    use super::decode::decode_working_bytes;
    // An RGBA8 image is reused, and a quarter turn copies it.
    assert_eq!(decode_working_bytes(1024, true, false, 1024), 1024);
    assert_eq!(decode_working_bytes(1024, true, true, 1024), 2048);
    // A narrower native buffer is turned before it is converted.
    assert_eq!(decode_working_bytes(768, false, true, 1024), 1792);
    assert_eq!(decode_working_bytes(256, false, true, 1024), 1280);
    // A wider one is converted first, and the RGBA8 copy is turned.
    assert_eq!(decode_working_bytes(2048, false, true, 1024), 3072);
}

/// A 1x1 PNG whose only pixel is stored as (0x99, 0, 0) and tagged with an
/// sRGB profile whose red and green primaries trade places, so it really is
/// sRGB (0, 0x99, 0).
fn swapped_primaries_png() -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut profile = moxcms::ColorProfile::new_srgb();
    std::mem::swap(&mut profile.red_colorant, &mut profile.green_colorant);
    let mut encoded = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut encoded);
    encoder.set_icc_profile(profile.encode().unwrap()).unwrap();
    encoder
        .write_image(&[0x99, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    encoded
}

#[test]
fn background_raster_converts_a_tagged_image_to_srgb() {
    let decoded = decode_background_raster(&swapped_primaries_png(), 1024).unwrap();
    assert_eq!(decoded.rgba, [0, 0x99, 0, 255]);
}
#[cfg(feature = "cache-accounting-diagnostics")]
mod accounting_probe_tests;

/// Resources whose response byte budget holds one copy of `bytes`, over a
/// provider serving them.
fn one_image_budget(provider: &CountingPngProvider) -> RenderResources<'_> {
    RenderResources::new()
        .network_provider(provider)
        .resource_limits(
            ResourceLimits::new().max_aggregate_resource_bytes(Some(provider.bytes.len() as u64)),
        )
}

/// Let `waiter` wait on a fetch of `url` that `owner` holds, then finish the
/// fetch as refused by `owner`'s spent budget. Returns what `waiter` reported.
fn wait_on_a_fetch_over_budget(
    owner: &RenderResources<'_>,
    waiter: &RenderResources<'_>,
    url: &Url,
) -> Vec<RenderWarning> {
    *owner.budget.lock().unwrap() = 1;
    let (entry, is_owner) = owner.join_background_inflight(url);
    assert!(is_owner);
    let warnings = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        scope.spawn(|| waiter.fetch_background_image(url.clone(), &warnings, None));
        // The map and this thread hold the entry until the waiter joins it.
        while Arc::strong_count(&entry) < 3 {
            std::thread::yield_now();
        }
        let (warning, over_budget) = owner.fetch_and_decode_network_owned(url.clone(), None);
        assert!(over_budget);
        let outcome = InflightOutcome::OverBudget {
            warning: warning.expect("the refusal"),
            budget: Arc::clone(&owner.budget),
        };
        owner.finish_background_inflight(url, &entry, outcome);
    });
    warnings.lock().unwrap().clone()
}

#[test]
fn a_render_waiting_on_a_fetch_another_budget_refused_fetches_it_itself() {
    let provider = CountingPngProvider::new(png_bytes(1, 1));
    let resources = one_image_budget(&provider);
    let url = Url::parse("https://images.test/shared.png").unwrap();
    let owner = resources.for_operation();
    let waiter = resources.for_operation();
    assert!(wait_on_a_fetch_over_budget(&owner, &waiter, &url).is_empty());
    assert!(waiter.cached_background_image(&url).is_some());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_finished_fetch_leaves_the_in_flight_map_before_its_waiters_wake() {
    use std::sync::atomic::AtomicBool;
    let resources = RenderResources::new();
    let url = Url::parse("https://images.test/shared.png").unwrap();
    let (entry, is_owner) = resources.join_background_inflight(&url);
    assert!(is_owner);
    let map_held = AtomicBool::new(false);
    let woke_while_map_held = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            let (joined, is_owner) = resources.join_background_inflight(&url);
            assert!(!is_owner);
            joined.wait_for_done();
            map_held.load(Ordering::SeqCst)
        });
        while Arc::strong_count(&entry) < 3 {
            std::thread::yield_now();
        }
        // While this thread holds the map, the owner cannot leave it, so it
        // must not wake the waiter either.
        let map = resources.background_inflight.lock().unwrap();
        map_held.store(true, Ordering::SeqCst);
        let owner = scope.spawn(|| {
            resources.finish_background_inflight(&url, &entry, InflightOutcome::Done(None));
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        map_held.store(false, Ordering::SeqCst);
        drop(map);
        owner.join().unwrap();
        waiter.join().unwrap()
    });
    assert!(!woke_while_map_held);
    assert!(
        !resources
            .background_inflight
            .lock()
            .unwrap()
            .contains_key(&url)
    );
}

#[test]
fn a_render_waiting_on_a_fetch_its_own_budget_refused_reports_the_refusal() {
    let provider = CountingPngProvider::new(png_bytes(1, 1));
    let resources = one_image_budget(&provider);
    let url = Url::parse("https://images.test/shared.png").unwrap();
    let owner = resources.for_operation();
    let seen = wait_on_a_fetch_over_budget(&owner, &owner.clone(), &url);
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(
        seen[0].details,
        "CSS background image was denied by the resource policy"
    );
    assert!(owner.cached_background_image(&url).is_none());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn empty_and_fragment_marker_urls_request_nothing() {
    let provider = SvgNetworkProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let html = br#"<!doctype html><style>li { list-style-position:inside }</style>
        <li style="list-style-image:url()"></li>
        <li style="list-style-image:url('#m')"></li>
        <li style="list-style-image:url(marker.svg)"></li>"#;
    let options = ParseOptions {
        extra_stylesheets: &[],
        network: None,
        base_url: None,
    };
    let uncascaded = crate::parse(html.as_slice(), &options).unwrap();
    let cascade = crate::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let base = Url::parse("https://images.test/page.html").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    resources.preload_list_marker_images(
        &cascade,
        Some(&base),
        &warnings,
        &mut Default::default(),
        None,
    );
    assert_eq!(
        *provider.requests.lock().unwrap(),
        [(
            Url::parse("https://images.test/marker.svg").unwrap(),
            ResourceKind::Image
        )]
    );
}

#[test]
fn only_failures_that_repeat_are_kept_for_later_layouts() {
    let url = Url::parse("https://page.example/a.png").unwrap();
    let warning = |kind| RenderWarning::new(kind, String::new());
    let policy = |violation_type| {
        warning(WarningKind::PolicyWarning {
            violation: PolicyViolation::new(
                ResourceKind::Image,
                url.clone(),
                violation_type,
                String::new(),
            ),
        })
    };
    let fetch_failed = warning(WarningKind::NetworkFallback {
        url: redacted_url(&url),
    });
    let undecodable = warning(WarningKind::ResourceFallback {
        kind: ResourceKind::Image,
        url: Some(redacted_url(&url)),
    });
    assert!(lasting_failure(std::slice::from_ref(&fetch_failed)));
    assert!(lasting_failure(&[undecodable]));
    assert!(lasting_failure(&[policy(ViolationType::HostNotAllowed)]));
    assert!(!lasting_failure(&[]));
    assert!(!lasting_failure(&[policy(ViolationType::Timeout)]));
    assert!(!lasting_failure(&[
        fetch_failed,
        policy(ViolationType::DecodedTooLarge {
            limit: 1,
            actual: 2,
        }),
    ]));
    assert!(!lasting_failure(&[warning(request_limit_kind())]));
}

#[test]
fn remaining_bytes_are_reserved_before_io_and_exhaustion_stops_new_requests() {
    struct Probe(Mutex<Vec<Option<u64>>>);
    impl NetworkProvider for Probe {
        fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
            self.0.lock().unwrap().push(request.max_response_bytes);
            if request.url.path() == "/capped" {
                return Err(NetworkError::PolicyViolation(Box::new(
                    raikiri_traits::PolicyViolation::new(
                        request.kind,
                        request.url,
                        raikiri_traits::ViolationType::FetchTooLarge {
                            limit: 2,
                            actual: 2,
                        },
                        String::new(),
                    ),
                )));
            }
            Ok(FetchOutcome::Body(FetchedResource::new(
                b"abc".as_slice().into(),
                request.url,
            )))
        }
    }
    for (total, second) in [(5, "ignored"), (5, "capped"), (6, "exact")] {
        let probe = Probe(Mutex::new(Vec::new()));
        let resources = RenderResources::new()
            .network_provider(&probe)
            .resource_limits(
                ResourceLimits::new()
                    .max_resource_bytes(Some(4))
                    .max_aggregate_resource_bytes(Some(total)),
            );
        let network = resources.network_adapter().unwrap();
        let fetch = |name: &str| {
            network.fetch(Request::new(
                Url::parse(&format!("https://example.test/{name}")).unwrap(),
                ResourceKind::Image,
            ))
        };
        fetch("first").unwrap();
        assert_eq!(fetch(second).is_ok(), total == 6);
        assert!(fetch("third").is_err());
        assert_eq!(*probe.0.lock().unwrap(), [Some(4), Some(total - 3)]);
    }
}

#[test]
fn an_inflight_request_reserves_capacity_and_refunds_the_unused_part() {
    struct Buffered {
        started: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl NetworkProvider for Buffered {
        fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
            if request.url.path() == "/first" {
                assert_eq!(request.max_response_bytes, Some(4));
                self.started.send(()).unwrap();
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            } else {
                assert_eq!(request.max_response_bytes, Some(3));
            }
            Ok(FetchOutcome::Body(FetchedResource::new(
                b"x".as_slice().into(),
                request.url,
            )))
        }
    }

    let (started, receiving) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let provider = Buffered {
        started,
        release: Mutex::new(wait),
    };
    let resources = RenderResources::new()
        .network_provider(&provider)
        .resource_limits(ResourceLimits::new().max_aggregate_resource_bytes(Some(4)));
    let network = resources.network_adapter().unwrap();
    let fetch = |name: &str| {
        network.fetch(Request::new(
            Url::parse(&format!("https://example.test/{name}")).unwrap(),
            ResourceKind::Image,
        ))
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(|| fetch("first"));
        receiving.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(fetch("second").is_err());
        release.send(()).unwrap();
        first.join().unwrap().unwrap();
    });
    fetch("third").unwrap();
}
