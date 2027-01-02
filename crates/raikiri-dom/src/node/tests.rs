use super::*;
use crate::layout::test_support::with_ahem;

thread_local! {
    static TYPOGRAPHIC_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn record_typographic_probe() {
    TYPOGRAPHIC_PROBES.with(|count| count.set(count.get() + 1));
}

#[test]
fn retained_typographic_lookup_has_linear_work_across_many_inline_owners() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    let mut fixture = sheet_fixture(
        "div::first-letter{color:red}",
        "width:10000px",
        |doc, root| {
            for _ in 0..128 {
                let span = doc.append_element(Some(root), "span", Some("display:inline"));
                doc.append_text(span, "“");
            }
            doc.append_text(root, "A");
            for _ in 0..32 {
                let span = doc.append_element(Some(root), "span", Some("display:inline"));
                doc.append_text(span, "Y");
            }
        },
    );
    fixture.doc.set_font_collection(ahem_fonts());
    crate::layout::layout_single_page(
        &mut fixture.doc,
        &fixture.cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let node = fixture.doc.get_node(fixture.root).unwrap();
    assert_eq!(node.ifc.as_ref().unwrap().letter_styles.len(), 129);
    let pieces = node.ifc_inline_boxes().unwrap();
    TYPOGRAPHIC_PROBES.with(|count| count.set(0));
    let mut retained = 0;
    for piece in &pieces {
        let result =
            node.ifc_typographic_fragment(piece.node, piece.source_container, piece.source_owner);
        if let Some((style, owner)) = result {
            retained += 1;
            assert_eq!(style.color.r, 255);
            assert_eq!(Some(owner), piece.source_owner);
        }
    }
    assert_eq!(retained, 129);
    let work = TYPOGRAPHIC_PROBES.with(std::cell::Cell::get);
    assert!(work > 0);
    assert!(
        work <= pieces.len() * 2,
        "{work} candidate probes for {} pieces",
        pieces.len()
    );
}

#[cfg(test)]
mod ifc_geometry_tests {
    use super::*;
    use crate::layout::layout_single_page;
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts, page_box_800x600};

    #[test]
    fn a_laid_out_ifc_root_exposes_its_writing_mode_and_physical_content_size() {
        let css = "box-sizing:border-box;width:100px;height:40px;writing-mode:vertical-rl;padding:5px 4px 3px 6px;border:1px solid";
        let (mut doc, cascade, root) = ahem_paragraph("aa", css);
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");

        assert_eq!(
            doc.nodes[root].ifc_writing_mode(),
            Some(shodo::geometry::WritingMode::VerticalRl)
        );
        assert_eq!(
            doc.nodes[root].ifc_physical_content_size(),
            Some(shodo::geometry::PhysicalSize {
                width: 88.0,
                height: 30.0,
            })
        );
        assert_eq!(doc.nodes[root].ifc_size(), Some((30.0, 10.0)));
    }

    #[test]
    fn vertical_inline_size_constrains_lines_like_height() {
        let layout = |size_css: &str| {
            let css = format!("writing-mode:vertical-rl;{size_css}");
            let fixture = crate::layout::ifc::test_support::block_fixture_with_font_collection(
                &format!("line-height:10px;{css}"),
                |doc, root| {
                    doc.append_text(root, "aaaa bbbb cccc");
                },
                ifc_ahem_fonts(),
            );
            let mut doc = fixture.doc;
            let cascade = fixture.cascade;
            let root = fixture.root;
            layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
            let lines = doc.nodes[root].ifc_lines().expect("lines").len();
            (
                lines,
                doc.nodes[root].ifc_physical_content_size(),
                crate::layout::test_support::absolute_rect(&doc, root),
            )
        };

        let logical = layout("inline-size:40px");
        assert_eq!(logical, layout("height:40px"));
        // A `ch` inline size is measured onto the same physical axis.
        assert_eq!(layout("inline-size:4ch"), logical);
        assert_eq!(logical.0, 3, "40px of inline extent fits one word per line");
        assert_eq!(
            logical.1.map(|size| size.height),
            Some(40.0),
            "inline-size is the physical height in vertical-rl"
        );
    }

    #[test]
    fn vertical_flex_container_maps_logical_sizes_onto_its_own_axes() {
        // A flex container lays out on the axes of its own writing mode, so
        // `block-size` is the physical width of a vertical flex container and
        // `inline-size` its physical height.
        let layout = |size_css: &str| {
            let css = format!("display:flex;writing-mode:vertical-lr;{size_css}");
            let (mut doc, cascade, root) = ahem_paragraph("", &css);
            doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
            layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
            crate::layout::test_support::absolute_rect(&doc, root)
        };

        let block = layout("block-size:100px");
        assert_eq!(block, layout("width:100px"));
        assert_eq!(block.2, 100.0);
        let inline = layout("inline-size:100px");
        assert_eq!(inline, layout("height:100px"));
        assert_eq!(inline.3, 100.0);
    }

    #[test]
    fn ifc_inline_boxes_are_reported_in_vertical_physical_coordinates() {
        let css = "box-sizing:border-box;width:100px;height:40px;writing-mode:vertical-rl";
        let (mut doc, _, root) = ahem_paragraph("", css);
        let inline = doc.append_element(
            Some(root),
            "span",
            Some("display:inline;padding-left:3px;padding-right:3px"),
        );
        doc.append_text(inline, "bb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");

        let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].node, inline);
        // The 10px content area fills the column (centered on the central
        // baseline), and the 3px paddings stick out on both sides of it.
        assert_eq!(
            (pieces[0].border_box.x, pieces[0].border_box.y),
            (87.0, 0.0)
        );
        assert_eq!(
            (pieces[0].border_box.width, pieces[0].border_box.height),
            (16.0, 20.0)
        );
    }
}

