mod fragment_tests;

use super::*;
use raikiri_traits::{ReplacedResolver, ResolverRequest};

struct StaticBytesProvider(&'static [u8]);
impl raikiri_traits::NetworkProvider for StaticBytesProvider {
    fn fetch_one_hop(
        &self,
        _request: raikiri_traits::Request,
    ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
        Ok(raikiri_traits::FetchOutcome::Body(
            raikiri_traits::FetchedResource::new(
                self.0.to_vec().into(),
                url::Url::parse("file:///fixture.png").unwrap(),
            )
            .content_type(Some("image/png".into())),
        ))
    }
}

/// A hand-encoded 2x1 RGBA8 PNG (red, green), generated once via the
/// `png` crate's own encoder in a throwaway script — not checked-in
/// tooling, just a fixed byte constant.
const TINY_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 249, 207, 192, 240, 159,
    17, 72, 0, 0, 16, 33, 3, 3, 30, 93, 32, 80, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const TWO_COLOR_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1" viewBox="0 0 2 1"><rect width="1" height="1" fill="#ff0000"/><rect x="1" width="1" height="1" fill="#00ff00"/></svg>"##;

struct StaticSvgProvider(&'static [u8]);

impl raikiri_traits::NetworkProvider for StaticSvgProvider {
    fn fetch_one_hop(
        &self,
        request: raikiri_traits::Request,
    ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
        Ok(raikiri_traits::FetchOutcome::Body(
            raikiri_traits::FetchedResource::new(self.0.to_vec().into(), request.url)
                .content_type(Some("image/svg+xml".into())),
        ))
    }
}

#[test]
fn resolve_returns_intrinsic_size_from_decoded_png() {
    let resolver = ImageResolver::new(StaticBytesProvider(TINY_PNG));
    let url = url::Url::parse("file:///fixture.png").unwrap();
    let result = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    assert_eq!(
        (result.intrinsic.width, result.intrinsic.height),
        (2.0, 1.0)
    );
}

#[test]
fn resolves_svg_intrinsics_and_rasterizes_at_the_requested_size() {
    use raikiri_traits::{ImagePixelSource, ImageRasterSize};

    let resolver = ImageResolver::new(StaticSvgProvider(TWO_COLOR_SVG));
    let url = url::Url::parse("https://images.test/two-color.svg").unwrap();
    let resolved = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let natural = resolver
        .intrinsic_size(&url)
        .expect("SVG metadata is cached");
    let decoded = resolver
        .get_decoded_at_size(
            &url,
            ImageRasterSize {
                width: 4.0,
                height: 2.0,
            },
            None,
        )
        .expect("SVG rasterizes at the requested size");

    assert_eq!(
        (resolved.intrinsic.width, resolved.intrinsic.height),
        (2.0, 1.0)
    );
    assert_eq!(natural.width, Some(2.0));
    assert_eq!(natural.height, Some(1.0));
    assert_eq!(natural.aspect_ratio, Some(2.0));
    assert_eq!((decoded.width, decoded.height), (4, 2));
    assert_eq!(&decoded.rgba[..4], &[255, 0, 0, 255]);
    assert_eq!(&decoded.rgba[8..12], &[0, 255, 0, 255]);
}

#[test]
fn resolves_percent_encoded_data_svg_with_ratio_only_intrinsics() {
    use raikiri_traits::ImagePixelSource;

    let source = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 2"><rect width="4" height="2" fill="blue"/></svg>"#;
    let encoded = source
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect::<String>();
    let url = url::Url::parse(&format!("data:image/svg+xml,{encoded}")).unwrap();
    let resolver = ImageResolver::new(RejectingProvider);
    let resolved = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let natural = resolver
        .intrinsic_size(&url)
        .expect("SVG metadata is cached");

    assert_eq!(resolved.intrinsic.aspect_ratio, Some(2.0));
    assert_eq!(natural.width, None);
    assert_eq!(natural.height, None);
    assert_eq!(natural.aspect_ratio, Some(2.0));
}

#[test]
fn get_decoded_after_resolve_returns_cached_pixels() {
    use raikiri_traits::ImagePixelSource;
    let resolver = ImageResolver::new(StaticBytesProvider(TINY_PNG));
    let url = url::Url::parse("file:///fixture.png").unwrap();
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let decoded = resolver
        .get_decoded(&url)
        .expect("should be cached after resolve");
    assert_eq!((decoded.width, decoded.height), (2, 1));
    assert_eq!(decoded.rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]); // red px, green px
}

/// Encodes an 8-bit PNG of `color` from `data` and hands it to a fresh
/// resolver, returning that resolver plus the fixture URL. The bytes are
/// produced by `png::Encoder` at test time (same approach as the
/// 16-bit-depth PNG coverage below) rather than hand-crafted, so the
/// fixtures stay valid if the `png` crate's output details change.
fn resolver_for_encoded(
    color: png::ColorType,
    width: u32,
    height: u32,
    data: &[u8],
    palette: Option<Vec<u8>>,
) -> (ImageResolver<StaticBytesProvider>, url::Url) {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        if let Some(palette) = palette {
            encoder.set_palette(palette);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
    }
    (
        ImageResolver::new(StaticBytesProvider(Box::leak(buf.into_boxed_slice()))),
        url::Url::parse("file:///fixture.png").unwrap(),
    )
}

/// `ColorType::Rgb` is the most common real-world PNG color type, and its
/// arm does real 3→4 byte index arithmetic. Pin both the expansion and
/// the opaque alpha it synthesizes.
#[test]
fn decodes_rgb_png_to_rgba8_with_opaque_alpha() {
    use raikiri_traits::ImagePixelSource;

    // 2x1: red, then blue.
    let (resolver, url) =
        resolver_for_encoded(png::ColorType::Rgb, 2, 1, &[255, 0, 0, 0, 0, 255], None);
    let resolved = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    assert_eq!(
        (resolved.intrinsic.width, resolved.intrinsic.height),
        (2.0, 1.0)
    );

    let decoded = resolver.get_decoded(&url).expect("cached after resolve");
    assert_eq!(
        decoded.rgba,
        vec![255, 0, 0, 255, 0, 0, 255, 255],
        "each 3-byte RGB pixel must expand to RGBA with alpha=255"
    );
}

/// `ColorType::Grayscale` expands 1 byte to 4, replicating the gray value
/// across R/G/B and synthesizing an opaque alpha.
#[test]
fn decodes_grayscale_png_to_rgba8_with_replicated_channels() {
    use raikiri_traits::ImagePixelSource;

    // 3x1: black, mid-gray, white.
    let (resolver, url) =
        resolver_for_encoded(png::ColorType::Grayscale, 3, 1, &[0, 128, 255], None);
    resolver.resolve(ResolverRequest::new(&url)).unwrap();

    let decoded = resolver.get_decoded(&url).expect("cached after resolve");
    assert_eq!(
        decoded.rgba,
        vec![0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255],
        "gray value must land in R, G and B, with alpha=255"
    );
}

/// `ColorType::GrayscaleAlpha` expands 2 bytes to 4, replicating the gray
/// value and carrying the source alpha through rather than forcing 255.
#[test]
fn decodes_grayscale_alpha_png_to_rgba8_preserving_alpha() {
    use raikiri_traits::ImagePixelSource;

    // 2x1: opaque mid-gray, then half-transparent white.
    let (resolver, url) = resolver_for_encoded(
        png::ColorType::GrayscaleAlpha,
        2,
        1,
        &[128, 255, 255, 128],
        None,
    );
    resolver.resolve(ResolverRequest::new(&url)).unwrap();

    let decoded = resolver.get_decoded(&url).expect("cached after resolve");
    assert_eq!(
        decoded.rgba,
        vec![128, 128, 128, 255, 255, 255, 255, 128],
        "source alpha must be carried through, not replaced by 255"
    );
}

/// The generic decoder expands indexed PNG pixels to the shared RGBA8
/// contract instead of exposing palette indices to the paint path.
#[test]
fn decodes_indexed_palette_png_to_rgba8() {
    use raikiri_traits::ImagePixelSource;

    // 2x1 image of palette entries 0 and 1 (red, blue).
    let (resolver, url) = resolver_for_encoded(
        png::ColorType::Indexed,
        2,
        1,
        &[0, 1],
        Some(vec![255, 0, 0, 0, 0, 255]),
    );

    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let decoded = resolver.get_decoded(&url).expect("cached after resolve");
    assert_eq!(decoded.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
}

/// Higher-depth PNG input is down-converted by the generic decoder while
/// preserving the invariant that paint receives exactly RGBA8 bytes.
#[test]
fn decodes_16_bit_depth_png_to_rgba8() {
    use raikiri_traits::ImagePixelSource;

    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[0, 255, 0, 255, 0, 255, 0, 255])
            .unwrap();
    }

    let resolver = ImageResolver::new(StaticBytesProvider(Box::leak(buf.into_boxed_slice())));
    let url = url::Url::parse("file:///sixteen-bit.png").unwrap();
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let decoded = resolver.get_decoded(&url).expect("cached after resolve");
    assert_eq!((decoded.width, decoded.height), (1, 1));
    assert_eq!(decoded.rgba.len(), 4);
}

