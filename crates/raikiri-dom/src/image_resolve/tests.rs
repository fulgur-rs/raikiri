use super::*;
use raikiri_traits::{IntrinsicBox, ResolveDisposition, ResolvedIntrinsic};
use std::cell::Cell;

struct FixedSizeResolver(f32, f32);
impl ReplacedResolver for FixedSizeResolver {
    fn resolve(&self, _req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        Ok(ResolvedIntrinsic::new(
            IntrinsicBox::new(self.0, self.1),
            ResolveDisposition::Ok,
        ))
    }
}

/// Returns an intentional Consumer-side fallback size. Per
/// `ReplacedResolver`'s contract this is a *success*, not an error — the
/// disposition is only a reporting channel, and the `intrinsic` it
/// carries is as usable as `ResolveDisposition::Ok`'s.
struct FallbackResolver(f32, f32);
impl ReplacedResolver for FallbackResolver {
    fn resolve(&self, _req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        Ok(ResolvedIntrinsic::new(
            IntrinsicBox::new(self.0, self.1),
            ResolveDisposition::Fallback {
                reason: "placeholder".into(),
            },
        ))
    }
}

struct AlwaysErrResolver;
impl ReplacedResolver for AlwaysErrResolver {
    fn resolve(&self, _req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        Err(ResolverError::Decode("nope".into()))
    }
}

/// Counts calls and fails every one, so a test can check *how far* the
/// walk got before the terminal error stopped it.
#[derive(Default)]
struct CountingErrResolver {
    calls: Cell<usize>,
}
impl ReplacedResolver for CountingErrResolver {
    fn resolve(&self, _req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        self.calls.set(self.calls.get() + 1);
        Err(ResolverError::Decode("nope".into()))
    }
}

/// Fails loudly if resolved at all — for nodes this pass must never
/// reach (resolving them would mean a real `NetworkProvider::fetch`
/// side effect for an element that is never laid out or painted).
struct NeverCalledResolver;
impl ReplacedResolver for NeverCalledResolver {
    fn resolve(&self, req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        unimplemented!(
            "resolve() must not be called for an <img> outside the rendered \
                 flat tree (was called for {})",
            req.url()
        )
    }
}

#[test]
fn skips_img_inside_template_contents() {
    // An `<img>` in a `<template>` element's detached contents fragment is
    // never laid out or painted, so resolving it would perform a real fetch
    // for nothing. Membership is decided by `Node::is_in_document()` (the
    // repo-wide convention — see this crate's module doc "Flat tree
    // membership"), not by a tag-name check for "template". The `<img>` is
    // therefore placed in the contents fragment (the parser's shape), not as
    // an ordinary light-DOM child of the template element (which stays
    // in-document — see `resolves_img_appended_directly_under_template`).
    let mut doc = Document::new();
    let root = doc.root_index();
    let tmpl = doc.append_element(Some(root), "template", None::<&str>);
    let frag = doc.allocate_template_fragment_root(tmpl);
    let img = doc.append_element(Some(frag), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    doc.mark_in_document_flags();
    assert!(
        !doc.nodes[img].is_in_document(),
        "test premise: a <template> contents-fragment descendant must be !is_in_document"
    );

    resolve_images(&mut doc, &NeverCalledResolver)
        .expect("an inert <img> must be skipped, not resolved");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), None);
}

#[test]
fn resolves_img_appended_directly_under_template() {
    // An `<img>` appended directly under a `<template>` element (the DOM
    // `appendChild` shape) is an ordinary light-DOM child: it stays
    // in-document and is resolved like any other reachable `<img>`.
    let mut doc = Document::new();
    let root = doc.root_index();
    let tmpl = doc.append_element(Some(root), "template", None::<&str>);
    let img = doc.append_element(Some(tmpl), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    doc.mark_in_document_flags();
    assert!(
        doc.nodes[img].is_in_document(),
        "test premise: a real <template> child must be is_in_document"
    );

    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));
}

#[test]
fn resolves_img_with_absolute_src() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);

    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));
}

/// A `Fallback` disposition is a successful resolve: the pass must use
/// its `intrinsic` just like `Ok`'s, and must not treat it as an error.
#[test]
fn uses_intrinsic_from_a_fallback_disposition() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);

    resolve_images(&mut doc, &FallbackResolver(30.0, 40.0))
        .expect("a Fallback disposition is Ok, not an error");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((30.0, 40.0)));
}