#[cfg(test)]
mod flags_tests {
    use super::*;

    #[test]
    fn node_flags_default_is_empty() {
        let f = NodeFlags::default();
        assert!(!f.contains(NodeFlags::IS_IN_DOCUMENT));
    }

    #[test]
    fn node_new_document_has_is_in_document_set_by_default() {
        // Node::new_document() creates the Document root, always in the flat tree.
        let n = Node::new_document();
        assert!(n.is_in_document());
    }

    #[test]
    fn node_new_element_has_is_in_document_set_by_default() {
        let n = Node::new_element(SmolStr::new("p"), None);
        assert!(n.is_in_document());
    }

    #[test]
    fn node_new_text_has_is_in_document_set_by_default() {
        let n = Node::new_text(SmolStr::new("hi"));
        assert!(n.is_in_document());
    }

    #[test]
    fn set_in_document_toggles_bit() {
        let mut n = Node::new_document();
        n.set_in_document(false);
        assert!(!n.is_in_document());
        n.set_in_document(true);
        assert!(n.is_in_document());
    }

    #[test]
    fn node_new_comment_kind_and_default_flag_state() {
        // A Comment constructor has kind = NodeKind::Comment,
        // with IS_IN_DOCUMENT=true by default (an optimistic initial value
        // cleared later by mark_in_document_flags, as with Element / Text).
        let n = Node::new_comment(SmolStr::new("hello"));
        assert_eq!(n.kind(), NodeKind::Comment);
        assert!(
            n.is_in_document(),
            "constructor default follows Element/Text pattern"
        );
        // tag_name returns None for a Comment (not an Element).
        assert_eq!(n.tag_name(), None);
    }

    #[test]
    fn node_new_processing_instruction_kind_and_default_flag_state() {
        let n = Node::new_processing_instruction(
            SmolStr::new("xml-stylesheet"),
            SmolStr::new("href='x.css'"),
        );
        assert_eq!(n.kind(), NodeKind::ProcessingInstruction);
        assert!(n.is_in_document());
        assert_eq!(n.tag_name(), None);
    }

    #[test]
    fn node_new_document_fragment_kind_and_default_flag_state() {
        let n = Node::new_document_fragment();
        assert_eq!(n.kind(), NodeKind::DocumentFragment);
        // The Fragment root starts detached when used, so it becomes false after
        // marking; the constructor itself defaults to true.
        assert!(n.is_in_document());
        assert_eq!(n.tag_name(), None);
    }

