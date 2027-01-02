use super::*;

#[test]
fn cloned_projection_keeps_marker_text_after_the_original_is_dropped() {
    let mut document = Document::new();
    let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
    document.append_element(
        Some(body),
        "li",
        Some("display:list-item;list-style-type:decimal;font:10px Ahem"),
    );
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let cloned = document.clone();
    drop(document);
    let runs = cloned.page_text_runs(&cascade, 0);
    assert!(
        runs.iter()
            .any(|run| run.is_standalone_marker() && run.text.trim_end() == "1.")
    );
    let diagnostic = format!("{cloned:?}");
    assert!(
        diagnostic.contains("MarkerText") && diagnostic.contains("lines: 1"),
        "marker cache must remain inspectable"
    );
}

#[test]
fn marker_projection_propagates_a_cached_counter_snapshot_budget_error() {
    let mut document = Document::new();
    let owner = document.append_element(Some(0), "li", Some("display:list-item"));
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let limit = crate::MAX_COUNTER_SNAPSHOT_ESTIMATED_BYTES;
    document
        .compact_counter_snapshot_cache
        .set((
            cascade.element_generation(),
            Err(crate::CounterSnapshotLimitExceeded {
                limit,
                actual: limit + 1,
            }),
        ))
        .unwrap();
    let roots = [ProjectedTextRoot {
        node: crate::generated_content::generated_node_id(owner, PseudoElem::Marker),
        x: 0.0,
        y: 0.0,
        width: 0.0,
        lines_along_x: false,
        is_repeat: false,
        fragmentainer: None,
        fragment_clip: None,
        overflow_chain: None,
        painted_shift: 0.0,
    }];
    let error = prepare_markers(&document, &cascade, &roots, &[]).unwrap_err();
    let raikiri_traits::LayoutError::CounterSnapshotLimitExceeded { limit, actual } = error else {
        panic!("expected a snapshot budget error: {error:?}")
    };
    assert_eq!(limit, crate::MAX_COUNTER_SNAPSHOT_ESTIMATED_BYTES);
    assert!(actual > limit);
}

#[test]
fn each_glyph_covers_its_cluster_up_to_the_next_one() {
    // Clusters at bytes 10, 11 and 13 of a run spanning 10..15; the glyph
    // of cluster 11 is a ligature of two characters.
    assert_eq!(
        glyph_text_ranges(&[10, 11, 13], 10, 15),
        vec![0..1, 1..3, 3..5]
    );
}

#[test]
fn glyphs_of_one_cluster_share_its_range() {
    // A base and its mark share cluster 4.
    assert_eq!(glyph_text_ranges(&[4, 4, 6], 4, 8), vec![0..2, 0..2, 2..4]);
}

#[test]
fn a_cluster_outside_the_run_is_clamped_to_the_run_text() {
    // A cluster shared with the previous run starts before this run.
    assert_eq!(glyph_text_ranges(&[2, 5], 3, 7), vec![0..2, 2..4]);
    assert_eq!(glyph_text_ranges(&[9], 3, 7), vec![4..4]);
}

#[test]
fn variations_keep_their_axis_and_value() {
    let variation = shodo::style::FontVariation {
        tag: *b"wght",
        value: 650.0,
    };
    assert_eq!(
        font_variation(&variation),
        FontVariation {
            tag: Tag(*b"wght"),
            value: 650.0,
        }
    );
}

#[test]
fn ellipsis_text_is_one_ellipsis_or_one_period_per_glyph() {
    assert_eq!(
        ellipsis_text(1, false),
        ("\u{2026}", std::iter::once(0..3).collect())
    );
    assert_eq!(ellipsis_text(3, false), ("...", vec![0..1, 1..2, 2..3]));
    // A period of a fallback split across fonts is a run of its own.
    assert_eq!(
        ellipsis_text(1, true),
        (".", std::iter::once(0..1).collect())
    );
    assert_eq!(ellipsis_text(2, true), ("..", vec![0..1, 1..2]));
    // Extra glyphs share the last period.
    assert_eq!(
        ellipsis_text(4, false),
        ("...", vec![0..1, 1..2, 2..3, 2..3])
    );
}

#[test]
fn a_typographic_box_is_not_reported_as_generated_before_text() {
    let mut document = Document::new();
    let owner = document.append_element(Some(0), "div", None::<&str>);
    let letter = crate::generated_content::generated_node_id(owner, PseudoElem::FirstLetter);
    assert_eq!(run_source(&document, letter), None);
    for (pseudo, kind) in [
        (PseudoElem::Before, GeneratedKind::Before),
        (PseudoElem::After, GeneratedKind::After),
        (PseudoElem::Marker, GeneratedKind::Marker),
    ] {
        let id = crate::generated_content::generated_node_id(owner, pseudo);
        assert_eq!(
            run_source(&document, id),
            Some(RunSource::Generated(NodeId::new(owner as u64), kind))
        );
    }
}

/// A flex container of Ahem items, each given as its style and text, with
/// 7px of padding above them.
fn flex_items(items: &[&str]) -> (Document, CascadeResult, usize) {
    container_items(
        "display:flex;align-items:baseline;padding-top:7px;font:10px Ahem",
        items,
    )
}

/// A grid container of Ahem items with 20px lines, each given as its style,
/// with 7px of padding above them. An item styled with `empty` has no text.
fn grid_items(container: &str, items: &[&str]) -> (Document, CascadeResult, usize) {
    container_items(
        &format!("display:grid;padding-top:7px;font:10px/20px Ahem;{container}"),
        items,
    )
}

