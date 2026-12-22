use super::*;

fn url() -> Url {
    Url::parse("https://example.test/a").unwrap()
}

#[test]
fn a_request_starts_as_a_plain_get_and_takes_each_other_part_from_a_setter() {
    let request = Request::new(url(), ResourceKind::Image);
    assert_eq!(request.url, url());
    assert_eq!(request.method, Method::Get);
    assert_eq!(request.content_type, None);
    assert!(request.headers.is_empty());
    assert!(matches!(request.body, Body::Empty));
    assert!(request.signal.is_none());
    assert!(matches!(request.kind, ResourceKind::Image));

    let controller = AbortController::new();
    let request = request
        .method(Method::Post)
        .content_type(Some("text/plain".to_owned()))
        .headers(vec![("X-Test".to_owned(), "yes".to_owned())])
        .body(Body::Bytes(Bytes::from_static(b"a=1")))
        .signal(Some(controller.signal.clone()));
    assert_eq!(request.method, Method::Post);
    assert_eq!(request.content_type.as_deref(), Some("text/plain"));
    assert_eq!(request.headers, [("X-Test".to_owned(), "yes".to_owned())]);
    assert!(matches!(&request.body, Body::Bytes(bytes) if bytes.as_ref() == b"a=1"));
    controller.abort();
    assert!(request.signal.is_some_and(|signal| signal.is_aborted()));
}

#[test]
fn a_fetched_resource_starts_without_a_type_or_an_encoding() {
    let resource = FetchedResource::new(Bytes::from_static(b"body"), url());
    assert_eq!(resource.bytes.as_ref(), b"body");
    assert_eq!(resource.final_url, url());
    assert_eq!(resource.content_type, None);
    assert_eq!(resource.encoding, None);

    let resource = resource
        .content_type(Some("text/css".to_owned()))
        .encoding(Some("utf-8".to_owned()));
    assert_eq!(resource.content_type.as_deref(), Some("text/css"));
    assert_eq!(resource.encoding.as_deref(), Some("utf-8"));
}

fn post(url: &str) -> Request {
    Request::new(Url::parse(url).unwrap(), ResourceKind::Image)
        .method(Method::Post)
        .content_type(Some("text/plain".to_owned()))
        .headers(vec![
            ("Authorization".to_owned(), "Bearer secret".to_owned()),
            ("Content-Type".to_owned(), "text/plain".to_owned()),
            ("X-Keep".to_owned(), "yes".to_owned()),
        ])
        .body(Body::Bytes(Bytes::from_static(b"a=1")))
}

fn names(request: &Request) -> Vec<&str> {
    request
        .headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect()
}

fn redirected(request: &Request, location: &str, status: u16) -> Result<Request, NetworkError> {
    request.redirected(Url::parse(location).unwrap(), status)
}

