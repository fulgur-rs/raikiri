use super::*;
use raikiri_traits::{FetchOutcome, Method, NetworkError, NetworkProvider};
use std::sync::atomic::{AtomicUsize, Ordering};

mod admission_tests;
mod fragment_tests;
mod scene_flight_tests;
pub(super) mod svg_parse_tests;

struct RejectingProvider;

impl NetworkProvider for RejectingProvider {
    fn fetch_one_hop(&self, _request: Request) -> Result<FetchOutcome, NetworkError> {
        Err(NetworkError::Other("provider was called".into()))
    }
}

#[test]
fn base64_data_url_is_decoded_without_calling_provider() {
    let resolver = ResourceLoader::new(RejectingProvider);
    let url = Url::parse(concat!(
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEElEQVR4nGP5z8Dw",
        "nxFIAAAQIQMDHl0gUAAAAABJRU5ErkJggg==",
    ))
    .unwrap();

    let decoded = resolver.load(&url).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 1));
}

/// A hand-encoded 2x1 RGBA8 PNG (red, green).
const TINY_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 249, 207, 192, 240, 159,
    17, 72, 0, 0, 16, 33, 3, 3, 30, 93, 32, 80, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn percent_encoded_data_url_is_decoded_without_calling_provider() {
    let encoded = TINY_PNG
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect::<String>();
    let resolver = ResourceLoader::new(RejectingProvider);
    let url = Url::parse(&format!("data:image/png,{encoded}")).unwrap();

    let decoded = resolver.load(&url).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 1));
}

#[test]
fn malformed_data_url_is_a_decode_error() {
    let resolver = ResourceLoader::new(RejectingProvider);
    let url = Url::parse("data:image/png;base64,not-valid").unwrap();
    let error = resolver.load(&url).unwrap_err();

    assert!(matches!(
        error,
        ResolverError::Decode(message)
            if message.contains("invalid data URL payload")
    ));
}

#[test]
fn invalid_data_url_image_bytes_are_decode_errors() {
    let resolver = ResourceLoader::new(RejectingProvider);
    let url = Url::parse("data:image/png,not-an-image").unwrap();
    let error = resolver.load(&url).unwrap_err();

    assert!(matches!(
        error,
        ResolverError::Decode(message)
            if message.contains("data URL image decode failed")
    ));
}

struct RecordingProvider {
    fetch_count: AtomicUsize,
    bytes: &'static [u8],
}

impl NetworkProvider for RecordingProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        assert_eq!(request.method, Method::Get);
        assert!(matches!(request.kind, ResourceKind::Image));
        self.fetch_count.fetch_add(1, Ordering::Relaxed);
        Ok(FetchOutcome::Body(
            FetchedResource::new(self.bytes.to_vec().into(), request.url)
                .content_type(Some("image/png".into())),
        ))
    }
}

#[test]
fn fetched_invalid_image_bytes_are_decode_errors() {
    let resolver = ResourceLoader::new(RecordingProvider {
        fetch_count: AtomicUsize::new(0),
        bytes: b"not an image",
    });
    let url = Url::parse("file:///fixture.png").unwrap();
    let error = resolver.load(&url).unwrap_err();

    assert!(matches!(error, ResolverError::Decode(message) if !message.is_empty()));
}

#[test]
fn resource_loader_caches_successful_decodes() {
    let provider = RecordingProvider {
        fetch_count: AtomicUsize::new(0),
        bytes: TINY_PNG,
    };
    let resolver = ResourceLoader::new(provider);
    let url = Url::parse("file:///fixture.png").unwrap();

    let first = resolver.load(&url).unwrap();
    let second = resolver.load(&url).unwrap();

    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.width, 2);
    assert_eq!(first.height, 1);
    assert_eq!(resolver.network.fetch_count.load(Ordering::Relaxed), 1);
    assert!(resolver.cached(&url).is_some());
}