/// A container of the given style holding one `p` per item style, each
/// with an X unless its style mentions `empty`.
fn container_items(container: &str, items: &[&str]) -> (Document, CascadeResult, usize) {
    let mut document = Document::new();
    let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
    let container_node = document.append_element(Some(body), "div", Some(container));
    for style in items {
        let item = document.append_element(
            Some(container_node),
            "p",
            Some(&format!(
                "display:block;margin:0;{}",
                style.replace("empty", "")
            )),
        );
        if !style.contains("empty") {
            document.append_text(item, "X".to_string());
        }
    }
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    crate::layout_single_page(&mut document, &cascade, raikiri_traits::PageBox::A4).unwrap();
    (document, cascade, container_node)
}

/// A flex container's first line is the one its layout took the first
/// baseline from; the middle of that line decides its page, not the baseline.
#[test]
fn a_flex_first_line_keeps_the_center_of_its_item_line() {
    let (document, cascade, flex) = flex_items(&["line-height:50px"]);
    let line = first_line(&document, &cascade, flex).unwrap();
    // Ahem's ascent is 0.8em, and the 40px of leading is split evenly.
    assert_eq!(line.baseline, 7.0 + 20.0 + 8.0);
    assert_eq!(line.center, 7.0 + 25.0);
}

/// Items that share the baseline are searched in layout order, so the line
/// is the one of the item `order` places first.
#[test]
fn a_flex_first_line_follows_the_order_of_the_items() {
    let (document, cascade, flex) = flex_items(&[
        "line-height:50px",
        "order:-1;font-size:20px;line-height:20px",
    ]);
    let line = first_line(&document, &cascade, flex).unwrap();
    // The 20px item's baseline, 16px down, aligns with the other's at 28px.
    assert_eq!(line.baseline, 7.0 + 28.0);
    assert_eq!(line.center, 7.0 + 12.0 + 10.0);
}

/// A relative offset moves the item's box, not the line the flex layout
/// aligned, so the item still supplies the line's middle.
#[test]
fn a_flex_first_line_ignores_the_relative_offset_of_its_item() {
    let (document, cascade, flex) = flex_items(&["line-height:50px;position:relative;top:9px"]);
    let line = first_line(&document, &cascade, flex).unwrap();
    assert_eq!(line.baseline, 7.0 + 20.0 + 8.0);
    assert_eq!(line.center, 7.0 + 25.0);
}

/// A percentage offset resolves against the container's definite height,
/// as layout resolves it, so taking it back out leaves the line in place.
#[test]
fn a_first_line_ignores_a_percentage_relative_offset() {
    let (document, cascade, flex) = container_items(
        "display:flex;align-items:baseline;height:100px;padding-top:7px;font:10px Ahem",
        &["line-height:50px;position:relative;top:calc(10% - 1px)"],
    );
    let line = first_line(&document, &cascade, flex).unwrap();
    assert_eq!(line.baseline, 7.0 + 20.0 + 8.0);
    assert_eq!(line.center, 7.0 + 25.0);
    // Hand-computed: the 20px line of the X starts 7px down, with its
    // baseline 5px of half-leading plus 8px of ascent below that, whatever
    // the 50px offset that 50% of the 100px container gives the block.
    let (document, cascade, block) = container_items(
        "display:block;height:100px;padding-top:7px;font:10px/20px Ahem",
        &["position:relative;top:50%"],
    );
    let line = first_line(&document, &cascade, block).unwrap();
    assert_eq!(line.baseline, 7.0 + 5.0 + 8.0);
    assert_eq!(line.center, 7.0 + 10.0);
}

/// A percentage offset of a grid item resolves against its grid area, as
/// layout resolves it, whether or not the grid has a height of its own, so
/// taking it back out leaves the line in place.
#[test]
fn a_grid_first_line_ignores_a_percentage_relative_offset() {
    for container in [
        "height:100px;grid-template-rows:40px 60px",
        "grid-template-rows:40px 60px",
    ] {
        let (document, cascade, grid) =
            grid_items(container, &["position:relative;top:calc(50% + 1px)"]);
        let line = first_line(&document, &cascade, grid).unwrap();
        // Hand-computed: the 20px line of the X starts 7px down, with its
        // baseline 5px of half-leading plus 8px of ascent below that.
        assert_eq!(line.baseline, 7.0 + 5.0 + 8.0, "{container}");
        assert_eq!(line.center, 7.0 + 10.0, "{container}");
    }
}

/// Manual column placement leaves the block offset of a relative box to the
/// painter, which resolves a percentage against the multicol container.
#[test]
fn a_column_box_shift_resolves_a_percentage_relative_offset() {
    let (document, cascade, multicol) = container_items(
        "display:block;column-count:2;width:200px;height:60px;font:10px/20px Ahem",
        &["min-block-size:40px;break-inside:avoid;position:relative;left:10%;top:calc(10% + 2px)"],
    );
    let item = document.nodes[multicol].children[0];
    assert!(document.nodes[item].needs_relative_block_paint_offset());
    let shift = box_paint_shift(
        &document,
        &cascade,
        &RunContext::default(),
        item,
        &cascade.computed[item],
        false,
        false,
    )
    .unwrap();
    // Hand-computed: 10% of 60px plus 2px; the horizontal offset is
    // already part of the layout location.
    assert_eq!(shift.offset, (0.0, 8.0));
}