/// The common non-PNG formats enabled in Cargo.toml all flow through the
/// same RGBA8 normalization path. The URL suffix is intentionally not
/// involved in format detection.
#[test]
fn decodes_common_non_png_formats_to_rgba8() {
    use std::io::Cursor;

    let source = image::RgbImage::from_raw(2, 1, vec![255, 0, 0, 0, 255, 0]).unwrap();
    for (format, suffix) in [
        (image::ImageFormat::Jpeg, "fixture.bin"),
        (image::ImageFormat::Gif, "fixture.dat"),
        (image::ImageFormat::WebP, "fixture.unknown"),
    ] {
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(source.clone())
            .write_to(&mut encoded, format)
            .unwrap_or_else(|error| panic!("encode {format:?}: {error}"));
        let resolver = ImageResolver::new(StaticBytesProvider(Box::leak(
            encoded.into_inner().into_boxed_slice(),
        )));
        let url = url::Url::parse(&format!("file:///{suffix}")).unwrap();
        resolver.resolve(ResolverRequest::new(&url)).unwrap();
        let decoded = resolver.get_decoded(&url).expect("cached after resolve");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.rgba.len(), 2 * 4);
        assert!(decoded.rgba.chunks_exact(4).all(|pixel| pixel[3] == 255));
    }
}

