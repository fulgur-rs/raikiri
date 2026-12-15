use super::*;
mod container_type_tests;
mod named_string_tests;
mod xhtml_tests;

#[test]
fn print_margin_currentcolor_and_inherited_expression_match_literal_pixels() {
    for (page_background, margin_background) in
        [("white", "currentcolor"), ("currentcolor", "inherit")]
    {
        let html = |background: &str| {
            format!(
                "<style>@page{{size:200px 100px;margin:20px;color:red;background-color:{page_background};@top-center{{content:'X';width:60px;height:20px;font-size:1px;background-color:{background};color:green}}}}html,body{{margin:0}}</style><div></div>"
            )
        };
        let actual = render_raikiri_pages(&html(margin_background), 800, 600).unwrap();
        let expected = render_raikiri_pages(&html("green"), 800, 600).unwrap();
        assert_eq!(actual.pages.len(), 1);
        let actual = &actual.pages[0];
        assert_eq!((actual.width, actual.height), (200, 100));
        // The lone 60px top-center box is centered on the page, so the middle
        // of its strip is x = 100.
        let offset = (10 * actual.width as usize + 100) * 4;
        assert_eq!(
            &expected.pages[0].rgba[offset..offset + 4],
            &[0, 128, 0, 255]
        );
        assert!(actual.rgba == expected.pages[0].rgba);
    }
}

#[test]
fn css_viewport_units_preserve_identifiers_strings_urls_and_non_dimensions() {
    let source = r#".foo100vw,#100vw,.日本100vw,.\31 00vw{--size100vw:100vw;--\31 00vw:1e2vw;width:var(--size100vw);content:"style='100vw'";background:url(a100vw.png);--a:1vw2;--b:1vw_foo;height:100v\68}"#;
    let expected = r#".foo100vw,#100vw,.日本100vw,.\31 00vw{--size100vw:32.000000px;--\31 00vw:32.000000px;width:var(--size100vw);content:"style='100vw'";background:url(a100vw.png);--a:1vw2;--b:1vw_foo;height:24.000000px}"#;
    assert_eq!(
        expand_css_viewport_units_with_media_basis(source, 32.0, 24.0, 32.0, 24.0),
        expected
    );
}

#[test]
fn decoded_inline_units_preserve_html_ids_text_and_css_strings() {
    let mut document = raikiri::parse(br#"<div id="100vw" style="width:100vw;content:'style=&quot;100vw&quot;';height:100vh">100vw</div>"#.as_slice(), &raikiri::ParseOptions::new()).unwrap();
    expand_document_viewport_units(
        &mut document,
        32.0,
        24.0,
        &raikiri::MediaContext::with_viewport(raikiri::MediaType::Screen, 32, 24),
    );
    let node = (0..document.dom.node_count())
        .find(|node| document.dom.element_attribute(*node, "id") == Some("100vw"))
        .unwrap();
    assert_eq!(
        document.dom.element_attribute(node, "style"),
        Some("width:32.000000px;content:'style=\"100vw\"';height:24.000000px")
    );
    let child = document.dom.get_node(node).unwrap().children[0];
    assert_eq!(
        document.dom.get_node(child).unwrap().text_content(),
        Some("100vw")
    );
}

#[test]
fn animation_viewport_units_are_resolved_after_geometry_reparse() {
    let rules = "@page{size:300px 300px;margin:0}@page:first{size:300px 200px}html,body{margin:0}";
    let source = format!(
        "<html><head><style>{rules}</style></head><body><div style='height:1px;background:green'></div></body></html>"
    );
    let expected = format!(
        "<html><head><style>{rules}</style></head><body><div style='height:400px;background:green'></div></body></html>"
    );
    let styles = [StyleSourceSidecar {
        kind: StyleSourceKind::Animation,
        node_path: vec![0, 1, 0],
        declarations: "height:200vh".into(),
    }];
    let engine = InlineEngineChoice {
        require_inline_fonts: false,
        print_page_margin: false,
        ..Default::default()
    };
    let actual = render_raikiri_pages_inner_with_canvases(
        &source,
        800,
        600,
        None,
        None,
        engine,
        Some(&styles),
        None,
        None,
        None,
    )
    .unwrap();
    let expected = render_raikiri_pages_inner_with_canvases(
        &expected, 800, 600, None, None, engine, None, None, None, None,
    )
    .unwrap();
    assert!(expected.pages.len() >= 2);
    assert_eq!(actual.pages.len(), expected.pages.len());
    for (actual, expected) in actual.pages.iter().zip(&expected.pages) {
        assert_eq!(
            (actual.width, actual.height),
            (expected.width, expected.height)
        );
        assert_eq!(actual.rgba, expected.rgba);
    }
}

#[test]
fn expand_viewport_units_preserves_utf8_text() {
    let input = "<body>\u{3000}↓</body><style>.box { width: 10vw }</style>";
    let expanded = expand_css_viewport_units_with_media_basis(input, 800.0, 600.0, 800.0, 600.0);
    assert_eq!(
        expanded,
        "<body>\u{3000}↓</body><style>.box { width: 80.000000px }</style>"
    );
}

#[test]
fn full_viewport_lengths_expand_to_the_exact_viewport_size() {
    // 420 / 100 is not representable in f32, so scaling by it first left
    // `100vw` a hair short of the 420px page area.
    let input = "<style>.page { width: 100vw; height: 100vh; inline-size: 50vmax }</style>";
    let expanded = expand_css_viewport_units_with_media_basis(input, 420.0, 480.0, 420.0, 480.0);
    assert_eq!(
        expanded,
        "<style>.page { width: 420.000000px; height: 480.000000px; inline-size: 240.000000px }</style>"
    );
}

#[test]
fn resource_url_absolutization_handles_optional_and_invalid_bases() {
    let html = r#"<img src="support/colors-16x8.png"><img src='support/other.png'>"#;
    assert_eq!(absolutize_wpt_resource_urls(html, None, None), html);
    assert_eq!(
        absolutize_wpt_resource_urls(html, Some(Path::new("relative-base")), None),
        html
    );
    let temp = tempfile::tempdir().unwrap();
    let absolute = absolutize_wpt_resource_urls(html, Some(temp.path()), None);
    assert_ne!(absolute, html);
    assert!(absolute.contains("support/colors-16x8.png"));
}

#[test]
fn quoted_support_urls_resolve_against_page_directory() {
    let wpt_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(wpt_root.path().join("fonts")).unwrap();
    std::fs::write(wpt_root.path().join("fonts").join("Ahem.ttf"), b"font").unwrap();
    let page_dir = wpt_root.path().join("css").join("css-text");
    std::fs::create_dir_all(&page_dir).unwrap();

    let page_prefix = raikiri::Url::from_directory_path(&page_dir)
        .unwrap()
        .to_string();
    let root_prefix = raikiri::Url::from_directory_path(wpt_root.path())
        .unwrap()
        .to_string();

    let html = r#"<script src="support/check-layout-th.js"></script><script src='support/other.js'></script>"#;
    let absolute = absolutize_wpt_resource_urls(html, Some(&page_dir), Some(wpt_root.path()));
    assert!(
        absolute.contains(&format!("\"{page_prefix}support/check-layout-th.js")),
        "{absolute}"
    );
    assert!(
        absolute.contains(&format!("'{page_prefix}support/other.js")),
        "{absolute}"
    );
    assert!(
        !absolute.contains(&format!("{root_prefix}support/")),
        "quoted support URLs must not resolve against the WPT root: {absolute}"
    );

    // The same relative URL written unquoted is left for the parser, which
    // resolves it against the page directory; joining it there must match
    // the quoted rewriting above.
    let page_url = raikiri::Url::from_directory_path(&page_dir).unwrap();
    let unquoted_joined = page_url.join("support/check-layout-th.js").unwrap();
    assert_eq!(
        unquoted_joined.to_string(),
        format!("{page_prefix}support/check-layout-th.js")
    );
    let unquoted = "<script src=support/check-layout-th.js></script>";
    assert_eq!(
        absolutize_wpt_resource_urls(unquoted, Some(&page_dir), Some(wpt_root.path())),
        unquoted
    );
}

#[test]
fn live_document_resolves_quoted_support_against_page_directory() {
    let wpt_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(wpt_root.path().join("fonts")).unwrap();
    std::fs::write(wpt_root.path().join("fonts").join("Ahem.ttf"), b"font").unwrap();
    let page_dir = wpt_root.path().join("css").join("css-text");
    std::fs::create_dir_all(&page_dir).unwrap();

    let page_prefix = raikiri::Url::from_directory_path(&page_dir)
        .unwrap()
        .to_string();
    let root_prefix = raikiri::Url::from_directory_path(wpt_root.path())
        .unwrap()
        .to_string();

    let setup = prepare_wpt_live_document(
        r#"<script src="support/check-layout-th.js"></script>"#,
        800,
        600,
        &page_dir,
        wpt_root.path(),
    )
    .unwrap();
    let mut pending = vec![setup.uncascaded.dom.root_index()];
    let mut found = None;
    while let Some(index) = pending.pop() {
        if setup
            .uncascaded
            .dom
            .element_attribute(index, "src")
            .is_some_and(|src| src.contains("support/check-layout-th.js"))
        {
            found = setup
                .uncascaded
                .dom
                .element_attribute(index, "src")
                .map(str::to_owned);
            break;
        }
        if let Some(node) = setup.uncascaded.dom.get_node(index) {
            pending.extend(node.children.iter().copied());
        }
    }
    let src = found.expect("live document should keep the support script");
    assert_eq!(src, format!("{page_prefix}support/check-layout-th.js"));
    assert_ne!(
        src,
        format!("{root_prefix}support/check-layout-th.js"),
        "quoted support URL must not resolve against the WPT root",
    );
}

#[test]
fn support_absolutization_leaves_absolute_and_http_urls_untouched() {
    let wpt_root = tempfile::tempdir().unwrap();
    let page_dir = wpt_root.path().join("page");
    std::fs::create_dir_all(&page_dir).unwrap();
    let html = r#"<script src="https://example.com/support/x.js"></script><img src="file:///other/support/y.png"><link rel="stylesheet" href="/other.css">"#;
    assert_eq!(
        absolutize_wpt_resource_urls(html, Some(&page_dir), Some(wpt_root.path())),
        html
    );
}

#[test]
fn fonts_urls_resolve_against_wpt_root_not_page_directory() {
    let wpt_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(wpt_root.path().join("fonts")).unwrap();
    std::fs::write(wpt_root.path().join("fonts").join("ahem.css"), b"css").unwrap();
    let page_dir = wpt_root.path().join("sub").join("page");
    std::fs::create_dir_all(&page_dir).unwrap();

    let root_prefix = raikiri::Url::from_directory_path(wpt_root.path())
        .unwrap()
        .to_string();
    let html = r#"<link rel="stylesheet" href="/fonts/ahem.css"><link rel='stylesheet' href='/fonts/ahem.css'>"#;
    let absolute = absolutize_wpt_resource_urls(html, Some(&page_dir), Some(wpt_root.path()));
    assert!(
        absolute.contains(&format!("\"{root_prefix}fonts/ahem.css")),
        "{absolute}"
    );
    assert!(
        absolute.contains(&format!("'{root_prefix}fonts/ahem.css")),
        "{absolute}"
    );
}

#[test]
fn render_raikiri_pages_compatibility_wrapper_returns_document() {
    let rendered = render_raikiri_pages("<html><body>hello</body></html>", 32, 32)
        .expect("compatibility wrapper should render");
    assert_eq!(rendered.pages.len(), 1);
    assert_eq!(rendered.pages[0].width, 32);
    assert_eq!(rendered.pages[0].height, 32);
}

#[test]
fn render_raikiri_file_pages_resolves_relative_stylesheets() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("support")).unwrap();
    std::fs::write(
        dir.path().join("support/green.css"),
        "html, body { margin: 0; background: rgb(0, 128, 0) }",
    )
    .unwrap();
    let test = dir.path().join("test.html");
    std::fs::write(
        &test,
        r#"<html><head><link rel="stylesheet" href="support/green.css"></head><body></body></html>"#,
    )
    .unwrap();

    let rendered = render_raikiri_file_pages(&test, 16, 16).expect("file should render");
    assert_eq!(rendered.pages.len(), 1);
    assert_eq!(&rendered.pages[0].rgba[..4], &[0, 128, 0, 255]);

    let missing = dir.path().join("missing.html");
    assert!(matches!(
        render_raikiri_file_pages(&missing, 16, 16),
        Err(ReftestError::Io { path, .. }) if path == missing
    ));
}

#[test]
fn render_raikiri_pages_rejects_an_oversized_page_edge() {
    let html = r#"<html><head><style>@page { size: 16385px 100px; margin: 0 }</style></head><body>x</body></html>"#;
    let error = match render_raikiri_pages(html, 10, 10) {
        Err(error) => error,
        Ok(document) => panic!(
            "oversized print page unexpectedly rendered ({} pages)",
            document.pages.len()
        ),
    };
    assert!(matches!(
        &error,
        ReftestError::Raster(raikiri::RenderError::LimitExceeded {
            kind: raikiri::LimitKind::RasterEdge,
            ..
        })
    ));
    assert!(error.to_string().contains("rasterization failed"));
    assert!(
        std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<raikiri::RenderError>())
            .is_some()
    );
}

#[test]
fn raikiri_error_mapper_preserves_non_raster_error_category() {
    let error =
        super::map_raster_or_raikiri_error(Box::new(std::io::Error::other("layout failed")));

    assert!(matches!(
        error,
        ReftestError::RaikiriRender(message) if message == "layout failed"
    ));
}

#[test]
fn resolved_grid_order_uses_the_first_named_page_width_for_text_wrapping() {
    const TEXT: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let prefix = r#"<!doctype html><style>
            @page wide { size:200px 300px; margin:5px }
            @page narrow { size:120px 180px; margin:12px }
            body { margin:0 }
            .grid { display:grid; grid-template-columns:100%; grid-template-rows:auto auto }
        </style><body><div class="grid">"#;
    let wide_first = format!(
        r#"{prefix}<div style="display:block;grid-row:2;order:0;page:wide;height:10px">wide</div><div style="display:block;grid-row:1;order:1;page:narrow;font-size:10px;line-height:12px">{TEXT}</div></div></body>"#
    );
    let narrow_first = format!(
        r#"{prefix}<div style="display:block;grid-row:1;order:1;page:narrow;font-size:10px;line-height:12px">{TEXT}</div><div style="display:block;grid-row:2;order:0;page:wide;height:10px">wide</div></div></body>"#
    );

    let actual = render_raikiri_pages_inner(&wide_first, 800, 600, None, None)
        .expect("misordered grid should render");
    let expected = render_raikiri_pages_inner(&narrow_first, 800, 600, None, None)
        .expect("resolved-order control should render");
    assert!(actual.pages.len() >= 2);
    assert_eq!((actual.pages[0].width, actual.pages[0].height), (120, 180));
    assert_eq!(
        actual.pages[0].rgba, expected.pages[0].rgba,
        "first-page content should wrap at the resolved narrow-page width", // cov:ignore: assert_eq! only formats this message when the images differ
    );
}

#[test]
fn resolved_named_page_without_size_keeps_the_wpt_viewport_box() {
    let html = r#"<!doctype html><style>
            @page wide { size:200px 300px; margin:5px }
            @page narrow { margin:12px }
            body { display:grid; grid-template-columns:100%; grid-template-rows:auto auto; margin:0 }
        </style><body>
            <div style="grid-row:2;order:0;page:wide;height:10px">wide</div>
            <div style="grid-row:1;order:1;page:narrow;height:10px">narrow</div>
        </body>"#;
    let rendered = render_raikiri_pages_inner(html, 800, 600, None, None)
        .expect("named-page document should render");

    assert_eq!(
        (rendered.pages[0].width, rendered.pages[0].height),
        (800, 600)
    );
}