/// Two Ahem paragraphs, one X per 10px line: 25 lines, then 3 lines below.
fn tall_paragraphs() -> (Document, CascadeResult, [usize; 2]) {
    let mut document = Document::new();
    let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
    let mut roots = [0; 2];
    for (root, count) in roots.iter_mut().zip([25, 3]) {
        *root = document.append_element(
            Some(body),
            "div",
            Some("display:block;width:10px;font:10px/10px Ahem"),
        );
        document.append_text(*root, vec!["X"; count].join(" "));
    }
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    crate::layout_single_page(&mut document, &cascade, raikiri_traits::PageBox::A4).unwrap();
    (document, cascade, roots)
}

fn project_at(document: &mut Document, cascade: &CascadeResult, origins: &[f32]) {
    let slices: Vec<_> = origins
        .iter()
        .enumerate()
        .map(|(index, &content_origin_y)| crate::PageSlice {
            page_index: index as u32,
            content_origin_y,
            page_name: None,
        })
        .collect();
    document
        .project_pages(cascade, raikiri_traits::PageBox::A4, &slices, &[])
        .unwrap();
}

/// The distinct lines of a page's runs, as (root, line index) in run order.
fn page_lines(document: &Document, cascade: &CascadeResult, page: u32) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    for run in document.page_text_runs(cascade, page) {
        let line = (run.line.root.0 as usize, run.line.index);
        if lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    lines
}

#[test]
fn each_page_draws_only_the_lines_in_its_flow_slice() {
    let (mut document, cascade, [first, second]) = tall_paragraphs();
    project_at(&mut document, &cascade, &[0.0, 100.0, 200.0, 300.0]);
    let lines_of = |root, range: std::ops::Range<usize>| range.map(move |index| (root, index));
    assert_eq!(
        page_lines(&document, &cascade, 0),
        lines_of(first, 0..10).collect::<Vec<_>>()
    );
    assert_eq!(
        page_lines(&document, &cascade, 1),
        lines_of(first, 10..20).collect::<Vec<_>>()
    );
    assert_eq!(
        page_lines(&document, &cascade, 2),
        lines_of(first, 20..25)
            .chain(lines_of(second, 0..3))
            .collect::<Vec<_>>()
    );
    assert!(page_lines(&document, &cascade, 3).is_empty());
    // Each paragraph is listed only for the pages its lines reach.
    let by_page = &document.page_projection.text_roots_by_page;
    let roots = &document.page_projection.text_roots;
    let listed = |page: usize| -> Vec<usize> {
        by_page[page]
            .iter()
            .map(|&index| roots[index].node)
            .collect()
    };
    assert_eq!(listed(0), [first]);
    assert_eq!(listed(1), [first]);
    assert_eq!(listed(2), [first, second]);
    assert!(listed(3).is_empty());
}

#[test]
fn pages_without_ordered_flow_slices_are_each_checked() {
    let (mut document, cascade, [first, second]) = tall_paragraphs();
    // A repeated origin gives the first page a slice that runs past the
    // second's, so the pages cannot be searched in order.
    project_at(&mut document, &cascade, &[0.0, 0.0, 250.0]);
    let first_lines = (0..25).map(|index| (first, index));
    let second_lines = (0..3).map(|index| (second, index));
    assert_eq!(
        page_lines(&document, &cascade, 0),
        first_lines
            .clone()
            .chain(second_lines.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        page_lines(&document, &cascade, 1),
        first_lines.collect::<Vec<_>>()
    );
    assert_eq!(
        page_lines(&document, &cascade, 2),
        second_lines.collect::<Vec<_>>()
    );
}

/// `float` does not apply to a flex item, which still gives the line.
#[test]
fn a_flex_first_line_includes_a_floated_item() {
    let (document, cascade, flex) = flex_items(&["line-height:50px;float:left"]);
    let line = first_line(&document, &cascade, flex).unwrap();
    assert_eq!(line.baseline, 7.0 + 20.0 + 8.0);
    assert_eq!(line.center, 7.0 + 25.0);
}

/// A grid container takes its first line from the first item of its first
/// row, measured from that item's own line rather than its box.
#[test]
fn a_grid_first_line_is_the_line_of_its_first_row_item() {
    let (document, cascade, grid) = grid_items("", &["padding-top:20px", ""]);
    let line = first_line(&document, &cascade, grid).unwrap();
    // Ahem's ascent is 0.8em, and the 10px of leading is split evenly.
    assert_eq!(line.baseline, 7.0 + 20.0 + 5.0 + 8.0);
    assert_eq!(line.center, 7.0 + 20.0 + 10.0);
}

/// A first-row item that takes part in baseline alignment gives the line
/// before an earlier item that does not.
#[test]
fn a_grid_first_line_prefers_a_baseline_aligned_item() {
    let (document, cascade, grid) = grid_items(
        "grid-template-columns:50px 50px",
        &["padding-top:20px", "align-self:baseline"],
    );
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 5.0 + 8.0);
    assert_eq!(line.center, 7.0 + 10.0);
}

/// A percentage height in an intrinsically or flexibly sized row depends on
/// the row, so that item takes no part in baseline alignment and the next
/// baseline-aligned item gives the line, as in layout.
#[test]
fn a_grid_first_line_skips_an_item_with_a_cyclic_percentage_height() {
    for rows in [
        "",
        "grid-template-rows:auto",
        "grid-template-rows:1fr",
        "grid-template-rows:minmax(10px,max-content)",
        "grid-auto-rows:min-content",
        "grid-template-rows:repeat(2,fit-content(40px))",
    ] {
        let (document, cascade, grid) = grid_items(
            &format!("grid-template-columns:50px 50px;{rows}"),
            &[
                "align-self:baseline;height:50%;padding-top:20px",
                "align-self:baseline",
            ],
        );
        let line = first_line(&document, &cascade, grid).unwrap();
        assert_eq!(line.baseline, 7.0 + 5.0 + 8.0, "{rows}");
        assert_eq!(line.center, 7.0 + 10.0, "{rows}");
    }
}