#[test]
fn resource_loader_bounds_distinct_entries_without_evicting_cache_hits() {
    let resolver = ResourceLoader::new(RecordingProvider {
        fetch_count: AtomicUsize::new(0),
        bytes: TINY_PNG,
    });
    let first_url = Url::parse("https://images.test/0.png").unwrap();
    let first = resolver.load(&first_url).unwrap();
    for index in 1..256 {
        let url = Url::parse(&format!("https://images.test/{index}.png")).unwrap();
        resolver.load(&url).unwrap();
    }
    let overflow_url = Url::parse("https://images.test/overflow.png").unwrap();
    assert!(matches!(
        resolver.load(&overflow_url),
        Err(ResolverError::Decode(_))
    ));
    assert!(resolver.cached(&overflow_url).is_none());
    assert!(Arc::ptr_eq(&first, &resolver.load(&first_url).unwrap()));
    assert_eq!(resolver.network.fetch_count.load(Ordering::Relaxed), 256);
}

#[test]
fn provider_errors_remain_network_errors() {
    let resolver = ResourceLoader::new(RejectingProvider);
    let url = Url::parse("file:///fixture.png").unwrap();
    let error = resolver.load(&url).unwrap_err();
    assert!(matches!(
        error,
        ResolverError::Network(NetworkError::Other(_))
    ));
}

fn tiny_decoded() -> DecodedImage {
    DecodedImage::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
}

#[test]
fn raster_source_rasterize_respects_output_limit() {
    let source = ImageSource::raster(Arc::new(tiny_decoded()), test_budget(MAX_CACHE_BYTES));
    let size = ImageRasterSize {
        width: 2.0,
        height: 1.0,
    };
    assert!(source.rasterize(size, None).is_some());
    assert!(source.rasterize(size, Some(8)).is_some());
    assert_eq!(source.rasterize(size, Some(7)), None);
}

#[test]
fn raster_source_reports_decoded_byte_len() {
    let source = ImageSource::raster(Arc::new(tiny_decoded()), test_budget(MAX_CACHE_BYTES));
    assert_eq!(source.decoded_byte_len(), Some(8));
}

const TWO_COLOR_SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\"><rect width=\"4\" height=\"2\" fill=\"red\"/></svg>";

#[test]
fn svg_source_rasterize_caches_second_call() {
    let document = SvgDocument::parse(TWO_COLOR_SVG).expect("parse svg");
    let source = ImageSource::svg(document, test_budget(MAX_CACHE_BYTES));
    assert_eq!(source.decoded_byte_len(), None);
    let size = ImageRasterSize {
        width: 4.0,
        height: 2.0,
    };
    let first = source.rasterize(size, None).expect("rasterize");
    assert_eq!((first.width, first.height), (4, 2));
    assert!(source.cached_raster().is_some());
    let second = source.rasterize(size, None).expect("cached rasterize");
    assert_eq!(second.rgba, first.rgba);
}

#[test]
fn svg_source_keeps_rasters_of_sizes_painted_in_turn() {
    let document = SvgDocument::parse(TWO_COLOR_SVG).expect("parse svg");
    let budget = test_budget(MAX_CACHE_BYTES);
    let source = ImageSource::svg(document, budget.clone());
    let size = |width: f32| ImageRasterSize { width, height: 2.0 };
    let small = source.rasterize(size(2.0), None).unwrap();
    let large = source.rasterize(size(4.0), None).unwrap();
    assert!(Arc::ptr_eq(
        &small,
        &source.rasterize(size(2.0), None).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &large,
        &source.rasterize(size(4.0), None).unwrap()
    ));
    assert_eq!(budget.lock().unwrap().used, 16 + 32);

    // Past the size limit the least recently used raster goes.
    for width in [5.0, 6.0, 7.0] {
        source.rasterize(size(width), None).unwrap();
    }
    assert_eq!(budget.lock().unwrap().used, (5 + 6 + 7) * 8 + 32);
    assert!(Arc::ptr_eq(
        &large,
        &source.rasterize(size(4.0), None).unwrap()
    ));
    assert!(!Arc::ptr_eq(
        &small,
        &source.rasterize(size(2.0), None).unwrap()
    ));
}

fn svg_retained_bytes(bytes: &[u8]) -> u64 {
    Arc::new(SvgDocument::parse(bytes).unwrap())
        .into_source_only()
        .source_only_retained_bytes()
        .unwrap()
}

