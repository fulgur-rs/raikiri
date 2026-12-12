use crate::{
    Document, PageContentInsets, PageMargins, PageSlice, layout_pages, layout_single_page,
    layout_single_page_with_resolver,
};
use raikiri_style::{CascadeResult, build_rule_tree, cascade};
use raikiri_traits::{
    NodeId, PageBox, PaintTransform, ReplacedResolver, ResolvedIntrinsic, ResolverError,
    ResolverRequest,
};

#[test]
fn decoration_preparation_checks_budget_and_cancellation_before_publication() {
    use crate::layout::{ProjectionWork, project_slices_with_control};
    use raikiri_traits::{DecodedImage, ImagePixelSource, LayoutError};
    use std::cell::Cell;
    use std::sync::Arc;
    struct Pixels;
    impl ImagePixelSource for Pixels {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            Some(Arc::new(DecodedImage::new(
                4,
                4,
                [255, 0, 0, 255].repeat(16),
            )))
        }
    }
    for kind in ["before", "inside", "outside", "image"] {
        let crate::layout::ifc::test_support::Fixture {
            mut doc, cascade, ..
        } = crate::layout::ifc::test_support::sheet_fixture(
            match kind {
                "before" => "div::before{content:'X';background:red}",
                "image" => "div::before{content:url(https://images.test/a.png)}",
                _ => "",
            },
            &if kind == "before" || kind == "image" {
                "width:40px;line-height:10px".to_owned()
            } else {
                format!(
                    "display:list-item;list-style:{kind} url(https://images.test/marker.png);width:40px;line-height:10px"
                )
            },
            |doc, root| {
                doc.append_text(root, "A");
            },
        );
        if kind != "before" {
            doc.prepare_list_marker_images(&cascade, &Pixels, None);
        }
        let page = crate::layout::test_support::page_box_800x600();
        layout_single_page(
            crate::layout::test_support::with_ahem(&mut doc),
            &cascade,
            page,
        )
        .unwrap();
        let slices = [PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }];
        let control = crate::PageLayoutControl::default();
        let (pages, roots, _, _, cache, _) =
            project_slices_with_control(&doc, &cascade, page, &slices, &[], &control).unwrap();
        for abort_at in 0..=12 {
            let checks = Cell::new(0);
            let abort = || {
                checks.set(checks.get() + 1);
                abort_at > 0 && checks.get() >= abort_at
            };
            let control = crate::PageLayoutControl::default().with_abort_check(&abort);
            for budget in 0..=32 {
                checks.set(0);
                let mut work = ProjectionWork::new(&control, budget);
                let result = if kind == "image" {
                    super::generated_images::prepare(
                        &doc, &cascade, &roots, &pages, &cache, &mut work,
                    )
                    .map(|images| {
                        images
                            .values()
                            .map(std::collections::BTreeMap::len)
                            .sum::<usize>()
                    })
                } else if kind == "before" {
                    super::generated_boxes::prepare(
                        &doc, &cascade, &roots, &pages, &cache, &mut work,
                    )
                    .map(|(boxes, _)| {
                        boxes
                            .values()
                            .flat_map(|page| page.values())
                            .map(Vec::len)
                            .sum::<usize>()
                    })
                } else {
                    super::image_markers::prepare(&doc, &cascade, &roots, &pages, &cache, &mut work)
                        .map(|markers| {
                            markers
                                .pages
                                .values()
                                .map(std::collections::BTreeMap::len)
                                .sum::<usize>()
                        })
                };
                if abort_at == 1 {
                    assert!(matches!(result, Err(LayoutError::Aborted)));
                } else if abort_at == 0 && budget == 0 {
                    assert!(matches!(
                        result,
                        Err(LayoutError::FragmentLimitExceeded { limit: 0 })
                    ));
                } else if abort_at == 0 && budget == 32 {
                    assert!(result.is_ok());
                }
                match result {
                    Ok(count) => assert_eq!(count, 1, "{kind}"),
                    Err(LayoutError::Aborted) => assert_eq!(checks.get(), abort_at),
                    Err(LayoutError::FragmentLimitExceeded { limit }) => assert_eq!(limit, budget),
                    Err(error) => panic!("unexpected preparation error: {error:?}"),
                }
            }
        }
    }
}