#[test]
fn skips_img_with_relative_src_without_a_base() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "relative.png".into())]);

    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), None);
}

#[test]
fn resolves_relative_img_src_against_document_base() {
    struct Capture(std::cell::RefCell<Option<Url>>);
    impl ReplacedResolver for Capture {
        fn resolve(&self, req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
            *self.0.borrow_mut() = Some(req.url().clone());
            Ok(ResolvedIntrinsic::new(
                IntrinsicBox::new(10.0, 20.0),
                ResolveDisposition::Ok,
            ))
        }
    }

    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "../image.png".into())]);
    let resolver = Capture(std::cell::RefCell::new(None));
    let base = Url::parse("https://example.test/book/chapter.html").unwrap();

    resolve_images_with_base(&mut doc, &resolver, Some(&base)).expect("resolve Ok");

    assert_eq!(
        resolver.0.borrow().as_ref(),
        Some(&Url::parse("https://example.test/image.png").unwrap()),
    );
    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));
}

/// A resolver `Err` is terminal by `ReplacedResolver`'s contract, so this
/// pass propagates it instead of leaving the element unsized. Swallowing
/// it would silently perform the Consumer's fallback on its behalf —
/// which the Consumer expresses as `ResolveDisposition::Fallback`.
#[test]
fn propagates_resolver_error() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);

    let err = resolve_images(&mut doc, &AlwaysErrResolver)
        .expect_err("a resolver Err must propagate, not be swallowed");

    assert!(
        matches!(err, ResolverError::Decode(_)),
        "the resolver's own error must come back verbatim, got {err:?}"
    );
}

#[test]
fn resolver_error_clears_stale_size_and_dirties_layout() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    doc.mark_in_document_flags();

    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).unwrap();
    doc.layout_dirty = false;
    assert!(resolve_images(&mut doc, &AlwaysErrResolver).is_err());

    assert_eq!(doc.nodes[img].image_intrinsic_size(), None);
    assert!(doc.layout_dirty);
}

/// "Terminal" means the walk stops: a second `<img>` after the failing
/// one is never resolved (and so never fetched).
#[test]
fn resolver_error_stops_the_walk_at_the_first_failure() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let first = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(first, vec![("src".into(), "file:///a.png".into())]);
    let second = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(second, vec![("src".into(), "file:///b.png".into())]);

    let resolver = CountingErrResolver::default();
    resolve_images(&mut doc, &resolver).expect_err("first <img> fails");

    assert_eq!(
        resolver.calls.get(),
        1,
        "the walk must return on the first failure, not keep resolving"
    );
}

#[test]
fn ignores_non_img_elements() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let div = doc.append_element(Some(root), "div", None::<&str>);
    doc.set_element_attributes(div, vec![("src".into(), "file:///x.png".into())]);

    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");

    assert_eq!(doc.nodes[div].image_intrinsic_size(), None);
}

#[test]
fn re_resolving_after_src_becomes_unresolvable_clears_stale_value() {
    // Regression check for the re-entrance reset: a node that previously
    // resolved to `Some` must not keep that value once its `src` is
    // mutated to something unresolvable and `resolve_images` runs again.
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));

    doc.set_element_attributes(img, vec![("src".into(), "relative.png".into())]);
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");

    assert_eq!(doc.nodes[img].image_intrinsic_size(), None);
}

#[test]
fn intrinsic_size_changes_dirty_layout_caches_without_dirtying_unchanged_sizes() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    doc.mark_in_document_flags();

    doc.layout_dirty = false;
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert!(doc.layout_dirty);
    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));

    doc.layout_dirty = false;
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert!(!doc.layout_dirty);

    resolve_images(&mut doc, &FixedSizeResolver(11.0, 20.0)).expect("resolve Ok");
    assert!(doc.layout_dirty);
    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((11.0, 20.0)));

    doc.layout_dirty = false;
    doc.set_element_attributes(img, vec![("src".into(), "relative.png".into())]);
    resolve_images(&mut doc, &FixedSizeResolver(11.0, 20.0)).expect("resolve Ok");
    assert!(doc.layout_dirty);
    assert_eq!(doc.nodes[img].image_intrinsic_size(), None);
}