/// In a row of fixed size the same item keeps its part in baseline
/// alignment; spanning into an intrinsic row takes it away again.
#[test]
fn a_grid_first_line_keeps_a_percentage_height_item_in_a_fixed_row() {
    for rows in [
        "grid-template-rows:100px",
        "grid-auto-rows:100px",
        "grid-template-rows:repeat(auto-fill,100px)",
        "grid-template-rows:50%",
    ] {
        let (document, cascade, grid) = grid_items(
            &format!("grid-template-columns:50px 50px;height:200px;{rows}"),
            &[
                "align-self:baseline;height:50%;padding-top:20px",
                "align-self:baseline",
            ],
        );
        let line = first_line(&document, &cascade, grid).unwrap();
        assert_eq!(line.baseline, 7.0 + 20.0 + 5.0 + 8.0, "{rows}");
    }
    let (document, cascade, grid) = grid_items(
        "grid-template-columns:50px 50px;grid-template-rows:100px",
        &[
            "align-self:baseline;height:50%;padding-top:20px;grid-row:1/span 2",
            "align-self:baseline",
        ],
    );
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 5.0 + 8.0);
}

/// Items are searched in order-modified grid order.
#[test]
fn a_grid_first_line_follows_the_order_of_the_items() {
    let (document, cascade, grid) = grid_items(
        "grid-template-columns:50px 50px",
        &["padding-top:20px", "order:-1;line-height:40px"],
    );
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 15.0 + 8.0);
    assert_eq!(line.center, 7.0 + 20.0);
}

/// An item with no line gives the bottom of its border box, and a relative
/// offset does not move it.
#[test]
fn a_grid_first_line_synthesizes_the_baseline_of_an_empty_item() {
    let (document, cascade, grid) =
        grid_items("", &["empty;height:30px;position:relative;top:9px", ""]);
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 30.0);
    assert_eq!(line.center, 7.0 + 30.0);
}

/// Items that only start in a later row do not give the line, even when
/// they come first in the source.
#[test]
fn a_grid_first_line_skips_items_placed_in_later_rows() {
    let (document, cascade, grid) = grid_items(
        "grid-template-columns:50px",
        &["grid-row:2;padding-top:20px", "grid-row:1;line-height:40px"],
    );
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 15.0 + 8.0);
    assert_eq!(line.center, 7.0 + 20.0);
}

/// Grid order runs along the first row by column, so an item placed in the
/// first column gives the line before one earlier in the source.
#[test]
fn a_grid_first_line_follows_the_columns_of_the_first_row() {
    let (document, cascade, grid) = grid_items(
        "grid-template-columns:50px 50px",
        &[
            "grid-row:1;grid-column:2;padding-top:20px",
            "grid-row:1;grid-column:1;line-height:40px",
        ],
    );
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 15.0 + 8.0);
    assert_eq!(line.center, 7.0 + 20.0);
}

/// The line of a scrolling item that lies below its box is clamped to the
/// bottom of the box.
#[test]
fn a_grid_first_line_clamps_the_baseline_of_a_scrolling_item() {
    let (document, cascade, grid) = grid_items("", &["overflow:auto;height:10px;padding-top:20px"]);
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 30.0);
    assert_eq!(line.center, 7.0 + 30.0);
}

/// Text directly in a grid is an anonymous item that gives its own line.
#[test]
fn a_grid_first_line_includes_text_directly_in_the_grid() {
    let mut document = Document::new();
    let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
    let grid = document.append_element(
        Some(body),
        "div",
        Some("display:grid;padding-top:7px;font:10px/20px Ahem"),
    );
    document.append_text(grid, "X".to_string());
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    crate::layout_single_page(&mut document, &cascade, raikiri_traits::PageBox::A4).unwrap();
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 5.0 + 8.0);
    assert_eq!(line.center, 7.0 + 10.0);
}

/// A layout-contained item exports no baseline, so the bottom of its border
/// box stands in for its line.
#[test]
fn a_grid_first_line_synthesizes_the_baseline_of_a_layout_contained_item() {
    let (document, cascade, grid) = grid_items("", &["contain:layout;height:30px"]);
    let line = first_line(&document, &cascade, grid).unwrap();
    assert_eq!(line.baseline, 7.0 + 30.0);
    assert_eq!(line.center, 7.0 + 30.0);
}

/// Items inside a `display: contents` child of the grid are grid items of
/// their own.
#[test]
fn a_grid_first_line_finds_items_inside_display_contents() {
    let (document, cascade, grid) = grid_items("", &["display:contents", ""]);
    let line = first_line(&document, &cascade, grid).unwrap();
    // The X inside the contents box is an anonymous item on the first row.
    assert_eq!(line.baseline, 7.0 + 5.0 + 8.0);
    assert_eq!(line.center, 7.0 + 10.0);
}