    #[test]
    fn node_flags_bit_values_match_blitz_raw() {
        // Regression check: blitz `NodeFlags` must match the raw bit values
        // defined in blitz-dom/src/node/node.rs:50-58:
        //   IS_TABLE_ROOT = 0b010, IS_IN_DOCUMENT = 0b100 (bit 0, blitz's
        //   IS_INLINE_ROOT, is unused here)
        //
        // This makes future blitz-compat conversion a trivial
        // `NodeFlags::from_bits(x)` cast. Add future bits at the same positions
        // as blitz.
        assert_eq!(NodeFlags::IS_TABLE_ROOT.bits(), 0b010);
        assert_eq!(NodeFlags::IS_IN_DOCUMENT.bits(), 0b100);
    }
}

#[cfg(test)]
mod is_non_rendered_html_element_tests {
    //! The `<template>` path tests
    //! trigger `is_in_document()` first, leaving little direct coverage
    //! of the predicate itself. Test the DOM predicate directly with a builder
    //! and namespace mutation, including its namespace branch.

    use super::*;

    fn html_element(tag: &str) -> Node {
        Node::new_element(SmolStr::new(tag), None)
    }

    fn set_ns(n: &mut Node, ns: &str) {
        if let NodeData::Element(e) = &mut n.data {
            e.namespace = Some(SmolStr::new(ns));
        }
    }

    /// Nine elements from d9y.5 plus four added for complete §15.3.1 coverage
    /// in s8w (datalist / noembed / noframes / rp). The tag list matches
    /// the arms of `Node::is_non_rendered_html_element` one to one.
    const SKIP_SET_TAGS: &[&str] = &[
        // d9y.5 original:
        "head", "title", "meta", "link", "base", "noscript", "script", "style", "template",
        // s8w additions (complete §15.3.1 coverage):
        "datalist", "noembed", "noframes", "rp",
    ];

    #[test]
    fn predicate_true_for_html_default_namespace_skip_set() {
        for tag in SKIP_SET_TAGS {
            let n = html_element(tag);
            assert!(
                n.is_non_rendered_html_element(),
                "{tag} in HTML default namespace (None) must be non-rendered"
            );
        }
    }

    #[test]
    fn predicate_true_for_explicit_xhtml_namespace_skip_set() {
        for tag in SKIP_SET_TAGS {
            let mut n = html_element(tag);
            set_ns(&mut n, "http://www.w3.org/1999/xhtml");
            assert!(
                n.is_non_rendered_html_element(),
                "{tag} with explicit xhtml namespace must be non-rendered"
            );
        }
    }

    #[test]
    fn predicate_false_for_svg_namespace_same_named_elements() {
        // SVG <title>, <style>, and <script> are rendered / effective in SVG.
        // The predicate must filter only the HTML namespace; paint will handle
        // SVG rendering in a separate future pipeline.
        for tag in ["title", "style", "script"] {
            let mut n = html_element(tag);
            set_ns(&mut n, "http://www.w3.org/2000/svg");
            assert!(
                !n.is_non_rendered_html_element(),
                "SVG {tag} must NOT be filtered — SVG rendering owns these"
            );
        }
    }

    #[test]
    fn predicate_false_for_mathml_namespace_same_named_elements() {
        for tag in ["style", "script"] {
            let mut n = html_element(tag);
            set_ns(&mut n, "http://www.w3.org/1998/Math/MathML");
            assert!(
                !n.is_non_rendered_html_element(),
                "MathML {tag} must NOT be filtered"
            );
        }
    }

    #[test]
    fn predicate_false_for_normal_html_elements() {
        for tag in [
            "p", "div", "span", "h1", "a", "body", "html", "img", "table",
        ] {
            let n = html_element(tag);
            assert!(
                !n.is_non_rendered_html_element(),
                "{tag} is rendered content — predicate must return false"
            );
        }
    }

    #[test]
    fn predicate_false_for_non_element_nodes() {
        // Text / Document nodes are not Elements, so return false.
        let text = Node::new_text(SmolStr::new("hi"));
        assert!(!text.is_non_rendered_html_element());
        let doc = Node::new_document();
        assert!(!doc.is_non_rendered_html_element());
    }
}