#[test]
fn canvas_intrinsic_uses_width_height_with_defaults_and_ratio() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let canvas = doc.append_element(Some(root), "canvas", None::<&str>);
    doc.mark_in_document_flags();
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(
        doc.nodes[canvas].image_intrinsic_size(),
        Some((300.0, 150.0))
    );
    doc.set_element_attributes(
        canvas,
        vec![
            ("width".into(), "50".into()),
            ("height".into(), "100".into()),
        ],
    );
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(
        doc.nodes[canvas].image_intrinsic_size(),
        Some((50.0, 100.0))
    );
    let intrinsic = doc.nodes[canvas]
        .image_intrinsic_box()
        .expect("intrinsic box");
    assert!((intrinsic.aspect_ratio.expect("ratio") - 0.5).abs() < 0.001);
}

#[test]
fn canvas_intrinsic_skips_non_canvas_and_inert_subtrees() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let div = doc.append_element(Some(root), "div", None::<&str>);
    doc.set_element_attributes(div, vec![("width".into(), "50".into())]);
    doc.mark_in_document_flags();
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(doc.nodes[div].image_intrinsic_size(), None);
}

#[test]
fn canvas_intrinsic_handles_invalid_zero_overlong_and_foreign() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let canvas = doc.append_element(Some(root), "canvas", None::<&str>);
    doc.set_element_attributes(
        canvas,
        vec![
            ("width".into(), "bogus".into()),
            ("height".into(), "000".into()),
        ],
    );
    doc.mark_in_document_flags();
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(doc.nodes[canvas].image_intrinsic_size(), Some((300.0, 0.0)));
    assert!(
        doc.nodes[canvas]
            .image_intrinsic_box()
            .expect("box")
            .aspect_ratio
            .is_none()
    );

    doc.set_element_attributes(
        canvas,
        vec![
            ("width".into(), "123456789012".into()),
            ("height".into(), "10".into()),
        ],
    );
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(
        doc.nodes[canvas].image_intrinsic_size(),
        Some((u32::MAX as f32, 10.0))
    );

    // Foreign-namespace canvas is not a canvas for intrinsic purposes.
    let foreign = doc.append_element(Some(root), "canvas", None::<&str>);
    doc.set_element_namespace(foreign, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(
        foreign,
        vec![
            ("width".into(), "50".into()),
            ("height".into(), "50".into()),
        ],
    );
    resolve_canvas_intrinsic_sizes(&mut doc);
    assert_eq!(doc.nodes[foreign].image_intrinsic_size(), None);
}

#[test]
fn embedded_content_takes_the_default_object_size_without_a_ratio() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let iframe = doc.append_element(Some(root), "iframe", None::<&str>);
    let video = doc.append_element(Some(root), "video", None::<&str>);
    let embed = doc.append_element(Some(root), "embed", None::<&str>);
    doc.mark_in_document_flags();
    resolve_default_object_sizes(&mut doc);
    for id in [iframe, video, embed] {
        let natural = doc.nodes[id].image_intrinsic_box().expect("a natural size");
        assert_eq!((natural.width, natural.height), (300.0, 150.0));
        assert_eq!(natural.aspect_ratio, None);
        assert!(!doc.nodes[id].size_gives_ratio());
    }
    // Nothing changed the second time, so the layout caches stay valid.
    doc.layout_dirty = false;
    resolve_default_object_sizes(&mut doc);
    assert!(!doc.layout_dirty);
}

#[test]
fn an_image_without_a_source_has_a_natural_size_of_nothing() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let bare = doc.append_element(Some(root), "img", None::<&str>);
    let empty_alt = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(empty_alt, vec![("alt".into(), " ".into())]);
    // These name a source or have text to show: the resolver or the text
    // decides their size.
    let sourced = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(sourced, vec![("src".into(), "a.png".into())]);
    let blank_src = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(blank_src, vec![("src".into(), "".into())]);
    let set = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(set, vec![("srcset".into(), "a.png 2x".into())]);
    let blank_set = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(blank_set, vec![("srcset".into(), " ".into())]);
    let alt = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(alt, vec![("alt".into(), "text".into())]);
    let picture = doc.append_element(Some(root), "picture", None::<&str>);
    let in_picture = doc.append_element(Some(picture), "img", None::<&str>);
    doc.mark_in_document_flags();
    resolve_default_object_sizes(&mut doc);
    for id in [bare, empty_alt, blank_set] {
        assert_eq!(doc.nodes[id].image_intrinsic_size(), Some((0.0, 0.0)));
    }
    for id in [sourced, blank_src, set, alt, in_picture] {
        assert_eq!(doc.nodes[id].image_intrinsic_size(), None);
    }
    // An image whose source is taken away has nothing to show, and shows its
    // text once it has some.
    doc.set_element_attributes(sourced, Vec::new());
    resolve_default_object_sizes(&mut doc);
    assert_eq!(doc.nodes[sourced].image_intrinsic_size(), Some((0.0, 0.0)));
    doc.set_element_attributes(sourced, vec![("alt".into(), "text".into())]);
    resolve_default_object_sizes(&mut doc);
    assert_eq!(doc.nodes[sourced].image_intrinsic_size(), None);
}