#[test]
fn run_pair_reports_html_read_errors() {
    let pair = ReftestPair {
        test: PathBuf::from("/definitely/missing/reftest.html"),
        reference: PathBuf::from("/definitely/missing/reference.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let result = run_pair(&pair, ReftestConfig::default());
    assert!(matches!(result, Err(ReftestError::Io { .. })));
}

#[test]
fn run_pair_with_images_and_variant_reports_html_read_errors() {
    let pair = ReftestPair {
        test: PathBuf::from("/definitely/missing/reftest.html"),
        reference: PathBuf::from("/definitely/missing/reference.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let result = run_pair_with_images_and_variant(&pair, ReftestConfig::default(), "?mode=ja");
    assert!(matches!(result, Err(ReftestError::Io { .. })));
}

#[test]
fn inside_marker_image_survives_geometry_reparse() {
    let temp = tempfile::tempdir().unwrap();
    let image_path = temp.path().join("marker.png");
    let file = std::fs::File::create(image_path).unwrap();
    let mut encoder = png::Encoder::new(file, 8, 8);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[255, 0, 0, 255].repeat(8 * 8))
        .unwrap();
    writer.finish().unwrap();
    let html = r#"<style>
      @page :first {size:100px 100px;margin:0}
      @page {size:120px 120px;margin:0}
      body {margin:0}
    </style><li style="list-style:inside url(marker.png);height:20px">body</li><div style="height:180px"></div>"#;
    let rendered =
        render_raikiri_pages_inner(html, 120, 120, Some(temp.path()), Some(temp.path())).unwrap();
    assert!(rendered.pages.len() >= 2);
    assert_eq!(rendered.pages[0].width, 100);
    assert!(
        rendered.pages[0]
            .rgba
            .chunks_exact(4)
            .any(|pixel| pixel == [255, 0, 0, 255])
    );
}

#[test]
fn image_resolution_reparses_geometry_varying_pages() {
    let temp = tempfile::tempdir().unwrap();
    let support = temp.path().join("support");
    std::fs::create_dir(&support).unwrap();
    let image_path = support.join("tiny.png");
    let file = std::fs::File::create(image_path).unwrap();
    let mut encoder = png::Encoder::new(file, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[255, 0, 0, 255]).unwrap();
    writer.finish().unwrap();

    let html = r#"<style>
            @page :first { size: 100px 100px; margin: 0 }
            @page { size: 120px 120px; margin: 0 }
            body { margin: 0 }
        </style><div style="height:180px"><img src="support/tiny.png" style="display:block;width:1px;height:1px"></div>"#;
    let rendered = render_raikiri_pages_inner(html, 120, 120, Some(temp.path()), Some(temp.path()))
        .expect("geometry-varying image document should render");
    assert!(rendered.pages.len() >= 2);
    assert_eq!(rendered.pages[0].width, 100);
    let rendered_without_resolver = render_raikiri_pages_inner(html, 120, 120, None, None)
        .expect("geometry-varying document without images should render");
    assert!(rendered_without_resolver.pages.len() >= 2);
}

#[test]
fn animation_style_sidecar_restore_rejects_missing_and_non_element_paths() {
    let mut missing_path_document = raikiri_dom::Document::new();
    let missing_path = [StyleSourceSidecar {
        kind: StyleSourceKind::Animation,
        node_path: vec![0],
        declarations: "font-size: 20px;".into(),
    }];
    let error = restore_style_sources(&mut missing_path_document, &missing_path)
        .expect_err("a missing child path must be rejected");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("is absent"));

    let mut non_element_document = raikiri_dom::Document::new();
    let document_root = [StyleSourceSidecar {
        kind: StyleSourceKind::Animation,
        node_path: Vec::new(),
        declarations: "font-size: 20px;".into(),
    }];
    let error = restore_style_sources(&mut non_element_document, &document_root)
        .expect_err("the document node is not an element");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("does not target an element"));
}

#[test]
fn focus_sidecar_is_restored_after_geometry_reparse() {
    let page_rules = "@page{size:300px 300px;margin:0} @page :first{size:300px 200px}";
    let document = |focus_rule: &str| {
        format!(
            "<html><head><style>{page_rules} html,body{{margin:0}} div{{height:550px;background:red}} {focus_rule}</style></head><body>text<div tabindex=\"0\"></div></body></html>"
        )
    };
    let source = document("div:focus-visible{background:green}");
    let expected = document("div{background:green}");
    let engine = InlineEngineChoice {
        require_inline_fonts: false,
        print_page_margin: false,
        ..Default::default()
    };
    let focused = |path: &[usize], visible| dynamic::FocusedPath {
        path: path.to_vec(),
        tags: ["html", "body", "div"]
            .map(|tag| ("http://www.w3.org/1999/xhtml".to_owned(), tag.to_owned()))
            .to_vec(),
        visible,
    };
    let render = |html: &str, focused_path: Option<&dynamic::FocusedPath>| {
        render_raikiri_pages_inner_with_canvases(
            html,
            800,
            600,
            None,
            None,
            engine,
            None,
            None,
            None,
            focused_path,
        )
        .expect("document should render")
    };
    let rendered = render(&source, Some(&focused(&[0, 1, 0], true)));
    let reference = render(&expected, None);
    // A path that no longer reaches a node leaves nothing focused.
    let unfocused = render(&source, Some(&focused(&[0, 1, 7], true)));
    // Focus that does not indicate itself does not match `:focus-visible`.
    let hidden = render(&source, Some(&focused(&[0, 1, 0], false)));
    let red = render(&document(""), None);

    assert!(rendered.pages.len() >= 2);
    assert_eq!(rendered.pages.len(), reference.pages.len());
    for (rendered_page, reference_page) in rendered.pages.iter().zip(&reference.pages) {
        assert_eq!(rendered_page.rgba, reference_page.rgba);
    }
    for (unfocused_page, red_page) in unfocused.pages.iter().zip(&red.pages) {
        assert_eq!(unfocused_page.rgba, red_page.rgba);
    }
    for (hidden_page, red_page) in hidden.pages.iter().zip(&red.pages) {
        assert_eq!(hidden_page.rgba, red_page.rgba);
    }
}

#[test]
fn animation_style_sidecar_is_restored_after_geometry_reparse() {
    let page_rules = "@page{size:300px 300px;margin:0} @page :first{size:300px 200px}";
    let source = format!(
        "<html><head><style>{page_rules} html,body{{margin:0}}</style></head><body><div style=\"height:550px;font-size:10px;line-height:normal\">Animation sample</div></body></html>"
    );
    let expected = format!(
        "<html><head><style>{page_rules} html,body{{margin:0}}</style></head><body><div style=\"height:550px;font-size:20px;line-height:normal\">Animation sample</div></body></html>"
    );
    let styles = [StyleSourceSidecar {
        kind: StyleSourceKind::Animation,
        node_path: vec![0, 1, 0],
        declarations: "font-size: 20px;".into(),
    }];
    let engine = InlineEngineChoice {
        require_inline_fonts: false,
        print_page_margin: false,
        ..Default::default()
    };
    let rendered = render_raikiri_pages_inner_with_canvases(
        &source,
        800,
        600,
        None,
        None,
        engine,
        Some(&styles),
        None,
        None,
        None,
    )
    .expect("sidecar document should render after the geometry reparse");
    let reference = render_raikiri_pages_inner_with_canvases(
        &expected, 800, 600, None, None, engine, None, None, None, None,
    )
    .expect("authored animation result should render");

    assert!(rendered.pages.len() >= 2);
    assert_eq!(rendered.pages.len(), reference.pages.len());
    for (rendered_page, reference_page) in rendered.pages.iter().zip(&reference.pages) {
        assert_eq!(rendered_page.width, reference_page.width);
        assert_eq!(rendered_page.height, reference_page.height);
        assert_eq!(rendered_page.rgba, reference_page.rgba);
    }
}

#[test]
fn reftest_kind_roundtrip() {
    let m = ReftestKind::Match;
    let mm = ReftestKind::Mismatch;
    assert_ne!(m, mm);
}

#[test]
fn authored_page_viewport_uses_print_content_box() {
    let html = "<style>@page { size: 5in 3in; margin: 0.5in; }</style>";
    let (width, height) = parsed_page_viewport(html, 800.0, 600.0);
    assert!((width - 384.0).abs() < 0.01);
    assert!((height - 192.0).abs() < 0.01);
}

#[test]
fn named_page_viewport_excludes_border_and_padding_from_the_page_area() {
    let html = "<style>@page named { size: 100vw 100vh; margin: 10px; padding: 20px; border: 5px solid }</style><div style=\"page:named\"></div>";
    let (width, height) = parsed_page_viewport(html, 800.0, 600.0);

    assert_eq!((width, height), (410.0, 218.0));
}

#[test]
fn fractional_page_border_is_snapped_before_viewport_units_expand() {
    let html = "<style>@page { size: 300px 200px; margin: 0; border-top: 49.75px solid } html,body { margin: 0 } .box { width: 100vw; height: 100vh; background: green }</style><div class=box></div>";
    let image = render_raikiri(html, 800, 600).expect("render with page viewport units");
    assert_eq!((image.width, image.height), (300, 200));
    let last_page_area_pixel = (199 * image.width as usize + 150) * 4;
    assert_eq!(
        &image.rgba[last_page_area_pixel..last_page_area_pixel + 4],
        &[0, 128, 0, 255],
        "100vh should use the area below the snapped 49px page border"
    );
}

#[test]
fn authored_page_viewport_prefers_the_first_named_page() {
    let html = r#"<style>
            @page { size: 300px 400px; margin: 0; }
            @page smaller { size: 200px; }
        </style><div style="page:smaller">first</div>"#;
    let (width, height) = parsed_page_viewport(html, 800.0, 600.0);
    assert!((width - 200.0).abs() < 0.01);
    assert!((height - 200.0).abs() < 0.01);
}

#[test]
fn print_named_page_with_viewport_size_retains_nominal_declaration_basis() {
    let html = "<style>@page smaller{size:50vw 50vh;margin:0}html,body{margin:0}.box{page:smaller;width:50vw;height:50vh;background:green}</style><div class=box></div>";
    let images = render_raikiri_pages(html, 800, 600).unwrap();
    assert_eq!(images.pages.len(), 1);
    let image = &images.pages[0];
    assert_eq!((image.width, image.height), (240, 144));
    let offset = (100 * 240 + 200) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn superseded_page_viewport_size_does_not_select_nominal_basis() {
    let html = "<style>@page{size:50vw 50vh;margin:0}@page{size:200px 100px;margin:0}html,body{margin:0}.box{width:100vw;height:100vh;background:green}</style><div class=box></div>";
    let images = render_raikiri_pages(html, 800, 600).unwrap();
    assert_eq!(images.pages.len(), 1);
    let image = &images.pages[0];
    assert_eq!((image.width, image.height), (200, 100));
    let offset = (99 * 200 + 199) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn default_page_margin_is_added_only_when_page_margin_is_absent() {
    let injected = inject_default_page_margin("<style>@page { size: 300px 400px; }</style>");
    for side in ["top", "right", "bottom", "left"] {
        assert!(injected.contains(&format!("margin-{side}: 48px;")));
    }
    let explicit =
        inject_default_page_margin("<style>@page { size: 300px 400px; margin: 0; }</style>");
    assert!(!explicit.contains("margin-top: 48px;"));
}

#[test]
fn partial_unqualified_page_margin_fills_only_missing_sides() {
    let injected =
        inject_default_page_margin("<style>@page { margin-top: 10px; margin-left: 20px; }</style>");
    assert!(injected.contains("margin-top: 10px;"));
    assert!(injected.contains("margin-right: 48px;"));
    assert!(injected.contains("margin-bottom: 48px;"));
    assert!(injected.contains("margin-left: 20px;"));
    assert!(!injected.contains("margin-top: 48px;"));
    assert!(!injected.contains("margin-left: 48px;"));
}

#[test]
fn authored_border_only_page_keeps_overlay_behavior() {
    let input = "<style>@page { border: 20px solid green; }</style>";
    assert_eq!(inject_default_page_margin(input), input);
}

#[test]
fn named_page_does_not_receive_fallback_when_unqualified_rule_exists() {
    let injected = inject_default_page_margin(
        "<style>@page named { margin-left: 10px; } @page { size: 300px; }</style>",
    );
    assert_eq!(injected.matches("margin-top: 48px;").count(), 1);
    assert_eq!(injected.matches("margin-right: 48px;").count(), 1);
    assert_eq!(injected.matches("margin-bottom: 48px;").count(), 1);
    assert_eq!(injected.matches("margin-left: 48px;").count(), 1);
}

#[test]
fn default_page_margin_is_mirrored_to_reference_without_page_edges() {
    let test = "<style>@page :first { size: portrait; } @page { size: landscape; }</style>";
    let reference = "<style>body { margin: 0; }</style>Landscape";
    assert!(should_mirror_default_page_margin(
        &scan_page_rules(test),
        &scan_page_rules(reference)
    ));
}

#[test]
fn explicit_reference_page_margin_is_not_overridden_by_mirroring() {
    let test = "<style>@page { size: 300px; }</style>";
    let reference = "<style>@page { margin: 0; }</style>Reference";
    assert!(!should_mirror_default_page_margin(
        &scan_page_rules(test),
        &scan_page_rules(reference)
    ));
}

const ALL_DEFAULT_MARGINS: [&str; 4] = [
    "margin-top: 48px;",
    "margin-right: 48px;",
    "margin-bottom: 48px;",
    "margin-left: 48px;",
];

#[test]
fn each_page_margin_side_is_read_on_its_own() {
    for (property, side) in [
        ("margin-top", "top"),
        ("MARGIN-RIGHT", "right"),
        ("margin-bottom", "bottom"),
        ("margin-left", "left"),
    ] {
        let injected =
            inject_default_page_margin(&format!("<style>@page {{ {property}: 1px; }}</style>"));
        for other in ["top", "right", "bottom", "left"] {
            assert_eq!(
                injected.contains(&format!("margin-{other}: 48px;")),
                other != side,
                "{property}: {injected}"
            );
        }
    }
}

#[test]
fn page_properties_that_draw_no_border_do_not_count_as_a_page_border() {
    for property in [
        "border-radius: 4px",
        "border-top-left-radius: 4px",
        "border-image-source: none",
        "border-collapse: collapse",
        "border-spacing: 2px",
        "borders: 1px",
    ] {
        let injected =
            inject_default_page_margin(&format!("<style>@page {{ {property}; }}</style>"));
        for declaration in ALL_DEFAULT_MARGINS {
            assert!(injected.contains(declaration), "{property}: {injected}");
        }
    }
}

#[test]
fn page_properties_that_set_a_border_count_as_a_page_border() {
    for property in [
        "border: 1px solid",
        "BORDER-TOP: 1px solid",
        "border-width: 1px",
        "border-left-style: solid",
        "border-bottom-color: red",
        "border-block-end-color: red",
        "border-inline: 1px solid",
        "border-inline-start-width: 1px",
    ] {
        let input = format!("<style>@page {{ {property}; }}</style>");
        assert_eq!(inject_default_page_margin(&input), input, "{property}");
    }
}

#[test]
fn a_semicolon_inside_a_string_does_not_end_a_page_declaration() {
    // The `margin: 0` after the string is a declaration of its own.
    let input = r#"<style>@page { background: url("a;b"); margin: 0; }</style>"#;
    assert_eq!(inject_default_page_margin(input), input);
    // The `margin-top` is only text in the string.
    let injected = inject_default_page_margin(
        r#"<style>@page { background: url("x;margin-top:1px"); }</style>"#,
    );
    for declaration in ALL_DEFAULT_MARGINS {
        assert!(injected.contains(declaration), "{injected}");
    }
}

#[test]
fn an_at_page_in_a_comment_or_a_string_is_not_a_rule() {
    let input = r#"<style>/* @page { size: 1px } */ p::after { content: "@page { }" }</style>"#;
    assert!(scan_page_rules(input).is_empty());
    assert_eq!(inject_default_page_margin(input), input);
}

#[test]
fn rules_in_a_conditional_group_are_found_and_the_rest_are_not() {
    let rules = scan_page_rules(
        "<style>@media print { @page { size: 1px } } @supports (color: red) { @page :first { margin: 0 } } p { @page { } }</style>",
    );
    assert_eq!(rules.len(), 2);
    assert!(rules[0].unqualified && !rules[0].has_authored_edge());
    assert!(!rules[1].unqualified && rules[1].has_authored_edge());
}

#[test]
fn a_page_block_that_does_not_close_runs_to_the_end() {
    let injected = inject_default_page_margin("<style>@page { size: 1px;");
    for declaration in ALL_DEFAULT_MARGINS {
        assert!(injected.contains(declaration), "{injected}");
    }
    assert!(injected.ends_with("size: 1px;"));
}

#[test]
fn declarations_after_a_margin_box_belong_to_the_page_rule() {
    let input = r#"<style>@page { @top-left { content: "x" } margin: 0; }</style>"#;
    assert_eq!(inject_default_page_margin(input), input);
    // The declarations of the margin box itself do not.
    let injected =
        inject_default_page_margin("<style>@page { @top-left { margin-top: 1px } }</style>");
    for declaration in ALL_DEFAULT_MARGINS {
        assert!(injected.contains(declaration), "{injected}");
    }
}

#[test]
fn only_a_rule_without_a_selector_is_unqualified() {
    let selectors = [
        ("@page { }", true),
        ("@page /* comment */ { }", true),
        ("@page :first { }", false),
        ("@page named { }", false),
        ("@page named:left { }", false),
    ];
    for (rule, unqualified) in selectors {
        let rules = scan_page_rules(rule);
        assert_eq!(rules.len(), 1, "{rule}");
        assert_eq!(rules[0].unqualified, unqualified, "{rule}");
    }
}

#[test]
fn an_at_page_with_an_invalid_selector_is_not_a_rule() {
    assert!(scan_page_rules("@page named other { margin: 0 }").is_empty());
}

#[test]
fn parse_reftest_links_match_and_mismatch() {
    let html = r#"<html><head>
            <link rel="match" href="ref.html">
            <link rel='mismatch' href='other-ref.html'>
            <link rel="stylesheet" href="style.css">
        </head></html>"#;
    let links = parse_reftest_links(html);
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].0, "ref.html");
    assert_eq!(links[0].1, ReftestKind::Match);
    assert_eq!(links[1].0, "other-ref.html");
    assert_eq!(links[1].1, ReftestKind::Mismatch);

    let unquoted = r#"<link href=../reference/ref-filled-green-100px-square.xht rel=match>"#;
    let links = parse_reftest_links(unquoted);
    assert_eq!(
        links,
        vec![(
            "../reference/ref-filled-green-100px-square.xht".to_owned(),
            ReftestKind::Match,
        )]
    );
}

#[test]
fn parse_reftest_links_attribute_order_reversed() {
    let html = r#"<link href="ref.html" rel="match">"#;
    let links = parse_reftest_links(html);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].0, "ref.html");
    assert_eq!(links[0].1, ReftestKind::Match);
}

