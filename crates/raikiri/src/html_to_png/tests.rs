use super::*;

/// PNG magic bytes: \x89 P N G \r \n \x1A \n (same pin as raikiri-vrt tests).
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// Check that `html_to_png` and `html_to_png_with_render_fonts` delegate to
/// the shared implementation (DRY delegation).
#[test]
fn html_to_png_and_the_font_variant_delegate_to_impl() {
    let input = br#"<p>x</p>"#;
    let a = html_to_png(&input[..]).expect("html_to_png Ok");
    let a_impl = html_to_png_impl(&input[..], None).expect("html_to_png_impl Ok");
    assert_eq!(a, a_impl, "html_to_png must produce byte-identical PNG");
    let b = html_to_png_with_render_fonts(&input[..], ahem_fonts())
        .expect("html_to_png_with_render_fonts Ok");
    let b_impl = html_to_png_impl(&input[..], Some(ahem_fonts())).expect("html_to_png_impl Ok");
    assert_eq!(
        b, b_impl,
        "html_to_png_with_render_fonts must produce byte-identical PNG"
    );
}

#[test]
fn html_to_png_returns_png_bytes_for_hello_world() {
    let html = b"<p style=\"color:red\">Hi</p>";
    let png = html_to_png(&html[..]).expect("html_to_png must succeed");
    assert!(
        png.len() > 8,
        "PNG payload should include header + IDAT chunks"
    );
    assert_eq!(
        &png[..8],
        &PNG_MAGIC,
        "output must start with PNG magic bytes; got {:?}",
        &png[..8]
    );
}

#[test]
fn html_to_png_uses_first_page_size_descriptor_for_png_dimensions() {
    let html =
        br#"<html><head><style>@page { size: 300px 50px }</style></head><body>Hi</body></html>"#;
    let png = html_to_png(&html[..]).expect("custom @page size should render");
    assert!(png.len() >= 24, "PNG must contain the IHDR header");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!((width, height), (300, 50));
}

#[test]
fn html_to_png_rejects_page_that_exceeds_raster_byte_budget() {
    let html = br#"<html><head><style>@page { size: 4097px 4096px; margin: 0 }</style></head><body>x</body></html>"#;
    let error = match html_to_png(&html[..]) {
        Err(error) => error,
        Ok(png) => panic!(
            "oversized page unexpectedly rendered ({} output bytes)",
            png.len()
        ),
    };
    assert!(
        matches!(error, RenderError::LimitExceeded { .. }),
        "expected a structured raster limit error, got {error:?}"
    );
}

#[test]
fn resolver_backed_png_render_prepares_inside_marker_images() {
    use raikiri_traits::{
        DecodedImage, ImagePixelSource, IntrinsicBox, ReplacedResolver, ResolveDisposition,
        ResolvedIntrinsic, ResolverError, ResolverRequest,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    struct Marker(AtomicBool);
    impl ReplacedResolver for Marker {
        fn resolve(
            &self,
            request: ResolverRequest<'_>,
        ) -> Result<ResolvedIntrinsic, ResolverError> {
            assert_eq!(request.url().as_str(), "https://images.test/marker.png");
            self.0.store(true, Ordering::SeqCst);
            Ok(ResolvedIntrinsic::new(
                IntrinsicBox::new(8.0, 8.0),
                ResolveDisposition::Ok,
            ))
        }
    }
    impl ImagePixelSource for Marker {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            self.0
                .load(Ordering::SeqCst)
                .then(|| Arc::new(DecodedImage::new(8, 8, [255, 0, 0, 255].repeat(8 * 8))))
        }
    }
    let marker = Marker(AtomicBool::new(false));
    let html = br#"<style>body{margin:0}li{list-style:inside url(https://images.test/marker.png)}</style><li>body</li>"#;
    let rendered = html_to_png_with_resolver(html.as_slice(), &marker, &marker).unwrap();
    assert!(marker.0.load(Ordering::SeqCst));
    assert_ne!(rendered, html_to_png(html.as_slice()).unwrap());
    for (html, expected) in [
        (
            "<base href='https://images.test/'><li style='list-style:inside url(marker.png)'>body</li>",
            true,
        ),
        (
            "<li style='list-style:inside url(marker.png)'>body</li>",
            false,
        ),
        ("<li style='list-style:inside decimal'>body</li>", false),
        (
            "<style>li::marker{content:'custom'}</style><li style='list-style:inside url(https://images.test/marker.png)'>body</li>",
            false,
        ),
        (
            "<style>p::before{content:url(https://images.test/marker.png)}</style><p>body</p>",
            true,
        ),
        (
            "<base href='https://images.test/'><style>p::after{content:'a' url(marker.png)}</style><p>body</p>",
            true,
        ),
        (
            "<style>p::before{content:url(marker.png)}</style><p>body</p>",
            false,
        ),
        // A floated pseudo-element is laid out in a float of its own, and an
        // absolutely positioned one in a box of its own.
        (
            "<style>p::before{content:url(https://images.test/marker.png);float:left}</style><p>body</p>",
            true,
        ),
        (
            "<style>p::before{content:url(https://images.test/marker.png);position:absolute}</style><p>body</p>",
            true,
        ),
        // The `::before` of a flex container is an item.
        (
            "<style>p::before{content:url(https://images.test/marker.png)}</style><p style='display:flex'>body</p>",
            true,
        ),
        (
            "<style>p::before{content:url(https://images.test/marker.png);position:absolute}</style><p style='display:flex'>body</p>",
            true,
        ),
        // Columns lay out no generated float.
        (
            "<style>p::before{content:url(https://images.test/marker.png);float:left}</style><p style='columns:2'>body</p>",
            false,
        ),
        // Elements in a `display: none` subtree generate no boxes.
        (
            "<style>p::before{content:url(https://images.test/marker.png)}</style><p style='display:none'>body</p>",
            false,
        ),
        (
            "<style>p::before{content:url(https://images.test/marker.png)}</style><div style='display:none'><div><p>body</p></div></div>",
            false,
        ),
    ] {
        let marker = Marker(AtomicBool::new(false));
        html_to_png_with_resolver(html.as_bytes(), &marker, &marker).unwrap();
        assert_eq!(marker.0.load(Ordering::SeqCst), expected);
    }
}