fn test_budget(limit: u64) -> Arc<Mutex<CacheBudget>> {
    Arc::new(Mutex::new(CacheBudget {
        used: 0,
        limit,
        released: Vec::new(),
    }))
}

fn svg_source(budget: &Arc<Mutex<CacheBudget>>) -> ImageSource {
    let document = SvgDocument::parse(TWO_COLOR_SVG).expect("parse svg");
    ImageSource::svg(document, budget.clone())
}

fn box_of(width: f32) -> ImageRasterSize {
    ImageRasterSize { width, height: 2.0 }
}

fn scene_bytes(scene: &VectorImage) -> u64 {
    u64::try_from(scene.estimated_heap_bytes()).unwrap()
}

#[test]
fn svg_source_builds_one_scene_per_box_size() {
    let budget = test_budget(MAX_CACHE_BYTES);
    let source = svg_source(&budget);
    let first = source.scene(box_of(8.0)).expect("a scene");
    assert_eq!(first.size, (8.0, 2.0));
    assert!(Arc::ptr_eq(&first, &source.scene(box_of(8.0)).unwrap()));
    let other = source.scene(box_of(4.0)).expect("a scene for another box");
    assert!(!Arc::ptr_eq(&first, &other));
    // Both scenes are kept, and charged to the budget of the pixels.
    assert!(Arc::ptr_eq(&first, &source.scene(box_of(8.0)).unwrap()));
    assert_eq!(
        budget.lock().unwrap().used,
        scene_bytes(&first) + scene_bytes(&other)
    );
}

#[test]
fn svg_source_drops_the_oldest_scene_past_the_size_limit() {
    let budget = test_budget(MAX_CACHE_BYTES);
    let source = svg_source(&budget);
    let first = source.scene(box_of(1.0)).unwrap();
    for width in [2.0, 3.0, 4.0] {
        source.scene(box_of(width)).unwrap();
    }
    // The fifth size pushes the first one out.
    source.scene(box_of(5.0)).unwrap();
    assert_eq!(
        budget.lock().unwrap().used,
        4 * scene_bytes(&source.scene(box_of(5.0)).unwrap())
    );
    assert!(!Arc::ptr_eq(&first, &source.scene(box_of(1.0)).unwrap()));
}

#[test]
fn svg_source_drops_older_scenes_to_make_room_in_the_budget() {
    let one = scene_bytes(
        &svg_source(&test_budget(MAX_CACHE_BYTES))
            .scene(box_of(1.0))
            .unwrap(),
    );
    // Room for two scenes.
    let budget = test_budget(2 * one);
    let source = svg_source(&budget);
    // Only scenes nobody else holds free their bytes when dropped.
    let first = Arc::downgrade(&source.scene(box_of(1.0)).unwrap());
    source.scene(box_of(2.0)).unwrap();
    let third = source.scene(box_of(3.0)).unwrap();
    assert_eq!(budget.lock().unwrap().used, 2 * one);
    assert!(Arc::ptr_eq(&third, &source.scene(box_of(3.0)).unwrap()));
    assert!(first.upgrade().is_none());
}

#[test]
fn svg_source_does_not_keep_a_scene_the_budget_has_no_room_for() {
    let budget = test_budget(0);
    let source = svg_source(&budget);
    let first = source.scene(box_of(8.0)).expect("the scene is still given");
    assert_eq!(budget.lock().unwrap().used, 0);
    assert!(!Arc::ptr_eq(&first, &source.scene(box_of(8.0)).unwrap()));
}

#[test]
fn svg_source_scene_keeps_the_root_opacity_of_the_document() {
    let dimmed: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\" opacity=\"0.5\"><rect width=\"4\" height=\"2\" fill=\"red\"/></svg>";
    let source = ImageSource::svg(
        SvgDocument::parse(dimmed).unwrap(),
        test_budget(MAX_CACHE_BYTES),
    );
    let scene = source.scene(box_of(4.0)).expect("a scene");
    let dimmed = scene.root.children.iter().any(
        |node| matches!(node, raikiri_traits::vector::Node::Group(group) if group.opacity == 0.5),
    );
    assert!(dimmed, "the picture is half transparent: {scene:?}");
}