#[test]
fn generated_image_ids_name_only_before_and_after_images() {
    use super::generated_images::GeneratedImageId;
    let after = GeneratedImageId::new(3, true, 2);
    assert_eq!(after.key(), Some((3, true, 2)));
    assert_eq!(after.pseudo(), raikiri_style::PseudoElem::After);
    let marker = GeneratedImageId {
        kind: crate::GeneratedKind::Marker,
        ..after
    };
    assert_eq!(marker.key(), None);
    assert_eq!(Document::new().page_generated_image(0, marker), None);
}

#[test]
fn many_pages_keep_only_one_overflow_record_per_source() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let mut parent = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    for _ in 0..250 {
        parent = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;height:1px;overflow-x:clip;overflow-y:visible"),
        );
    }
    doc.append_element(
        Some(parent),
        "div",
        Some("display:block;width:10px;height:100000px"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout");
    let slices: Vec<_> = (0..1000)
        .map(|index| PageSlice {
            page_index: index,
            content_origin_y: index as f32 * 100.0,
            page_name: None,
        })
        .collect();
    project(&mut doc, &cascade, page, &slices);
    assert_eq!(doc.page_overflow_clips(999).count(), 250);
    let retained = doc.page_projection.overflow_clips.len();
    assert!(
        retained <= 250,
        "250 source clips must not become {retained} persistent page copies"
    );
    doc.append_element(Some(parent), "div", None::<&str>);
    assert!(doc.page_projection.overflow_clips.is_empty());
}

#[test]
fn shared_source_clips_snap_after_fractional_page_translation() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let node = doc.append_element(
        Some(body), "div", Some("display:block;position:absolute;left:.6px;top:.6px;box-sizing:border-box;width:10px;height:150px;border:.1px solid;overflow:clip;border-radius:50%"),
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_single_page(&mut doc, &cascade, page).expect("layout");
    let slices = [
        PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        },
        PageSlice {
            page_index: 1,
            content_origin_y: 100.4,
            page_name: None,
        },
    ];
    let geometry = (
        page,
        PageMargins {
            top: 0.6,
            right: 0.0,
            bottom: 0.0,
            left: 0.6,
        },
        PageContentInsets::default(),
    );
    doc.project_pages(&cascade, page, &slices, &[geometry, geometry])
        .unwrap();
    for (index, y) in [(0, 1.0), (1, -99.0)] {
        let clip = doc
            .page_overflow_clips(index)
            .find(|entry| entry.node == NodeId(node as u64))
            .expect("clip")
            .clip;
        assert_eq!(
            clip.rect,
            raikiri_traits::PaintRect::new(1.0, y, 10.0, 150.0)
        );
        assert_eq!(clip.corner_radii, Some([[4.9, 74.9]; 4]));
        let fragment = doc
            .page_fragments(index)
            .find(|fragment| fragment.node() == NodeId(node as u64))
            .expect("fragment");
        assert_eq!(fragment.overflow_clip(), Some(clip));
    }
}

fn fixture() -> (
    Document,
    CascadeResult,
    PageBox,
    Vec<PageSlice>,
    usize,
    usize,
) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let div = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:10px;height:10px"),
    );
    let link = doc.append_element(Some(div), "a", None::<&str>);
    doc.set_element_attributes(link, vec![("href".into(), " /go ".into())]);
    let text = doc.append_text(link, "x");
    let fixed = doc.append_element(
        Some(body),
        "a",
        Some("position:fixed;top:0;width:10px;height:10px"),
    );
    doc.set_element_attributes(fixed, vec![("href".into(), "#fixed".into())]);
    doc.append_text(fixed, "f");
    let img = doc.append_element(Some(body), "img", None::<&str>);
    doc.set_element_attributes(
        img,
        vec![("src".into(), "https://example.test/image.png".into())],
    );
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).expect("layout");
    (doc, cascade, page, slices, div, text)
}