#[test]
fn html_to_png_with_resolver_uses_raster_border_width_snapping() {
    use raikiri_traits::{
        DecodedImage, ImagePixelSource, ReplacedResolver, ResolvedIntrinsic, ResolverError,
        ResolverRequest,
    };
    use std::sync::Arc;

    struct NoopResolver;
    impl ReplacedResolver for NoopResolver {
        fn resolve(
            &self,
            _request: ResolverRequest<'_>,
        ) -> Result<ResolvedIntrinsic, ResolverError> {
            Ok(ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(0.0, 0.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }
    impl ImagePixelSource for NoopResolver {
        fn get_decoded(&self, _url: &url::Url) -> Option<Arc<DecodedImage>> {
            None
        }
    }

    let html = br#"<div style="width:20px;height:20px;border:1.4px solid black"></div>"#;
    let resolver = NoopResolver;
    let with_resolver = html_to_png_with_resolver(html.as_slice(), &resolver, &resolver).unwrap();
    let regular = html_to_png(html.as_slice()).unwrap();
    assert_eq!(with_resolver, regular);
}

/// Exercise intrinsic sizing, decoding and painting through the resolver API.
#[test]
fn html_to_png_with_resolver_paints_an_img_element() {
    use raikiri_net::{FileNetworkProvider, ImageResolver};
    use std::io::Write;

    // 2x1 PNG with red and green pixels (identical bytes to
    // `TINY_PNG` in raikiri-net's image_resolver.rs).
    const PNG_BYTES: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 249, 207, 192, 240,
        159, 17, 72, 0, 0, 16, 33, 3, 3, 30, 93, 32, 80, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
        130,
    ];
    let mut tmp = tempfile::NamedTempFile::with_suffix(".png").unwrap();
    tmp.write_all(PNG_BYTES).unwrap();
    let url = url::Url::from_file_path(tmp.path()).unwrap();

    let html = format!(
        r#"<html><head><style>img {{ width: 20px; height: 20px }}</style></head><body><img src="{url}"></body></html>"#
    );

    let resolver = ImageResolver::new(FileNetworkProvider);
    let png = html_to_png_with_resolver(html.as_bytes(), &resolver, &resolver)
        .expect("should render with a resolved <img>");

    assert_eq!(&png[0..8], &PNG_MAGIC);

    // Magic bytes alone would pass even if resolve/decode/paint silently
    // no-op'd (unresolved `<img>` just paints nothing, per
    // `raikiri_traits::ImagePixelSource::get_decoded` doc). Compare
    // against the resolver-less path (same HTML/geometry) to prove the
    // decoded pixels actually reached the canvas.
    let without_resolver = html_to_png(html.as_bytes()).expect("baseline render");
    assert_ne!(
        png, without_resolver,
        "resolver path must paint different pixels than the no-resolver baseline"
    );
}

/// A `ReplacedResolver::resolve()` `Err` is terminal: it must fail the
/// whole render as `RenderError::Resolver`, not be swallowed into a
/// silently unsized `<img>`. Graceful degradation is the Consumer's job,
/// expressed as `Ok(ResolvedIntrinsic::new(intrinsic, ResolveDisposition::Fallback { .. }))`
/// (see `raikiri_traits::ReplacedResolver`'s doc), so raikiri must not
/// perform it on the Consumer's behalf.
#[test]
fn html_to_png_with_resolver_propagates_a_terminal_resolver_error() {
    use raikiri_traits::{
        DecodedImage, ImagePixelSource, ReplacedResolver, ResolvedIntrinsic, ResolverError,
        ResolverRequest,
    };
    use std::sync::Arc;

    struct AlwaysErrResolver;
    impl ReplacedResolver for AlwaysErrResolver {
        fn resolve(&self, _req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
            Err(ResolverError::Decode("simulated decode failure".into()))
        }
    }
    impl ImagePixelSource for AlwaysErrResolver {
        fn get_decoded(&self, _url: &url::Url) -> Option<Arc<DecodedImage>> {
            // Unreachable: the render fails before paint. Returning None
            // keeps this honest rather than fabricating pixels.
            None
        }
    }

    // The `src` must parse as an absolute URL — a relative one is skipped
    // before `resolve()` is ever called, which would make this vacuous.
    let resolver = AlwaysErrResolver;
    for html in [
        r#"<html><body><img src="file:///nonexistent-fixture.png"></body></html>"#,
        r#"<li style="list-style:inside url(file:///nonexistent-fixture.png)">body</li>"#,
        r#"<style>p::before{content:url(file:///nonexistent-fixture.png)}</style><p>body</p>"#,
    ] {
        let err = html_to_png_with_resolver(html.as_bytes(), &resolver, &resolver)
            .expect_err("a resolver Err must fail the render");
        assert!(matches!(
            err,
            RenderError::Resolver(ResolverError::Decode(_))
        ));
    }
}

#[test]
fn html_to_png_propagates_parse_error_from_io() {
    struct FailingReader;
    impl std::io::Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("boom"))
        }
    }
    let err = html_to_png(FailingReader).expect_err("must fail on reader error");
    assert!(
        matches!(err, RenderError::Parse(raikiri_traits::ParseError::Io(_))),
        "expected RenderError::Parse(ParseError::Io), got {err:?}"
    );
}