#[test]
fn a_raster_source_has_no_scene() {
    let source = ImageSource::raster(Arc::new(tiny_decoded()), test_budget(MAX_CACHE_BYTES));
    assert!(source.scene(box_of(8.0)).is_none());
}

#[test]
fn svg_source_remembers_a_document_that_needs_the_raster_path() {
    // A mask is outside the vector subset.
    let masked: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\"><mask id=\"m\"><rect width=\"2\" height=\"2\" fill=\"white\"/></mask><rect width=\"4\" height=\"2\" fill=\"red\" mask=\"url(#m)\"/></svg>";
    let budget = test_budget(MAX_CACHE_BYTES);
    let source = ImageSource::svg(SvgDocument::parse(masked).unwrap(), budget.clone());
    assert!(source.scene(box_of(4.0)).is_none());
    assert!(source.raster_only.load(Ordering::Relaxed));
    assert!(source.scene(box_of(4.0)).is_none());
    // The raster of the same document is still available.
    assert!(source.rasterize(box_of(4.0), None).is_some());
    assert_eq!(budget.lock().unwrap().used, 4 * 2 * 4);
}

#[test]
fn a_box_that_is_no_size_has_no_scene_but_the_document_stays_vector() {
    let source = svg_source(&test_budget(MAX_CACHE_BYTES));
    assert!(source.scene(box_of(0.0)).is_none());
    assert!(!source.raster_only.load(Ordering::Relaxed));
    assert!(source.scene(box_of(4.0)).is_some());
}

#[test]
fn aggregate_pixel_and_key_budget_is_checked_before_cache_admission() {
    let first_url = Url::parse("https://images.test/a.png").unwrap();
    let second_url = Url::parse("https://images.test/b.png").unwrap();
    let budget = (first_url.as_str().len() + second_url.as_str().len() + 15) as u64;
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TINY_PNG,
        },
        budget,
        256,
    );
    let first = resolver.load(&first_url).unwrap();
    assert!(resolver.load(&second_url).is_err());
    assert!(resolver.cached_source(&second_url).is_none());
    assert_eq!(
        resolver.budget.lock().unwrap().used,
        first_url.as_str().len() as u64 + 8
    );
    assert!(Arc::ptr_eq(&first, &resolver.load(&first_url).unwrap()));
}

#[test]
fn exact_budget_allows_cache_hits_but_rejects_another_url_before_fetch() {
    let url = Url::parse("https://images.test/a.png").unwrap();
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TINY_PNG,
        },
        url.as_str().len() as u64 + 8,
        256,
    );
    let first = resolver.load(&url).unwrap();
    assert!(Arc::ptr_eq(&first, &resolver.load(&url).unwrap()));
    assert!(
        resolver
            .load(&Url::parse("https://images.test/b.png").unwrap())
            .is_err()
    );
    assert_eq!(resolver.network.fetch_count.load(Ordering::Relaxed), 1);
}

#[test]
fn data_urls_share_the_byte_budget_and_failed_decode_does_not_charge_it() {
    let encoded = TINY_PNG
        .iter()
        .map(|b| format!("%{b:02X}"))
        .collect::<String>();
    let url = Url::parse(&format!("data:image/png,{encoded}")).unwrap();
    let resolver =
        ResourceLoader::with_limits(RejectingProvider, url.as_str().len() as u64 + 8, 256);
    assert!(
        resolver
            .load(&Url::parse("data:image/png,invalid").unwrap())
            .is_err()
    );
    assert_eq!(resolver.budget.lock().unwrap().used, 0);
    let first = resolver.load(&url).unwrap();
    assert!(
        resolver
            .load(&Url::parse(&format!("{url}#second")).unwrap())
            .is_err()
    );
    assert!(Arc::ptr_eq(&first, &resolver.load(&url).unwrap()));
}