#[test]
fn the_inline_svg_pass_leaves_the_sizes_other_passes_set() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let frame = doc.append_element(Some(root), "iframe", None::<&str>);
    let canvas = doc.append_element(Some(root), "canvas", None::<&str>);
    let div = doc.append_element(Some(root), "div", None::<&str>);
    doc.mark_in_document_flags();
    resolve_canvas_intrinsic_sizes(&mut doc);
    resolve_default_object_sizes(&mut doc);
    doc.layout_dirty = false;
    resolve_inline_svg_intrinsic_sizes(&mut doc);
    assert!(!doc.layout_dirty);
    assert_eq!(
        doc.nodes[frame].image_intrinsic_size(),
        Some((300.0, 150.0))
    );
    assert_eq!(
        doc.nodes[canvas].image_intrinsic_size(),
        Some((300.0, 150.0))
    );
    assert_eq!(doc.nodes[div].image_intrinsic_size(), None);
}

#[test]
fn default_object_sizes_skip_other_elements_foreign_ones_and_inert_subtrees() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let div = doc.append_element(Some(root), "div", None::<&str>);
    let foreign = doc.append_element(Some(root), "iframe", None::<&str>);
    doc.set_element_namespace(foreign, Some("http://www.w3.org/2000/svg".into()));
    doc.mark_in_document_flags();
    resolve_default_object_sizes(&mut doc);
    assert_eq!(doc.nodes[div].image_intrinsic_size(), None);
    assert_eq!(doc.nodes[foreign].image_intrinsic_size(), None);
    // An element outside the rendered tree is not visited.
    let inert = doc.append_element(None, "iframe", None::<&str>);
    doc.mark_in_document_flags();
    resolve_default_object_sizes(&mut doc);
    assert_eq!(doc.nodes[inert].image_intrinsic_size(), None);
}

#[test]
fn resolved_urls_follow_relative_sources_base_changes_and_attribute_mutation() {
    let mut document = Document::new();
    let root = document.root_index();
    let image = document.append_element(Some(root), "img", None::<&str>);
    document.set_element_attributes(image, vec![("src".into(), "image.png".into())]);
    document.mark_in_document_flags();
    let first = Url::parse("https://first.test/sub/document.html").unwrap();
    resolve_images_with_base(&mut document, &FixedSizeResolver(4.0, 2.0), Some(&first)).unwrap();
    assert_eq!(
        document.resolved_image_url(image).unwrap().as_str(),
        "https://first.test/sub/image.png"
    );
    assert_eq!(document.nodes[image].attribute("src"), Some("image.png"));
    document.set_element_attributes(image, vec![("src".into(), "next.png".into())]);
    assert_eq!(document.resolved_image_url(image), None);
    let second = Url::parse("https://second.test/document.html").unwrap();
    resolve_images_with_base(&mut document, &FixedSizeResolver(4.0, 2.0), Some(&second)).unwrap();
    assert_eq!(
        document.resolved_image_url(image).unwrap().as_str(),
        "https://second.test/next.png"
    );
    document.set_element_attributes(image, Vec::new());
    assert_eq!(document.resolved_image_url(image), None);
    assert_eq!(document.resolved_image_url(usize::MAX), None);
}