#[cfg(test)]
mod attribute_ns_tests {
    use super::*;

    const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

    fn element_with_namespaced_attr() -> Node {
        let mut node = Node::new_element(SmolStr::new("use"), None);
        if let NodeData::Element(element) = &mut node.data {
            element.attributes.push(Attr {
                namespace: Some(SmolStr::new(XLINK_NS)),
                prefix: Some(SmolStr::new("xlink")),
                local: SmolStr::new("href"),
                value: SmolStr::new("#shape"),
            });
            element.attributes.push(Attr {
                namespace: None,
                prefix: None,
                local: SmolStr::new("href"),
                value: SmolStr::new("#plain"),
            });
        }
        node
    }

    #[test]
    fn attribute_ns_finds_namespaced_value_and_ignores_prefix() {
        let node = element_with_namespaced_attr();
        assert_eq!(node.attribute_ns(XLINK_NS, "href"), Some("#shape"));
        assert_eq!(node.attribute("href"), Some("#plain"));
    }

    #[test]
    fn attribute_ns_is_exact_and_returns_none_for_mismatch() {
        let node = element_with_namespaced_attr();
        assert_eq!(node.attribute_ns(XLINK_NS, "HREF"), None);
        assert_eq!(
            node.attribute_ns("http://www.w3.org/2000/svg", "href"),
            None
        );
        assert_eq!(node.attribute_ns(XLINK_NS, "title"), None);
    }

    #[test]
    fn attribute_ns_returns_none_for_non_elements() {
        let text = Node::new_text(SmolStr::new("hi"));
        assert_eq!(text.attribute_ns(XLINK_NS, "href"), None);
        let doc = Node::new_document();
        assert_eq!(doc.attribute_ns(XLINK_NS, "href"), None);
    }

    #[test]
    fn attribute_position_skips_namespaced_attributes() {
        let node = element_with_namespaced_attr();
        assert_eq!(node.attribute_position("href"), Some(1));
        assert_eq!(node.attribute_position("title"), None);
        let text = Node::new_text(SmolStr::new("hi"));
        assert_eq!(text.attribute_position("href"), None);
    }
}

#[test]
fn an_ifc_root_exposes_no_layout_children() {
    use crate::Document;
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", None::<&str>);
    let root = doc.append_element(Some(html), "div", None::<&str>);
    doc.append_text(root, "aa");
    assert_eq!(doc.nodes[root].layout_children().len(), 1);
    doc.nodes[root].flags.insert(NodeFlags::IS_IFC_ROOT);
    assert!(doc.nodes[root].layout_children().is_empty());
    // The DOM children are untouched: only the taffy view changes.
    assert_eq!(doc.nodes[root].children.len(), 1);
}

#[test]
fn a_laid_out_ifc_root_exposes_its_lines() {
    use crate::layout::layout_single_page;
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts, page_box_800x600};
    let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:50px");
    // Before a layout the block holds no lines.
    assert!(doc.nodes[root].ifc_lines().is_none());
    // After it: three 10px lines.
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    assert!(doc.nodes[root].is_ifc_root());
    assert_eq!(doc.nodes[root].ifc_lines().map(<[_]>::len), Some(3));
}

#[test]
fn a_box_known_only_by_its_display_gets_the_matching_formatting_context() {
    for (display, expected) in [
        (Display::None, FormattingContext::None),
        (Display::Flex, FormattingContext::Flex),
        (Display::Grid, FormattingContext::Grid),
        (Display::Block, FormattingContext::Block),
        (Display::FlowRoot, FormattingContext::Block),
    ] {
        assert_eq!(FormattingContext::from_layout_display(display), expected);
    }
}