#[test]
fn svg_source_and_late_rasterization_share_the_aggregate_budget() {
    let url = Url::parse("https://images.test/a.svg").unwrap();
    let source_bytes = url.as_str().len() as u64 + svg_retained_bytes(TWO_COLOR_SVG);
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TWO_COLOR_SVG,
        },
        source_bytes + 32,
        256,
    );
    let source = resolver.load_source(&url).unwrap();
    assert_eq!(resolver.budget.lock().unwrap().used, source_bytes);
    // Held by nobody but the cache, so evicting it frees its bytes.
    let first = Arc::downgrade(
        &source
            .rasterize(
                ImageRasterSize {
                    width: 4.0,
                    height: 2.0,
                },
                None,
            )
            .unwrap(),
    );
    assert_eq!(resolver.budget.lock().unwrap().used, source_bytes + 32);
    assert!(
        source
            .rasterize(
                ImageRasterSize {
                    width: 5.0,
                    height: 2.0
                },
                None
            )
            .is_none()
    );
    assert!(Arc::ptr_eq(
        &first.upgrade().unwrap(),
        &source.cached_raster().unwrap()
    ));
    let smaller = source
        .rasterize(
            ImageRasterSize {
                width: 2.0,
                height: 2.0,
            },
            None,
        )
        .unwrap();
    assert_eq!(smaller.rgba.len(), 16);
    assert_eq!(resolver.budget.lock().unwrap().used, source_bytes + 16);
    assert!(
        source
            .rasterize(
                ImageRasterSize {
                    width: 2.0,
                    height: 2.0
                },
                Some(15)
            )
            .is_none()
    );
    assert!(
        source
            .rasterize(
                ImageRasterSize {
                    width: 4.0,
                    height: 2.0
                },
                Some(31)
            )
            .is_none()
    );
    assert!(Arc::ptr_eq(&smaller, &source.cached_raster().unwrap()));
    assert_eq!(resolver.budget.lock().unwrap().used, source_bytes + 16);
}

#[test]
fn an_evicted_raster_stays_charged_while_a_caller_holds_it() {
    let url = Url::parse("https://images.test/a.svg").unwrap();
    let source_bytes = url.as_str().len() as u64 + svg_retained_bytes(TWO_COLOR_SVG);
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TWO_COLOR_SVG,
        },
        source_bytes + 32,
        256,
    );
    let source = resolver.load_source(&url).unwrap();
    let size = |width| ImageRasterSize { width, height: 2.0 };
    let painted = source.rasterize(size(4.0), None).unwrap();
    // The held raster cannot make room: a paint keeping every size it drew
    // would otherwise hold any number of rasters the budget had let go.
    assert!(source.rasterize(size(3.0), None).is_none());
    assert!(Arc::ptr_eq(&painted, &source.cached_raster().unwrap()));
    drop(painted);
    let next = source.rasterize(size(3.0), None).unwrap();
    assert_eq!(next.rgba.len(), 24);
    assert_eq!(resolver.budget.lock().unwrap().used, source_bytes + 24);
}

#[test]
fn a_raster_evicted_past_the_size_count_stays_charged_while_held() {
    let url = Url::parse("https://images.test/a.svg").unwrap();
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TWO_COLOR_SVG,
        },
        MAX_CACHE_BYTES,
        256,
    );
    let source = resolver.load_source(&url).unwrap();
    let size = |width| ImageRasterSize { width, height: 1.0 };
    let held = source.rasterize(size(1.0), None).unwrap();
    for width in [2.0, 3.0, 4.0] {
        source.rasterize(size(width), None).unwrap();
    }
    let before = resolver.budget.lock().unwrap().remaining();
    // The fifth size evicts the first, which its holder keeps charged.
    let fifth = source.rasterize(size(5.0), None).unwrap();
    assert_eq!(
        resolver.budget.lock().unwrap().remaining(),
        before - fifth.rgba.len() as u64
    );
    drop(held);
    assert_eq!(
        resolver.budget.lock().unwrap().remaining(),
        before - fifth.rgba.len() as u64 + 4
    );
}

#[test]
fn svg_sources_cannot_evade_the_budget_by_remaining_unrasterized() {
    let url = Url::parse("https://images.test/a.svg").unwrap();
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TWO_COLOR_SVG,
        },
        (url.as_str().len() + TWO_COLOR_SVG.len() - 1) as u64,
        256,
    );
    assert!(resolver.load_source(&url).is_err());
    assert!(resolver.cached_source(&url).is_none());
    assert_eq!(resolver.budget.lock().unwrap().used, 0);
}

