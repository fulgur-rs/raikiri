use super::*;

#[test]
fn resolver_request_carries_url() {
    let url = Url::parse("file:///tmp/x.png").unwrap();
    let req = ResolverRequest::new(&url);
    assert_eq!(req.url(), &url);
}

#[test]
fn intrinsic_box_carries_dimensions() {
    let b = IntrinsicBox::new(64.0, 32.0);
    assert_eq!((b.width, b.height), (64.0, 32.0));
}

#[test]
fn resolver_error_network_and_decode_display() {
    let net_err = NetworkError::Other("boom".into());
    let e = ResolverError::Network(net_err);
    assert!(format!("{e}").contains("boom"));

    let e = ResolverError::Decode("bad PNG".into());
    assert_eq!(format!("{e}"), "image decode failed: bad PNG");
}

#[test]
fn resolver_request_carries_the_policy_it_was_given() {
    let policy = crate::net::tests::TestPolicy::new(vec!["cdn.test"]);
    let url = Url::parse("https://example.test/x.png").unwrap();
    let plain = ResolverRequest::new(&url);
    assert!(plain.policy().is_none());
    assert_eq!(
        format!("{plain:?}"),
        r#"ResolverRequest { url: Url { scheme: "https", cannot_be_a_base: false, username: "", password: None, host: Some(Domain("example.test")), port: None, path: "/x.png", query: None, fragment: None }, has_policy: false }"#
    );
    let policed = ResolverRequest::new(&url).with_policy(&policy);
    let given = policed.policy().unwrap();
    assert!(!given.is_host_allowed("example.test", crate::ResourceKind::Image));
    assert!(format!("{policed:?}").ends_with("has_policy: true }"));
}