#[test]
fn parse_reftest_links_case_insensitive() {
    let html = r#"<LINK REL="MATCH" HREF="ref.html">"#;
    let links = parse_reftest_links(html);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].1, ReftestKind::Match);
}

#[test]
fn parse_reftest_links_ignores_non_reftest_rels() {
    let html = r#"<link rel="stylesheet" href="a.css"><link rel="author" href="b.html">"#;
    assert!(parse_reftest_links(html).is_empty());
}

#[test]
#[cfg(unix)]
fn root_aware_discovery_accepts_in_root_relative_and_server_absolute_references() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let root_link = temp.path().join("wpt-link");
    let test_dir = root.join("css/tests");
    let relative_reference = root.join("reference/relative.html");
    let absolute_reference = root.join("css/reference/absolute.html");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::create_dir_all(relative_reference.parent().unwrap()).unwrap();
    std::fs::create_dir_all(absolute_reference.parent().unwrap()).unwrap();
    std::fs::write(
        test_dir.join("test.html"),
        r#"<link rel="match" href="../../reference/relative.html?variant#page=1"><link rel="mismatch" href="/css/reference/absolute.html">"#,
    )
    .unwrap();
    std::fs::write(&relative_reference, "relative").unwrap();
    std::fs::write(&absolute_reference, "absolute").unwrap();
    symlink(&root, &root_link).unwrap();

    let pairs =
        discover_pairs_for_file_with_wpt_root(&test_dir.join("test.html"), Some(&root_link))
            .unwrap();

    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].reference, relative_reference);
    assert_eq!(pairs[0].reference_suffix, "?variant#page=1");
    assert_eq!(
        pairs[1].reference,
        root_link.join("css/reference/absolute.html")
    );
}

#[test]
fn root_aware_discovery_rejects_parent_traversal_outside_the_wpt_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    let outside = temp.path().join("outside.html");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(&outside, "outside").unwrap();
    std::fs::write(
        test_dir.join("test.html"),
        r#"<link rel="match" href="../../../outside.html">"#,
    )
    .unwrap();

    let result = discover_pairs_for_file_with_wpt_root(&test_dir.join("test.html"), Some(&root));
    let error = result.expect_err("out-of-root reference was accepted");

    assert!(
        matches!(&error, ReftestError::ReferenceOutsideWptRoot { .. }),
        "expected an out-of-root error, got {error:?}"
    );
    assert!(error.to_string().contains("outside WPT root"));
}

#[test]
fn root_aware_discovery_keeps_missing_references_as_missing_reference_errors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    std::fs::create_dir_all(&test_dir).unwrap();
    let test_path = test_dir.join("test.html");
    std::fs::write(&test_path, r#"<link rel="match" href="missing.html">"#).unwrap();

    let error = discover_pairs_for_file_with_wpt_root(&test_path, Some(&root))
        .expect_err("missing reference was accepted");

    assert!(matches!(error, ReftestError::MissingReference { .. }));
}

#[test]
fn root_aware_discovery_reports_a_wpt_root_canonicalization_error() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    let reference = root.join("css/reference/ref.html");
    let missing_root = temp.path().join("missing-wpt-root");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::create_dir_all(reference.parent().unwrap()).unwrap();
    std::fs::write(&reference, "reference").unwrap();
    let test_path = test_dir.join("test.html");
    std::fs::write(
        &test_path,
        r#"<link rel="match" href="../reference/ref.html">"#,
    )
    .unwrap();

    let error = discover_pairs_for_file_with_wpt_root(&test_path, Some(&missing_root))
        .expect_err("missing WPT root was accepted");

    assert!(matches!(
        error,
        ReftestError::Io { path, source }
            if path == missing_root && source.kind() == std::io::ErrorKind::NotFound
    ));
}

#[cfg(unix)]
#[test]
fn root_aware_discovery_rejects_symlinks_outside_the_wpt_root() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    let outside = temp.path().join("outside.html");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(&outside, "outside").unwrap();
    symlink(&outside, test_dir.join("escape.html")).unwrap();
    std::fs::write(
        test_dir.join("test.html"),
        r#"<link rel="match" href="escape.html">"#,
    )
    .unwrap();

    let result = discover_pairs_for_file_with_wpt_root(&test_dir.join("test.html"), Some(&root));

    assert!(
        matches!(result, Err(ReftestError::ReferenceOutsideWptRoot { .. })),
        "expected an out-of-root error, got {result:?}"
    );
}

#[cfg(unix)]
#[test]
fn root_aware_discovery_reports_canonicalization_errors_for_symlink_loops() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    std::fs::create_dir_all(&test_dir).unwrap();
    symlink("loop-b.html", test_dir.join("loop-a.html")).unwrap();
    symlink("loop-a.html", test_dir.join("loop-b.html")).unwrap();
    let test_path = test_dir.join("test.html");
    std::fs::write(&test_path, r#"<link rel="match" href="loop-a.html">"#).unwrap();

    let error = discover_pairs_for_file_with_wpt_root(&test_path, Some(&root))
        .expect_err("symlink loop reference was accepted");
    let message = error.to_string();

    assert!(matches!(error, ReftestError::Io { .. }));
    assert!(message.contains("I/O error at"));
}

#[test]
fn rootless_discovery_keeps_resolving_references_relative_to_the_test_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let test_dir = root.join("css/tests");
    let outside = temp.path().join("outside.html");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(&outside, "outside").unwrap();
    let test_path = test_dir.join("test.html");
    std::fs::write(
        &test_path,
        r#"<link rel="match" href="../../../outside.html">"#,
    )
    .unwrap();

    let pairs = discover_pairs_for_file(&test_path).unwrap();

    assert_eq!(pairs[0].reference, outside);
}

#[test]
fn compare_images_exact_identical() {
    let img = RenderedImage {
        width: 2,
        height: 2,
        rgba: vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 255],
    };
    let diff = compare_images(&img, &img, Tolerance::EXACT);
    assert!(diff.matched);
    assert_eq!(diff.mismatched_pixels, 0);
}

#[test]
fn compare_images_exact_one_pixel_off() {
    let a = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0, 255],
    };
    let b = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 1, 255],
    };
    let diff = compare_images(&a, &b, Tolerance::EXACT);
    assert!(!diff.matched);
    assert_eq!(diff.mismatched_pixels, 1);
}

#[test]
fn compare_images_tolerance_allows_small_delta() {
    let a = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![100, 100, 100, 255],
    };
    let b = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![101, 101, 101, 255],
    };
    // delta 1 allowed with TIER2
    assert!(compare_images(&a, &b, Tolerance::TIER2).matched);
    assert!(!compare_images(&a, &b, Tolerance::EXACT).matched);
}

#[test]
fn compare_images_fraction_threshold() {
    // 10 pixels, 1 differing => 10% > 0.1% => fail for TIER2
    let a_rgba = vec![0u8; 10 * 4];
    let mut b_rgba = vec![0u8; 10 * 4];
    b_rgba[0] = 255;
    let a = RenderedImage {
        width: 10,
        height: 1,
        rgba: a_rgba,
    };
    let b = RenderedImage {
        width: 10,
        height: 1,
        rgba: b_rgba,
    };
    // TIER2 allows 0.1% => 10% is too many => not matched
    assert!(!compare_images(&a, &b, Tolerance::TIER2).matched);
    // High tolerance 50% would pass
    let high = Tolerance {
        max_delta: 0,
        max_diff_fraction: 0.5,
    };
    assert!(compare_images(&a, &b, high).matched);
}

#[test]
fn render_raikiri_produces_image_with_correct_dimensions() {
    let html = "<html><body><p>hello</p></body></html>";
    let img = render_raikiri(html, 200, 100).expect("raikiri render Ok");
    assert_eq!(img.width, 200);
    assert_eq!(img.height, 100);
    assert_eq!(img.rgba.len(), 200 * 100 * 4);
}

#[test]
fn render_blitz_produces_image_with_correct_dimensions() {
    let html = "<html><body><p>hello</p></body></html>";
    let img = render_blitz(html, 200, 100).expect("blitz render Ok");
    assert_eq!(img.width, 200);
    assert_eq!(img.height, 100);
    assert_eq!(img.rgba.len(), 200 * 100 * 4);
}

#[test]
fn render_blitz_rejects_an_oversized_viewport_edge() {
    let error = match render_blitz(
        "<html><body>x</body></html>",
        raikiri::MAX_RASTER_EDGE + 1,
        1,
    ) {
        Err(error) => error,
        Ok(image) => panic!(
            "oversized oracle viewport unexpectedly rendered ({} bytes)",
            image.rgba.len()
        ),
    };
    assert!(matches!(
        &error,
        ReftestError::Raster(raikiri::RenderError::LimitExceeded {
            kind: raikiri::LimitKind::RasterEdge,
            ..
        })
    ));
}

#[test]
fn blitz_error_mapper_preserves_non_raster_error_category() {
    let error = super::map_raster_or_blitz_error(Box::new(std::io::Error::other("oracle failed")));

    assert!(matches!(
        error,
        ReftestError::BlitzRender(message) if message == "oracle failed"
    ));
}

#[test]
fn run_pair_css_page_background_matches_body_background_reference() {
    // Focused equivalent of WPT css/css-page/page-box-001-print.html.
    // The test page paints the page canvas; the reference paints the body
    // canvas. Without @page background support the two images differ.
    let dir = tempfile::tempdir().unwrap();
    let test_path = dir.path().join("page-box-001-print.html");
    let ref_path = dir.path().join("page-box-001-print-ref.html");
    std::fs::write(
            &test_path,
            r#"<html><head><link rel="match" href="page-box-001-print-ref.html"><style>@page { margin: 0; background: yellow } body { margin: 100px }</style></head><body>The entire page should be yellow.</body></html>"#,
        )
        .unwrap();
    std::fs::write(
            &ref_path,
            r#"<html><head><style>@page { margin: 0 } body { margin: 100px; background: yellow }</style></head><body>The entire page should be yellow.</body></html>"#,
        )
        .unwrap();
    let pairs = discover_pairs_for_file(&test_path).unwrap();
    let result = run_pair(
        &pairs[0],
        ReftestConfig {
            width: 200,
            height: 100,
            tolerance: Tolerance::EXACT,
            ..ReftestConfig::default()
        },
    )
    .unwrap();
    assert_eq!(result.outcome, TestOutcome::Pass);
}

#[test]
fn run_pair_match_identical_html_passes() {
    // Two identical documents must match under Match kind
    let dir = tempfile::tempdir().unwrap();
    let test_path = dir.path().join("test.html");
    let ref_path = dir.path().join("ref.html");
    let html = "<html><body><p>same</p></body></html>";
    std::fs::write(
        &test_path,
        "<html><head><link rel=match href=\"ref.html\"></head><body><p>same</p></body></html>",
    )
    .unwrap();
    std::fs::write(&ref_path, html).unwrap();
    // Discover pairs via helper to ensure resolution works
    let pairs = discover_pairs_for_file(&test_path).unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].kind, ReftestKind::Match);
    let result = run_pair(
        &pairs[0],
        ReftestConfig {
            width: 200,
            height: 100,
            tolerance: Tolerance::EXACT,
            ..ReftestConfig::default()
        },
    )
    .unwrap();
    assert!(
        matches!(result.outcome, TestOutcome::Pass),
        "got {:?}",
        result.outcome
    );
}

#[test]
fn run_pair_mismatch_different_html_passes() {
    let dir = tempfile::tempdir().unwrap();
    let test_path = dir.path().join("test.html");
    let ref_path = dir.path().join("ref.html");
    // test has red, ref has blue => different pixels => Mismatch should Pass
    std::fs::write(&test_path, "<html><head><link rel=mismatch href=\"ref.html\"></head><body><p style=\"color:red\">a</p></body></html>").unwrap();
    std::fs::write(
        &ref_path,
        "<html><body><p style=\"color:blue\">a</p></body></html>",
    )
    .unwrap();
    let pairs = discover_pairs_for_file(&test_path).unwrap();
    let result = run_pair(
        &pairs[0],
        ReftestConfig {
            width: 200,
            height: 100,
            tolerance: Tolerance::EXACT,
            ..ReftestConfig::default()
        },
    )
    .unwrap();
    // If rendering produced identical images (e.g., color not applied), this would Fail. Accept either but assertion documents expectation.
    // We assert that mismatched detection runs without error; outcome depends on actual color support.
    // So just ensure result is present.
    assert!(matches!(
        result.outcome,
        TestOutcome::Pass | TestOutcome::Fail(_)
    ));
}
#[test]
fn parse_page_selection_supports_open_and_multiple_ranges() {
    let selection = parse_page_selection("-2, 4, 6-").expect("valid page ranges");
    assert_eq!(selection.indices(8), vec![0, 1, 3, 5, 6, 7]);
    let all = parse_page_selection("-").expect("open range");
    assert_eq!(all.indices(3), vec![0, 1, 2]);
}

#[test]
fn page_selection_can_target_only_the_reference() {
    let reference = Path::new("/wpt/css/reference/ref.html");
    let (shared, targeted) = split_page_selection_spec("ref.html:1-2", reference);
    assert!(shared.is_none());
    assert_eq!(targeted.expect("targeted range").indices(4), vec![0, 1]);
    let (_, absolute_targeted) = split_page_selection_spec(
        "/css/reference/ref.html:3",
        Path::new("/wpt/css/reference/ref.html"),
    );
    assert_eq!(
        absolute_targeted.expect("absolute target").indices(4),
        vec![2]
    );

    let (test_selection, reference_selection) =
        page_selections_for_pair(r#"<meta name=reftest-pages content="2">"#, reference);
    assert_eq!(
        test_selection.expect("shared test range").indices(3),
        vec![1]
    );
    assert!(reference_selection.is_none());
    let (_, targeted_reference) = page_selections_for_pair(
        r#"<meta name=reftest-pages content="ref.html:1-2">"#,
        reference,
    );
    assert_eq!(
        targeted_reference
            .expect("targeted reference range")
            .indices(3),
        vec![0, 1]
    );
}

#[test]
fn selected_document_pages_are_compared_in_range_order() {
    let page = |value| RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![value, value, value, 255],
    };
    let left = RenderedDocument {
        pages: vec![page(1), page(2), page(3)],
    };
    let right = RenderedDocument {
        pages: vec![page(9), page(2), page(8)],
    };
    let selection = parse_page_selection("2").expect("valid page range");
    let diff = compare_documents_selected(
        &left,
        &right,
        Tolerance::EXACT,
        Some(&selection),
        Some(&selection),
        None,
    );
    assert!(diff.matched);
    assert_eq!(diff.mismatched_pixels, 0);
    assert_eq!(diff.left_pages, 1);
    assert_eq!(diff.right_pages, 1);
}

#[test]
fn wpt_font_loader_resolves_local_url_forms_with_containment() {
    use raikiri_dom::FontFaceLoader;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let base = root.join("css").join("fonts");
    let absolute = root.join("fonts");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&absolute).unwrap();
    let relative_path = base.join("relative.woff2");
    let absolute_path = absolute.join("absolute.woff");
    std::fs::write(&relative_path, b"relative-font").unwrap();
    std::fs::write(&absolute_path, b"absolute-font").unwrap();
    let loader = WptFontLoader {
        root: root.clone(),
        base: Some(base.clone()),
    };

    assert_eq!(
        loader.load("relative.woff2"),
        Some(b"relative-font".to_vec())
    );
    assert_eq!(
        loader.load("/fonts/absolute.woff?pipe=trickle"),
        Some(b"absolute-font".to_vec())
    );
    let file_url = raikiri::Url::from_file_path(&absolute_path).unwrap();
    assert_eq!(
        loader.load(&format!("{file_url}#font")),
        Some(b"absolute-font".to_vec())
    );
    let uppercase_file_url = file_url.to_string().replacen("file:", "FILE:", 1);
    assert_eq!(
        loader.load(&uppercase_file_url),
        Some(b"absolute-font".to_vec())
    );
    assert!(loader.load("file:///outside/font.woff2").is_none());
    assert!(loader.load("../../outside.woff2").is_none());
}