fn project(doc: &mut Document, cascade: &CascadeResult, page: PageBox, slices: &[PageSlice]) {
    let geometries: Vec<_> = slices
        .iter()
        .map(|_| {
            (
                page,
                PageMargins {
                    top: 20.0,
                    right: 20.0,
                    bottom: 20.0,
                    left: 20.0,
                },
                PageContentInsets {
                    top: 5.0,
                    right: 5.0,
                    bottom: 5.0,
                    left: 5.0,
                },
            )
        })
        .collect();
    doc.project_pages(cascade, page, slices, &geometries)
        .unwrap();
}

#[test]
fn projection_view_adds_page_origin_once() {
    let (mut doc, cascade, page, slices, div, text) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    let fragment = doc
        .page_fragments(0)
        .find(|f| f.node() == NodeId(div as u64))
        .expect("div");
    let rect = fragment.rect();
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (25.0, 25.0, 10.0, 10.0)
    );
    assert_eq!(fragment.fragment_index(), 0);
    assert_eq!(fragment.fragmentainer(), 0);
    assert_eq!(fragment.is_first_fragment(), Some(true));
    assert_eq!(fragment.is_last_fragment(), Some(true));
    assert_eq!(fragment.repeat(), None);
    assert!(!fragment.continuation());
    let text = doc
        .page_fragments(0)
        .find(|f| f.node() == NodeId(text as u64))
        .expect("text");
    assert_eq!(text.line_range(), Some(0..1));
    let (_, target, quads) = doc
        .page_links(0)
        .find(|(_, target, _)| *target == "/go")
        .expect("link");
    assert_eq!(target, "/go");
    assert_eq!(quads, &[text.rect()]);
}

#[test]
fn projection_replaces_pages_and_links() {
    let (mut doc, cascade, page, slices, _, _) = fixture();
    let two = vec![
        slices[0].clone(),
        PageSlice {
            page_index: 1,
            content_origin_y: 100.0,
            page_name: None,
        },
    ];
    project(&mut doc, &cascade, page, &two);
    assert!(doc.page_fragments(1).next().is_some());
    assert!(doc.page_links(1).next().is_some());
    let count = doc.page_fragments(0).count();
    let links = doc.page_links(0).count();
    project(&mut doc, &cascade, page, &two[..1]);
    assert_eq!(doc.page_fragments(0).count(), count);
    assert_eq!(doc.page_links(0).count(), links);
    assert_eq!(doc.page_fragments(1).count(), 0);
    assert_eq!(doc.page_links(1).count(), 0);
    assert_eq!(doc.page_fragments(99).count(), 0);
    assert_eq!(doc.page_links(99).count(), 0);
}