struct RejectingProvider;

impl raikiri_traits::NetworkProvider for RejectingProvider {
    fn fetch_one_hop(
        &self,
        _request: raikiri_traits::Request,
    ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
        Err(raikiri_traits::NetworkError::Other(
            "data URL must not reach the provider".into(),
        ))
    }
}

#[test]
fn non_data_provider_errors_are_propagated() {
    let resolver = ImageResolver::new(RejectingProvider);
    let url = url::Url::parse("file:///fixture.png").unwrap();
    let error = resolver.resolve(ResolverRequest::new(&url)).unwrap_err();
    assert!(matches!(
        error,
        raikiri_traits::ResolverError::Network(raikiri_traits::NetworkError::Other(message))
            if message == "data URL must not reach the provider"
    ));
}

#[test]
fn decodes_base64_data_url_without_calling_network_provider() {
    let resolver = ImageResolver::new(RejectingProvider);
    let url = url::Url::parse(concat!(
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEElEQVR4nGP5z8Dw",
        "nxFIAAAQIQMDHl0gUAAAAABJRU5ErkJggg==",
    ))
    .unwrap();
    let resolved = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    assert_eq!(
        (resolved.intrinsic.width, resolved.intrinsic.height),
        (2.0, 1.0)
    );
    assert!(resolver.get_decoded(&url).is_some());
}

#[test]
fn decodes_percent_encoded_data_url_without_calling_network_provider() {
    let encoded = TINY_PNG
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect::<String>();
    let url = url::Url::parse(&format!("data:image/png,{encoded}")).unwrap();
    let resolver = ImageResolver::new(RejectingProvider);
    let resolved = resolver.resolve(ResolverRequest::new(&url)).unwrap();
    assert_eq!(
        (resolved.intrinsic.width, resolved.intrinsic.height),
        (2.0, 1.0)
    );
}

#[test]
fn invalid_data_url_is_reported_as_a_decode_error() {
    let resolver = ImageResolver::new(RejectingProvider);
    let url = url::Url::parse("data:image/png;base64,not-valid").unwrap();
    let error = resolver.resolve(ResolverRequest::new(&url)).unwrap_err();
    assert!(matches!(
        error,
        raikiri_traits::ResolverError::Decode(message)
            if message.contains("invalid data URL payload")
    ));
}