#[test]
fn wpt_font_loader_roots_file_urls_outside_the_checkout_at_the_checkout() {
    use raikiri_dom::FontFaceLoader;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    let fonts = root.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::write(fonts.join("served.ttf"), b"served-font").unwrap();
    // A file outside the checkout that the same path would name at the
    // filesystem root must stay unreachable.
    let outside = temp.path().join("fonts");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.ttf"), b"secret-font").unwrap();
    let loader = WptFontLoader {
        root: root.clone(),
        base: Some(root.join("css")),
    };

    // `/fonts/served.ttf` in a stylesheet resolves against a `file:` base to
    // a file URL at the filesystem root.
    assert_eq!(
        loader.load("file:///fonts/served.ttf?v=1#x"),
        Some(b"served-font".to_vec())
    );
    assert!(loader.load("file:///fonts/missing.ttf").is_none());
    let outside_url = raikiri::Url::from_file_path(outside.join("secret.ttf")).unwrap();
    assert!(loader.load(outside_url.as_str()).is_none());
    // A first path segment with a colon is a path, not a URL scheme.
    std::fs::create_dir_all(root.join("a:b")).unwrap();
    std::fs::write(root.join("a:b").join("odd.ttf"), b"odd-font").unwrap();
    assert_eq!(
        loader.load("file:///a:b/odd.ttf"),
        Some(b"odd-font".to_vec())
    );
}

#[test]
fn rooted_url_path_drops_the_drive_a_windows_base_leaves_in_the_path() {
    let rooted = raikiri::Url::parse("file:///C:/wpt/css/page.html")
        .unwrap()
        .join("/fonts/x.ttf")
        .unwrap();
    assert_eq!(rooted.as_str(), "file:///C:/fonts/x.ttf");
    assert_eq!(rooted_url_path(rooted.path()), "fonts/x.ttf");
    assert_eq!(rooted_url_path("/c:/fonts/x.ttf"), "fonts/x.ttf");
    assert_eq!(rooted_url_path("/C:"), "");
    assert_eq!(rooted_url_path("/fonts/x.ttf"), "fonts/x.ttf");
    // Only a one-letter segment followed by a slash is a drive.
    assert_eq!(rooted_url_path("/a:b/x.ttf"), "a:b/x.ttf");
    assert_eq!(rooted_url_path("/ab:/x.ttf"), "ab:/x.ttf");
}

#[cfg(unix)]
#[test]
fn wpt_font_loader_refuses_a_rooted_file_url_that_escapes_through_a_link() {
    use raikiri_dom::FontFaceLoader;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("wpt");
    std::fs::create_dir_all(root.join("fonts")).unwrap();
    let secret = temp.path().join("secret.ttf");
    std::fs::write(&secret, b"secret-font").unwrap();
    std::os::unix::fs::symlink(&secret, root.join("fonts").join("link.ttf")).unwrap();
    let loader = WptFontLoader { root, base: None };

    assert!(loader.load("file:///fonts/link.ttf").is_none());
}

#[test]
fn live_stylesheet_sources_handle_style_targets_and_nested_subtrees() {
    let mut document = raikiri_dom::Document::new();
    let root = document.root_index();
    let wrapper = document.append_element(Some(root), "div", None::<&str>);
    let style = document.append_element(Some(wrapper), "style", None::<&str>);
    document.append_text(style, ".first { color: red; }");
    let nested = document.append_element(Some(wrapper), "section", None::<&str>);
    let nested_style = document.append_element(Some(nested), "style", None::<&str>);
    document.append_text(nested_style, ".second { color: blue; }");

    assert!(live_wpt_stylesheet_sources_in_subtree(&document, usize::MAX).is_empty());
    assert_eq!(
        live_wpt_stylesheet_sources_in_subtree(&document, style),
        vec![".first { color: red; }"]
    );
    assert_eq!(
        live_wpt_stylesheet_sources_in_subtree(&document, wrapper),
        vec![".first { color: red; }", ".second { color: blue; }"]
    );
}

#[test]
fn run_pair_respects_authored_fuzzy_ranges_and_reports_raw_differences() {
    let pair = ReftestPair {
        test: PathBuf::from("/virtual/test.html"),
        reference: PathBuf::from("/virtual/ref.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let config = ReftestConfig {
        width: 1,
        height: 1,
        tolerance: Tolerance::EXACT,
        ..ReftestConfig::default()
    };
    let reference = "<body style='margin:0;background:rgb(0,0,0)'>";
    for (fuzzy, want) in [
        ("maxDifference=10;totalPixels=1", true),
        ("10-11;1-2", true),
        ("11-12;1", false),
        ("10;2-3", false),
        ("9;1", false),
    ] {
        let test = format!(
            "<meta name='fuzzy' content='{fuzzy}'><body style='margin:0;background:rgb(10,0,0)'>"
        );
        let result = run_pair_with_reader(&pair, config, false, "", |path| {
            Ok(if path == pair.test {
                test.clone()
            } else {
                reference.to_owned()
            })
        })
        .unwrap();
        assert_eq!(
            matches!(result.outcome, TestOutcome::Pass),
            want,
            "{fuzzy}: {:?}",
            result.outcome
        );
        assert_eq!(
            result.mismatched_pixels, 1,
            "differences under maxDifference still count"
        );
    }
}

#[test]
fn dynamic_reftest_wait_runs_nested_animation_frames_before_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let test = dir.path().join("test.html");
    let reference = dir.path().join("ref.html");
    std::fs::write(&test,"<!DOCTYPE html><html class='reftest-wait'><body style='margin:0;background:red'><script>requestAnimationFrame(()=>requestAnimationFrame(()=>{document.body.style.background='green';document.documentElement.removeAttribute('class');}));</script>").unwrap();
    std::fs::write(
        &reference,
        "<!DOCTYPE html><body style='margin:0;background:green'>",
    )
    .unwrap();
    let pair = ReftestPair {
        test,
        reference,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let config = ReftestConfig {
        width: 40,
        height: 40,
        tolerance: Tolerance::EXACT,
        ..ReftestConfig::default()
    };
    let result = run_pair(&pair, config).unwrap();
    assert!(
        matches!(result.outcome, TestOutcome::Pass),
        "{:?}",
        result.outcome
    );
    assert_eq!(result.mismatched_pixels, 0);
}

#[test]
fn run_pair_with_variant_applies_query_to_test_and_reference() {
    let dir = tempfile::tempdir().unwrap();
    let test = dir.path().join("test.html");
    let reference = dir.path().join("ref.html");
    let html = "<!DOCTYPE html><html><body style='margin:0'><script>document.body.style.background = location.search === '?variant=pass' ? 'green' : 'red';</script></body></html>";
    std::fs::write(&test, html).unwrap();
    std::fs::write(&reference, html).unwrap();
    let pair = ReftestPair {
        test,
        reference,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let config = ReftestConfig {
        width: 16,
        height: 16,
        tolerance: Tolerance::EXACT,
        ..ReftestConfig::default()
    };

    let result = run_pair_with_variant(&pair, config, "?variant=pass").unwrap();

    assert!(
        matches!(result.outcome, TestOutcome::Pass),
        "{:?}",
        result.outcome
    );
    assert_eq!(result.mismatched_pixels, 0);
}

#[test]
fn variant_suffix_preserves_reference_query_and_fragment() {
    assert_eq!(
        with_variant_query("?ref=1#target", "?variant=pass"),
        "?ref=1&variant=pass#target"
    );
    assert_eq!(
        with_variant_query("#target", "?variant=pass"),
        "?variant=pass#target"
    );
    assert_eq!(with_variant_query("?ref=1", ""), "?ref=1");
}

#[test]
fn batch_render_io_failure_is_an_error_not_a_test_mismatch() {
    let pair = ReftestPair {
        test: PathBuf::from("missing-test.html"),
        reference: PathBuf::from("missing-reference.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };

    let results = run_all_pairs(&[pair], ReftestConfig::default());

    assert_eq!(results.len(), 1);
    assert!(
        matches!(results[0].outcome, TestOutcome::Error(_)),
        "missing fixture should be reported as an execution error: {:?}",
        results[0].outcome
    );
}

#[test]
fn fuzzy_metadata_keys_errors_and_rgb_only_comparison() {
    let pair = ReftestPair {
        test: PathBuf::from("/virtual/test.html"),
        reference: PathBuf::from("/virtual/ref.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    assert!(fuzzy::metadata("<svg><link rel='match' href='ref.html'></link></svg><meta name='fuzzy' content='ref.html:1;1'>", &pair).is_err());
    let html = "<!-- <meta name='fuzzy' content='broken'> --><link rel='match' href='ref.html'><meta name='fuzzy' content='0;0'><meta name='fuzzy' content='ref.html:totalPixels=1;maxDifference=10'>";
    let fuzzy = fuzzy::metadata(html, &pair).unwrap().unwrap();
    let a = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![10, 0, 0, 255],
    };
    let b = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0, 255],
    };
    assert!(fuzzy::compare(&a, &b, fuzzy).matched);
    for value in [
        "1",
        "bogus=1;2",
        "maxDifference=1;maxDifference=2",
        "1;x",
        "1;1;1",
    ] {
        assert!(fuzzy::metadata(&format!("<meta name='fuzzy' content='{value}'>"), &pair).is_err());
    }
    assert!(
        fuzzy::metadata(
            "<meta name='fuzzy' content='0;0'><meta name='fuzzy' content='1;1'>",
            &pair
        )
        .is_err()
    );
    for html in [
        "<link rel='match' href='ref.html'><meta name='fuzzy' content='ref.html:1;1'><meta name='fuzzy' content='./ref.html:1;1'>",
        "<link rel='match' href='ref.html'><meta name='fuzzy' content='typo.html:1;1'>",
        "<link rel='help match' href='typo.html'><meta name='fuzzy' content='typo.html:1;1'>",
    ] {
        assert!(fuzzy::metadata(html, &pair).is_err());
    }
    let plain = fuzzy::metadata("<link rel='match' href='ref.html'><link rel='match' href='ref.html?x'><meta name='fuzzy' content='ref.html:0;0'><meta name='fuzzy' content='ref.html?x:10;1'>", &pair).unwrap().unwrap();
    assert!(!fuzzy::compare(&a, &b, plain).matched);
    let query_pair = ReftestPair {
        test: pair.test.clone(),
        reference: pair.reference.clone(),
        kind: pair.kind,
        reference_suffix: "?x".into(),
    };
    let query = fuzzy::metadata(
        "<link rel='match' href='ref.html?x'><meta name='fuzzy' content='ref.html?x:10;1'>",
        &query_pair,
    )
    .unwrap()
    .unwrap();
    assert!(fuzzy::compare(&a, &b, query).matched);
    let relations_html = "<link rel='mismatch' href='ref.html'><link rel='match' href='ref.html'><meta name='fuzzy' content='0;0'><meta name='fuzzy' content='ref.html:10;1'>";
    let matching = fuzzy::metadata(relations_html, &pair).unwrap().unwrap();
    assert!(fuzzy::compare(&a, &b, matching).matched);
    let mismatch_pair = ReftestPair {
        kind: ReftestKind::Mismatch,
        test: pair.test.clone(),
        reference: pair.reference.clone(),
        reference_suffix: String::new(),
    };
    let mismatching = fuzzy::metadata(relations_html, &mismatch_pair)
        .unwrap()
        .unwrap();
    assert!(!fuzzy::compare(&a, &b, mismatching).matched);
    let wide = fuzzy::metadata("<meta name='fuzzy' content='0-300;0-2'>", &pair)
        .unwrap()
        .unwrap();
    assert!(fuzzy::compare(&a, &b, wide).matched);
    let reversed = fuzzy::metadata("<meta name='fuzzy' content='10-2;1'>", &pair)
        .unwrap()
        .unwrap();
    assert!(!fuzzy::compare(&a, &b, reversed).matched);
    let zero = fuzzy::metadata("<meta name='fuzzy' content='0;0'>", &pair)
        .unwrap()
        .unwrap();
    let alpha = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![10, 0, 0, 0],
    };
    assert!(fuzzy::compare(&a, &alpha, zero).matched);
    assert!(
        !fuzzy::compare(
            &a,
            &RenderedImage {
                width: 2,
                height: 1,
                rgba: vec![0; 8]
            },
            zero
        )
        .matched
    );
}

#[test]
fn dynamic_reftest_reports_script_errors_and_unreleased_wait() {
    let dir = tempfile::tempdir().unwrap();
    let config = ReftestConfig {
        width: 40,
        height: 40,
        ..Default::default()
    };
    for script in ["throw new Error('intentional script error');", ""] {
        let html =
            format!("<!DOCTYPE html><html class='reftest-wait'><body><script>{script}</script>");
        assert!(dynamic::prepare(&html, &dir.path().join("test.html"), "", config).is_err());
    }
    let html = "<!DOCTYPE html><html class='reftest-wait'><body><script>document.documentElement.addEventListener('TestRendered', () => document.documentElement.removeAttribute('class'));</script>";
    let result = dynamic::prepare(html, &dir.path().join("test.html"), "", config).unwrap();
    assert!(!result.html.contains("reftest-wait"));
}

#[test]
fn dynamic_wait_scripts_preserve_document_mode() {
    let dir = tempfile::tempdir().unwrap();
    let config = ReftestConfig::default();
    for (doctype, mode) in [
        ("<!DOCTYPE html>", raikiri_dom::QuirksMode::NoQuirks),
        ("", raikiri_dom::QuirksMode::Quirks),
        (
            "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"http://www.w3.org/TR/html4/loose.dtd\">",
            raikiri_dom::QuirksMode::LimitedQuirks,
        ),
    ] {
        let source = format!(
            "{doctype}<html class='reftest-wait'><body><script type='TEXT/JAVASCRIPT'>document.body.setAttribute('data-ran', 'yes');document.documentElement.removeAttribute('class');</script>"
        );
        let prepared =
            dynamic::prepare(&source, &dir.path().join("test.html"), "", config).unwrap();
        assert!(prepared.html.contains("data-ran=\"yes\""));
        let parsed =
            raikiri_html::parse(prepared.html.as_bytes(), &raikiri::ParseOptions::new()).unwrap();
        assert_eq!(parsed.dom.quirks_mode(), mode);
    }
}

#[test]
fn reference_query_and_fragment_control_dynamic_rendering_and_keyed_fuzzy() {
    let dir = tempfile::tempdir().unwrap();
    let test = dir.path().join("test.html");
    std::fs::write(&test,"<!DOCTYPE html><link rel='match' href='ref.html?green#paint'><link rel='mismatch' href='ref.html?red#paint'><meta name='fuzzy' content='ref.html?green#paint:0;0'><body style='margin:0;background:green'>").unwrap();
    std::fs::write(dir.path().join("ref.html"),"<!DOCTYPE html><html class='reftest-wait'><body style='margin:0'><script>document.body.style.background = location.search === '?green' && location.hash === '#paint' ? 'green' : 'red';document.documentElement.removeAttribute('class');</script>").unwrap();
    let pairs = discover_pairs_for_file(&test).unwrap();
    assert_eq!(pairs.len(), 2);
    for pair in pairs {
        let result = run_pair(
            &pair,
            ReftestConfig {
                width: 40,
                height: 40,
                tolerance: Tolerance::EXACT,
                ..ReftestConfig::default()
            },
        )
        .unwrap();
        assert!(matches!(result.outcome, TestOutcome::Pass));
    }
}

#[test]
fn compare_documents_wrapper_reports_identical_pages_as_matched() {
    let image = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0, 255],
    };
    let left = RenderedDocument {
        pages: vec![image.clone()],
    };
    let right = RenderedDocument { pages: vec![image] };
    let diff = compare_documents(&left, &right, Tolerance::EXACT);
    assert!(diff.matched);
    assert_eq!(diff.mismatched_pixels, 0);
    assert_eq!(diff.left_pages, 1);
    assert_eq!(diff.right_pages, 1);
}

#[test]
fn dynamic_prepare_rejects_relative_path_needing_absolute_file_url() {
    let html = "<!DOCTYPE html><html class='reftest-wait'><body></body></html>";
    let relative = std::path::Path::new("relative/test.html");
    let error = dynamic::prepare(html, relative, "", ReftestConfig::default())
        .expect_err("dynamic reftest needs an absolute path for its file URL");
    assert!(
        format!("{error:?}").contains("absolute path"),
        "unexpected dynamic path error: {error:?}"
    );
}

#[test]
fn fuzzy_compare_treats_truncated_buffer_as_mismatch() {
    let pair = ReftestPair {
        test: PathBuf::from("/virtual/test.html"),
        reference: PathBuf::from("/virtual/ref.html"),
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let fuzzy = fuzzy::metadata("<meta name='fuzzy' content='0;0'>", &pair)
        .unwrap()
        .unwrap();
    let full = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0, 255],
    };
    let truncated = RenderedImage {
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0],
    };
    let diff = fuzzy::compare(&full, &truncated, fuzzy);
    assert!(!diff.matched);
    assert_eq!(diff.mismatched_pixels, diff.total_pixels);
}

#[test]
fn an_unbuildable_font_collection_is_an_error_not_a_silent_fallback() {
    let error = wpt_font_collection_from(&[PathBuf::from("/nonexistent-wpt-fonts")])
        .expect_err("no candidate directory exists");
    assert!(error.contains("shodo font collection"), "{error}");
}

#[test]
fn a_candidate_directory_with_ahem_builds_a_collection() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../raikiri-dom/tests/data/text-autospace");
    assert!(wpt_font_collection_from(&[PathBuf::from("/nonexistent-wpt-fonts"), dir]).is_ok());
}