#[test]
fn projection_is_cleared_by_mutation_and_relayout() {
    let (mut doc, cascade, page, slices, div, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    assert!(doc.page_fragments(0).next().is_some());
    doc.append_element(Some(div), "span", None::<&str>);
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
    let rules = build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    layout_single_page(&mut doc, &cascade, page).expect("relayout");
    project(&mut doc, &cascade, page, &slices[..1]);
    assert!(doc.page_links(0).next().is_some());
    layout_single_page(&mut doc, &cascade, page).expect("relayout");
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
}

#[test]
fn projection_is_cleared_before_a_resolver_error() {
    struct Fails;
    impl ReplacedResolver for Fails {
        fn resolve(&self, _: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
            Err(ResolverError::Decode("failed".into()))
        }
    }
    let (mut doc, cascade, page, slices, _, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    assert!(doc.page_links(0).next().is_some());
    let error = layout_single_page_with_resolver(&mut doc, &cascade, page, &Fails)
        .expect_err("resolver failure");
    assert!(matches!(error, raikiri_traits::LayoutError::Resolver(_)));
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
}

#[test]
fn projection_clone_and_replacement_are_independent() {
    let (mut doc, cascade, page, slices, _, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    let count = doc.page_fragments(0).count();
    let links = doc.page_links(0).count();
    let mut cloned = doc.clone();
    assert_eq!(cloned.page_fragments(0).count(), count);
    assert_eq!(cloned.page_links(0).count(), links);
    project(&mut cloned, &cascade, page, &[]);
    assert_eq!(cloned.page_fragments(0).count(), 0);
    assert_eq!(cloned.page_links(0).count(), 0);
    assert_eq!(doc.page_fragments(0).count(), count);
    assert_eq!(doc.page_links(0).count(), links);
}

fn assert_paged_resolver_error_clears_projection(with_geometry: bool) {
    struct Fails;
    impl ReplacedResolver for Fails {
        fn resolve(&self, _: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
            Err(ResolverError::Decode("failed".into()))
        }
    }
    let (mut doc, cascade, page, slices, _, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    assert!(doc.page_fragments(0).next().is_some());
    assert!(doc.page_links(0).next().is_some());
    let result = if with_geometry {
        crate::layout_pages_with_options(
            &mut doc,
            &cascade,
            page,
            crate::PageLayoutOptions {
                page_steps: &[100.0],
                page_widths: &[100.0],
                images: Some(crate::PageImageOptions {
                    resolver: &Fails,
                    base_url: None,
                    media_context: None,
                }),
                ..Default::default()
            },
        )
    } else {
        crate::layout_pages_with_options(
            &mut doc,
            &cascade,
            page,
            crate::PageLayoutOptions {
                images: Some(crate::PageImageOptions {
                    resolver: &Fails,
                    base_url: None,
                    media_context: None,
                }),
                ..Default::default()
            },
        )
    };
    assert!(matches!(
        result,
        Err(raikiri_traits::LayoutError::Resolver(_))
    ));
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
}

#[test]
fn projection_is_cleared_before_paged_resolver_error() {
    assert_paged_resolver_error_clears_projection(false);
}

#[test]
fn projection_is_cleared_before_scheduled_resolver_error() {
    assert_paged_resolver_error_clears_projection(true);
}

fn assert_metadata_change_clears_projection(change: u8) {
    let (mut doc, cascade, page, slices, div, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    let owner = doc
        .page_links(0)
        .find(|(_, target, _)| *target == "/go")
        .expect("link")
        .0
        .0 as usize;
    let layout_dirty = doc.layout_dirty;
    assert!(doc.page_fragments(0).next().is_some());
    match change {
        0 => doc.set_element_attributes(owner, vec![("href".into(), "/new".into())]),
        1 => doc
            .set_element_attribute(owner, "href", "/new")
            .expect("set href"),
        2 => {
            assert!(
                doc.remove_element_attribute(owner, "href")
                    .expect("remove href")
                    .is_some()
            );
        }
        3 => doc.set_element_inline_style(div, Some("width:40px".into())),
        4 => doc.set_element_namespace(div, Some("http://www.w3.org/2000/svg".into())),
        5 => doc
            .set_element_namespaced_attribute(owner, "urn:example", None, "href", "/new")
            .expect("qualified attribute"),
        6 => doc
            .set_element_attribute(div, "style", "width:40px")
            .expect("set style"),
        7 => {
            assert!(
                doc.remove_element_attribute(div, "style")
                    .expect("remove style")
                    .is_some()
            );
        }
        _ => unreachable!(),
    }
    assert_eq!(doc.layout_dirty, layout_dirty);
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
}

#[test]
fn projection_is_cleared_by_attribute_list_change() {
    assert_metadata_change_clears_projection(0);
}
#[test]
fn projection_is_cleared_by_href_change() {
    assert_metadata_change_clears_projection(1);
}
#[test]
fn projection_is_cleared_by_href_removal() {
    assert_metadata_change_clears_projection(2);
}
#[test]
fn projection_is_cleared_by_inline_style_change() {
    assert_metadata_change_clears_projection(3);
}
#[test]
fn projection_is_cleared_by_namespace_change() {
    assert_metadata_change_clears_projection(4);
}
#[test]
fn projection_is_cleared_by_namespaced_attribute_change() {
    assert_metadata_change_clears_projection(5);
}
#[test]
fn projection_is_cleared_by_style_attribute_change() {
    assert_metadata_change_clears_projection(6);
}
#[test]
fn projection_is_cleared_by_style_attribute_removal() {
    assert_metadata_change_clears_projection(7);
}

#[test]
fn projection_is_cleared_by_text_relayout() {
    let (mut doc, cascade, page, slices, _, _) = fixture();
    project(&mut doc, &cascade, page, &slices[..1]);
    assert!(doc.page_fragments(0).next().is_some());
    assert!(doc.page_links(0).next().is_some());
    crate::relayout_text_for_width(&mut doc, &cascade, 5.0);
    assert_eq!(doc.page_fragments(0).count(), 0);
    assert_eq!(doc.page_links(0).count(), 0);
}

mod column_rule_tests;

// A paragraph's content images are looked for only on the pages its lines can
// reach, so projection work grows with the paragraph and page counts rather
// than with their product.
#[test]
fn generated_image_projection_work_stays_linear_in_page_count() {
    use crate::layout::{ProjectionWork, project_slices_with_control};
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;
    struct Pixels;
    impl ImagePixelSource for Pixels {
        fn get_decoded(&self, _: &url::Url) -> Option<Arc<DecodedImage>> {
            Some(Arc::new(DecodedImage::new(
                4,
                4,
                [255, 0, 0, 255].repeat(16),
            )))
        }
    }
    let spent = |count: usize| {
        let crate::layout::ifc::test_support::Fixture {
            mut doc, cascade, ..
        } = crate::layout::ifc::test_support::sheet_fixture(
            "p::before{content:url(https://images.test/a.png)}",
            "width:40px;line-height:10px",
            |doc, root| {
                for _ in 0..count {
                    let paragraph = doc.append_element(
                        Some(root),
                        "p",
                        Some("display:block;height:100px;margin:0"),
                    );
                    doc.append_text(paragraph, "A");
                }
            },
        );
        doc.prepare_list_marker_images(&cascade, &Pixels, None);
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        layout_single_page(
            crate::layout::test_support::with_ahem(&mut doc),
            &cascade,
            page,
        )
        .unwrap();
        let slices: Vec<_> = (0..count)
            .map(|index| PageSlice {
                page_index: index as u32,
                content_origin_y: index as f32 * 100.0,
                page_name: None,
            })
            .collect();
        let control = crate::PageLayoutControl::default();
        let (pages, roots, _, _, cache, _) =
            project_slices_with_control(&doc, &cascade, page, &slices, &[], &control).unwrap();
        let budget = usize::MAX / 2;
        let mut work = ProjectionWork::new(&control, budget);
        let images =
            super::generated_images::prepare(&doc, &cascade, &roots, &pages, &cache, &mut work)
                .unwrap();
        // One image on each page, owned by that page alone.
        assert_eq!(images.len(), count);
        assert!(images.values().all(|page| page.len() == 1));
        budget - work.remaining()
    };
    let (small, large) = (spent(50), spent(200));
    assert!(
        large <= small * 5,
        "four times the pages cost {large} work units against {small}"
    );
}

#[test]
fn paint_space_queries_without_motion_keep_layout_geometry() {
    let (mut doc, cascade, page, slices, _, _) = fixture();
    project(&mut doc, &cascade, page, &slices);
    let links: Vec<_> = doc.page_links(0).collect();
    assert!(!links.is_empty());
    let paint = doc.page_link_paint_quads(&cascade, 0);
    assert_eq!(paint.len(), links.len());
    for ((_, _, quads), paint) in links.iter().zip(&paint) {
        let corners: Vec<_> = quads
            .iter()
            .map(|q| {
                [
                    (q.x, q.y),
                    (q.x + q.width, q.y),
                    (q.x + q.width, q.y + q.height),
                    (q.x, q.y + q.height),
                ]
            })
            .collect();
        assert_eq!(paint, &corners);
    }
    // The root element is above the body, where the paint order starts.
    assert_eq!(
        doc.page_paint_transforms(&cascade, 0, [NodeId(1), NodeId(1_000_000)]),
        [Some(PaintTransform::IDENTITY), None]
    );
    assert!(
        doc.page_paint_transforms(&cascade, 99, [NodeId(1)])
            .is_empty()
    );
    assert_eq!(
        doc.page_revealed_paint_transforms(&cascade, 0, [NodeId(0), NodeId(1), NodeId(1_000_000)]),
        [
            Some((PaintTransform::IDENTITY, false)),
            Some((PaintTransform::IDENTITY, false)),
            None
        ]
    );
    assert!(
        doc.page_revealed_paint_transforms(&cascade, 99, [NodeId(1)])
            .is_empty()
    );
    assert!(doc.page_link_paint_quads(&cascade, 99).is_empty());
}

/// The page projection clips a cell that spans a collapsed row to its border
/// box, as the paint rules do: in the block axis when the cell itself clips
/// only inline-axis overflow, and on both axes when it clips nothing.
#[test]
fn a_cell_spanning_a_collapsed_row_clips_to_its_border_box_on_the_page() {
    for (cell_css, clip_x) in [("", 0.0), ("overflow-x:clip;border-left:2px solid", 2.0)] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
        let table =
            doc.append_element(Some(body), "div", Some("display:table;border-spacing:10px"));
        let group = doc.append_element(Some(table), "div", Some("display:table-row-group"));
        let mut span = 0;
        for row_css in [
            "display:table-row",
            "display:table-row;visibility:collapse",
            "display:table-row",
        ] {
            let row = doc.append_element(Some(group), "div", Some(row_css));
            doc.append_element(
                Some(row),
                "div",
                Some("display:table-cell;width:20px;height:20px;padding:0"),
            );
            if span == 0 {
                span = doc.append_element(
                    Some(row),
                    "div",
                    Some(&format!(
                        "display:table-cell;width:20px;padding:0;{cell_css}"
                    )),
                );
                doc.set_element_attributes(span, vec![("rowspan".into(), "3".into())]);
                doc.append_element(
                    Some(span),
                    "div",
                    Some("display:block;width:100px;height:10px;position:relative;top:60px"),
                );
            }
        }
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        let mut page = PageBox::new();
        page.width = 400.0;
        page.height = 400.0;
        layout_single_page(&mut doc, &cascade, page).expect("layout");
        assert!(doc.nodes[span].clips_collapsed_table_span);
        project(
            &mut doc,
            &cascade,
            page,
            &[PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
        );
        let entry = doc
            .page_overflow_clips(0)
            .find(|entry| entry.node == NodeId(span as u64))
            .expect("clip");
        let border_box = entry.border_box;
        assert_eq!(border_box.height, 50.0, "{cell_css}");
        assert_eq!(
            entry.clip.rect,
            raikiri_traits::PaintRect::new(
                border_box.x + clip_x,
                border_box.y,
                border_box.width - clip_x,
                border_box.height,
            ),
            "{cell_css}"
        );
        assert!(entry.clip.clip_x && entry.clip.clip_y, "{cell_css}");
        let fragment = doc
            .page_fragments(0)
            .find(|fragment| fragment.node() == NodeId(span as u64))
            .expect("fragment");
        assert_eq!(fragment.overflow_clip(), Some(entry.clip), "{cell_css}");
    }
}