#[test]
fn a_selected_image_url_outlives_base_changes_until_src_changes() {
    let mut document = Document::new();
    let root = document.root_index();
    let image = document.append_element(Some(root), "img", None::<&str>);
    document.set_element_attributes(image, vec![("src".into(), "image.png".into())]);
    document.mark_in_document_flags();
    let selected = Url::parse("https://first.test/image.png").unwrap();
    document.select_image_url(image, "image.png", selected.clone());
    assert_eq!(document.selected_image_url(image), Some(&selected));
    let later = Url::parse("https://second.test/document.html").unwrap();
    resolve_images_with_base(&mut document, &FixedSizeResolver(4.0, 2.0), Some(&later)).unwrap();
    assert_eq!(document.resolved_image_url(image), Some(selected.clone()));
    // An extracted copy keeps the selection under its new index.
    let copy = document.extract_nodes(&[root, image]);
    assert_eq!(copy.selected_image_url(1), Some(&selected));
    // A new `src` value is no longer covered by the old selection.
    document.set_element_attributes(image, vec![("src".into(), "next.png".into())]);
    assert_eq!(document.selected_image_url(image), None);
    resolve_images_with_base(&mut document, &FixedSizeResolver(4.0, 2.0), Some(&later)).unwrap();
    assert_eq!(
        document.resolved_image_url(image).unwrap().as_str(),
        "https://second.test/next.png"
    );
    assert_eq!(document.selected_image_url(usize::MAX), None);
}

#[test]
fn svg_root_lengths_are_read_as_single_css_tokens() {
    for (value, expected) in [
        ("10", Some(10.0)),
        (" 10px ", Some(10.0)),
        ("1IN", Some(96.0)),
        ("6pc", Some(96.0)),
        ("10 px", None),
        ("10.px", None),
        ("10px 5", None),
        ("inf", None),
        ("50%", None),
        ("0", None),
        ("1e40px", None),
    ] {
        assert_eq!(parse_absolute_svg_length(value), expected, "{value:?}");
    }
}

#[test]
fn a_later_pass_keeps_the_absolute_url_it_parsed_before() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(
        img,
        vec![("src".into(), "data:image/svg+xml,%3Csvg/%3E".into())],
    );
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    let first = doc.resolved_image_urls[&img].1.as_str().as_ptr();
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert_eq!(doc.resolved_image_urls[&img].1.as_str().as_ptr(), first);
    assert_eq!(doc.nodes[img].image_intrinsic_size(), Some((10.0, 20.0)));

    // A new `src` is parsed again.
    doc.set_element_attributes(img, vec![("src".into(), "file:///y.png".into())]);
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert_eq!(doc.resolved_image_urls[&img].1.as_str(), "file:///y.png");
}

#[test]
fn a_relative_url_follows_a_new_base() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(img, vec![("src".into(), "image.png".into())]);
    let first = Url::parse("https://a.test/").unwrap();
    let second = Url::parse("https://b.test/").unwrap();
    resolve_images_with_base(&mut doc, &FixedSizeResolver(1.0, 1.0), Some(&first)).unwrap();
    resolve_images_with_base(&mut doc, &FixedSizeResolver(1.0, 1.0), Some(&second)).unwrap();
    assert_eq!(
        doc.resolved_image_urls[&img].1.as_str(),
        "https://b.test/image.png"
    );
}

#[test]
fn a_copy_made_before_layout_takes_over_the_parsed_urls_but_not_the_sizes() {
    let mut doc = Document::new();
    let root = doc.root_index();
    let img = doc.append_element(Some(root), "img", None::<&str>);
    doc.set_element_attributes(
        img,
        vec![("src".into(), "data:image/svg+xml,%3Csvg/%3E".into())],
    );
    let mut copy = doc.clone();
    resolve_images(&mut doc, &FixedSizeResolver(10.0, 20.0)).expect("resolve Ok");
    assert!(copy.resolved_image_urls.is_empty());

    copy.reuse_image_urls_of(&doc);
    assert_eq!(copy.resolved_image_urls, doc.resolved_image_urls);
    assert_eq!(copy.nodes[img].image_intrinsic_size(), None);
    resolve_images(&mut copy, &FixedSizeResolver(30.0, 40.0)).expect("resolve Ok");
    assert_eq!(copy.nodes[img].image_intrinsic_size(), Some((30.0, 40.0)));
    assert_eq!(
        copy.resolved_image_urls[&img].1.as_str(),
        "data:image/svg+xml,%3Csvg/%3E"
    );
}