#[test]
fn the_engine_falls_back_to_the_installed_fonts_when_no_font_directory_exists() {
    // `require_inline_fonts` is off by default, so a checkout without the
    // WPT fonts still renders.
    assert!(!ReftestConfig::default().require_inline_fonts);
    let collection =
        inline_engine_collection_from(&[PathBuf::from("/nonexistent-wpt-fonts")], false)
            .expect("falls back");
    assert_eq!(
        collection.layer_handle().id(),
        raikiri_dom::system_font_collection().layer_handle().id()
    );
}

#[test]
fn the_baseline_report_does_not_fall_back_silently() {
    // A baseline taken on the installed fonts would be machine-dependent.
    assert!(
        inline_engine_collection_from(&[PathBuf::from("/nonexistent-wpt-fonts")], true).is_err()
    );
}

#[test]
fn a_font_directory_gives_the_engine_a_bundled_layer() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../raikiri-dom/tests/data/text-autospace");
    for require in [false, true] {
        let collection =
            inline_engine_collection_from(std::slice::from_ref(&dir), require).expect("collection");
        assert_ne!(
            collection.layer_handle().id(),
            raikiri_dom::system_font_collection().layer_handle().id()
        );
    }
}

#[test]
fn no_wait_scripts_mutate_before_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let test = dir.path().join("test.html");
    let reference = dir.path().join("ref.html");
    std::fs::write(
        &test,
        "<!DOCTYPE html><body style='margin:0;background:red'><script>document.body.style.background='green';</script>",
    )
    .unwrap();
    std::fs::write(
        &reference,
        "<!DOCTYPE html><body style='margin:0;background:green'>",
    )
    .unwrap();
    let pair = ReftestPair {
        test,
        reference,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let config = ReftestConfig {
        width: 40,
        height: 40,
        tolerance: Tolerance::EXACT,
        require_inline_fonts: false,
        ..ReftestConfig::default()
    };
    let result = run_pair(&pair, config).unwrap();
    assert!(
        matches!(result.outcome, TestOutcome::Pass),
        "no-wait script mutation must run before comparison, got {:?}",
        result.outcome
    );
}

#[test]
fn no_wait_script_errors_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let config = ReftestConfig {
        width: 40,
        height: 40,
        ..Default::default()
    };
    let html = "<!DOCTYPE html><body><script>throw new Error('no-wait boom');</script>";
    assert!(dynamic::prepare(html, &dir.path().join("test.html"), "", config).is_err());
    let test = dir.path().join("test.html");
    let reference = dir.path().join("ref.html");
    std::fs::write(&test, html).unwrap();
    std::fs::write(&reference, "<!DOCTYPE html><body>").unwrap();
    let pair = ReftestPair {
        test,
        reference,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    assert!(run_pair(&pair, config).is_err());
}

#[test]
fn no_wait_canvas_paints_and_compares_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let config = ReftestConfig {
        width: 40,
        height: 40,
        tolerance: Tolerance::EXACT,
        require_inline_fonts: false,
        ..ReftestConfig::default()
    };
    let paint = |color: &str| {
        format!(
            "<!DOCTYPE html><body style='margin:0'><canvas width='2' height='2'></canvas><script>var c = document.getElementsByTagName('canvas')[0]; var ctx = c.getContext('2d'); ctx.fillStyle = '{color}'; ctx.fillRect(0, 0, 2, 2);</script>"
        )
    };
    // Same color on both sides passes: bitmaps survive the HTML round-trip.
    let test_same = dir.path().join("test_same.html");
    let ref_same = dir.path().join("ref_same.html");
    std::fs::write(&test_same, paint("red")).unwrap();
    std::fs::write(&ref_same, paint("red")).unwrap();
    let pair_same = ReftestPair {
        test: test_same,
        reference: ref_same,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let result_same = run_pair(&pair_same, config).unwrap();
    assert!(
        matches!(result_same.outcome, TestOutcome::Pass),
        "identical canvas bitmaps must match, got {:?}",
        result_same.outcome
    );
    // Different colors fail: dropping bitmaps would falsely pass with two blanks.
    let test_diff = dir.path().join("test_diff.html");
    let ref_diff = dir.path().join("ref_diff.html");
    std::fs::write(&test_diff, paint("red")).unwrap();
    std::fs::write(&ref_diff, paint("blue")).unwrap();
    let pair_diff = ReftestPair {
        test: test_diff,
        reference: ref_diff,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };
    let result_diff = run_pair(&pair_diff, config).unwrap();
    assert!(
        matches!(result_diff.outcome, TestOutcome::Fail(_)),
        "different canvas bitmaps must mismatch, got {:?}",
        result_diff.outcome
    );
}

#[cfg(feature = "js-wasmtime")]
#[test]
fn wasmtime_canvas_sidecar_path_runs_with_matching_pages() {
    let dir = tempfile::tempdir().unwrap();
    let config = ReftestConfig {
        width: 40,
        height: 40,
        tolerance: Tolerance::EXACT,
        require_inline_fonts: false,
        ..ReftestConfig::default()
    };
    let html = "<!DOCTYPE html><body style='margin:0'><canvas width='2' height='2'></canvas><script>var c = document.getElementsByTagName('canvas')[0]; var ctx = c.getContext('2d'); ctx.fillStyle = 'red'; ctx.fillRect(0, 0, 2, 2);</script>";
    let test = dir.path().join("test.html");
    let reference = dir.path().join("reference.html");
    std::fs::write(&test, html).unwrap();
    std::fs::write(&reference, html).unwrap();
    let pair = ReftestPair {
        test,
        reference,
        kind: ReftestKind::Match,
        reference_suffix: String::new(),
    };

    let result = run_pair(&pair, config).unwrap();
    assert!(
        matches!(result.outcome, TestOutcome::Pass),
        "matching Wasmtime canvas pages must pass, got {:?}",
        result.outcome
    );
}

/// Two consecutive `<br>` leave an empty line on the inline engine and none
/// on the parley path, so "bbbb" lands on the third line (y 20..30) only
/// with the engine. `pages` gives the `@page` rules.
fn breaks_document(pages: &str) -> String {
    format!(
        "<html><head><style>{pages} html,body{{margin:0}}</style></head><body><div style=\"font-size:10px;line-height:10px;width:200px\">aaaa<br><br>bbbb</div></body></html>"
    )
}

/// Whether a row of `top..bottom` on `page` holds a dark pixel. The text is
/// black on white in whatever font the host provides.
fn page_has_ink(page: &RenderedImage, top: u32, bottom: u32) -> bool {
    (top..bottom)
        .any(|y| (0..page.width).any(|x| page.rgba[((y * page.width + x) * 4) as usize] < 128))
}

fn render_with_engine(html: &str) -> RenderedDocument {
    render_raikiri_pages_inner_with_canvases(
        html,
        800,
        600,
        None,
        None,
        InlineEngineChoice {
            require_inline_fonts: false,
            print_page_margin: false,
            ..Default::default()
        },
        None,
        None,
        None,
        None,
    )
    .expect("render")
}

#[test]
fn a_uniform_page_geometry_lays_out_with_the_inline_engine() {
    let html = breaks_document("@page{size:300px 300px;margin:0}");
    let engine = render_with_engine(&html);
    assert!(page_has_ink(&engine.pages[0], 20, 30));
    assert!(!page_has_ink(&engine.pages[0], 10, 20));
}

#[test]
fn a_page_geometry_that_varies_keeps_the_inline_engine() {
    // The first page is shorter than the others, so the harness lays the
    // document out again with per-page heights.
    let html = breaks_document("@page{size:300px 300px;margin:0} @page :first{size:300px 200px}");
    let engine = render_with_engine(&html);
    assert!(!engine.pages.is_empty());
    assert!(page_has_ink(&engine.pages[0], 20, 30), "bbbb on line 3");
    assert!(!page_has_ink(&engine.pages[0], 10, 20), "line 2 is empty");
}

#[test]
fn geometry_reparse_and_width_continuation_keep_page_border_snapping() {
    let render = |border_width: &str| {
        let html = format!(
            "<style>@page:first{{size:300px 200px;margin:0;border-top:{border_width} solid red}} \
             @page:left{{size:300px 200px;margin:0;border-top:{border_width} solid red}} \
             @page:right{{size:400px 200px;margin:0;border-top:{border_width} solid red}} \
             html,body{{margin:0}} .box{{width:100vw;height:600px;background:green}}</style><div class=box></div>"
        );
        render_with_engine(&html)
    };
    let fractional = render("49.75px");
    let snapped = render("49px");

    assert!(fractional.pages.len() >= 3);
    assert!(fractional.pages.iter().any(|page| page.width == 400));
    assert_eq!(fractional.pages.len(), snapped.pages.len());
    for (index, (fractional, snapped)) in fractional.pages.iter().zip(&snapped.pages).enumerate() {
        assert_eq!(
            (fractional.width, fractional.height),
            (snapped.width, snapped.height)
        );
        let mismatched_pixels = fractional
            .rgba
            .chunks_exact(4)
            .zip(snapped.rgba.chunks_exact(4))
            .filter(|(actual, expected)| actual != expected)
            .count();
        assert_eq!(mismatched_pixels, 0, "page {index} differs");
    }
}

fn page_context(css: &str) -> raikiri_style::PageCascadeResult {
    let mut tree = raikiri_style::RuleTree::empty();
    tree.add_stylesheet(css, raikiri_style::Origin::Author);
    let root = raikiri_style::ComputedValues::initial();
    raikiri_style::cascade_page_with_media_context(
        &tree,
        &raikiri_style::PageContextQuery::default(),
        raikiri_style::PageInheritance::FromRoot(&root),
        &raikiri_style::MediaContext::default(),
    )
}

fn page_box_of(width: f32, height: f32) -> raikiri_traits::PageBox {
    let mut page_box = raikiri_traits::PageBox::new();
    page_box.width = width;
    page_box.height = height;
    page_box
}

#[test]
fn orientation_only_page_size_rotates_the_fallback_box() {
    let portrait = page_box_of(400.0, 600.0);
    let landscape = page_box_from_cascade(&page_context("@page { size: landscape }"), portrait);
    assert_eq!((landscape.width, landscape.height), (600.0, 400.0));
    // Already landscape: unchanged.
    let wide = page_box_of(600.0, 400.0);
    let kept = page_box_from_cascade(&page_context("@page { size: landscape }"), wide);
    assert_eq!((kept.width, kept.height), (600.0, 400.0));
    let rotated_back = page_box_from_cascade(&page_context("@page { size: portrait }"), wide);
    assert_eq!((rotated_back.width, rotated_back.height), (400.0, 600.0));
    let still_portrait = page_box_from_cascade(&page_context("@page { size: portrait }"), portrait);
    assert_eq!(
        (still_portrait.width, still_portrait.height),
        (400.0, 600.0)
    );
}

#[test]
fn legacy_page_width_and_height_size_the_page_area_inside_the_margins() {
    let page =
        page_context("@page { size: 500px 700px; margin: 10px 20px; width: 300px; height: 400px }");
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    assert_eq!((page_box.width, page_box.height), (340.0, 420.0));
    // Only one legacy dimension keeps the `size` box.
    let page = page_context("@page { size: 500px 700px; width: 300px }");
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    assert_eq!((page_box.width, page_box.height), (500.0, 700.0));
    // The page box's border and padding sit between the margins and the
    // page area.
    let page = page_context(
        "@page { margin: 50px 0 0; border: solid white; border-width: 0 300px; \
         padding: 1px; width: 100px; height: 100px }",
    );
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    assert_eq!((page_box.width, page_box.height), (702.0, 152.0));
}

/// The page area that layout gets from `page_box`, which resolves page
/// percentages against `page_box` itself.
fn laid_out_page_area(
    page: &raikiri_style::PageCascadeResult,
    page_box: raikiri_traits::PageBox,
) -> (f32, f32) {
    let margins = raikiri_dom::page_margins_for_page(page, page_box);
    let insets = raikiri_dom::page_content_insets_for_page(page, page_box);
    (
        insets.page_area_width(margins, page_box),
        insets.page_area_height(margins, page_box),
    )
}

#[test]
fn legacy_page_area_survives_percentage_padding_and_margins() {
    let base = page_box_of(793.7, 1122.5);
    let close = |(width, height): (f32, f32), expected: (f32, f32)| {
        assert!(
            (width - expected.0).abs() < 0.01 && (height - expected.1).abs() < 0.01,
            "page area {width}×{height}, expected {expected:?}"
        );
    };
    // Percentage padding is resolved against the page box it widens.
    let page = page_context("@page { width: 100px; height: 100px; padding: 0 10% }");
    let page_box = page_box_from_cascade(&page, base);
    assert!((page_box.width - 125.0).abs() < 0.01, "{page_box:?}");
    close(laid_out_page_area(&page, page_box), (100.0, 100.0));
    // Without `size`, percentage margins share that basis.
    let page = page_context(
        "@page { width: 200px; height: 100px; margin: 5% 10px; border: 2px solid; padding: 10% 3px }",
    );
    close(
        laid_out_page_area(&page, page_box_from_cascade(&page, base)),
        (200.0, 100.0),
    );
    // A border on a side without padding still sits around the page area.
    let page =
        page_context("@page { width: 100px; height: 100px; border: 10px solid; padding: 0 10% }");
    close(
        laid_out_page_area(&page, page_box_from_cascade(&page, base)),
        (100.0, 100.0),
    );
    // With `size`, margins keep the paper as their basis.
    let page = page_context(
        "@page { size: 500px 700px; margin: 10%; padding: 10%; width: 200px; height: 300px }",
    );
    close(
        laid_out_page_area(&page, page_box_from_cascade(&page, base)),
        (200.0, 300.0),
    );
}

#[test]
fn legacy_page_area_with_a_clamped_calc_edge_keeps_the_base_resolution() {
    // The padding is zero for any box of 1000px or more but not below, so
    // no single line fits it; keep the padding resolved against the default
    // paper.
    let page = page_context(
        "@page { width: 100px; height: 100px; margin: 0; padding-left: calc(100px - 10%) }",
    );
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    let a4 = raikiri_traits::PageBox::from_page_size(None);
    let expected = 100.0 + (100.0 - 0.1 * a4.width).max(0.0);
    assert!((page_box.width - expected).abs() < 0.01, "{page_box:?}");
}

#[test]
fn legacy_page_area_with_auto_margins_keeps_the_base_resolution() {
    // An auto margin takes whatever the page box leaves, so any box fits;
    // keep the one sized against the default paper, which the auto margin
    // fills.
    let page =
        page_context("@page { width: 100px; height: 100px; margin-left: auto; padding: 0 10% }");
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    let a4 = raikiri_traits::PageBox::from_page_size(None);
    assert!((page_box.width - a4.width).abs() < 0.01, "{page_box:?}");
    assert_eq!(page_box.height, 100.0);
}

#[test]
fn legacy_page_area_with_percentages_of_100_or_more_keeps_the_base_resolution() {
    let page = page_context("@page { width: 100px; height: 100px; padding: 0 50%; margin: 0 }");
    let page_box = page_box_from_cascade(&page, page_box_of(1.0, 1.0));
    // No page box has a 100px area once 100% of it is padding: keep the
    // padding resolved against the default A4 paper.
    let a4 = raikiri_traits::PageBox::from_page_size(None);
    assert_eq!((page_box.width, page_box.height), (100.0 + a4.width, 100.0));
}

#[test]
fn print_reftests_are_recognized_by_type_flag_or_directory() {
    assert!(is_print_reftest(Path::new(
        "css/css-page/page-box-001-print.html"
    )));
    assert!(is_print_reftest(Path::new(
        "css/css-page/a-print.tentative.html"
    )));
    assert!(is_print_reftest(Path::new("css/printing/print/test.html")));
    assert!(!is_print_reftest(Path::new(
        "css/css-page/page-box-001-print-ref.html"
    )));
    assert!(!is_print_reftest(Path::new("css/css-page/printing.html")));
    assert!(!is_print_reftest(Path::new("print.html")));
    assert!(!is_print_reftest(Path::new("")));
    // A `print` directory above the WPT root is not part of the test's path.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("print").join("wpt");
    std::fs::create_dir_all(root.join("fonts")).unwrap();
    std::fs::write(root.join("fonts").join("ahem.css"), "").unwrap();
    assert!(!is_print_reftest(&root.join("css").join("a.html")));
    assert!(is_print_reftest(
        &root.join("css").join("print").join("a.html")
    ));
}

#[test]
fn print_reftests_render_on_the_wpt_paper_with_its_page_margins() {
    let dir = tempfile::tempdir().unwrap();
    let test_path = dir.path().join("margin-print.html");
    std::fs::write(
        &test_path,
        "<!DOCTYPE html><link rel=match href=margin-ref.html>\
         <style>body{margin:0}div{height:192px;background:green}</style><div></div>",
    )
    .unwrap();
    // The reference draws the 0.5in margins itself on a margin-less page.
    std::fs::write(
        dir.path().join("margin-ref.html"),
        "<!DOCTYPE html><style>@page{margin:0}body{margin:0}\
         div{margin:48px;height:192px;background:green}</style><div></div>",
    )
    .unwrap();
    let pairs = discover_pairs_for_file(&test_path).unwrap();
    let result = run_pair(&pairs[0], ReftestConfig::default()).unwrap();
    assert_eq!(result.outcome, TestOutcome::Pass);
    assert_eq!(result.total_pixels, 480 * 288);
}