#[test]
fn ruby_annotations_project_above_their_base_without_its_decorations() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem;text-decoration:underline"),
    );
    let ruby = document.append_element(Some(body), "ruby", Some("display:ruby"));
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation =
        document.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:5px"));
    document.append_text(annotation, "xx");
    let underlined = document.append_element(
        Some(ruby),
        "rt",
        Some("display:ruby-text;font-size:5px;text-decoration:overline"),
    );
    document.append_text(underlined, "yy");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let base = runs.iter().find(|run| run.text == "aa").expect("base run");
    let annotation = runs
        .iter()
        .find(|run| run.text == "xx")
        .expect("annotation");
    assert!(annotation.origin.1 < base.origin.1);
    assert!(!base.decorations.is_empty());
    assert!(annotation.decorations.is_empty());
    // An annotation's own decorations are drawn.
    let own = runs
        .iter()
        .find(|run| run.text == "yy")
        .expect("second level");
    assert_eq!(own.decorations.len(), 1);
    // Annotations are read after their base.
    assert!(annotation.text_offset >= base.text_offset + base.text.len());
}

/// An annotation's decoration stays at the annotation's baseline across a
/// raised descendant.
#[test]
fn annotation_decorations_stay_on_the_annotation_baseline() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let ruby = document.append_element(Some(body), "ruby", Some("display:ruby"));
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aaaa");
    let annotation = document.append_element(
        Some(ruby),
        "rt",
        Some("display:ruby-text;font-size:5px;text-decoration:underline"),
    );
    document.append_text(annotation, "xx");
    let raised = document.append_element(Some(annotation), "span", Some("vertical-align:super"));
    document.append_text(raised, "yy");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let plain = runs.iter().find(|run| run.text == "xx").expect("plain");
    let raised = runs.iter().find(|run| run.text == "yy").expect("raised");
    assert!(raised.origin.1 < plain.origin.1);
    assert_eq!(plain.decorations.len(), 1);
    assert_eq!(raised.decorations.len(), 1);
    assert_eq!(raised.decorations[0].y, plain.decorations[0].y);
}

/// A ruby that layout blockifies (here, an absolutely positioned one) is
/// transformable, though its computed display stays `ruby`.
#[test]
fn blockified_rubies_take_their_transforms() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let ruby = document.append_element(
        Some(body),
        "ruby",
        Some("display:ruby;position:absolute;left:0;top:0;transform:translate(7px,0)"),
    );
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation =
        document.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:5px"));
    document.append_text(annotation, "xx");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let base = runs.iter().find(|run| run.text == "aa").expect("base");
    let transform = base.transform.expect("the ruby's transform");
    assert_eq!((transform.e, transform.f), (7.0, 0.0), "{transform:?}");
}

/// An inter-character annotation runs across a horizontal line; its
/// decorations, drawn along the line, are not drawn on it.
#[test]
fn inter_character_annotations_draw_no_decorations() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let ruby = document.append_element(
        Some(body),
        "ruby",
        Some("display:ruby;text-decoration:underline;ruby-position:inter-character"),
    );
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation = document.append_element(
        Some(ruby),
        "rt",
        Some("display:ruby-text;font-size:5px;text-decoration:underline"),
    );
    document.append_text(annotation, "xx");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let base = runs.iter().find(|run| run.text == "aa").expect("base");
    let annotation = runs
        .iter()
        .find(|run| run.text == "xx")
        .expect("annotation");
    assert_eq!(base.decorations.len(), 1);
    assert!(
        annotation.decorations.is_empty(),
        "{:?}",
        annotation.decorations
    );
}

/// A ruby nested in a decorated annotation passes the annotation's
/// decorations to its base, not to its own annotation.
#[test]
fn nested_ruby_bases_keep_their_annotation_decorations() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let outer = document.append_element(Some(body), "ruby", Some("display:ruby"));
    let base = document.append_element(Some(outer), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation = document.append_element(
        Some(outer),
        "rt",
        Some("display:ruby-text;font-size:5px;text-decoration:underline"),
    );
    let inner = document.append_element(Some(annotation), "ruby", Some("display:ruby"));
    let inner_base = document.append_element(Some(inner), "rb", Some("display:ruby-base"));
    document.append_text(inner_base, "bb");
    let inner_annotation =
        document.append_element(Some(inner), "rt", Some("display:ruby-text;font-size:5px"));
    document.append_text(inner_annotation, "yy");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let base = runs.iter().find(|run| run.text == "aa").expect("base run");
    let nested_base = runs
        .iter()
        .find(|run| run.text == "bb")
        .expect("nested base");
    let nested_annotation = runs
        .iter()
        .find(|run| run.text == "yy")
        .expect("nested annotation");
    assert!(base.decorations.is_empty());
    assert_eq!(nested_base.decorations.len(), 1);
    assert!(nested_annotation.decorations.is_empty());
}

/// A floated ruby is a `block ruby` container: its decorations reach its
/// base but not its annotations.
#[test]
fn floated_ruby_decorations_skip_its_annotations() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let ruby = document.append_element(
        Some(body),
        "ruby",
        Some("display:ruby;float:left;text-decoration:underline"),
    );
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation =
        document.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:5px"));
    document.append_text(annotation, "xx");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let base = runs.iter().find(|run| run.text == "aa").expect("base run");
    let annotation = runs
        .iter()
        .find(|run| run.text == "xx")
        .expect("annotation");
    assert!(annotation.origin.1 < base.origin.1);
    assert!(!base.decorations.is_empty());
    assert!(annotation.decorations.is_empty());
}