#[test]
fn svg_use_expansion_preserves_pixels_after_source_only_admission() {
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"2\"><defs><g id=\"g0\"><rect width=\"4\" height=\"2\" fill=\"red\"/></g>",
    );
    for depth in 1..=8 {
        let previous = depth - 1;
        svg.push_str(&format!(
            "<g id=\"g{depth}\"><use href=\"#g{previous}\"/><use href=\"#g{previous}\"/></g>"
        ));
    }
    svg.push_str("</defs><use href=\"#g8\"/></svg>");
    let encoded = svg.bytes().map(|b| format!("%{b:02X}")).collect::<String>();
    let url = Url::parse(&format!("data:image/svg+xml,{encoded}")).unwrap();
    let source_bytes = url.as_str().len() as u64 + svg_retained_bytes(svg.as_bytes());
    let resolver = ResourceLoader::with_limits(RejectingProvider, source_bytes + 32, 256);
    let source = resolver.load_source(&url).unwrap();
    assert_eq!(source.intrinsic.width, Some(4.0));
    assert_eq!(source.intrinsic.height, Some(2.0));
    let size = ImageRasterSize {
        width: 4.0,
        height: 2.0,
    };
    let first = source.rasterize(size, None).unwrap();
    assert!(
        first
            .rgba
            .chunks_exact(4)
            .all(|pixel| pixel == [255, 0, 0, 255])
    );
    assert!(Arc::ptr_eq(&first, &source.rasterize(size, None).unwrap()));
    assert!(
        resolver
            .load_source(&Url::parse(&format!("{url}#second")).unwrap())
            .is_err()
    );
    assert!(Arc::ptr_eq(&source, &resolver.load_source(&url).unwrap()));
}

#[test]
fn concurrent_duplicate_misses_fetch_and_charge_once() {
    let url = Url::parse("https://images.test/a.png").unwrap();
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TINY_PNG,
        },
        url.as_str().len() as u64 + 8,
        256,
    );
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                assert!(resolver.load(&url).is_ok());
            });
        }
    });
    assert_eq!(resolver.network.fetch_count.load(Ordering::Relaxed), 1);
    assert_eq!(
        resolver.budget.lock().unwrap().used,
        url.as_str().len() as u64 + 8
    );
}

#[test]
fn concurrent_distinct_misses_cannot_exceed_the_byte_budget() {
    let cost = "https://images.test/00.png".len() as u64 + 8;
    let resolver = ResourceLoader::with_limits(
        RecordingProvider {
            fetch_count: AtomicUsize::new(0),
            bytes: TINY_PNG,
        },
        2 * cost,
        256,
    );
    let successes = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for index in 0..8 {
            let resolver = &resolver;
            let successes = &successes;
            scope.spawn(move || {
                let url = Url::parse(&format!("https://images.test/{index:02}.png")).unwrap();
                if resolver.load(&url).is_ok() {
                    successes.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    assert_eq!(successes.load(Ordering::Relaxed), 2);
    assert_eq!(resolver.budget.lock().unwrap().used, 2 * cost);
    assert_eq!(resolver.state.lock().unwrap().cache.len(), 2);
}

struct OversizedImageProvider;

impl NetworkProvider for OversizedImageProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        Ok(FetchOutcome::Body(
            FetchedResource::new(vec![b'x'; MAX_SVG_BYTES + 1].into(), request.url)
                .content_type(Some("image/png".into())),
        ))
    }
}

#[test]
fn oversized_encoded_images_are_rejected_without_cache_admission() {
    let resolver = ResourceLoader::new(OversizedImageProvider);
    let url = Url::parse("https://images.test/large.png").unwrap();
    assert!(
        matches!(resolver.load(&url), Err(ResolverError::Decode(message)) if message.contains("input exceeds"))
    );
    assert_eq!(resolver.budget.lock().unwrap().used, 0);
    assert!(resolver.cached_source(&url).is_none());

    let data = Url::parse(&format!("data:image/png,{}", "x".repeat(MAX_SVG_BYTES + 1))).unwrap();
    assert!(
        matches!(resolver.load(&data), Err(ResolverError::Decode(message)) if message.contains("input exceeds"))
    );
    assert_eq!(resolver.budget.lock().unwrap().used, 0);
    assert!(resolver.cached_source(&data).is_none());
}