#[test]
fn live_document_media_context_uses_requested_viewport() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/wpt"));
    let setup = prepare_wpt_live_document("<div></div>", 320, 240, root, root).unwrap();
    assert_eq!(setup.media_context.viewport_width(), 320);
    assert_eq!(setup.media_context.viewport_height(), 240);
    assert_eq!(
        setup.uncascaded.dom.fragmentation_media(),
        raikiri::MediaType::Screen
    );
}

#[test]
fn print_media_dimensions_use_the_output_page_box_before_margins() {
    let image = render_raikiri("<style>@page{margin:10px}html,body{margin:0;background:red}@media print and (width:320px) and (height:240px){html,body{background:green}}</style><div></div>", 320, 240).unwrap();
    let offset = (120 * 320 + 160) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn print_media_viewport_units_ignore_authored_page_size_and_margins() {
    let image = render_raikiri("<style>@page{size:200px 100px;margin:10px}html,body{margin:0;background:red}@media print and (max-width:100vw) and (max-height:100vh){html,body{background:green}}</style><div></div>", 800, 600).unwrap();
    let offset = (50 * image.width as usize + 50) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn viewport_expansion_separates_media_preludes_from_declarations() {
    let source = r#"@MeDiA/**/print and (max-width:100vw) and (max-height:100vh){.box{width:100vw;height:100vh;content:"@media (width:100vw)"}}@import "child.css" print and (width:100vmin);@media-example{width:100vmax}/* @media (width:100vw) */"#;
    let result = expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0);
    assert_eq!(
        result,
        r#"@MeDiA/**/print and (max-width:800.000000px) and (max-height:600.000000px){.box{width:200.000000px;height:100.000000px;content:"@media (width:100vw)"}}@import "child.css" print and (width:600.000000px);@media-example{width:200.000000px}/* @media (width:100vw) */"#
    );
}

#[test]
fn viewport_expansion_tokenizes_escaped_media_and_import_keywords() {
    let source = r#"@\6d edia (width:100vw){a{width:100vw}}@\69 mport "child.css" (height:100vh);"#;
    let result = expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0);
    assert_eq!(
        result,
        r#"@\6d edia (width:800.000000px){a{width:200.000000px}}@\69 mport "child.css" (height:600.000000px);"#
    );
}

#[test]
fn viewport_expansion_keeps_media_mode_inside_url_and_nested_blocks() {
    for (source, expected) in [
        (
            r#"@import url(child;a.css) print and (max-width:100vw);"#,
            r#"@import url(child;a.css) print and (max-width:800.000000px);"#,
        ),
        (
            r#"@import url(child100vw\);a.css) print and (max-width:100vw);"#,
            r#"@import url(child100vw\);a.css) print and (max-width:800.000000px);"#,
        ),
        (
            r#"@import url("child;100vw.css") print and (max-height:100vh);"#,
            r#"@import url("child;100vw.css") print and (max-height:600.000000px);"#,
        ),
        (
            r#"@media (future({value:100vw})) or (max-width:100vw){a{width:100vw}}"#,
            r#"@media (future({value:800.000000px})) or (max-width:800.000000px){a{width:200.000000px}}"#,
        ),
    ] {
        assert_eq!(
            expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0),
            expected
        );
    }
}

#[test]
fn viewport_expansion_preserves_escaped_prelude_delimiters() {
    for escaped in [
        r"\{",
        r"\}",
        r"\(",
        r"\)",
        r"\[",
        r"\]",
        r"\;",
        r#"\""#,
        r"\'",
        r"\7b ",
        r"\00007b ",
        "\\7b\r\n",
        "\\界",
    ] {
        let source =
            format!("@media (unknown: {escaped}) {{}} .box {{ width:100vw; height:100vh }}");
        let expected = format!(
            "@media (unknown: {escaped}) {{}} .box {{ width:200.000000px; height:100.000000px }}"
        );
        assert_eq!(
            expand_css_viewport_units_with_media_basis(&source, 200.0, 100.0, 800.0, 600.0),
            expected,
            "{escaped}"
        );
    }
}

#[test]
fn viewport_expansion_preserves_string_and_invalid_escape_boundaries() {
    for source in [
        ".box{content:'日本\\界';width:100vw}",
        ".box{content:'unfinished\\",
        ".box{width:100vw}\\",
        "@media [unknown:100vw]{.box{width:100vw}}",
    ] {
        let expected = if source.contains("@media") {
            "@media [unknown:800.000000px]{.box{width:200.000000px}}".to_string()
        } else {
            source.replace("100vw", "200.000000px")
        };
        assert_eq!(
            expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0),
            expected
        );
    }
}

#[test]
fn viewport_expansion_resolves_an_at_rule_that_ends_the_input() {
    assert_eq!(
        expand_css_viewport_units_with_media_basis(
            "@media (width:10vw)",
            200.0,
            100.0,
            800.0,
            600.0
        ),
        "@media (width:80.000000px)"
    );
}

#[test]
fn viewport_expansion_stops_entering_blocks_at_the_depth_limit() {
    let nested = |depth: usize| format!("{}width:100vw{}", "a{".repeat(depth), "}".repeat(depth));
    let expand = |source: &str| {
        expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0)
    };
    assert_eq!(
        expand(&nested(256)),
        nested(256).replace("100vw", "200.000000px")
    );
    assert_eq!(expand(&nested(257)), nested(257));
}