/// The painter moves an element by its `transform` exactly when layout
/// treats it as transformable (CSS Transforms 1 §1): a non-replaced inline
/// box is not, but a form control, a MathML root and an inline that layout
/// blockifies are.
#[test]
fn box_paint_shift_translates_the_boxes_layout_finds_transformable() {
    let mut document = Document::new();
    let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
    let paragraph = document.append_element(Some(body), "p", Some("display:block;margin:0"));
    let translated = "display:inline;transform:translateX(10px)";
    let span = document.append_element(Some(paragraph), "span", Some(translated));
    document.append_text(span, "X".to_string());
    let button = document.append_element(Some(paragraph), "button", Some(translated));
    let math = document.append_element(Some(paragraph), "math", Some(translated));
    let floated = document.append_element(
        Some(paragraph),
        "span",
        Some(&format!("{translated};float:left")),
    );
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    crate::layout_single_page(&mut document, &cascade, raikiri_traits::PageBox::A4).unwrap();
    let offset = |id: usize| {
        box_paint_shift(
            &document,
            &cascade,
            &RunContext::default(),
            id,
            &cascade.computed[id],
            false,
            false,
        )
        .unwrap()
        .offset
    };
    assert_eq!(offset(span), (0.0, 0.0));
    assert_eq!(offset(button), (10.0, 0.0));
    assert_eq!(offset(math), (10.0, 0.0));
    assert_eq!(offset(floated), (10.0, 0.0));
}

/// shodo sets an inter-character annotation beside horizontal text upright,
/// so its reported glyphs need no orientation: they stand one below the
/// other at their placed positions.
#[test]
fn inter_character_annotation_glyphs_are_reported_upright_one_below_the_other() {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/20px Ahem"),
    );
    let ruby = document.append_element(
        Some(body),
        "ruby",
        Some("display:ruby;ruby-position:inter-character"),
    );
    let base = document.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    document.append_text(base, "aa");
    let annotation = document.append_element(
        Some(ruby),
        "rt",
        Some("display:ruby-text;font-size:5px;text-orientation:sideways"),
    );
    document.append_text(annotation, "xx");
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let runs = document.page_text_runs(&cascade, 0);
    let annotation = runs
        .iter()
        .find(|run| run.text == "xx")
        .expect("annotation");
    // The annotation's line runs down beside the base, so its pen moves down.
    assert!(annotation.vertical);
    assert_eq!(annotation.glyph_transform, None);
    let mut pen = annotation.origin.1;
    let positions: Vec<(f32, f32)> = annotation
        .glyphs
        .iter()
        .map(|glyph| {
            let position = (annotation.origin.0 + glyph.x_offset, pen + glyph.y_offset);
            pen += glyph.advance;
            position
        })
        .collect();
    assert_eq!(positions.len(), 2, "{positions:?}");
    assert_eq!(positions[0].0, positions[1].0, "{positions:?}");
    assert_eq!(positions[1].1 - positions[0].1, 5.0, "{positions:?}");
    // The origin is on the annotation's own baseline, beside its glyphs.
    assert!(
        (annotation.origin.0 - positions[0].0).abs() <= 5.0,
        "{:?} {positions:?}",
        annotation.origin
    );
    assert!(document.omitted_text_run_roots(&cascade).is_empty());
}

#[test]
fn a_fixed_outside_marker_ignores_the_body_relative_translation() {
    use crate::layout::test_support::with_ahem;

    for body_offset in [0, 20] {
        let mut document = Document::new();
        with_ahem(&mut document);
        let html = document.append_element(Some(0), "html", Some("display:block"));
        let body = document.append_element(
            Some(html),
            "body",
            Some(format!(
                "display:block;margin:0;font:20px/1 Ahem;position:relative;top:{body_offset}px"
            )),
        );
        let fixed = document.append_element(
            Some(body), "li", Some("display:list-item;list-style:decimal outside;position:fixed;left:0;top:70px;padding-top:20px"),
        );
        document.append_text(fixed, "X");
        let cascade =
            raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
        let mut page = raikiri_traits::PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        let slices = crate::layout_pages(&mut document, &cascade, page).unwrap();
        document
            .project_pages(&cascade, page, &slices, &[])
            .unwrap();
        assert_eq!(
            document.list_marker_text_top(&cascade, fixed, (0.0, true), 70.0, 100.0),
            Some(Some(80.0))
        );
        assert!(
            document
                .page_text_runs(&cascade, 0)
                .iter()
                .any(|run| run.is_standalone_marker() && run.text.trim_end() == "1.")
        );
    }
}

#[test]
fn duplicate_page_indices_keep_the_lines_of_each_matching_fragment() {
    let (mut document, cascade, [first, _]) = tall_paragraphs();
    let slices = [
        crate::PageSlice {
            page_index: 7,
            content_origin_y: 0.0,
            page_name: None,
        },
        crate::PageSlice {
            page_index: 7,
            content_origin_y: 100.0,
            page_name: None,
        },
        crate::PageSlice {
            page_index: 8,
            content_origin_y: 200.0,
            page_name: None,
        },
    ];
    document
        .project_pages(&cascade, raikiri_traits::PageBox::A4, &slices, &[])
        .unwrap();
    assert_eq!(
        page_lines(&document, &cascade, 7),
        (0..20).map(|line| (first, line)).collect::<Vec<_>>()
    );
}