#[test]
fn canvas_bitmap_errors_have_descriptive_messages() {
    let cases = [
        (
            CanvasBitmapError::DimensionsTooLarge,
            "canvas bitmap dimensions exceed the per-canvas limit",
        ),
        (
            CanvasBitmapError::AllocationFailed,
            "canvas bitmap allocation failed",
        ),
        (
            CanvasBitmapError::DocumentLimitExceeded,
            "canvas bitmap exceeds the document memory limit",
        ),
        (
            CanvasBitmapError::InvalidRgbaLength,
            "canvas bitmap has an invalid RGBA buffer length",
        ),
        (
            CanvasBitmapError::SizeMismatch,
            "canvas bitmap dimensions do not match the canvas element",
        ),
        (CanvasBitmapError::NotCanvas, "node is not a canvas element"),
    ];

    for (error, expected) in cases {
        assert_eq!(error.to_string(), expected);
    }
}

#[cfg(test)]
mod min_content_tests {
    use super::*;
    use crate::layout::layout_single_page;
    use crate::layout::test_support::{absolute_rect, ifc_ahem_fonts, page_box_800x600};

    /// A border box as `(x, y, width, height)`.
    type Rect = (f32, f32, f32, f32);

    /// The border box of `wrapper` and of its float ancestor, for a
    /// `width:min-content` wrapper around a block of Ahem text.
    fn min_content_rects(float: bool) -> (Rect, Rect) {
        let mut doc = crate::Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        let outer = doc.append_element(
            Some(body),
            "div",
            Some(if float {
                "display:block;float:left;font-family:Ahem;font-size:10px;line-height:10px"
            } else {
                "display:block;font-family:Ahem;font-size:10px;line-height:10px"
            }),
        );
        let wrapper =
            doc.append_element(Some(outer), "div", Some("display:block;width:min-content"));
        let inner = doc.append_element(Some(wrapper), "div", Some("display:block"));
        let text = doc.append_element(Some(inner), "div", Some("display:block"));
        doc.append_text(text, "aaaa bbbb cccc");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
        (absolute_rect(&doc, wrapper), absolute_rect(&doc, outer))
    }

    #[test]
    fn a_min_content_wrapper_is_as_wide_as_its_longest_word() {
        let (wrapper, _) = min_content_rects(false);
        assert_eq!(wrapper.2, 40.0);
    }

    #[test]
    fn a_float_around_a_min_content_wrapper_shrinks_to_it() {
        let (wrapper, float) = min_content_rects(true);
        assert_eq!(wrapper.2, 40.0);
        assert_eq!(float.2, 40.0);
    }
}

#[test]
fn a_new_node_reads_the_initial_box_state_without_holding_one() {
    for node in [
        Node::new_document(),
        Node::new_element("div".into(), None),
        Node::new_text("text".into()),
        Node::new_comment("note".into()),
    ] {
        assert!(!node.has_box_state());
        assert_eq!(node.paragraph_orphans, 2);
        assert_eq!(node.paragraph_widows, 2);
        assert!(node.multicol_auto_width);
        assert_eq!(node.used_writing_mode, WritingMode::HorizontalTb);
        assert_eq!(node.layout, BoxLayout::with_order(0));
        assert!(node.ifc.is_none());
        assert!(!node.is_multicol_container());
        // Reading allocates nothing.
        assert!(!node.has_box_state());
    }
}

#[test]
fn the_first_write_gives_a_node_its_own_box_state() {
    let mut node = Node::new_element("div".into(), None);
    let mut other = Node::new_element("div".into(), None);
    node.order = 3;
    assert!(node.has_box_state());
    assert_eq!(node.order, 3);
    // The rest of the state starts from the initial values.
    assert_eq!(node.paragraph_orphans, 2);
    // Another node still reads the shared initial values.
    assert_eq!(other.order, 0);
    assert!(!other.has_box_state());
    assert!(other.written_state().is_none());
    assert!(!other.has_box_state());
    node.written_state().expect("written").order = 5;
    assert_eq!(node.order, 5);
}

#[test]
fn a_copy_of_a_node_keeps_its_own_box_state() {
    let mut node = Node::new_element("div".into(), None);
    node.order = 3;
    let mut copy = node.clone();
    copy.order = 4;
    assert_eq!(node.order, 3);
    assert_eq!(copy.order, 4);
    assert!(!Node::new_text("text".into()).clone().has_box_state());
}