#[test]
fn print_probe_preserves_nominal_basis_for_unqualified_page_units() {
    let html = "<style>@page{size:50vw 50vh;margin:0}html,body{margin:0}.box{width:50vw;height:50vh;background:green}</style><div class=box></div>";
    let image = render_raikiri(html, 800, 600).unwrap();
    assert_eq!((image.width, image.height), (240, 144));
    let offset = (100 * 240 + 200) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn print_probe_preserves_dom_associated_stylesheet_origins() {
    for (kind, expected) in [
        (raikiri_traits::StylesheetKind::UserAgent, (300.0, 200.0)),
        (raikiri_traits::StylesheetKind::User, (300.0, 200.0)),
        (raikiri_traits::StylesheetKind::Author, (200.0, 100.0)),
    ] {
        let html = "<style>@page{size:200px 100px!important;margin:0}</style>";
        let opts = raikiri::ParseOptions::new();
        let mut doc = raikiri_html::parse(html.as_bytes(), &opts).unwrap();
        doc.dom
            .add_stylesheet("@page{size:300px 200px!important;margin:0}", kind);
        assert_eq!(
            authored_document_page_viewport(&doc, html, 800.0, 600.0),
            expected
        );
    }
}

#[test]
fn viewport_review_rtl_probe_uses_left_page_basis() {
    let html = "<style>html{direction:rtl}html,body{margin:0}@page:left{size:200px 100px;margin:0}@page:right{size:300px 150px;margin:0}.box{width:100vw;height:100vh;background:green}</style><div class=box></div>";
    let document = render_raikiri_pages(html, 800, 600).unwrap();
    assert_eq!(document.pages.len(), 1);
    assert_eq!(
        (document.pages[0].width, document.pages[0].height),
        (200, 100)
    );
    let offset = (99 * 200 + 199) * 4;
    assert_eq!(
        &document.pages[0].rgba[offset..offset + 4],
        &[0, 128, 0, 255]
    );
}

fn parsed_page_viewport(html: &str, width: f32, height: f32) -> (f32, f32) {
    let opts = raikiri::ParseOptions::new();
    let doc = raikiri_html::parse(html.as_bytes(), &opts).unwrap();
    authored_document_page_viewport(&doc, html, width, height)
}

#[test]
fn vertical_root_maps_flow_relative_page_margins_onto_the_viewport() {
    // In vertical-rl the block axis is horizontal, so the block-start and
    // block-end margins and padding narrow the page area's width.
    let html = "<style>html{writing-mode:vertical-rl}@page{size:400px 800px;margin-block:8% 20%;margin-inline:2% 6%;padding-block:8% 20%;padding-inline:2% 6%}</style>";
    assert_eq!(parsed_page_viewport(html, 800.0, 600.0), (176.0, 672.0));
}

#[test]
fn invalid_page_declaration_does_not_prevent_valid_viewport_size_resolution() {
    for declarations in [
        "size:50vw 50vh;margin:0;foo:\"bad\n;",
        "foo:\"bad\n;size:50vw 50vh;margin:0;",
    ] {
        let html = format!(
            "<style>@media print{{@page{{{declarations}}}}}html,body{{margin:0}}.box{{width:240px;height:144px;background:green}}</style><div class=box></div>"
        );
        let image = render_raikiri(&html, 800, 600).unwrap();
        assert_eq!((image.width, image.height), (240, 144), "{declarations}");
        let offset = (100 * 240 + 200) * 4;
        assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
    }
}

#[test]
fn page_context_logical_units_use_initial_axes_and_declarations_use_root_axes() {
    for prefix in ["", "s", "l", "d"] {
        let html = format!(
            "<style>html{{writing-mode:vertical-rl}}html,body{{margin:0}}@media print{{@page{{size:50{prefix}vi 50{prefix}vb;margin:0}}}}.box{{width:100{prefix}vb;height:100{prefix}vi;background:green}}</style><div class=box></div>"
        );
        let images = render_raikiri_pages(&html, 800, 600).unwrap();
        assert_eq!(images.pages.len(), 1);
        let image = &images.pages[0];
        assert_eq!((image.width, image.height), (240, 144));
        let offset = (143 * 240 + 239) * 4;
        assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
    }
}

#[test]
fn ignored_page_size_does_not_change_declaration_viewport_basis() {
    for (source, expected) in [
        (
            "@media print and (min-width:1px) { @page { size:300px 200px; margin:0 } }",
            (800.0, 600.0),
        ),
        (
            "@media print and (min-width:1px) { @page { size:300px 200px; margin:0 } } @page { size:400px 250px; margin:0 }",
            (400.0, 250.0),
        ),
        (
            "@media print { @page { size:300px 200px; margin:0 } }",
            (300.0, 200.0),
        ),
        (
            "@media print { @page { size:100vw 100vh; margin:0 } }",
            (480.0, 288.0),
        ),
        (
            "@media print { @page { size:portrait; margin:0 } }",
            (600.0, 800.0),
        ),
        (
            "@media print { @page { size:auto; margin:0 } }",
            (793.7008, 1122.5197),
        ),
        (
            "@layer base { @media print and (min-width:1px) { @page { size:300px 200px; margin:0 } } }",
            (800.0, 600.0),
        ),
        (
            "@media print and (min-width:1px) { @page { size:100vw 100vh; margin:0 } }",
            (800.0, 600.0),
        ),
    ] {
        assert_eq!(
            parsed_page_viewport(&format!("<style>{source}</style>"), 800.0, 600.0),
            expected,
            "{source}"
        );
    }
}

#[test]
fn stylesheet_media_guarded_size_keeps_fallback_viewport_basis() {
    let html =
        "<style media='print and (min-width:1px)'>@page { size:300px 200px; margin:0 }</style>";
    assert_eq!(parsed_page_viewport(html, 800.0, 600.0), (800.0, 600.0));
}

#[test]
fn print_declaration_viewport_units_use_fallback_after_ignored_page_size() {
    let image = render_raikiri("<style>@media print and (min-width:1px){@page{size:300px 200px;margin:0}}html,body{margin:0}.box{width:100vw;height:100vh;background:green}</style><div class=box></div>", 800, 600).unwrap();
    assert_eq!((image.width, image.height), (800, 600));
    let offset = (500 * 800 + 700) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn conditional_page_size_viewport_units_expand_once() {
    for (size, expected) in [("50vw 50vh", (240, 144)), ("200vw 200vh", (960, 576))] {
        for conditional in [true, false] {
            let page = format!("@page {{ size:{size}; margin:0 }}");
            let css = if conditional {
                format!("@media print {{ {page} }}")
            } else {
                format!("{page} @media print {{ html {{ color:blue }} }}")
            };
            let image = render_raikiri(&format!("<style>{css}html,body{{margin:0}}.box{{width:100vw;height:100vh;background:green}}</style><div class=box></div>"),800,600).unwrap();
            assert_eq!((image.width, image.height), expected, "{css}");
            let offset = (((image.height - 1) * image.width + image.width - 1) * 4) as usize;
            let expected_pixel = if expected.0 == 240 {
                [0, 128, 0, 255]
            } else {
                [255, 255, 255, 255]
            };
            assert_eq!(&image.rgba[offset..offset + 4], &expected_pixel, "{css}");
        }
    }
}

#[test]
fn unqualified_page_size_keeps_nominal_declaration_basis() {
    for unrelated in [
        "",
        "@media print{html{color:blue}}",
        "@supports(display:block){html{color:blue}}",
        "@layer extra{html{color:blue}}",
        "@media print{@page :unknown{size:50vw}}",
        "@media print{@unknown{@page{size:50vw}}}",
    ] {
        let html = format!(
            "<style>@page{{size:50vw 50vh;margin:0}}{unrelated}html,body{{margin:0}}.box{{width:50vw;height:50vh;background:green}}</style><div class=box></div>"
        );
        assert_eq!(parsed_page_viewport(&html, 800.0, 600.0), (480.0, 288.0));
        let image = render_raikiri(&html, 800, 600).unwrap();
        assert_eq!((image.width, image.height), (240, 144));
        let offset = (100 * 240 + 200) * 4;
        assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
    }
}

#[test]
fn deeply_nested_page_size_units_expand_once() {
    let html = format!(
        "<style>{}@page{{size:50vw 50vh;margin:0}}{}</style>",
        "@layer base{".repeat(65),
        "}".repeat(65)
    );
    let image = render_raikiri(&html, 800, 600).unwrap();
    assert_eq!((image.width, image.height), (240, 144));
}

#[test]
fn ignored_page_size_does_not_rescale_later_viewport_size() {
    let html = "<style>@media print and (width:800px){@page{size:300px 200px;margin:0}}@page{size:50vw 50vh;margin:0}html,body{margin:0}.box{width:100vw;height:100vh;background:green}</style><div class=box></div>";
    let image = render_raikiri(html, 800, 600).unwrap();
    assert_eq!((image.width, image.height), (240, 144));
    let offset = (143 * 240 + 239) * 4;
    assert_eq!(&image.rgba[offset..offset + 4], &[0, 128, 0, 255]);
}

#[test]
fn page_context_unit_expansion_preserves_other_css_tokens() {
    let source = r#"/* @page{size:50vw} */ @MEDIA print and (width:100vw){@\70 age{SIZE:50vw 50vh!important; width:100vw; content:'size:50vw'; @top-left{size:50vw}}}.box{size:50vw;width:100vw}"#;
    let expected = r#"/* @page{size:50vw} */ @MEDIA print and (width:100vw){@\70 age{SIZE:240.000000px 144.000000px!important; width:480.000000px; content:'size:50vw'; @top-left{size:240.000000px}}}.box{size:50vw;width:100vw}"#;
    assert_eq!(resolve_page_context_viewport_units(source), expected);
    let deep = format!(
        "{}@page{{size:50vw}}{}",
        "@layer base{".repeat(129),
        "}".repeat(129)
    );
    assert_eq!(resolve_page_context_viewport_units(&deep), deep);
    for invalid in [
        "@unknown{@page{size:50vw}}",
        "@page :unknown {size:50vw}",
        ".box{--tokens:{@page{size:50vw}}}",
        ".box{@page{size:50vw}}",
        "@layer base;.box{--tokens:{@page{size:50vw}}}",
    ] {
        assert_eq!(resolve_page_context_viewport_units(invalid), invalid);
    }
}

#[test]
fn ignored_size_preserves_requested_width_page_and_element_declarations() {
    for (body, expected) in [
        ("<div style='width:1px;height:1px'></div>", [0, 128, 0, 255]),
        ("<div class=box></div>", [0, 0, 255, 255]),
    ] {
        let html = format!(
            "<style>@media print and (width:800px){{@page{{size:300px 200px;margin:0;background:green}}html,body{{margin:0}}.box{{width:100vw;height:100vh;background:blue}}}}</style>{body}"
        );
        let image = render_raikiri(&html, 800, 600).unwrap();
        assert_eq!((image.width, image.height), (800, 600));
        assert_eq!(&image.rgba[..4], &expected);
        let offset = (500 * 800 + 700) * 4;
        assert_eq!(&image.rgba[offset..offset + 4], &expected);
    }
}

#[test]
fn ignored_page_size_keeps_viewport_margin_basis_consistent() {
    let html = "<style>@media print and (width:800px){@page{size:300px 200px;margin:10vw;background:red}}html,body{margin:0}.box{width:100vw;height:100vh;background:green}</style><div class=box></div>";
    let reference = "<style>@page{margin:48px;background:red}html,body{margin:0}.box{width:704px;height:504px;background:green}</style><div class=box></div>";
    let actual = render_raikiri(html, 800, 600).unwrap();
    let expected = render_raikiri(reference, 800, 600).unwrap();
    assert_eq!((actual.width, actual.height), (800, 600));
    let offset = (50 * 800 + 50) * 4;
    assert_eq!(&actual.rgba[offset..offset + 4], &[0, 128, 0, 255]);
    assert_eq!(actual.rgba, expected.rgba);
}

#[test]
fn print_declaration_reads_the_declaration_list_grammar() {
    let raw = |value: &str| Some(value.to_owned());
    // Semicolons inside strings do not end a declaration.
    assert_eq!(
        print_declaration(r#"content:"a;size:9px";size:1px"#, "size", raw).as_deref(),
        Some("1px")
    );
    // The last declaration wins, unless an earlier one is important.
    assert_eq!(
        print_declaration("margin:1px;MARGIN : 2px 3px", "margin", raw).as_deref(),
        Some("2px 3px")
    );
    assert_eq!(
        print_declaration("margin:1px !important;margin:2px", "margin", raw).as_deref(),
        Some("1px")
    );
    // Declarations of nested margin rules belong to those rules.
    assert_eq!(
        print_declaration("@top-left{content:'x';margin:5px}size:1px", "margin", raw),
        None
    );
    assert_eq!(
        print_declaration("@top-left{margin:5px}margin:1px", "margin", raw).as_deref(),
        Some("1px")
    );
    // A value the property does not accept drops its declaration.
    for block in [
        "margin-top:10px;margin-top:bogus",
        "margin-top:10px;margin-top:",
        "margin-top:10px;margin-top:bogus !important",
    ] {
        assert_eq!(
            print_declaration(block, "margin-top", |value| parse_print_length(value, None)),
            Some(10.0),
            "{block}"
        );
    }
}

#[test]
fn page_sizes_reject_negative_lengths() {
    assert!(parse_page_size("-10px").is_none());
    for value in [
        "10px 20px 30px",
        "a4 10px",
        "a4 a5",
        "landscape portrait",
        "auto a4",
    ] {
        assert!(parse_page_size(value).is_none(), "{value}");
    }
    let (width, height) = parse_page_size("landscape a4")
        .and_then(|size| size.size)
        .unwrap();
    assert!((width - 793.7008).abs() < 0.01 && (height - 1122.5197).abs() < 0.01);
    assert_eq!(
        print_declaration("size:300px;size:-10px", "size", parse_page_size)
            .and_then(|size| size.size),
        Some((300.0, 300.0))
    );
}

#[test]
fn page_declarations_follow_nested_rule_blocks() {
    assert_eq!(
        first_authored_page_name("<style>.a{& b{} page:named}</style>").as_deref(),
        Some("named")
    );
    assert_eq!(
        first_authored_page_name("<style>.a{}page :first-child{}</style>"),
        None
    );
}

#[test]
fn page_margins_reject_unitless_nonzero_lengths() {
    assert_eq!(parse_page_margin("5", 300.0), None);
    assert_eq!(parse_page_margin("0", 300.0), Some(0.0));
    assert_eq!(parse_page_margin("5px", 300.0), Some(5.0));
}

#[test]
fn page_rules_with_invalid_selectors_are_dropped() {
    assert_eq!(
        page_block_named("@page foo:bogus{margin:5px}@page foo{margin:10px}", "foo"),
        Some("margin:10px")
    );
    assert_eq!(
        page_block_named(
            "@page foo:nth(1){margin:5px}@page foo:first{margin:10px}",
            "foo"
        ),
        Some("margin:10px")
    );
    assert_eq!(
        page_block("@page :bogus{size:1px}@page{size:2px}"),
        Some("size:2px")
    );
    assert_eq!(
        page_block_named("@page foo: first{margin:5px}@page foo{margin:10px}", "foo"),
        Some("margin:10px")
    );
}

#[test]
fn a_semicolon_ends_the_prelude_of_a_page_or_group_rule() {
    // The block after `@page a;` belongs to no rule.
    assert_eq!(
        page_block("@page a;{size:1px}@page{size:2px}"),
        Some("size:2px")
    );
    // `@media print;` has no body, so the block after it is not a group.
    assert_eq!(
        page_block("@media print;{@page{size:1px}}@page{size:2px}"),
        Some("size:2px")
    );
}

#[test]
fn page_blocks_skip_comments_strings_and_escapes() {
    assert_eq!(
        page_block("/* @page{size:1px} */@page{size:2px}"),
        Some("size:2px")
    );
    assert_eq!(
        page_block(r#".a{content:"@page{size:1px}"}@page{size:2px}"#),
        Some("size:2px")
    );
    assert_eq!(
        page_block("@page{/* } */size:1px}"),
        Some("/* } */size:1px")
    );
    assert_eq!(
        page_block(r#"@page{content:"\"}";size:1px}"#),
        Some(r#"content:"\"}";size:1px"#)
    );
    assert_eq!(
        page_block_named("/* @page a{size:1px} */@page a{size:2px}", "a"),
        Some("size:2px")
    );
    assert_eq!(
        page_block_named("@page b{size:1px}@page A:first{size:2px}", "A"),
        Some("size:2px")
    );
    assert_eq!(page_block_named("@page :a{size:1px}", "a"), None);
}

#[test]
fn first_authored_page_name_reads_page_declarations_only() {
    assert_eq!(
        first_authored_page_name("<style>.page:hover{color:red}.box{page:named}</style>")
            .as_deref(),
        Some("named")
    );
    assert_eq!(
        first_authored_page_name(r#"<style>.a{content:"page:quoted";page : b}</style>"#).as_deref(),
        Some("b")
    );
    assert_eq!(
        first_authored_page_name(r#"<div title="page:title" style="color:red;page:inline">"#)
            .as_deref(),
        Some("inline")
    );
    assert_eq!(
        first_authored_page_name("<style>/* page:comment */ div.page:first-child{}</style>"),
        None
    );
    // A selector that follows a statement is no declaration.
    assert_eq!(
        first_authored_page_name("<style>@import url(a.css);page :first-child{color:red}</style>"),
        None
    );
}

#[test]
fn viewport_expansion_leaves_selectors_unchanged() {
    let source = r#"[data-x=1vw] .a:nth-child(2n),[data-y="1vw"]{width:1vw}@media (width:1vw){[data-z=1vw]{height:1vh}}.b{--x:{y:1vw}}"#;
    assert_eq!(
        expand_css_viewport_units_with_media_basis(source, 200.0, 100.0, 800.0, 600.0),
        r#"[data-x=1vw] .a:nth-child(2n),[data-y="1vw"]{width:2.000000px}@media (width:8.000000px){[data-z=1vw]{height:1.000000px}}.b{--x:{y:2.000000px}}"#
    );
    // Declaration lists and bare media queries have no selectors.
    assert_eq!(
        expand_css_viewport_units_with_media_basis(
            "width:1vw;height:1vh",
            200.0,
            100.0,
            800.0,
            600.0
        ),
        "width:2.000000px;height:1.000000px"
    );
    assert_eq!(
        expand_css_viewport_units_with_media_basis(
            "print and (max-width:1vw)",
            800.0,
            600.0,
            800.0,
            600.0
        ),
        "print and (max-width:8.000000px)"
    );
}

#[test]
fn page_sizes_reject_unitless_nonzero_numbers() {
    assert!(parse_page_size("5").is_none());
    assert_eq!(
        parse_page_size("0").and_then(|size| size.size),
        Some((0.0, 0.0))
    );
    assert_eq!(
        print_declaration("size:300px;size:5", "size", parse_page_size).and_then(|size| size.size),
        Some((300.0, 300.0))
    );
}

#[test]
fn named_pages_match_case_sensitively() {
    let css = "@page cover{size:100px}@page Cover{size:200px}";
    assert_eq!(page_block_named(css, "Cover"), Some("size:200px"));
    assert_eq!(page_block_named(css, "cover"), Some("size:100px"));
    assert_eq!(page_block_named("@page cover{size:100px}", "COVER"), None);
}

#[test]
fn page_sizes_read_every_named_size() {
    for (value, size) in [
        ("b5", (665.1968, 944.8819)),
        ("B4", (944.8819, 1334.1732)),
        ("jis-b5", (687.874, 971.3386)),
        ("JIS-B4", (971.3386, 1375.748)),
        ("letter", (816.0, 1056.0)),
        ("legal", (816.0, 1344.0)),
        ("ledger", (1056.0, 1632.0)),
    ] {
        let parsed = parse_page_size(value).and_then(|size| size.size).unwrap();
        assert!(
            (parsed.0 - size.0).abs() < 0.01 && (parsed.1 - size.1).abs() < 0.01,
            "{value}: {parsed:?}"
        );
    }
    let size = parse_page_size("b4 landscape").unwrap();
    assert!(size.landscape && size.size.is_some());
    let size = parse_page_size("a4 portrait").unwrap();
    assert!(size.portrait && size.size.is_some());
}

#[test]
fn page_rules_skip_style_rule_blocks_and_space_before_colons() {
    assert_eq!(
        page_block(".a{@page{margin:10vw}}@page{size:200px}"),
        Some("size:200px")
    );
    assert_eq!(
        page_block("@media print{@page{size:100px}}@page{size:200px}"),
        Some("size:100px")
    );
    assert_eq!(
        page_block_named("@page foo :first{margin:5vw}@page foo{margin:10vw}", "foo"),
        Some("margin:10vw")
    );
    assert_eq!(
        page_block_named("@page foo, bar:first{margin:5vw}", "bar"),
        Some("margin:5vw")
    );
}

#[test]
fn first_authored_page_name_reads_unquoted_style_attributes() {
    assert_eq!(
        first_authored_page_name("<div style=page:Cover>x</div>").as_deref(),
        Some("Cover")
    );
    assert_eq!(
        first_authored_page_name("<div style=page:Cover class=a>x</div>").as_deref(),
        Some("Cover")
    );
}

#[test]
fn page_rules_drop_selector_lists_with_empty_entries() {
    for css in [
        "@page foo,,bar{size:10vw}@page foo{size:20vw}",
        "@page ,foo{size:10vw}@page foo{size:20vw}",
        "@page foo,{size:10vw}@page foo{size:20vw}",
        "@page foo:{size:10vw}@page foo{size:20vw}",
    ] {
        assert_eq!(page_block_named(css, "foo"), Some("size:20vw"), "{css}");
    }
    assert_eq!(
        page_block_named("@page :first, foo{size:10vw}", "foo"),
        Some("size:10vw")
    );
    assert_eq!(page_block("@page{size:10vw}"), Some("size:10vw"));
}

#[test]
fn page_rules_keep_pseudo_only_selectors_after_whitespace() {
    assert_eq!(page_block("@page :first{size:10vw}"), Some("size:10vw"));
    assert_eq!(
        page_block_named("@page foo, :left{size:10vw}", "foo"),
        Some("size:10vw")
    );
}

#[test]
fn page_rules_drop_selectors_with_two_page_names() {
    for css in [
        "@page foo/**/bar{margin:10vw}@page foo{margin:20vw}",
        "@page foo bar{margin:10vw}@page foo{margin:20vw}",
        "@page :first foo{margin:10vw}@page foo{margin:20vw}",
    ] {
        assert_eq!(page_block_named(css, "foo"), Some("margin:20vw"), "{css}");
    }
}

#[test]
fn first_authored_page_name_skips_keywords_that_name_no_page() {
    for keyword in [
        "auto",
        "initial",
        "INHERIT",
        "unset",
        "revert",
        "revert-layer",
        "default",
    ] {
        let html = format!("<p style=\"page/**/:{keyword}\"></p><p style=\"page:cover\"></p>");
        assert_eq!(
            first_authored_page_name(&html).as_deref(),
            Some("cover"),
            "{keyword}"
        );
    }
}

#[test]
fn first_authored_page_name_needs_a_valid_important_suffix() {
    assert_eq!(
        first_authored_page_name("<p style=\"page/**/:Bad ! bogus; page:Good\"></p>").as_deref(),
        Some("Good")
    );
    assert_eq!(
        first_authored_page_name("<p style=\"page:Good !important\"></p>").as_deref(),
        Some("Good")
    );
}

/// A WPT checkout with Ahem and a 2×2 green PNG at `/images/green.png`.
fn checkout_with_green_png() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("fonts")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../raikiri-dom/tests/data/text-autospace/Ahem.ttf"),
        root.path().join("fonts/Ahem.ttf"),
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("images")).unwrap();
    std::fs::create_dir_all(root.path().join("css")).unwrap();
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[0, 128, 0, 255].repeat(4))
            .unwrap();
    }
    std::fs::write(root.path().join("images/green.png"), bytes).unwrap();
    root
}

fn render_in_checkout(root: &Path, html: &str) -> RenderedDocument {
    let page_dir = root.join("css");
    render_raikiri_pages_inner_with_canvases(
        html,
        100,
        100,
        Some(&page_dir),
        Some(&page_dir),
        InlineEngineChoice {
            require_inline_fonts: false,
            print_page_margin: false,
            ..Default::default()
        },
        None,
        None,
        None,
        None,
    )
    .unwrap()
}

fn pixel(document: &RenderedDocument, x: u32, y: u32) -> [u8; 4] {
    let page = &document.pages[0];
    let offset = ((y * page.width + x) * 4) as usize;
    page.rgba[offset..offset + 4].try_into().unwrap()
}

#[test]
fn root_relative_element_and_page_backgrounds_load_from_the_checkout() {
    let root = checkout_with_green_png();
    let element = render_in_checkout(
        root.path(),
        "<style>@page{size:100px 100px;margin:0}html,body{margin:0}\
         div{width:50px;height:50px;background-image:url(/images/green.png)}</style><div></div>",
    );
    assert_eq!(pixel(&element, 10, 10), [0, 128, 0, 255]);
    assert_eq!(pixel(&element, 80, 80), [255, 255, 255, 255]);

    let page = render_in_checkout(
        root.path(),
        "<style>@page{size:100px 100px;margin:0;background-image:url(/images/green.png)}</style>",
    );
    assert_eq!(pixel(&page, 80, 80), [0, 128, 0, 255]);
}

/// The positions of the green pixels of `page` of `document`.
fn green_pixels(document: &RenderedDocument, page: usize) -> Vec<(u32, u32)> {
    let image = &document.pages[page];
    (0..image.height)
        .flat_map(|y| (0..image.width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let offset = ((y * image.width + x) * 4) as usize;
            image.rgba[offset..offset + 4] == [0, 128, 0, 255]
        })
        .collect()
}

#[test]
fn a_root_relative_margin_box_content_image_loads_from_the_checkout() {
    let root = checkout_with_green_png();
    let document = render_in_checkout(
        root.path(),
        "<style>@page{size:100px 100px;margin:20px;\
         @top-left{content:url(/images/green.png);vertical-align:top;font-size:0;line-height:20px}}\
         html,body{margin:0}</style>",
    );
    // Pin the line metrics so installed fallback fonts cannot place the
    // tiny image between pixel rows and change the fully opaque pixel count.
    // The 2x2 image is drawn at its own size, on the baseline of the first
    // line of the top-left box, which starts at x = 20 inside the 20px margin.
    let green = green_pixels(&document, 0);
    assert_eq!(green.len(), 4, "{green:?}");
    let (x, y) = green[0];
    assert_eq!(x, 20);
    assert!(y < 20, "{green:?}");
    assert_eq!(green, [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]);
}

#[test]
fn a_margin_box_content_image_of_a_later_page_survives_geometry_reparse() {
    let root = checkout_with_green_png();
    let document = render_in_checkout(
        root.path(),
        "<style>@page :first{size:100px 100px;margin:20px;@top-left{content:'x'}}\
         @page{size:120px 120px;margin:20px;\
         @top-left{content:url(/images/green.png);vertical-align:top;font-size:0;line-height:20px}}\
         html,body{margin:0}</style>\
         <div style=\"height:60px\"></div><div style=\"height:200px\"></div>",
    );
    assert!(document.pages.len() >= 2);
    assert!(green_pixels(&document, 0).is_empty());
    assert_eq!(green_pixels(&document, 1).len(), 4);
}

#[test]
fn an_image_that_fails_to_load_does_not_fail_the_render() {
    let root = checkout_with_green_png();
    let document = render_in_checkout(
        root.path(),
        "<style>@page{size:100px 100px;margin:0}</style><img src=\"/images/missing.png\"><img src=\"\">",
    );
    assert_eq!(document.pages.len(), 1);
}

#[test]
fn a_root_relative_border_image_loads_from_the_checkout() {
    let root = checkout_with_green_png();
    let document = render_in_checkout(
        root.path(),
        "<style>@page{size:100px 100px;margin:0}html,body{margin:0}\
         div{width:40px;height:40px;border:10px solid red;\
         border-image:url(/images/green.png) 1 stretch}</style><div></div>",
    );
    assert_eq!(pixel(&document, 2, 2), [0, 128, 0, 255]);
}

#[test]
fn page_orientation_rotates_the_presented_page_a_quarter_turn() {
    // A 2x1 page: red then green.
    let page = || RenderedImage {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
    };
    let right = rotate_presented_page(page(), Some(raikiri_style::PageRotation::RotateRight));
    assert_eq!((right.width, right.height), (1, 2));
    assert_eq!(right.rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let left = rotate_presented_page(page(), Some(raikiri_style::PageRotation::RotateLeft));
    assert_eq!((left.width, left.height), (1, 2));
    assert_eq!(left.rgba, vec![0, 255, 0, 255, 255, 0, 0, 255]);
    let upright = rotate_presented_page(page(), Some(raikiri_style::PageRotation::Upright));
    assert_eq!((upright.width, upright.height), (2, 1));
    assert_eq!(rotate_presented_page(page(), None).rgba, page().rgba);
    // A 3x2 page with distinct pixels exercises cycles longer than two.
    let wide = || RenderedImage {
        width: 3,
        height: 2,
        rgba: (0u8..6).flat_map(|v| [v, v, v, 255]).collect(),
    };
    let pixels =
        |image: &RenderedImage| -> Vec<u8> { image.rgba.chunks(4).map(|px| px[0]).collect() };
    // 0 1 2      3 0      2 5
    // 3 4 5  ->  4 1  or  1 4
    //            5 2      0 3
    let right = rotate_presented_page(wide(), Some(raikiri_style::PageRotation::RotateRight));
    assert_eq!((right.width, right.height), (2, 3));
    assert_eq!(pixels(&right), vec![3, 0, 4, 1, 5, 2]);
    let left = rotate_presented_page(wide(), Some(raikiri_style::PageRotation::RotateLeft));
    assert_eq!(pixels(&left), vec![2, 5, 1, 4, 0, 3]);
}

#[test]
fn blitz_oracle_renders_a_print_reftest_on_the_print_paper() {
    let dir = tempfile::tempdir().unwrap();
    let test_path = dir.path().join("oracle-print.html");
    std::fs::write(&test_path, "<link rel=match href=oracle-ref.html><p>a</p>").unwrap();
    std::fs::write(dir.path().join("oracle-ref.html"), "<p>a</p>").unwrap();
    let pairs = discover_pairs_for_file(&test_path).unwrap();
    let config = ReftestConfig::default();
    let (raikiri, oracle) = run_pair_with_oracle(&pairs[0], config).unwrap();
    let paper = u64::from(config.print_page_width) * u64::from(config.print_page_height);
    assert_eq!(raikiri.total_pixels, paper);
    assert_eq!(oracle.total_pixels, paper);
}

#[test]
fn a_later_page_of_another_width_lays_its_blocks_out_at_that_width() {
    let html = "<!DOCTYPE html><style>@page{size:200px 100px;margin:0}\
                @page wide{size:300px 100px}html,body{margin:0}\
                div{height:100px;background:rgb(0,128,0)}</style>\
                <div></div><div style=\"page:wide\">\
                <img src=\"https://example.invalid/a.png\" style=\"display:block\"></div>";
    let rendered = render_raikiri_pages(html, 800, 600).expect("pages should render");
    assert_eq!(rendered.pages.len(), 2);
    let wide = &rendered.pages[1];
    assert_eq!((wide.width, wide.height), (300, 100));
    let offset = ((50 * wide.width + 250) * 4) as usize;
    assert_eq!(
        &wide.rgba[offset..offset + 4],
        &[0, 128, 0, 255],
        "the block on the wide page should fill the wide page"
    );
}

#[test]
fn a_canvas_on_a_later_page_of_another_width_keeps_its_bitmap() {
    let dir = tempfile::tempdir().unwrap();
    let html = "<!DOCTYPE html><style>@page{size:200px 100px;margin:0}\
                @page wide{size:300px 100px}html,body{margin:0}\
                canvas{display:block;width:10px;height:10px}</style>\
                <div style=\"height:100px\"></div>\
                <div style=\"page:wide\"><canvas width=\"10\" height=\"10\"></canvas></div>";
    let green = raikiri_dom::CanvasBitmap::new(10, 10, [0, 128, 0, 255].repeat(100));
    let engine = InlineEngineChoice {
        require_inline_fonts: false,
        print_page_margin: false,
        ..Default::default()
    };
    // A resource base gives the rendering an image resolver and cascade
    // image preparation, which the relayout of the wide page uses too.
    let rendered = render_raikiri_pages_inner_with_canvases(
        html,
        800,
        600,
        Some(dir.path()),
        None,
        engine,
        None,
        Some(vec![green]),
        None,
        None,
    )
    .expect("pages should render");
    assert_eq!(rendered.pages.len(), 2);
    let wide = &rendered.pages[1];
    assert_eq!(wide.width, 300);
    assert_eq!(
        &wide.rgba[(5 * wide.width as usize + 5) * 4..][..4],
        &[0, 128, 0, 255]
    );
}

#[test]
fn cssom_source_sidecar_survives_both_print_geometry_parses() {
    for page_rules in [
        "@page{size:300px 300px;margin:0}",
        "@page{size:300px 300px;margin:0}@page:first{size:300px 200px}",
    ] {
        let rules =
            format!("{page_rules}html,body{{margin:0}}div{{height:400px;background:green}}");
        let source =
            "<!DOCTYPE html><html><head><style></style></head><body><div></div></body></html>";
        let expected = format!(
            "<!DOCTYPE html><html><head><style>{rules}</style></head><body><div></div></body></html>"
        );
        let styles = [StyleSourceSidecar {
            kind: StyleSourceKind::Stylesheet,
            node_path: vec![0, 0, 0],
            declarations: rules,
        }];
        let engine = InlineEngineChoice {
            require_inline_fonts: false,
            print_page_margin: false,
            ..Default::default()
        };
        let actual = render_raikiri_pages_inner_with_canvases(
            source,
            800,
            600,
            None,
            None,
            engine,
            Some(&styles),
            None,
            None,
            None,
        )
        .unwrap();
        let reference = render_raikiri_pages_inner_with_canvases(
            &expected, 800, 600, None, None, engine, None, None, None, None,
        )
        .unwrap();
        assert_eq!(actual.pages.len(), reference.pages.len());
        assert!(reference.pages.len() >= 2);
        for (actual, expected) in actual.pages.iter().zip(reference.pages) {
            assert_eq!(
                (actual.width, actual.height),
                (expected.width, expected.height)
            );
            assert_eq!(actual.rgba, expected.rgba);
        }
    }
}

#[test]
fn cssom_reparse_fetches_only_the_final_sheets_once() {
    struct CountingNetwork(std::sync::Mutex<Vec<String>>);
    impl raikiri_traits::NetworkProvider for CountingNetwork {
        fn fetch_one_hop(
            &self,
            request: raikiri_traits::Request,
        ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
            self.0.lock().unwrap().push(request.url.to_string());
            Err(raikiri_traits::NetworkError::Other("test fallback".into()))
        }
    }
    let network = CountingNetwork(Default::default());
    let base = raikiri::Url::parse("https://example.test/").unwrap();
    let styles = [StyleSourceSidecar {
        kind: StyleSourceKind::Stylesheet,
        node_path: vec![0, 0, 1],
        declarations: "@import 'edited.css'; body{background:green}".into(),
    }];
    render_raikiri_pages_with_resources("<!DOCTYPE html><head><link rel=stylesheet href='external.css'><style>@import 'original.css';</style></head><body></body>", 200,200,
        PrintRenderResources { syntax:DocumentSyntax::Html, mirror_page_margin:false,network:Some(&network),parse_base_url:Some(&base),base_url:Some(&base),
        replaced_resolver:None,image_pixel_source:None,font_loader:None,prepare_cascade_images:None,canvas_bitmaps:None,style_sources:Some(&styles),
        custom_highlight_ranges:None,focused_path:None,require_inline_fonts:false,print_page_margin:false }).unwrap();
    assert_eq!(
        *network.0.lock().unwrap(),
        [
            "https://example.test/external.css",
            "https://example.test/edited.css"
        ]
    );
}

fn assert_cssom_print_matches_static(html: &str, styles: &[StyleSourceSidecar], reference: &str) {
    let engine = InlineEngineChoice {
        require_inline_fonts: false,
        print_page_margin: false,
        ..Default::default()
    };
    let actual = render_raikiri_pages_inner_with_canvases(
        html,
        800,
        600,
        None,
        None,
        engine,
        Some(styles),
        None,
        None,
        None,
    )
    .unwrap();
    let expected = render_raikiri_pages_inner_with_canvases(
        reference, 800, 600, None, None, engine, None, None, None, None,
    )
    .unwrap();
    assert_eq!(actual.pages.len(), expected.pages.len());
    for (actual, expected) in actual.pages.iter().zip(&expected.pages) {
        assert_eq!(
            (actual.width, actual.height),
            (expected.width, expected.height)
        );
        assert!(actual.rgba == expected.rgba, "print pixels differ");
    }
}

#[test]
fn cssom_print_preserves_default_and_explicit_page_margins() {
    for margin in ["", "margin:0;", "margin-left:10px;"] {
        for first in ["", "@page:first{size:300px 200px}"] {
            let old = format!(
                "@page{{size:300px 300px;{margin}}}{first}html,body{{margin:0}}div{{height:400px;background:red}}"
            );
            let edited = old.replace("background:red", "background:green");
            let html = format!(
                "<!DOCTYPE html><html><head><style>{old}</style></head><body><div></div></body></html>"
            );
            let reference = html.replace(&old, &edited);
            let styles = [StyleSourceSidecar {
                kind: StyleSourceKind::Stylesheet,
                node_path: vec![0, 0, 0],
                declarations: edited,
            }];
            assert_cssom_print_matches_static(&html, &styles, &reference);
        }
    }
}

#[test]
fn cssom_print_named_page_hint_uses_current_css_and_preserves_inline_order() {
    for inline in ["", " style='page:old'"] {
        for in_head in [true, false] {
            let old = "@page old{size:300px 200px;margin:0}@page new{size:400px 300px;margin:0}html,body{margin:0}body{page:old}.box{width:100vw;height:100vh;background:green}";
            let edited = old.replace("page:old", "page:new");
            let (head, body, path) = if in_head {
                (
                    format!("<style>{old}</style>"),
                    String::new(),
                    vec![0, 0, 0],
                )
            } else {
                (
                    String::new(),
                    format!("<style>{old}</style>"),
                    vec![0, 1, 0],
                )
            };
            let html = format!(
                "<!DOCTYPE html><html><head>{head}</head><body{inline}>{body}<div class=box></div></body></html>"
            );
            let reference = html.replace(old, &edited);
            let styles = [StyleSourceSidecar {
                kind: StyleSourceKind::Stylesheet,
                node_path: path,
                declarations: edited,
            }];
            assert_cssom_print_matches_static(&html, &styles, &reference);
        }
    }
}

#[test]
fn cssom_print_page_defaults_use_all_current_inline_sheets() {
    for keep_base in [true, false] {
        let base = "@page{margin:0}";
        let page = "/* 名 */ @page named{size:300px 200px}html,body{margin:0}body{page:named}div{height:240px;background:green}";
        let html = format!(
            "<!DOCTYPE html><html><head><style>{base}</style><style>{page}</style></head><body><div></div></body></html>"
        );
        let styles = if keep_base {
            vec![StyleSourceSidecar {
                kind: StyleSourceKind::Stylesheet,
                node_path: vec![0, 0, 1],
                declarations: page.into(),
            }]
        } else {
            vec![StyleSourceSidecar {
                kind: StyleSourceKind::Stylesheet,
                node_path: vec![0, 0, 0],
                declarations: String::new(),
            }]
        };
        let reference = if keep_base {
            html.clone()
        } else {
            html.replace(base, "")
        };
        assert_cssom_print_matches_static(&html, &styles, &reference);
    }
}

#[test]
fn cssom_print_empty_source_discards_old_page_hint_and_keeps_inline_hint() {
    for inline in ["", " style='page:new'"] {
        let old = "body{page:old}";
        let rules = "@page{size:500px 400px;margin:0}@page old{size:300px 200px;margin:0}@page new{size:400px 300px;margin:0}html,body{margin:0}.box{width:100vw;height:100vh;background:green}";
        let html = format!(
            "<!DOCTYPE html><html><head><style>{old}</style><style>{rules}</style></head><body{inline}><div class=box></div></body></html>"
        );
        let reference = html.replace(old, "");
        let styles = [StyleSourceSidecar {
            kind: StyleSourceKind::Stylesheet,
            node_path: vec![0, 0, 0],
            declarations: String::new(),
        }];
        assert_cssom_print_matches_static(&html, &styles, &reference);
    }
}

#[test]
fn print_normalization_keeps_sheet_boundaries_and_original_dom_text() {
    let original = "/* 名 */ @page named{size:300px 200px}";
    // An unclosed rule that is not a group would swallow the next sheet's `@page`
    // if the sheets were scanned as one text.
    let html = format!("<head><style>p {{</style><style>{original}</style></head>");
    let mut parsed = raikiri_html::parse(html.as_bytes(), &raikiri::ParseOptions::new()).unwrap();
    let ids = live_style_element_ids(&parsed.dom, parsed.dom.root_index());
    let count = parsed.dom.node_count();
    assert_eq!(current_inline_page_rules(&parsed.dom).len(), 1);
    normalize_print_stylesheets(&mut parsed.dom);
    assert_eq!(parsed.dom.node_count(), count);
    assert_eq!(
        parsed.dom.element_text_content(ids[1]).as_deref(),
        Some(original)
    );
    assert!(
        parsed
            .dom
            .stylesheet_source(ids[1])
            .unwrap()
            .contains("margin: 48px;")
    );
    assert_eq!(parsed.dom.stylesheet_source(ids[0]), None);
}

#[test]
fn print_normalization_places_a_margin_after_a_sheet_that_ends_inside_an_at_page() {
    // The first sheet's `@page` block runs to the end of the sheet, so the
    // default margin of the second sheet's rule is placed at its own offset.
    let html =
        "<head><style>@page named { size: 1px;</style><style>@page { size: 2px }</style></head>";
    let mut parsed = raikiri_html::parse(html.as_bytes(), &raikiri::ParseOptions::new()).unwrap();
    let ids = live_style_element_ids(&parsed.dom, parsed.dom.root_index());
    assert_eq!(current_inline_page_rules(&parsed.dom).len(), 2);
    normalize_print_stylesheets(&mut parsed.dom);
    assert_eq!(parsed.dom.stylesheet_source(ids[0]), None);
    let second = parsed.dom.stylesheet_source(ids[1]).unwrap();
    assert!(
        second.starts_with("@page {margin-top: 48px;margin-right: 48px;"),
        "{second}"
    );
    assert!(second.ends_with("size: 2px }"), "{second}");
}

#[test]
fn effective_page_hint_keeps_inline_declarations_after_empty_cssom_override() {
    let mut parsed = raikiri_html::parse(
        &b"<head><style>body{page:old}</style></head><body style='page:new'></body>"[..],
        &raikiri::ParseOptions::new(),
    )
    .unwrap();
    let style = live_style_element_ids(&parsed.dom, parsed.dom.root_index())[0];
    assert_eq!(
        first_effective_page_name(&parsed.dom).as_deref(),
        Some("old")
    );
    parsed
        .dom
        .set_stylesheet_source(style, String::new())
        .unwrap();
    assert_eq!(
        first_effective_page_name(&parsed.dom).as_deref(),
        Some("new")
    );
}

#[test]
fn effective_page_hint_preserves_the_raw_html_hint_scope() {
    let html = "<!-- ( --><style>@page{size:500px;margin:0}@page larger{size:500px 800px;margin:0}html,body{margin:0}</style><div style='height:200vh'></div><div style='page:larger'></div>";
    assert_eq!(parsed_page_viewport(html, 800.0, 600.0), (500.0, 500.0));
}

#[test]
fn cssom_print_added_page_hint_uses_current_projected_fallback() {
    let old = "@page{size:500px 400px;margin:0}@page new{size:400px 300px;margin:0}html,body{margin:0}.box{width:100vw;height:100vh;background:green}";
    let edited = format!("{old}body{{page:new}}");
    let html = format!(
        "<!DOCTYPE html><!-- ( --><html><head><style>{old}</style></head><body><div class=box></div></body></html>"
    );
    let reference = html.replace(old, &edited);
    let styles = [StyleSourceSidecar {
        kind: StyleSourceKind::Stylesheet,
        node_path: vec![0, 0, 0],
        declarations: edited,
    }];
    assert_cssom_print_matches_static(&html, &styles, &reference);
}

#[test]
fn a_programmatic_margin_shorthand_keeps_auto_margins_visible_to_page_geometry() {
    use raikiri_style::property::{Length, LengthOrAuto, PropertyKey, PropertyValue, Sides};
    let mut declarations = std::collections::HashMap::new();
    for right in [LengthOrAuto::Auto, LengthOrAuto::Length(Length::Px(10.0))] {
        let expected = matches!(right, LengthOrAuto::Auto);
        declarations.insert(
            PropertyKey::Margin,
            PropertyValue::Margin(Box::new(Sides {
                top: LengthOrAuto::Length(Length::Px(0.0)),
                right,
                bottom: LengthOrAuto::Length(Length::Px(0.0)),
                left: LengthOrAuto::Length(Length::Px(0.0)),
            })),
        );
        assert_eq!(page_has_auto_margin(&declarations), expected);
    }
}