#[test]
fn indexed_line_candidates_match_the_fresh_page_ownership_predicate() {
    for origins in [
        &[0.0, 100.0, 200.0, 300.0][..],
        &[0.0, 0.0, 250.0][..],
        &[200.0, 0.0, 100.0][..],
    ] {
        let (mut document, cascade, _) = tall_paragraphs();
        project_at(&mut document, &cascade, origins);
        let projection = &document.page_projection;
        for (placement, root) in projection.text_roots.iter().enumerate() {
            let Some(fresh) =
                crate::PositionedLines::new(&document, &cascade, root.node, root.fragmentainer)
            else {
                continue;
            };
            let view = projection
                .text_index
                .view(&document, &cascade, root)
                .unwrap();
            for (position, page) in projection.pages.iter().enumerate() {
                let expected: Vec<_> = fresh
                    .all_lines()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, line)| {
                        let offset = fresh.line_offset(index)?;
                        let top = root.y + offset.1 + line.block_offset();
                        page.owns_line(root, top, top + line.block_size())
                            .then_some(index)
                    })
                    .collect();
                let actual: Vec<_> = projection
                    .text_index
                    .lines(position, placement)
                    .map_or_else(Vec::new, |lines| lines.indices(&view).collect());
                assert_eq!(
                    actual, expected,
                    "origins={origins:?}, page={position}, root={}",
                    root.node
                );
            }
        }
    }
}

fn flow_pages(ranges: &[(f32, f32)]) -> Vec<PageFragment> {
    ranges
        .iter()
        .enumerate()
        .map(|(index, &range)| {
            let mut page = PageFragment::new();
            page.page_index = index as u32;
            page.content_origin_y = range.0;
            page.flow_range = Some(range);
            page
        })
        .collect()
}

#[test]
fn a_marker_goes_to_the_page_holding_the_middle_of_its_line() {
    let pages = flow_pages(&[(0.0, 100.0), (100.0, 200.0), (200.0, 300.0)]);
    let flow = FlowPages::new(&pages);
    let first = Some((0, 0.0));
    assert_eq!(marker_page(Some(50.0), Some(&flow), first), Some((0, 0.0)));
    assert_eq!(
        marker_page(Some(150.0), Some(&flow), first),
        Some((1, 100.0))
    );
    // Pages before the item's first one never draw its marker.
    assert_eq!(
        marker_page(Some(50.0), Some(&flow), Some((2, 200.0))),
        Some((2, 200.0))
    );
}

#[test]
fn a_marker_keeps_the_first_page_without_a_line_or_a_flow_down_the_page() {
    let pages = flow_pages(&[(0.0, 100.0), (100.0, 200.0)]);
    let flow = FlowPages::new(&pages);
    let first = Some((0, 0.0));
    // No line to align with.
    assert_eq!(marker_page(None, Some(&flow), first), first);
    // A flow that runs across the page, which has no flow pages here.
    assert_eq!(marker_page(Some(150.0), None, first), first);
    // A line past the end of the last page.
    assert_eq!(marker_page(Some(500.0), Some(&flow), first), first);
    // An item with no page at all.
    assert_eq!(marker_page(Some(150.0), Some(&flow), None), None);
}

#[test]
fn cell_runs_preserve_text_and_decline_vertical_lines_without_appending() {
    let mut document = Document::new();
    document.set_font_collection(
        crate::build_wpt_font_collection(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/text-autospace"
        )))
        .unwrap(),
    );
    let shape = |writing_mode| {
        document
            .shape_standalone_text(
                "cell",
                &crate::StandaloneStyle {
                    writing_mode,
                    ..Default::default()
                },
                None,
                crate::StandaloneAlign::Start,
            )
            .unwrap()
    };
    let horizontal = shape(shodo::geometry::WritingMode::HorizontalTb);
    let vertical = shape(shodo::geometry::WritingMode::VerticalRl);
    assert!(vertical.project_cell_line(0, "cell").is_none());
    assert!(horizontal.project_cell_line(1, "cell").is_none());
    assert!(horizontal.project_cell_line(0, "sell").is_none());
    let cell = NodeId::new(1);
    let text = NodeId::new(2);
    let mut runs = Vec::new();
    assert!(horizontal.append_cell_runs((2.0, 3.0), CssColor::BLACK, cell, text, &mut runs));
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text, "cell");
    assert_eq!(runs[0].source, RunSource::Text(text));
    assert_eq!(runs[0].line.root, cell);
    assert!(!vertical.append_cell_runs((2.0, 3.0), CssColor::BLACK, cell, text, &mut runs));
    assert_eq!(runs.len(), 1);
}

#[test]
fn projected_cell_lines_match_general_runs_including_byte_ranges() {
    let mut document = Document::new();
    document.set_font_collection(
        crate::build_wpt_font_collection(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/text-autospace"
        )))
        .unwrap(),
    );
    let source = "cell\nabc\nXYZ";
    let shaped = document
        .shape_standalone_text(
            source,
            &Default::default(),
            Some(120.0),
            crate::StandaloneAlign::Center,
        )
        .unwrap();
    let mut runs = Vec::new();
    assert!(shaped.append_cell_runs(
        (0., 0.),
        CssColor::BLACK,
        NodeId::new(1),
        NodeId::new(2),
        &mut runs
    ));
    assert_eq!(runs.len(), 3);
    for (index, run) in runs.into_iter().enumerate() {
        let projected = shaped.project_cell_line(index, source).unwrap();
        assert_eq!(projected.font, run.font.id);
        assert_eq!(projected.font_size, run.font_size);
        assert_eq!(projected.baseline, run.origin.1);
        assert_eq!(
            projected.text_range,
            run.text_offset..run.text_offset + run.text.len()
        );
        assert!(projected.run_starts.is_empty());
        let mut expected = run.glyphs;
        for glyph in &mut expected {
            glyph.x_offset += run.origin.0;
        }
        assert_eq!(projected.glyphs, expected);
        assert_eq!(
            projected.advance,
            expected.iter().map(|g| g.advance).sum::<f32>()
        );
    }
}