fn refusal(result: Result<Request, NetworkError>) -> String {
    match result {
        Err(NetworkError::Other(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_redirect_within_the_origin_keeps_the_request_as_it_was() {
    let request = post("https://example.test/a");
    // The default port is the same origin as no port.
    for location in ["https://example.test/b", "https://example.test:443/b?q=1"] {
        for status in [307, 308] {
            let next = redirected(&request, location, status).unwrap();
            assert_eq!(next.url.as_str(), Url::parse(location).unwrap().as_str());
            assert_eq!(next.method, Method::Post);
            assert_eq!(next.content_type.as_deref(), Some("text/plain"));
            assert_eq!(names(&next), ["Authorization", "Content-Type", "X-Keep"]);
            assert!(matches!(&next.body, Body::Bytes(bytes) if bytes.as_ref() == b"a=1"));
        }
    }
    // A GET stays a GET whatever the status.
    let get = Request::new(
        Url::parse("https://example.test/a").unwrap(),
        ResourceKind::Font,
    )
    .headers(vec![("Authorization".to_owned(), "x".to_owned())]);
    for status in [301, 302, 303, 307, 308] {
        let next = redirected(&get, "https://example.test/b", status).unwrap();
        assert_eq!(next.method, Method::Get);
        assert_eq!(names(&next), ["Authorization"]);
    }
}

#[test]
fn a_redirect_to_another_origin_drops_the_credentials_in_any_case() {
    let credentials = [
        "AUTHORIZATION",
        "Cookie",
        "cookie2",
        "Proxy-Authorization",
        "authorization",
    ];
    let mut headers: HeaderMap = credentials
        .iter()
        .map(|name| ((*name).to_owned(), "secret".to_owned()))
        .collect();
    headers.push(("Accept".to_owned(), "text/css".to_owned()));
    headers.push(("X-Test".to_owned(), "yes".to_owned()));
    for (from, to) in [
        ("https://example.test/a", "https://other.test/b"),
        ("https://example.test/a", "https://sub.example.test/b"),
        ("https://example.test/a", "https://example.test:8443/b"),
        ("http://example.test/a", "https://example.test/b"),
        ("http://example.test/a", "http://example.test:8080/b"),
        ("http://example.test/a", "http://example.test:81/b"),
    ] {
        let request =
            Request::new(Url::parse(from).unwrap(), ResourceKind::Image).headers(headers.clone());
        let next = redirected(&request, to, 302).unwrap();
        assert_eq!(names(&next), ["Accept", "X-Test"], "{from} to {to}");
        assert_eq!(next.url.as_str(), to);
    }
}

#[test]
fn a_redirect_that_downgrades_https_is_refused() {
    let secure = post("https://example.test/a");
    for location in ["http://example.test/b", "http://other.test/b"] {
        for status in [301, 302, 303, 307, 308] {
            assert_eq!(
                refusal(redirected(&secure, location, status)),
                "refused a redirect that downgrades https to http"
            );
        }
    }
    // Staying on http, and upgrading to https, are not downgrades.
    let plain = Request::new(
        Url::parse("http://example.test/a").unwrap(),
        ResourceKind::Font,
    );
    assert!(redirected(&plain, "http://example.test/b", 302).is_ok());
    assert!(redirected(&plain, "https://example.test/b", 302).is_ok());
}

#[test]
fn a_post_redirected_with_301_302_or_303_becomes_a_get_without_its_body() {
    let mut request = post("https://example.test/a");
    request
        .headers
        .push(("content-length".to_owned(), "3".to_owned()));
    request
        .headers
        .push(("CONTENT-ENCODING".to_owned(), "gzip".to_owned()));
    request
        .headers
        .push(("Transfer-Encoding".to_owned(), "chunked".to_owned()));
    for status in [301, 302, 303] {
        let next = redirected(&request, "https://example.test/b", status).unwrap();
        assert_eq!(next.method, Method::Get, "{status}");
        assert!(matches!(next.body, Body::Empty), "{status}");
        assert_eq!(next.content_type, None, "{status}");
        // The header that describes the body goes with it; the others stay.
        assert_eq!(names(&next), ["Authorization", "X-Keep"], "{status}");
    }
}

#[test]
fn a_body_is_not_replayed_to_another_origin() {
    let request = post("https://example.test/a");
    for status in [307, 308] {
        assert_eq!(
            refusal(redirected(&request, "https://other.test/b", status)),
            "refused to replay a request body to another origin"
        );
    }
    // Nothing to replay: a POST without a body goes on, without credentials.
    let empty = post("https://example.test/a").body(Body::Empty);
    let next = redirected(&empty, "https://other.test/b", 307).unwrap();
    assert_eq!(next.method, Method::Post);
    assert_eq!(names(&next), ["Content-Type", "X-Keep"]);
    // 301, 302 and 303 drop the body, so they have nothing to refuse.
    for status in [301, 302, 303] {
        let next = redirected(&request, "https://other.test/b", status).unwrap();
        assert_eq!(next.method, Method::Get);
        assert_eq!(names(&next), ["X-Keep"]);
    }
}

#[test]
fn a_get_with_a_body_leaves_the_origin_without_it() {
    // A GET sends no body, so there is nothing to refuse; it must not travel on
    // to another origin all the same.
    let get = Request::new(
        Url::parse("https://example.test/a").unwrap(),
        ResourceKind::Image,
    )
    .content_type(Some("text/plain".to_owned()))
    .headers(vec![
        ("Content-Type".to_owned(), "text/plain".to_owned()),
        ("X-Keep".to_owned(), "yes".to_owned()),
    ])
    .body(Body::Bytes(Bytes::from_static(b"a=1")));
    for status in [301, 302, 303, 307, 308] {
        let next = redirected(&get, "https://other.test/b", status).unwrap();
        assert_eq!(next.method, Method::Get, "{status}");
        assert!(matches!(next.body, Body::Empty), "{status}");
        assert_eq!(next.content_type, None, "{status}");
        assert_eq!(names(&next), ["X-Keep"], "{status}");
    }
    // Within the origin the request is left as it was.
    let next = redirected(&get, "https://example.test/b", 307).unwrap();
    assert!(matches!(&next.body, Body::Bytes(bytes) if bytes.as_ref() == b"a=1"));
}

#[test]
fn a_303_makes_a_get_of_every_method_and_a_301_or_302_only_of_a_post() {
    let post = post("https://example.test/a");
    assert_eq!(
        redirected(&post, "https://example.test/b", 303)
            .unwrap()
            .method,
        Method::Get
    );
    for status in [307, 308] {
        assert_eq!(
            redirected(&post, "https://example.test/b", status)
                .unwrap()
                .method,
            Method::Post
        );
    }
}

#[test]
fn a_url_without_a_host_has_an_origin_of_its_own() {
    let headers = vec![
        ("Authorization".to_owned(), "x".to_owned()),
        ("X-Keep".to_owned(), "yes".to_owned()),
    ];
    for (from, to) in [
        ("file:///a.css", "file:///b.css"),
        ("data:text/css,a", "data:text/css,a"),
        ("file:///a.css", "https://example.test/b"),
        ("https://example.test/a", "file:///b.css"),
    ] {
        let request =
            Request::new(Url::parse(from).unwrap(), ResourceKind::Image).headers(headers.clone());
        let next = redirected(&request, to, 302).unwrap();
        assert_eq!(names(&next), ["X-Keep"], "{from} to {to}");
    }
    // A host makes the origin, whatever the scheme.
    let custom = Request::new(
        Url::parse("custom://example.test/a").unwrap(),
        ResourceKind::Image,
    )
    .headers(headers);
    let next = redirected(&custom, "custom://example.test/b", 302).unwrap();
    assert_eq!(names(&next), ["Authorization", "X-Keep"]);
    let next = redirected(&custom, "custom://other.test/b", 302).unwrap();
    assert_eq!(names(&next), ["X-Keep"]);
}

#[test]
fn a_redirected_request_keeps_its_signal_and_its_kind() {
    let controller = AbortController::new();
    let request = Request::new(
        Url::parse("https://example.test/a").unwrap(),
        ResourceKind::Font,
    )
    .signal(Some(controller.signal.clone()));
    let next = redirected(&request, "https://other.test/b", 302).unwrap();
    assert!(matches!(next.kind, ResourceKind::Font));
    controller.abort();
    assert!(next.signal.is_some_and(|signal| signal.is_aborted()));
}

/// Answers each request with the next redirect of `chain` and, once that is
/// used up, with a body, keeping every request it was sent.
struct RedirectChain {
    chain: Vec<(&'static str, u16)>,
    seen: std::sync::Mutex<Vec<Request>>,
}

impl RedirectChain {
    fn new(chain: Vec<(&'static str, u16)>) -> Self {
        Self {
            chain,
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }
}

impl NetworkProvider for RedirectChain {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let mut seen = self.seen.lock().unwrap();
        let index = seen.len();
        let url = request.url.clone();
        seen.push(request);
        Ok(match self.chain.get(index) {
            Some((location, status)) => FetchOutcome::Redirect {
                location: Url::parse(location).unwrap(),
                status: *status,
            },
            None => FetchOutcome::Body(FetchedResource::new(Bytes::from_static(b"done"), url)),
        })
    }
}

#[test]
fn fetch_sends_each_hop_only_what_its_origin_may_have() {
    let provider = RedirectChain::new(vec![
        ("https://example.test/b", 307),
        ("https://other.test/c", 303),
        ("https://other.test/d", 302),
    ]);
    let fetched = provider.fetch(post("https://example.test/a")).unwrap();
    assert_eq!(fetched.final_url.as_str(), "https://other.test/d");
    let seen = provider.seen.lock().unwrap();
    let hops: Vec<_> = seen
        .iter()
        .map(|request| {
            (
                request.url.path().to_owned(),
                request.method.clone(),
                names(request),
                matches!(request.body, Body::Empty),
            )
        })
        .collect();
    assert_eq!(
        hops,
        [
            (
                "/a".to_owned(),
                Method::Post,
                vec!["Authorization", "Content-Type", "X-Keep"],
                false
            ),
            (
                "/b".to_owned(),
                Method::Post,
                vec!["Authorization", "Content-Type", "X-Keep"],
                false
            ),
            ("/c".to_owned(), Method::Get, vec!["X-Keep"], true),
            ("/d".to_owned(), Method::Get, vec!["X-Keep"], true),
        ]
    );
}

#[test]
fn fetch_does_not_request_a_target_it_refuses() {
    for (location, status, message) in [
        (
            "http://example.test/b",
            302,
            "refused a redirect that downgrades https to http",
        ),
        (
            "https://other.test/b",
            308,
            "refused to replay a request body to another origin",
        ),
    ] {
        let provider = RedirectChain::new(vec![(location, status)]);
        let error = provider.fetch(post("https://example.test/a")).unwrap_err();
        assert!(
            matches!(&error, NetworkError::Other(text) if text == message),
            "{error}"
        );
        assert_eq!(provider.seen.lock().unwrap().len(), 1, "{location}");
    }
}

/// A policy that allows the hosts in `hosts`, at most `hops` redirects, and
/// the MIME types in `mimes`, with an optional byte limit.
pub(crate) struct TestPolicy {
    hosts: Vec<&'static str>,
    hops: u32,
    redirects: bool,
    bytes: Option<u64>,
    mimes: Vec<String>,
}

impl TestPolicy {
    pub(crate) fn new(hosts: Vec<&'static str>) -> Self {
        Self {
            hosts,
            hops: 5,
            redirects: true,
            bytes: None,
            mimes: Vec::new(),
        }
    }
}

impl ResourcePolicy for TestPolicy {
    fn is_scheme_allowed(&self, scheme: &str, _kind: ResourceKind) -> bool {
        scheme == "https"
    }
    fn is_host_allowed(&self, host: &str, _kind: ResourceKind) -> bool {
        self.hosts.contains(&host)
    }
    fn allow_redirect(&self, _from: &Url, _to: &Url, _hop: u32) -> bool {
        self.redirects
    }
    fn max_redirect_hops(&self, _kind: ResourceKind) -> u32 {
        self.hops
    }
    fn max_fetch_bytes(&self, _kind: ResourceKind) -> Option<u64> {
        self.bytes
    }
    fn max_decoded_bytes(&self, _kind: ResourceKind) -> Option<u64> {
        None
    }
    fn fetch_timeout(&self, _kind: ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(1)
    }
    fn decode_timeout(&self, _kind: ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(1)
    }
    fn allowed_mime_types(&self, _kind: ResourceKind) -> Vec<String> {
        self.mimes.clone()
    }
    fn max_import_depth(&self) -> u32 {
        4
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        4
    }
}

fn image_request(url: &str) -> Request {
    Request::new(Url::parse(url).unwrap(), ResourceKind::Image)
}

/// The violation type and URL of a policy refusal.
fn violation(error: NetworkError) -> (String, String) {
    match error {
        NetworkError::PolicyViolation(violation) => (
            violation.violation_type.to_string(),
            violation.url.to_string(),
        ),
        other => panic!("not a policy violation: {other}"),
    }
}

#[test]
fn fetch_with_policy_follows_the_redirects_the_policy_allows() {
    let provider = RedirectChain::new(vec![
        ("https://example.test/b", 302),
        ("https://cdn.test/c", 302),
    ]);
    let policy = TestPolicy::new(vec!["example.test", "cdn.test"]);
    let fetched =
        fetch_with_policy(&provider, image_request("https://example.test/a"), &policy).unwrap();
    assert_eq!(fetched.final_url.as_str(), "https://cdn.test/c");
    assert_eq!(provider.seen.lock().unwrap().len(), 3);
}

#[test]
fn fetch_with_policy_requests_no_url_the_policy_refuses() {
    let mut no_redirects = TestPolicy::new(vec!["example.test", "cdn.test"]);
    no_redirects.redirects = false;
    let mut no_hops = TestPolicy::new(vec!["example.test", "cdn.test"]);
    no_hops.hops = 0;
    let cases = [
        (
            "https://example.test/a",
            "https://attacker.test/x",
            302,
            TestPolicy::new(vec!["example.test"]),
            ("host not allowed", "https://attacker.test/x"),
            1,
        ),
        (
            "https://example.test/a",
            "ftp://example.test/x",
            302,
            TestPolicy::new(vec!["example.test"]),
            ("scheme not allowed", "ftp://example.test/x"),
            1,
        ),
        (
            "https://example.test/a",
            "https://cdn.test/x",
            302,
            no_redirects,
            ("redirect denied", "https://cdn.test/x"),
            1,
        ),
        (
            "https://example.test/a",
            "https://cdn.test/x",
            302,
            no_hops,
            ("redirect denied", "https://cdn.test/x"),
            1,
        ),
        (
            "https://example.test/a",
            "http://cdn.test/x",
            302,
            TestPolicy::new(vec!["example.test", "cdn.test"]),
            ("redirect denied", "http://cdn.test/x"),
            1,
        ),
        (
            "https://attacker.test/a",
            "https://cdn.test/x",
            302,
            TestPolicy::new(vec!["example.test"]),
            ("host not allowed", "https://attacker.test/a"),
            0,
        ),
    ];
    for (start, location, status, policy, expected, requests) in cases {
        let provider = RedirectChain::new(vec![(location, status)]);
        let error = fetch_with_policy(&provider, image_request(start), &policy).unwrap_err();
        assert_eq!(
            violation(error),
            (expected.0.to_owned(), expected.1.to_owned()),
            "{location}"
        );
        assert_eq!(provider.seen.lock().unwrap().len(), requests, "{location}");
    }
}

#[test]
fn fetch_with_policy_checks_the_size_and_type_of_the_response() {
    let provider = RedirectChain::new(Vec::new());
    let mut small = TestPolicy::new(vec!["example.test"]);
    small.bytes = Some(3);
    assert_eq!(
        violation(
            fetch_with_policy(&provider, image_request("https://example.test/a"), &small)
                .unwrap_err()
        ),
        (
            "fetch too large (limit=3, actual=4)".to_owned(),
            "https://example.test/a".to_owned()
        )
    );
    let mut png_only = TestPolicy::new(vec!["example.test"]);
    png_only.mimes = vec!["image/png".to_owned()];
    assert_eq!(
        violation(
            fetch_with_policy(
                &provider,
                image_request("https://example.test/a"),
                &png_only
            )
            .unwrap_err()
        ),
        (
            "MIME type not allowed: <missing>".to_owned(),
            "https://example.test/a".to_owned()
        )
    );
    struct Typed(&'static str);
    impl NetworkProvider for Typed {
        fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
            Ok(FetchOutcome::Body(
                FetchedResource::new(Bytes::from_static(b"done"), request.url)
                    .content_type(Some(self.0.to_owned())),
            ))
        }
    }
    let error = fetch_with_policy(
        &Typed("text/html; charset=utf-8"),
        image_request("https://example.test/a"),
        &png_only,
    )
    .unwrap_err();
    assert_eq!(violation(error).0, "MIME type not allowed: text/html");
    assert!(
        fetch_with_policy(
            &Typed("IMAGE/PNG"),
            image_request("https://example.test/a"),
            &png_only
        )
        .is_ok()
    );
}

#[test]
fn the_test_policy_answers_the_questions_no_fetch_asks() {
    let policy = TestPolicy::new(Vec::new());
    assert_eq!(
        (
            policy.max_decoded_bytes(ResourceKind::Image),
            policy.fetch_timeout(ResourceKind::Image),
            policy.decode_timeout(ResourceKind::Image),
            policy.max_import_depth(),
            policy.max_svg_recursion_depth(),
        ),
        (
            None,
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
            4,
            4
        )
    );
}

#[test]
fn fetch_with_policy_never_follows_more_redirects_than_fetch_does() {
    let provider = RedirectChain::new(vec![("https://example.test/a", 302); 20]);
    let mut endless = TestPolicy::new(vec!["example.test"]);
    endless.hops = u32::MAX;
    let error = fetch_with_policy(&provider, image_request("https://example.test/a"), &endless)
        .unwrap_err();
    assert_eq!(violation(error).0, "redirect denied");
    assert_eq!(
        provider.seen.lock().unwrap().len() as u32,
        MAX_AUTO_REDIRECT_HOPS + 1
    );
}

#[test]
fn recorded_destinations_include_intermediate_and_effective_urls() {
    let chain = RedirectChain::new(vec![
        ("https://via.test/b", 302),
        ("https://end.test/c", 302),
    ]);
    let request = image_request("https://example.test/a");
    let (_, record) = fetch_recorded(&chain, request.clone(), None).unwrap();
    let mut policy = TestPolicy::new(vec!["example.test", "end.test"]);
    assert_eq!(
        violation(record.check(&request, &policy).unwrap_err()).1,
        "https://via.test/b"
    );
    policy.hosts.push("via.test");
    record.check(&request, &policy).unwrap();
    policy.hops = 1;
    assert_eq!(
        violation(record.check(&request, &policy).unwrap_err()).0,
        "redirect denied"
    );
    let endless = RedirectChain::new(vec![("https://example.test/a", 302); 20]);
    assert!(fetch_recorded(&endless, request.clone(), None).is_err());

    struct Effective;
    impl NetworkProvider for Effective {
        fn fetch_one_hop(&self, _: Request) -> Result<FetchOutcome, NetworkError> {
            Ok(FetchOutcome::Body(FetchedResource::new(
                Bytes::new(),
                Url::parse("https://other.test/").unwrap(),
            )))
        }
    }
    assert!(fetch_recorded(&Effective, request.clone(), Some(&policy)).is_err());
    let (_, record) = fetch_recorded(&Effective, request.clone(), None).unwrap();
    assert!(record.check(&request, &policy).is_err());
}

#[test]
fn dropping_a_fragment_on_a_direct_response_does_not_spend_a_redirect() {
    struct Direct;
    impl NetworkProvider for Direct {
        fn fetch_one_hop(&self, mut request: Request) -> Result<FetchOutcome, NetworkError> {
            request.url.set_fragment(None);
            Ok(FetchOutcome::Body(FetchedResource::new(
                Bytes::new(),
                request.url,
            )))
        }
    }
    let request = image_request("https://example.test/image.png?v=1#icon");
    let mut policy = TestPolicy::new(vec!["example.test"]);
    policy.hops = 0;
    let (_, record) = fetch_recorded(&Direct, request.clone(), Some(&policy)).unwrap();
    record.check(&request, &policy).unwrap();
    assert_eq!(record.extra_bytes(), 0);

    let redirect = RedirectChain::new(vec![("https://example.test/image.png?v=1#other", 302)]);
    assert_eq!(
        violation(fetch_with_policy(&redirect, request, &policy).unwrap_err()).0,
        "redirect denied"
    );
}