#[test]
#[cfg(target_pointer_width = "64")]
fn a_node_without_box_state_stays_small() {
    // The tree fields, the node's kind, the laid-out box, which pagination
    // moves for text as well, and a pointer to optional content limits, which cannot be
    // shared between threads as the initial state is; the other layout-side
    // fields are behind one pointer.
    assert_eq!(std::mem::size_of::<Node>(), 240);
    assert!(std::mem::size_of::<BoxState>() <= 848);
}

#[test]
fn laying_a_table_out_gives_its_text_no_box_state() {
    use crate::layout::test_support::page_box_800x600;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;font:10px Ahem"));
    let table = doc.append_element(Some(body), "table", Some("display:table"));
    let mut texts = Vec::new();
    for _ in 0..80 {
        let row = doc.append_element(Some(table), "tr", Some("display:table-row"));
        // Whitespace between rows, as markup has it.
        texts.push(doc.append_text(table, "\n"));
        for text in ["a", "bb cc"] {
            let cell = doc.append_element(Some(row), "td", Some("display:table-cell"));
            texts.push(doc.append_text(cell, text));
        }
    }
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).unwrap();
    with_ahem(&mut doc);
    let pages = crate::layout::layout_pages(&mut doc, &cascade, page_box_800x600()).unwrap();
    // The rows fill more than one page, so pagination has moved text.
    assert!(pages.len() > 1, "{}", pages.len());
    assert!(doc.nodes[table].has_box_state());
    let with_state = texts
        .iter()
        .filter(|&&text| doc.nodes[text].has_box_state())
        .count();
    assert_eq!(with_state, 0, "of {}", texts.len());
}

#[test]
fn a_node_counts_the_bytes_of_its_data() {
    let mut element = Node::new_element("th".into(), Some("color:red".into()));
    if let NodeData::Element(data) = &mut element.data {
        data.attributes.push(Attr {
            namespace: None,
            prefix: None,
            local: "class".into(),
            value: "head".into(),
        });
    }
    assert_eq!(
        element.data_byte_len(),
        "color:red".len() + "class".len() + 4
    );
    assert_eq!(Node::new_text("abc".into()).data_byte_len(), 3);
    assert_eq!(Node::new_comment("note".into()).data_byte_len(), 4);
    assert_eq!(
        Node::new_processing_instruction("xml".into(), "x=1".into()).data_byte_len(),
        6
    );
    assert_eq!(Node::new_document().data_byte_len(), 0);
}

#[test]
fn a_box_that_is_not_shown_keeps_no_box_state_through_layout() {
    use crate::layout::layout_single_page;
    use crate::layout::test_support::page_box_800x600;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let shown = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    let hidden = doc.append_element(Some(body), "div", Some("display:none;width:10px"));
    let inside = doc.append_element(Some(hidden), "div", Some("display:block"));
    doc.append_text(inside, "text");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    for _ in 0..2 {
        layout_single_page(&mut doc, &cascade, page_box_800x600()).expect("layout");
        assert!(doc.nodes[shown].has_box_state());
        assert!(!doc.nodes[hidden].has_box_state());
        assert!(!doc.nodes[inside].has_box_state());
        assert_eq!(doc.nodes[hidden].display(), DisplayValue::None);
    }
}

#[test]
fn ordinary_elements_keep_specialized_fields_out_of_line() {
    let mut p = Node::new_element("p".into(), Some("color:red".into()));
    let data = p.data.as_element_mut().unwrap();
    assert_eq!(data.attribute("style"), Some("color:red"));
    assert!(data.namespace.is_none());
    assert!(data.template_contents.is_none());
    assert!(data.image_intrinsic_size.is_none());
    assert!(data.extra.is_none());
    let mut copy = data.clone();
    copy.animation_style = Some("color:blue".into());
    assert!(data.extra.is_none());
    assert_eq!(copy.animation_style.as_deref(), Some("color:blue"));
    let common = 2 * size_of::<SmolStr>() + size_of::<Vec<Attr>>() + size_of::<usize>();
    assert!(
        size_of::<ElementData>() <= common,
        "{}",
        size_of::<ElementData>()
    );
}