#[test]
fn placed_text_preserves_cluster_ranges_and_glyph_order() {
    for clusters in [
        &[][..],
        &[4],
        &[2, 2, 4, 6, 6, 11],
        &[3, 4, 5, 5],
        &[8, 4, 4, 6, 2],
    ] {
        let glyphs: Vec<_> = clusters
            .iter()
            .enumerate()
            .map(|(i, &cluster)| LineGlyph {
                id: i as u32,
                x: i as f32,
                y: -2.0,
                advance: 1.5,
                cluster,
            })
            .collect();
        let expected: Vec<_> = glyph_text_ranges(clusters, 3, 9)
            .into_iter()
            .enumerate()
            .map(|(i, range)| (10.0 + i as f32, 3.0, i as u32, 1.5, range))
            .collect();
        assert_eq!(place_text(&glyphs, 3..9, (10.0, 5.0)), expected);
    }
}

#[test]
fn inline_min_tracks_the_fragment_not_the_glyph_origin() {
    for mode in ["horizontal-tb", "vertical-rl", "vertical-lr", "sideways-lr"] {
        let mut document = Document::new();
        let body = document.append_element(Some(0), "body", Some("display:block;margin:0"));
        let block = document.append_element(Some(body), "div", Some(&format!(
            "display:block;writing-mode:{mode};text-orientation:upright;height:100px;width:100px;font:10px/20px Ahem"
        )));
        document.append_text(block, "XX");
        let link = document.append_element(Some(block), "a", Some("color:red"));
        document.append_text(link, "YY");
        document.append_text(block, "ZZ");
        document.set_font_collection(
            crate::build_wpt_font_collection(std::path::Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/text-autospace"
            )))
            .unwrap(),
        );
        let cascade =
            raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
        crate::layout_single_page(&mut document, &cascade, raikiri_traits::PageBox::A4).unwrap();
        project_at(&mut document, &cascade, &[0.0]);
        let runs = document.page_text_runs(&cascade, 0);
        let link = runs.iter().find(|r| r.text == "YY").expect("link text");
        assert_eq!(link.vertical, mode != "horizontal-tb");
        let expected = if mode == "sideways-lr" { 60.0 } else { 20.0 };
        assert_eq!(link.inline_min(), expected, "{mode}: {link:?}");
        assert_eq!(link.advance, 20.0);
    }
}

fn placement(node: usize, fragmentainer: Option<usize>) -> ProjectedTextRoot {
    ProjectedTextRoot {
        node,
        fragmentainer,
        x: 0.0,
        y: 0.0,
        width: 10.0,
        lines_along_x: false,
        is_repeat: false,
        fragment_clip: None,
        overflow_chain: None,
        painted_shift: 0.0,
    }
}

#[test]
fn distinct_roots_keep_only_the_first_column() {
    let roots: Vec<_> = (0..1000)
        .map(|id| placement(id, (id % 2 == 0).then_some(id)))
        .collect();
    let seen = root_placements(&roots);
    assert_eq!(seen.len(), roots.len());
    for r in roots {
        assert!(matches!(seen[&r.node], Placements::Once(column) if column == r.fragmentainer));
    }
}

#[test]
fn repeated_roots_check_only_the_placed_column_ranges() {
    let fixture = crate::layout::ifc::test_support::block_fixture_with_ahem(
        "white-space:pre;line-height:10px",
        |doc, root| {
            doc.append_text(root, "a\nb\nc");
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    crate::layout_single_page(&mut doc, &cascade, raikiri_traits::PageBox::A4).unwrap();
    let overlaps = |doc: &Document, cols: &[Option<usize>]| {
        let roots: Vec<_> = cols.iter().map(|&c| placement(root, c)).collect();
        RunContext::new(doc, &roots, &[])
            .overlapping
            .contains(&root)
    };
    assert!(overlaps(&doc, &[Some(0), Some(1)]));
    doc.nodes[root].ifc.as_mut().unwrap().multicol_fragments = Some(
        [(0, 1, 3), (1, 0, 1), (2, 0, 2)]
            .into_iter()
            .map(
                |(fragmentainer, line_start, line_end)| crate::node::MulticolTextFragment {
                    fragmentainer,
                    line_start,
                    line_end,
                    x: 0.0,
                    y: 0.0,
                },
            )
            .collect(),
    );
    assert!(!overlaps(&doc, &[Some(0), Some(1)]));
    assert!(overlaps(&doc, &[Some(0), Some(2)]));
    assert!(overlaps(&doc, &[Some(0), Some(0)]));
    assert!(overlaps(&doc, &[Some(0), Some(1), Some(1)]));
    assert!(overlaps(&doc, &[None, Some(0)]));
}

#[test]
fn repeated_generated_roots_are_attributed_to_their_owner() {
    let mut doc = Document::new();
    let owner = doc.append_element(Some(0), "p", None::<&str>);
    let id = crate::generated_content::generated_node_id(owner, PseudoElem::Before);
    let roots = [placement(id, None), placement(id, None)];
    assert_eq!(
        RunContext::new(&doc, &roots, &[]).overlapping,
        HashSet::from([owner])
    );
}