fn ahem_fonts() -> raikiri_html::RenderFonts {
    raikiri_html::FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts")
}

/// The document `html_to_png_impl` lays out, with `fonts` given.
fn parsed_with(html: &str, fonts: Option<raikiri_html::RenderFonts>) -> raikiri_html::HtmlDocument {
    let mut resources = raikiri_html::RenderResources::new();
    if let Some(fonts) = fonts {
        resources = resources.fonts(fonts);
    }
    raikiri_html::parse_html_with_resources(html.as_bytes(), &resources).expect("parse")
}

#[test]
fn a_bundled_font_set_builds_in_parallel() {
    let (uncascaded, _) = parsed_with("<p>a</p>", None).into_parts();
    assert!(!uncascaded.dom.has_font_collection());
    assert!(!uncascaded.dom.ifc_parallel_build());
    let (uncascaded, _) = parsed_with("<p>a</p>", Some(ahem_fonts())).into_parts();
    assert!(uncascaded.dom.has_font_collection());
    assert!(uncascaded.dom.ifc_parallel_build());
}

#[test]
fn a_bundled_font_set_measures_lh_under_a_normal_line_height() {
    // Ahem's ascent and descent fill the em box with no line gap.
    let html = r#"<div style="font-family:Ahem;font-size:20px;height:1lh"></div>"#;
    let (uncascaded, cascade) = parsed_with(html, Some(ahem_fonts())).into_parts();
    let div = (0..uncascaded.dom.node_count())
        .find(|&i| uncascaded.dom.get_node(i).and_then(|n| n.tag_name()) == Some("div"))
        .expect("the div");
    assert_eq!(
        cascade.computed[div].height,
        raikiri_style::ComputedLengthPercentageOrAuto::Px(20.0)
    );
}

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));