#[test]
fn decoded_byte_len_reports_raster_bytes_and_svg_none() {
    use raikiri_traits::ImagePixelSource;
    let resolver = ImageResolver::new(StaticBytesProvider(TINY_PNG));
    let url = url::Url::parse("file:///fixture.png").unwrap();
    assert_eq!(resolver.decoded_byte_len(&url), None);
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    assert_eq!(resolver.decoded_byte_len(&url), Some(8));

    let svg_resolver = ImageResolver::new(StaticSvgProvider(TWO_COLOR_SVG));
    let svg_url = url::Url::parse("file:///fixture.svg").unwrap();
    svg_resolver
        .resolve(ResolverRequest::new(&svg_url))
        .unwrap();
    assert_eq!(svg_resolver.decoded_byte_len(&svg_url), None);
}

#[test]
fn an_svg_image_has_a_scene_for_the_box_it_is_asked_for() {
    use raikiri_traits::{ImagePixelSource, ImageRasterSize, ImageVectorRequest};

    let resolver = ImageResolver::new(StaticSvgProvider(TWO_COLOR_SVG));
    let url = url::Url::parse("https://images.test/two-color.svg").unwrap();
    let request = ImageVectorRequest::new(ImageRasterSize {
        width: 8.0,
        height: 4.0,
    });
    // Nothing is known of an image that was not resolved yet.
    assert!(resolver.get_vector(&url, &request).is_none());
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let scene = resolver.get_vector(&url, &request).expect("an SVG scene");
    assert_eq!(scene.size, (8.0, 4.0));
    assert!(scene.node_count() > 1, "the squares are in the scene");
    assert!(std::sync::Arc::ptr_eq(
        &scene,
        &resolver.get_vector(&url, &request).unwrap()
    ));
}

#[test]
fn a_raster_image_has_no_scene() {
    use raikiri_traits::{ImagePixelSource, ImageRasterSize, ImageVectorRequest};

    let resolver = ImageResolver::new(StaticBytesProvider(TINY_PNG));
    let url = url::Url::parse("file:///fixture.png").unwrap();
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let request = ImageVectorRequest::new(ImageRasterSize {
        width: 8.0,
        height: 4.0,
    });
    assert!(resolver.get_vector(&url, &request).is_none());
}

/// Redirects every request for `/start.png` to `target` and serves
/// `TINY_PNG` everywhere else, keeping each URL it was asked for.
struct RedirectingProvider {
    target: &'static str,
    seen: std::sync::Mutex<Vec<String>>,
}

impl raikiri_traits::NetworkProvider for RedirectingProvider {
    fn fetch_one_hop(
        &self,
        request: raikiri_traits::Request,
    ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
        self.seen.lock().unwrap().push(request.url.to_string());
        Ok(if request.url.path() == "/start.png" {
            raikiri_traits::FetchOutcome::Redirect {
                location: url::Url::parse(self.target).unwrap(),
                status: 302,
            }
        } else {
            raikiri_traits::FetchOutcome::Body(
                raikiri_traits::FetchedResource::new(TINY_PNG.to_vec().into(), request.url)
                    .content_type(Some("image/png".into())),
            )
        })
    }
}

/// Allows `https` URLs on the hosts it holds, and `data` URLs too when they
/// include the empty host, of the MIME types in `mimes` (any when empty).
struct HostPolicy(Vec<&'static str>, Vec<String>, Option<u64>, Option<u64>);

impl raikiri_traits::ResourcePolicy for HostPolicy {
    fn is_scheme_allowed(&self, scheme: &str, _: raikiri_traits::ResourceKind) -> bool {
        scheme == "https" || (scheme == "data" && self.0.contains(&""))
    }
    fn is_host_allowed(&self, host: &str, _: raikiri_traits::ResourceKind) -> bool {
        self.0.contains(&host)
    }
    fn allow_redirect(&self, _: &url::Url, _: &url::Url, _: u32) -> bool {
        true
    }
    fn max_redirect_hops(&self, _: raikiri_traits::ResourceKind) -> u32 {
        3
    }
    fn max_fetch_bytes(&self, _: raikiri_traits::ResourceKind) -> Option<u64> {
        self.2
    }
    fn max_decoded_bytes(&self, _: raikiri_traits::ResourceKind) -> Option<u64> {
        self.3
    }
    fn fetch_timeout(&self, _: raikiri_traits::ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(1)
    }
    fn decode_timeout(&self, _: raikiri_traits::ResourceKind) -> std::time::Duration {
        std::time::Duration::from_secs(1)
    }
    fn allowed_mime_types(&self, _: raikiri_traits::ResourceKind) -> Vec<String> {
        self.1.clone()
    }
    fn max_import_depth(&self) -> u32 {
        1
    }
    fn max_svg_recursion_depth(&self) -> u32 {
        1
    }
}

#[test]
fn the_host_policy_answers_the_questions_no_fetch_asks() {
    use raikiri_traits::{ResourceKind, ResourcePolicy};
    let policy = HostPolicy(Vec::new(), Vec::new(), None, None);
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
            1,
            1
        )
    );
}