#[test]
fn element_copies_preserve_namespaces_and_keep_ordinary_nodes_small() {
    use crate::Document;
    fn element(doc: &Document, index: usize) -> &ElementData {
        let NodeData::Element(element) = &doc.get_node(index).unwrap().data else {
            panic!("expected element")
        };
        element
    }

    let mut doc = Document::new();
    let p = doc.append_element(Some(0), "p", None::<&str>);
    let svg = doc.append_element(Some(p), "svg", None::<&str>);
    let ns = "http://www.w3.org/2000/svg";
    doc.set_element_namespace_info(svg, Some(ns.into()), Some("s".into()));
    let check_copy = |copy: &Document| {
        assert!(element(copy, p).extra.is_none());
        assert_eq!(element(copy, svg).namespace.as_deref(), Some(ns));
        assert_eq!(copy.element_prefix(svg), Some("s"));
    };
    check_copy(&doc.extract_nodes(&[0, p, svg]));
    #[cfg(feature = "logical-snapshot")]
    check_copy(&Document::from_logical_snapshot(doc.logical_snapshot(), 3).unwrap());
    let plain_copy = doc.clone_node(p, false).unwrap();
    let svg_copy = doc.clone_node(svg, false).unwrap();
    assert!(element(&doc, plain_copy).extra.is_none());
    assert_eq!(doc.element_prefix(svg_copy), Some("s"));
    doc.set_element_namespace_info(svg_copy, None, None);
    assert!(element(&doc, svg_copy).namespace.is_none());
    assert_eq!(doc.element_prefix(svg), Some("s"));
}

#[test]
fn child_projection_follows_order_and_grid_invalidation_independently() {
    let mut state = BoxState::initial();
    assert!(state.ordered_children().is_empty());
    state.invalidate_grid_rows();
    assert!(state.child_projection.is_none());

    let view = state.child_projection_mut();
    view.order_modified_children = Box::new([2, 1]);
    view.grid_column_count = 2;
    view.grid_item_row_starts = Box::new([(2, 1)]);
    view.grid_item_column_starts = Box::new([(2, 2)]);
    view.grid_items_without_baseline = Box::new([2]);
    view.grid_item_areas = Box::new([(
        2,
        Size {
            width: 2.,
            height: 3.,
        },
    )]);
    let mut copy = state.clone();
    state.invalidate_grid_rows();
    let view = state.child_projection();
    assert_eq!(view.grid_column_count, 0);
    assert!(view.grid_item_row_starts.is_empty());
    assert_eq!(state.ordered_children(), &[2, 1]);
    assert_eq!(&*view.grid_item_column_starts, &[(2, 2)]);
    assert_eq!(&*view.grid_items_without_baseline, &[2]);
    assert_eq!(view.grid_item_areas[0].1.height, 3.);
    assert_eq!(copy.child_projection().grid_column_count, 2);

    *copy.child_projection_mut() = ChildProjection::default();
    copy.invalidate_grid_rows();
    assert!(copy.child_projection.is_none());
}

#[test]
fn content_limits_are_sparse_and_independent_across_clones() {
    use raikiri_layout_style::values::Dimension;
    let mut node = Node::new_element("div".into(), None);
    assert!(node.content_limits.is_none());
    let mut limits = ContentLimits::NONE;
    limits.min.width = Dimension::min_content();
    node.set_content_limits(limits);
    let copy = node.clone();
    let original = node.content_limits.as_deref().map(std::ptr::from_ref);
    limits.max.height = Dimension::fit_content_px(18.0);
    node.set_content_limits(limits);
    assert_eq!(node.content_limits(), limits);
    assert_eq!(
        original,
        node.content_limits.as_deref().map(std::ptr::from_ref)
    );
    node.set_content_limits(ContentLimits::NONE);
    assert!(node.content_limits.is_none());
    assert_eq!(node.content_limits(), ContentLimits::NONE);
    assert_eq!(copy.content_limits().min.width, Dimension::min_content());
    assert!(copy.content_limits().max.height.is_auto());
    assert!(!copy.has_box_state());
}
