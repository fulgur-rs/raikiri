use super::*;

fn resolve(source: &str) -> String {
    let base = Url::parse("https://example.test/css/print.css").unwrap();
    absolutize_urls(source, &base, &mut { usize::MAX })
        .text
        .into_owned()
}

#[test]
fn relative_urls_resolve_against_the_stylesheet() {
    assert_eq!(
        resolve("div { background: url(bg.png) no-repeat }"),
        r#"div { background: url("https://example.test/css/bg.png") no-repeat }"#
    );
    assert_eq!(
        resolve(r#"li { list-style-image: URL( "../img/a b.png" ) }"#),
        r#"li { list-style-image: url("https://example.test/img/a%20b.png") }"#
    );
    assert_eq!(
        resolve("@media print { p { content: url('x.svg') } }"),
        r#"@media print { p { content: url("https://example.test/css/x.svg") } }"#
    );
    assert_eq!(
        resolve("@font-face { src: url(f.woff2) format('woff2') }"),
        r#"@font-face { src: url("https://example.test/css/f.woff2") format('woff2') }"#
    );
}

#[test]
fn absolute_fragment_empty_and_namespace_urls_are_kept() {
    for source in [
        "a { background: url(https://cdn.test/a.png) }",
        "a { background: url(data:image/png;base64,AAAA) }",
        "a { clip-path: url(#clip) }",
        "a { background: url() }",
        "a { mask: src(\" #icon\") }",
        "a { background: image-set(\" \" 1x) }",
        "@namespace svg url(svg-ns); a { color: red }",
        "a { content: 'url(x.png)' }",
    ] {
        assert_eq!(resolve(source), source);
    }
    assert_eq!(
        resolve("@namespace url(ns); a { background: url(a.png) }"),
        r#"@namespace url(ns); a { background: url("https://example.test/css/a.png") }"#
    );
}

#[test]
fn namespace_blocks_and_unjoinable_bases_are_left_alone() {
    // A block after `@namespace` ends the prelude; urls inside still resolve.
    assert_eq!(
        resolve("@namespace x { a { background: url(a.png) } }"),
        r#"@namespace x { a { background: url("https://example.test/css/a.png") } }"#
    );
    // Nested function arguments in the prelude are skipped as a unit.
    let source = "@namespace x foo(url(ns)); a { color: red }";
    assert_eq!(resolve(source), source);
    let data = Url::parse("data:text/css,a{}").unwrap();
    let source = "a { background: url(a.png) }";
    assert_eq!(
        absolutize_urls(source, &data, &mut { usize::MAX }).text,
        source
    );
}

#[test]
fn src_and_image_set_string_urls_resolve() {
    assert_eq!(
        resolve(r#"a { background: src("bg.png") }"#),
        r#"a { background: src("https://example.test/css/bg.png") }"#
    );
    assert_eq!(
        resolve(r#"a { background: image-set("a.png" 1x, 'b.png' type("image/png") 2x) }"#),
        r#"a { background: image-set("https://example.test/css/a.png" 1x, "https://example.test/css/b.png" type("image/png") 2x) }"#
    );
    assert_eq!(
        resolve(r#"a { background: -webkit-image-set("a.png" 1x, url(b.png) 2x) }"#),
        r#"a { background: -webkit-image-set("https://example.test/css/a.png" 1x, url("https://example.test/css/b.png") 2x) }"#
    );
    for source in [
        r##"a { background: src("#frag") }"##,
        r#"a { background: image-set("https://cdn.test/a.png" 1x) }"#,
        r#"a { font-family: "a.png", fn("b.png") }"#,
    ] {
        assert_eq!(resolve(source), source);
    }
}

#[test]
fn url_modifiers_follow_the_url_grammar() {
    // `<url-modifier>`s are kept and the string still resolves.
    assert_eq!(
        resolve(r#"a { background: url("a.png" cross-origin(anonymous) foo) }"#),
        r#"a { background: url("https://example.test/css/a.png" cross-origin(anonymous) foo) }"#
    );
    assert_eq!(
        resolve(r#"a { background: src("a.png" bar) }"#),
        r#"a { background: src("https://example.test/css/a.png" bar) }"#
    );
    // Anything else after the string makes the function invalid.
    for source in [
        r#"a { background: url("a.png" "b.png") }"#,
        r#"a { background: url("a.png" 1x) }"#,
    ] {
        assert_eq!(resolve(source), source);
    }
}

#[test]
fn urls_past_the_allowance_are_emptied() {
    let base = Url::parse("https://example.test/css/print.css").unwrap();
    let source = "a { background: url(a) } b { background: image-set(\"b\" 1x, url(#c) 2x) } \
                  c { mask: src(\"c\" m) url(https://cdn.test/c) }";
    let first_growth = r#"url("https://example.test/css/a")"#.len() - "url(a)".len();
    let emptied = "b { background: image-set(\"\" 1x, url(#c) 2x) } \
                   c { mask: src(\"\" m) url(https://cdn.test/c) }";

    let mut allowance = first_growth + 1;
    let result = absolutize_urls(source, &base, &mut allowance);
    // The overflow is the first URL's growth plus the second's.
    let second_growth = r#""https://example.test/css/b""#.len() - r#""b""#.len();
    assert_eq!(result.overflow, Some(first_growth + second_growth));
    assert_eq!(allowance, 0);
    assert_eq!(
        result.text,
        format!("a {{ background: url(\"https://example.test/css/a\") }} {emptied}")
    );

    // Nothing fits: every relative URL is emptied.
    let mut allowance = first_growth - 1;
    let result = absolutize_urls(source, &base, &mut allowance);
    assert_eq!(result.overflow, Some(first_growth));
    assert_eq!(result.text, format!("a {{ background: url() }} {emptied}"));

    // Enough for every URL: the growth is charged and nothing is emptied.
    let mut allowance = 1024;
    let result = absolutize_urls(source, &base, &mut allowance);
    assert_eq!(result.overflow, None);
    assert_eq!(1024 - allowance, result.text.len() - source.len());
    assert!(!result.text.contains("\"\""));
}

#[test]
fn deeply_nested_blocks_are_skipped_without_recursion() {
    // Within the bound, URLs at every depth resolve.
    let source = format!(
        "{}url(a){}",
        "(".repeat(MAX_URL_BLOCK_DEPTH),
        ")".repeat(MAX_URL_BLOCK_DEPTH)
    );
    assert!(resolve(&source).contains(r#"url("https://example.test/css/a")"#));

    // Past it, the block is left as written and the URLs after it resolve.
    for (open, close) in [("(", ")"), ("[", "]"), ("{", "}"), ("f(", ")")] {
        let unclosed = format!("{}url(a)", open.repeat(200_000));
        assert_eq!(resolve(&unclosed), unclosed);
        let closed = format!(
            "{}url(a){} b {{ background: url(b) }}",
            open.repeat(MAX_URL_BLOCK_DEPTH + 1),
            close.repeat(MAX_URL_BLOCK_DEPTH + 1)
        );
        assert_eq!(
            resolve(&closed),
            closed.replace("url(b)", r#"url("https://example.test/css/b")"#)
        );
        // A URL right after the skipped block keeps the block intact.
        let adjacent = format!(
            "{}url(a){}url(b){}",
            open.repeat(MAX_URL_BLOCK_DEPTH + 1),
            close,
            close.repeat(MAX_URL_BLOCK_DEPTH)
        );
        assert_eq!(
            resolve(&adjacent),
            adjacent.replace("url(b)", r#"url("https://example.test/css/b")"#)
        );
    }
}