#[test]
fn a_policy_on_the_request_stops_a_redirect_to_a_host_it_denies() {
    let resolver = ImageResolver::new(RedirectingProvider {
        target: "https://attacker.test/x.png",
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let url = url::Url::parse("https://cdn.test/start.png").unwrap();
    let policy = HostPolicy(vec!["cdn.test"], Vec::new(), None, None);
    let error = resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap_err();
    assert!(
        matches!(
            &error,
            raikiri_traits::ResolverError::Network(
                raikiri_traits::NetworkError::PolicyViolation(violation)
            ) if violation.url.as_str() == "https://attacker.test/x.png"
                && matches!(violation.violation_type, raikiri_traits::ViolationType::HostNotAllowed)
        ),
        "{error}"
    );
    assert_eq!(
        *resolver.resources.network().seen.lock().unwrap(),
        ["https://cdn.test/start.png"]
    );
    assert!(resolver.get_decoded(&url).is_none());
}

#[test]
fn a_policy_on_the_request_lets_an_allowed_redirect_through() {
    let resolver = ImageResolver::new(RedirectingProvider {
        target: "https://img.test/x.png",
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let url = url::Url::parse("https://cdn.test/start.png").unwrap();
    let policy = HostPolicy(vec!["cdn.test", "img.test"], Vec::new(), None, None);
    let resolved = resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap();
    assert_eq!(
        (resolved.intrinsic.width, resolved.intrinsic.height),
        (2.0, 1.0)
    );
    assert_eq!(
        *resolver.resources.network().seen.lock().unwrap(),
        ["https://cdn.test/start.png", "https://img.test/x.png"]
    );
}

#[test]
fn a_policy_on_the_request_can_deny_a_data_url() {
    let url = url::Url::parse(concat!(
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEElEQVR4nGP5z8Dw",
        "nxFIAAAQIQMDHl0gUAAAAABJRU5ErkJggg==",
    ))
    .unwrap();
    let denied = ImageResolver::new(RejectingProvider)
        .resolve(ResolverRequest::new(&url).with_policy(&HostPolicy(
            vec!["cdn.test"],
            Vec::new(),
            None,
            None,
        )))
        .unwrap_err();
    assert!(
        matches!(
            &denied,
            raikiri_traits::ResolverError::Network(
                raikiri_traits::NetworkError::PolicyViolation(violation)
            ) if matches!(violation.violation_type, raikiri_traits::ViolationType::SchemeNotAllowed)
        ),
        "{denied}"
    );
    assert!(
        ImageResolver::new(RejectingProvider)
            .resolve(ResolverRequest::new(&url).with_policy(&HostPolicy(
                vec![""],
                Vec::new(),
                None,
                None
            )))
            .is_ok()
    );
}

#[test]
fn a_policy_on_the_request_checks_the_type_of_a_data_url() {
    let url = url::Url::parse(concat!(
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEElEQVR4nGP5z8Dw",
        "nxFIAAAQIQMDHl0gUAAAAABJRU5ErkJggg==",
    ))
    .unwrap();
    let svg_only = HostPolicy(vec![""], vec!["image/svg+xml".to_owned()], None, None);
    let denied = ImageResolver::new(RejectingProvider)
        .resolve(ResolverRequest::new(&url).with_policy(&svg_only))
        .unwrap_err();
    assert!(
        matches!(
            &denied,
            raikiri_traits::ResolverError::Network(
                raikiri_traits::NetworkError::PolicyViolation(violation)
            ) if matches!(
                &violation.violation_type,
                raikiri_traits::ViolationType::MimeNotAllowed { mime } if mime == "image/png"
            )
        ),
        "{denied}"
    );
    let png_only = HostPolicy(vec![""], vec!["image/png".to_owned()], None, None);
    assert!(
        ImageResolver::new(RejectingProvider)
            .resolve(ResolverRequest::new(&url).with_policy(&png_only))
            .is_ok()
    );
}

#[test]
fn svg_fonts_are_consulted_for_both_scenes_and_pixels() {
    use raikiri_svg::{SvgFontRequest, SvgFontSource};
    use raikiri_traits::vector::FontFace;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Probe(AtomicUsize);
    impl SvgFontSource for Probe {
        fn select(&self, _: &SvgFontRequest) -> Option<FontFace> {
            self.0.fetch_add(1, Ordering::Relaxed);
            None
        }
        fn fallback(&self, _: &SvgFontRequest, _: char) -> Option<FontFace> {
            None
        }
    }
    let fonts = Arc::new(Probe(AtomicUsize::new(0)));
    let source=StaticSvgProvider(br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="2" height="2"/><text y="20">ABC</text></svg>"#);
    let resolver = ImageResolver::new_with_svg_fonts(source, fonts.clone());
    let url = Url::parse("https://images.test/text.svg").unwrap();
    resolver.resolve(ResolverRequest::new(&url)).unwrap();
    let request = ImageVectorRequest::new(ImageRasterSize {
        width: 40.0,
        height: 40.0,
    });
    assert!(resolver.get_vector(&url, &request).is_some());
    assert!(fonts.0.swap(0, Ordering::Relaxed) > 0);
    assert!(resolver.get_decoded(&url).is_some());
    assert!(fonts.0.load(Ordering::Relaxed) > 0);
}

#[test]
fn cached_responses_are_authorized_again_without_fetching() {
    let resolver = ImageResolver::new(RedirectingProvider {
        target: "https://img.test/x.png",
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let first = Url::parse("https://cdn.test/start.png#first").unwrap();
    resolver.resolve(ResolverRequest::new(&first)).unwrap();
    let url = Url::parse("https://cdn.test/start.png#second").unwrap();
    let hosts = vec!["cdn.test", "img.test"];
    for policy in [
        HostPolicy(vec!["cdn.test"], vec![], None, None),
        HostPolicy(hosts.clone(), vec!["image/jpeg".into()], None, None),
        HostPolicy(hosts.clone(), vec![], Some(1), None),
        HostPolicy(hosts.clone(), vec![], None, Some(7)),
    ] {
        assert!(matches!(
            resolver.resolve(ResolverRequest::new(&url).with_policy(&policy)),
            Err(ResolverError::Network(
                raikiri_traits::NetworkError::PolicyViolation(_)
            ))
        ));
    }
    let exact = HostPolicy(
        hosts,
        vec!["image/png".into()],
        Some(TINY_PNG.len() as u64),
        Some(8),
    );
    resolver
        .resolve(ResolverRequest::new(&url).with_policy(&exact))
        .unwrap();
    assert_eq!(resolver.resources.network().seen.lock().unwrap().len(), 2);
}

#[test]
fn decoded_policy_refusal_does_not_publish_pixels() {
    let resolver = ImageResolver::new(RedirectingProvider {
        target: "https://img.test/x.png",
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let url = Url::parse("https://img.test/x.png").unwrap();
    let mut policy = HostPolicy(vec!["img.test"], vec![], None, Some(7));
    let error = resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap_err();
    assert!(
        matches!(error, ResolverError::Network(raikiri_traits::NetworkError::PolicyViolation(v))
        if matches!(v.violation_type, raikiri_traits::ViolationType::DecodedTooLarge {limit: 7, actual: 8}))
    );
    assert!(resolver.get_decoded(&url).is_none());
    policy.3 = Some(8);
    resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap();
    assert_eq!(resolver.get_decoded(&url).unwrap().rgba.len(), 8);
}

#[test]
fn svg_pixels_obey_the_resolved_ceiling_even_on_a_cache_hit() {
    let resolver = ImageResolver::new(RejectingProvider);
    let url = Url::parse("data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='2'%20height='1'/%3E").unwrap();
    let mut policy = HostPolicy(vec![""], vec![], None, Some(8));
    resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap();
    assert_eq!(resolver.get_decoded(&url).unwrap().rgba.len(), 8);
    policy.3 = Some(7);
    resolver
        .resolve(ResolverRequest::new(&url).with_policy(&policy))
        .unwrap();
    assert!(resolver.get_decoded(&url).is_none());
    assert!(
        resolver
            .get_decoded_at_size(
                &url,
                ImageRasterSize {
                    width: 2.,
                    height: 2.
                },
                None
            )
            .is_none()
    );
}
