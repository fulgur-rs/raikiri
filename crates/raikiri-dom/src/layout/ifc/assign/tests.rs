use super::*;
use crate::IfcBuildMode;
use crate::layout::ifc::font::{BundledFace, bundled_collection};
use crate::layout::ifc::test_support::{AHEM, Fixture, ahem_fonts, block_fixture, span};
use shodo::limits::Limits;

/// A paragraph builder for table-driven cases.
type Build = fn(&mut crate::Document, usize);

#[test]
fn a_counters_marker_of_a_counter_that_does_not_exist_reads_zero_and_qualifies_the_parent() {
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        "div::marker {content:counters(absent, '.')}",
        "display:list-item;list-style:inside disc",
        |doc, root| {
            let child = doc.append_element(Some(root), "p", Some("display:block"));
            doc.append_text(child, "body");
        },
    );
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    assert_eq!(
        fixture.doc.nodes[fixture.root]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph
            .text(),
        "\u{2066}0\u{2069}\u{2029}"
    );
}

#[test]
fn vertical_block_children_with_inside_counter_text_qualify_the_parent() {
    let mut child = 0;
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        "body {counter-reset:section 7} span::marker {content:counters(section, '.')}",
        "writing-mode:vertical-rl",
        |doc, root| {
            child = doc.append_element(
                Some(root),
                "span",
                Some("display:list-item;list-style:inside none"),
            );
        },
    );
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    assert!(is_root(&fixture, child));
    assert_eq!(
        fixture.doc.nodes[child]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph
            .text(),
        "\u{2066}7\u{2069}"
    );
}

#[test]
fn ancestor_counters_qualify_empty_and_block_only_inside_markers() {
    for block_child in [false, true] {
        let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
            "body {counter-reset:section 7} div::marker {content:counters(section, '.')}",
            "display:list-item;list-style:inside none",
            |doc, root| {
                if block_child {
                    let child = doc.append_element(Some(root), "p", Some("display:block"));
                    doc.append_text(child, "body");
                }
            },
        );
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root));
        let paragraph = &fixture.doc.nodes[fixture.root]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph;
        assert_eq!(
            paragraph.text(),
            if block_child {
                "\u{2066}7\u{2069}\u{2029}"
            } else {
                "\u{2066}7\u{2069}"
            }
        );
    }
}

#[test]
fn suppressed_inside_markers_leave_block_children_on_the_block_path() {
    for (sheet, css) in [
        ("", "display:list-item;list-style:inside none"),
        ("", "display:list-item;list-style:inside ''"),
        (
            "div::marker {content:''}",
            "display:list-item;list-style:inside disc",
        ),
        (
            "div::marker {content:none}",
            "display:list-item;list-style:inside disc",
        ),
        (
            "div::marker {display:none;content:none}",
            "display:list-item;list-style:inside disc",
        ),
        (
            "",
            "display:list-item;list-style:inside none url(https://images.test/missing.png)",
        ),
    ] {
        let mut fixture =
            crate::layout::ifc::test_support::sheet_fixture(sheet, css, |doc, root| {
                let child =
                    doc.append_element(Some(root), "p", Some("display:block;margin-top:20px"));
                doc.append_text(child, "body");
            });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(!is_root(&fixture, fixture.root), "{sheet} / {css}");
    }
}

fn enable(fixture: &mut crate::layout::ifc::test_support::Fixture) {
    fixture
        .doc
        .set_font_collection_with_limits(ahem_fonts(), Limits::default());
}

fn assign(fixture: &mut crate::layout::ifc::test_support::Fixture) {
    assign_ifc_roots(&mut fixture.doc, &fixture.cascade).expect("assign");
}

fn is_root(fixture: &crate::layout::ifc::test_support::Fixture, id: usize) -> bool {
    fixture.doc.nodes[id].flags.contains(NodeFlags::IS_IFC_ROOT)
}

#[test]
fn many_atomic_boxes_keep_candidate_and_root_membership_work_linear() {
    const ATOMIC_COUNT: usize = 64;
    let mut atomics = Vec::with_capacity(ATOMIC_COUNT);
    let mut fixture = block_fixture("", |doc, root| {
        for _ in 0..ATOMIC_COUNT {
            atomics.push(span(
                doc,
                root,
                "display:inline-block;width:1px;height:10px",
            ));
        }
    });
    enable(&mut fixture);
    crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.with(|steps| steps.set(0));
    crate::layout::test_support::IFC_ROOT_BOX_MEMBERSHIP_STEPS.with(|steps| steps.set(0));

    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
    for atomic in atomics {
        assert!(
            !fixture.doc.nodes[atomic]
                .flags
                .contains(NodeFlags::IN_IFC_SUBTREE)
        );
    }
    let candidate_steps =
        crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.with(std::cell::Cell::get);
    let root_steps =
        crate::layout::test_support::IFC_ROOT_BOX_MEMBERSHIP_STEPS.with(std::cell::Cell::get);
    assert!(
        candidate_steps <= ATOMIC_COUNT * 4 && root_steps <= ATOMIC_COUNT * 4,
        "candidate membership did {candidate_steps} steps and root membership did {root_steps} steps for {ATOMIC_COUNT} atomics"
    );
}

#[test]
fn a_plain_paragraph_becomes_a_root_and_marks_its_subtree() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    assert!(fixture.doc.nodes[fixture.root].ifc.is_some());
    for &child in &fixture.doc.nodes[fixture.root].children.clone() {
        assert!(
            fixture.doc.nodes[child]
                .flags
                .contains(NodeFlags::IN_IFC_SUBTREE)
        );
    }
}

#[test]
fn without_fonts_no_root_is_assigned() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    assign(&mut fixture);
    assert!(!is_root(&fixture, fixture.root));
}

#[test]
fn a_box_without_inline_content_is_not_a_root() {
    let cases: [(&str, Build); 2] = [
        ("whitespace only", |doc, root| {
            doc.append_text(root, "   ");
        }),
        ("empty", |_, _| {}),
    ];
    for (name, build) in cases {
        let mut fixture = block_fixture("", build);
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(!is_root(&fixture, fixture.root), "{name}");
        assert!(fixture.doc.nodes[fixture.root].ifc.is_none(), "{name}");
    }
}

#[test]
fn empty_ruby_items_with_forced_breaks_in_multicol_are_an_inline_formatting_root() {
    let mut detached_child = 0;
    let mut fixture = block_fixture("columns:4;column-fill:auto;height:175px", |doc, root| {
        let mut first_ruby = None;
        doc.append_text(root, " ");
        for _ in 0..4 {
            let ruby = doc.append_element(Some(root), "ruby", Some("display:inline"));
            first_ruby.get_or_insert(ruby);
            doc.append_element(
                Some(ruby),
                "div",
                Some("display:inline-block;width:25px;height:75px"),
            );
            let rt = doc.append_element(Some(ruby), "rt", Some("display:inline"));
            doc.append_element(
                Some(rt),
                "div",
                Some("display:inline-block;width:25px;height:25px"),
            );
            doc.append_element(Some(root), "br", Some("display:inline"));
        }
        let hidden = doc.append_element(first_ruby, "span", Some("display:none"));
        doc.append_text(hidden, "hidden text");
        detached_child = doc.append_element(Some(root), "span", Some("display:inline"));
        doc.append_comment(Some(root), "layout-neutral comment");
    });
    fixture.doc.nodes[detached_child]
        .flags
        .remove(NodeFlags::IS_IN_DOCUMENT);
    enable(&mut fixture);
    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn ruby_multicol_with_text_remains_an_inline_formatting_root() {
    let mut fixture = block_fixture("columns:4;column-fill:auto;height:175px", |doc, root| {
        let ruby = doc.append_element(Some(root), "ruby", Some("display:inline"));
        doc.append_text(ruby, "base");
        doc.append_element(Some(root), "br", Some("display:inline"));
    });
    enable(&mut fixture);
    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn direct_text_in_ruby_multicol_remains_an_inline_formatting_root() {
    let mut fixture = block_fixture("columns:4;column-fill:auto;height:175px", |doc, root| {
        doc.append_text(root, "direct text");
        let ruby = doc.append_element(Some(root), "ruby", Some("display:inline"));
        doc.append_element(
            Some(ruby),
            "div",
            Some("display:inline-block;width:25px;height:75px"),
        );
        doc.append_element(Some(root), "br", Some("display:inline"));
    });
    enable(&mut fixture);
    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn ruby_multicol_without_forced_breaks_remains_an_inline_formatting_root() {
    let mut fixture = block_fixture("columns:4;column-fill:auto;height:175px", |doc, root| {
        let ruby = doc.append_element(Some(root), "ruby", Some("display:inline"));
        doc.append_element(
            Some(ruby),
            "div",
            Some("display:inline-block;width:25px;height:75px"),
        );
    });
    enable(&mut fixture);
    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn empty_ruby_in_a_single_column_multicol_is_an_inline_formatting_root() {
    let mut fixture = block_fixture("columns:1;column-fill:auto;height:60px", |doc, root| {
        let ruby = doc.append_element(Some(root), "ruby", Some("display:inline"));
        doc.append_element(
            Some(ruby),
            "div",
            Some("display:inline-block;width:100px;height:50px"),
        );
        let rt = doc.append_element(Some(ruby), "rt", Some("display:inline"));
        doc.append_element(
            Some(rt),
            "div",
            Some("display:inline-block;width:100px;height:50px"),
        );
    });
    enable(&mut fixture);
    assign(&mut fixture);

    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn reassignment_clears_stale_marks() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    // The switch stays on but the root no longer generates a box.
    fixture
        .doc
        .set_element_inline_style(fixture.root, Some("display:none".into()));
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    crate::layout::apply_computed_to_style(&mut fixture.doc, &fixture.cascade).expect("bridge");
    assert!(!is_root(&fixture, fixture.root));
    let text = fixture.doc.nodes[fixture.root].children[0];
    assert!(
        !fixture.doc.nodes[text]
            .flags
            .contains(NodeFlags::IN_IFC_SUBTREE)
    );
}

#[test]
fn a_root_beside_inline_text_is_still_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    // Put loose text next to the block under `body`: `body` becomes a
    // paragraph with the block as a box, and the block stays the root of its
    // own text.
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture.doc.append_text(body, "loose");
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    assert!(is_root(&fixture, body));
}

#[test]
fn a_root_inside_a_multicol_container_is_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture
        .doc
        .set_element_inline_style(body, Some("display:block;column-count:2".into()));
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_multicol_root_is_a_root() {
    let mut fixture = block_fixture("column-count:2", |doc, root| {
        doc.append_text(root, "aa bb cc dd");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    // The ifc dispatch runs before the multicol dispatch for a root and
    // splits its lines in columns.
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_vertical_root_is_a_root_laid_out_horizontally() {
    // Vertical writing is laid out as horizontal text; the paragraph is the
    // engine's.
    let mut fixture = block_fixture("writing-mode:vertical-rl", |doc, root| {
        doc.append_text(root, "aa bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_vertical_block_only_container_is_an_ifc_root() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let mut fixture = block_fixture(&format!("writing-mode:{mode}"), |doc, root| {
            for text in ["aa", "bb", "cc"] {
                let child = doc.append_element(Some(root), "div", Some("display:block"));
                doc.append_text(child, text);
            }
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{mode}");
        assert!(fixture.doc.nodes[fixture.root].ifc.is_some(), "{mode}");
    }
}

#[test]
fn empty_vertical_block_children_do_not_make_an_ifc_root() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let mut fixture = block_fixture(&format!("writing-mode:{mode}"), |doc, root| {
            for _ in 0..2 {
                doc.append_element(Some(root), "div", Some("display:block"));
            }
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(!is_root(&fixture, fixture.root), "{mode}");
    }
}

#[test]
fn vertical_multicol_block_children_stay_on_the_multicol_path() {
    for columns in ["column-count:3", "column-width:100px"] {
        let mut fixture = block_fixture(
            &format!("writing-mode:vertical-rl;{columns}"),
            |doc, root| {
                let child = doc.append_element(Some(root), "div", Some("display:block"));
                doc.append_text(child, "aa");
            },
        );
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(!is_root(&fixture, fixture.root), "{columns}");
    }
}

#[test]
fn assignment_drops_the_layout_cache_only_when_the_document_has_fonts() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    fixture.doc.layout_dirty = false;
    assign(&mut fixture);
    assert!(!fixture.doc.layout_dirty);
    enable(&mut fixture);
    fixture.doc.layout_dirty = false;
    assign(&mut fixture);
    assert!(fixture.doc.layout_dirty);
}

/// Append a sibling element under the root's parent.
fn add_sibling(doc: &mut crate::Document, root: usize, display: &str) {
    let parent = doc.parent_of(root).expect("root has a parent");
    let sibling = doc.append_element(
        Some(parent),
        "div",
        Some(format!("display:{display}").as_str()),
    );
    doc.append_text(sibling, "x");
}

#[test]
fn block_level_siblings_do_not_disqualify_a_paragraph() {
    for display in ["flex", "grid", "table", "list-item", "flow-root", "block"] {
        let mut fixture = block_fixture("", |doc, root| {
            doc.append_text(root, "aa");
            add_sibling(doc, root, display);
        });
        enable(&mut fixture);
        crate::layout::apply_computed_to_style(&mut fixture.doc, &fixture.cascade).unwrap();
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{display}");
    }
}

#[test]
fn inline_level_siblings_do_not_disqualify_a_paragraph() {
    for display in [
        "inline",
        "inline-block",
        "inline-flex",
        "inline-grid",
        "inline-table",
        "contents",
    ] {
        let mut fixture = block_fixture("", |doc, root| {
            doc.append_text(root, "aa");
            add_sibling(doc, root, display);
        });
        enable(&mut fixture);
        crate::layout::apply_computed_to_style(&mut fixture.doc, &fixture.cascade).unwrap();
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{display}");
    }
}

/// Assert that the paragraph `build` fills under a root styled `css` is laid
/// out by the engine.
fn assert_is_a_root(css: &str, build: impl FnOnce(&mut crate::Document, usize)) {
    let mut fixture = block_fixture(css, build);
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

fn assert_is_root(css: &str, build: impl FnOnce(&mut crate::Document, usize)) {
    let mut fixture = block_fixture(css, build);
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

fn text_only(text: &'static str) -> impl FnOnce(&mut crate::Document, usize) {
    move |doc, root| {
        doc.append_text(root, text);
    }
}

#[test]
fn an_rtl_paragraph_is_an_ifc_root() {
    for (css, text) in [("direction:rtl", "aa"), ("", "aa \u{05d0}\u{05d1}")] {
        let mut fixture = block_fixture(css, |doc, root| {
            doc.append_text(root, text);
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{css:?} {text:?}");
    }
}

#[test]
fn an_rtl_paragraph_with_a_box_is_laid_out_by_the_engine() {
    // An accepted degradation: boxes in a right-to-left paragraph are placed
    // where the engine puts them, not checked against CSS.
    let cases: [(&str, Build); 3] = [
        ("float", |doc, root| {
            doc.append_text(root, "aa ");
            let f = span(doc, root, "float:left;width:20px;height:10px");
            doc.append_text(f, "x");
        }),
        ("inline-block", |doc, root| {
            doc.append_text(root, "aa ");
            let b = span(doc, root, "display:inline-block;width:20px;height:10px");
            doc.append_text(b, "x");
        }),
        ("block child", |doc, root| {
            doc.append_text(root, "aa");
            let b = span(doc, root, "display:block");
            doc.append_text(b, "x");
        }),
    ];
    for (name, build) in cases {
        let mut fixture = block_fixture("direction:rtl", build);
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{name}");
    }
}

#[test]
fn a_box_in_a_paragraph_with_rtl_characters_is_laid_out_by_the_engine() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "\u{05d0} ");
        let b = span(doc, root, "display:inline-block;width:20px;height:10px");
        doc.append_text(b, "x");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn right_to_left_content_inside_a_box_does_not_make_the_paragraph_rtl() {
    // The box lays out its own content; the paragraph's lines stay left to
    // right.
    let cases: [(&str, Build); 2] = [
        ("rtl text in a float", |doc, root| {
            doc.append_text(root, "aa ");
            let f = span(doc, root, "float:left;width:20px;height:10px");
            doc.append_text(f, "\u{05d0}");
        }),
        ("an rtl inline-block", |doc, root| {
            doc.append_text(root, "aa ");
            let b = span(
                doc,
                root,
                "display:inline-block;direction:rtl;unicode-bidi:bidi-override;width:20px;height:10px",
            );
            doc.append_text(b, "x");
        }),
    ];
    for (name, build) in cases {
        let mut fixture = block_fixture("", build);
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{name}");
    }
}

#[test]
fn an_rtl_paragraph_with_a_unicode_bidi_value_is_laid_out_by_the_engine() {
    // The engine orders the text by `unicode-bidi` (UAX #9), as CSS Writing
    // Modes 3 requires.
    for value in [
        "bidi-override",
        "isolate-override",
        "embed",
        "isolate",
        "plaintext",
    ] {
        let css = format!("direction:rtl;unicode-bidi:{value}");
        assert_is_root(&css, text_only("aa"));
        // On a descendant of a right-to-left paragraph too.
        assert_is_root("direction:rtl", |doc, root| {
            doc.append_text(root, "aa ");
            let inner = span(doc, root, &format!("display:inline;unicode-bidi:{value}"));
            doc.append_text(inner, "bb");
        });
    }
}

#[test]
fn a_unicode_bidi_value_in_a_left_to_right_paragraph_is_still_a_root() {
    // Nothing is reordered without right-to-left content, so the value has no
    // effect on either path.
    let mut fixture = block_fixture("unicode-bidi:bidi-override", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn text_shadow_keeps_a_paragraph_an_ifc_root() {
    for (css, inner_css) in [
        ("text-shadow:1px 1px red", "display:inline"),
        ("", "display:inline;text-shadow:1px 1px 2px red"),
    ] {
        let mut fixture = block_fixture(css, |doc, root| {
            doc.append_text(root, "aa ");
            let inner = span(doc, root, inner_css);
            doc.append_text(inner, "bb");
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{css} {inner_css}");
    }
}

#[test]
fn hanging_punctuation_first_keeps_a_paragraph_an_ifc_root() {
    let mut fixture = block_fixture("hanging-punctuation:first", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn text_emphasis_keeps_a_paragraph_an_ifc_root() {
    // Emphasis marks are not drawn, so the paragraph lays out and paints as
    // it would without them.
    let mut fixture = block_fixture("text-emphasis-style:dot", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn an_rtl_inline_keeps_the_paragraph_an_ifc_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;direction:rtl");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_relative_inline_with_no_offset_keeps_a_paragraph_an_ifc_root() {
    for css in [
        "display:inline;position:relative",
        "display:inline;position:relative;top:0;left:0px",
        "display:inline;position:relative;top:auto;right:0;bottom:0",
    ] {
        let mut fixture = block_fixture("", |doc, root| {
            doc.append_text(root, "aa ");
            let inner = span(doc, root, css);
            doc.append_text(inner, "bb");
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{css}");
    }
}

#[test]
fn a_relative_inline_with_a_length_offset_is_a_root() {
    for css in [
        "display:inline;position:relative;left:5px;top:-2px",
        "display:inline;position:relative;right:-1px",
        "display:inline;position:relative;left:1em",
    ] {
        let mut fixture = block_fixture("", |doc, root| {
            doc.append_text(root, "aa");
            let inner = span(doc, root, css);
            doc.append_text(inner, "bb");
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{css}");
    }
}

#[test]
fn a_relative_inline_with_a_calc_offset_is_laid_out_by_the_engine() {
    // A plain percentage offset is dropped by the parser (both paths see
    // `auto`), so a mixed calc() stands in for the non-px forms. An accepted
    // degradation: such an inset is taken as zero.
    for css in [
        "display:inline;position:relative;left:calc(1% + 1px)",
        "display:inline;position:relative;bottom:calc(1% + 1px)",
    ] {
        assert_is_root("", |doc, root| {
            doc.append_text(root, "aa");
            let inner = span(doc, root, css);
            doc.append_text(inner, "bb");
        });
    }
}

#[test]
fn a_relative_inline_with_a_z_index_is_laid_out_by_the_engine() {
    // An accepted degradation: the offset is kept and the z-index is drawn in
    // the paragraph's order, without a stacking context of its own.
    for css in [
        "display:inline;position:relative;left:2px;z-index:1",
        "display:inline;position:relative;z-index:0",
    ] {
        assert_is_root("", |doc, root| {
            doc.append_text(root, "aa");
            let inner = span(doc, root, css);
            doc.append_text(inner, "bb");
        });
    }
}

#[test]
fn a_relative_inline_that_holds_a_box_is_a_root() {
    // The box is moved with the element's offset once its lines are placed.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
        let inner = span(doc, root, "display:inline;position:relative;left:5px");
        doc.append_text(inner, "bb");
        span(doc, inner, "display:inline-block;width:10px;height:10px");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn an_inline_with_opacity_is_laid_out_by_the_engine() {
    // An accepted degradation: the lines carry no opacity group, so the
    // element's text is drawn opaque.
    assert_is_root("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;opacity:0.5");
        doc.append_text(inner, "bb");
    });
}

#[test]
fn a_plain_ltr_paragraph_is_still_a_root() {
    let mut fixture = block_fixture("text-decoration:underline;color:red", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn the_root_itself_may_have_opacity_and_a_relative_position() {
    // Both act on the root's own box, which the walk handles before the lines.
    let mut fixture = block_fixture("opacity:0.5;position:relative;top:2px", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn word_space_transform_does_not_prevent_ifc_root_classification() {
    // The computed text style is still laid out through the IFC path.
    assert_is_root("word-space-transform:ideographic-space", text_only("aa bb"));
}

#[test]
fn a_full_width_text_transform_is_laid_out_by_the_engine() {
    // An accepted degradation: shodo's full-width mapping does not cover
    // every character; what it does not map is left as is.
    for value in [
        "full-width",
        "uppercase full-width",
        "full-width full-size-kana",
    ] {
        assert_is_root(&format!("text-transform:{value}"), text_only("aa"));
    }
}

#[test]
fn a_case_transform_alone_is_still_a_root() {
    let mut fixture = block_fixture("text-transform:uppercase", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn background_clip_text_is_laid_out_by_the_engine() {
    // An accepted degradation: the lines do not provide the glyph shapes the
    // clip needs; the background is drawn unclipped.
    assert_is_root("background-clip:text", text_only("aa"));
}

#[test]
fn background_clip_text_on_an_inline_is_laid_out_by_the_engine() {
    // An accepted degradation: the lines do not provide the glyph shapes the
    // clip needs; the background is drawn unclipped.
    assert_is_root("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;background-clip:text");
        doc.append_text(inner, "bb");
    });
}

#[test]
fn a_fixed_position_root_is_a_root() {
    // taffy sizes a fixed box against its nearest positioned ancestor on
    // either path; the engine breaks its lines at that width.
    assert_is_a_root("position:fixed;top:0", text_only("aa bb cc"));
}

#[test]
fn an_absolutely_positioned_root_is_still_a_root() {
    let mut fixture = block_fixture("position:absolute;top:0", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_beside_a_float_is_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
        add_sibling(doc, root, "block;float:left;width:30px");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_float_beside_an_ancestor_leaves_the_paragraph_a_root() {
    // The float sits next to the wrapper, above the paragraph, and intrudes
    // into its lines through the shared float context.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    let wrapper = fixture.doc.parent_of(fixture.root).expect("body");
    let outer = fixture.doc.parent_of(wrapper).expect("html");
    let float = fixture.doc.append_element(
        Some(outer),
        "div",
        Some("display:block;float:left;width:30px"),
    );
    fixture.doc.append_text(float, "x");
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_inside_a_fixed_box_without_a_width_is_a_root() {
    // taffy sizes the fixed box against its nearest positioned ancestor on
    // either path; the paragraph inside wraps at that width.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa bb cc");
    });
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture
        .doc
        .set_element_inline_style(body, Some("display:block;position:fixed;top:0".into()));
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_inside_a_fixed_box_with_a_width_is_still_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa bb cc");
    });
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture.doc.set_element_inline_style(
        body,
        Some("display:block;position:fixed;top:0;width:100px".into()),
    );
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_raised_inline_under_a_decoration_is_an_ifc_root() {
    // The painter places a decoration at the baseline of the element that
    // declares it, so a raised inline no longer keeps the paragraph off.
    let mut fixture = block_fixture("text-decoration:underline", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;vertical-align:super");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_raised_inline_under_an_ancestor_decoration_is_an_ifc_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;vertical-align:sub");
        doc.append_text(inner, "bb");
    });
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture
        .doc
        .set_element_inline_style(body, Some("display:block;text-decoration:underline".into()));
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_line_relative_inline_under_a_decoration_is_a_root() {
    for value in ["top", "bottom", "middle", "text-top", "text-bottom"] {
        assert_is_root("text-decoration:underline", |doc, root| {
            doc.append_text(root, "aa ");
            let inner = span(doc, root, &format!("display:inline;vertical-align:{value}"));
            doc.append_text(inner, "bb");
        });
    }
}

#[test]
fn a_line_relative_inline_under_an_ancestor_decoration_is_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;vertical-align:top");
        doc.append_text(inner, "bb");
    });
    let body = fixture.doc.parent_of(fixture.root).expect("body");
    fixture
        .doc
        .set_element_inline_style(body, Some("display:block;text-decoration:underline".into()));
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_line_relative_inline_with_its_own_decoration_is_a_root() {
    assert_is_root("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(
            doc,
            root,
            "display:inline;vertical-align:text-top;text-decoration:underline",
        );
        doc.append_text(inner, "bb");
    });
}

#[test]
fn a_line_relative_inline_without_a_decoration_is_still_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;vertical-align:top");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_length_or_percentage_raise_under_a_decoration_is_an_ifc_root() {
    for value in ["4px", "-3px", "50%"] {
        let mut fixture = block_fixture("text-decoration:underline", |doc, root| {
            doc.append_text(root, "aa ");
            let inner = span(doc, root, &format!("display:inline;vertical-align:{value}"));
            doc.append_text(inner, "bb");
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{value}");
    }
}

#[test]
fn a_raised_inline_without_a_decoration_is_still_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;vertical-align:super");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_decoration_with_baseline_aligned_inlines_is_still_a_root() {
    let mut fixture = block_fixture("text-decoration:underline", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_float_child_does_not_make_its_subtree_part_of_the_paragraph() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let float = span(doc, root, "display:block;float:left;width:30px;height:20px");
        doc.append_text(float, "ff");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    let float = fixture.doc.nodes[fixture.root].children[1];
    assert!(
        !fixture.doc.nodes[float]
            .flags
            .contains(NodeFlags::IN_IFC_SUBTREE)
    );
    // The float's text is the paragraph of the float itself, a root of its
    // own, not part of the outer paragraph.
    assert!(is_root(&fixture, float));
    assert_eq!(fixture.doc.nodes[fixture.root].ifc_boxes(), vec![float]);
}

#[test]
fn a_paragraph_whose_only_text_is_inside_a_float_is_not_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        let float = span(doc, root, "display:block;float:left;width:30px");
        doc.append_text(float, "ff");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(!is_root(&fixture, fixture.root));
}

#[test]
fn rtl_text_inside_a_float_keeps_the_paragraph_a_root() {
    // The float is painted as a box of its own, so what is inside it does not
    // matter to the paragraph painter.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let float = span(doc, root, "display:block;float:left;width:30px");
        doc.append_text(float, "\u{05d0}\u{05d1}");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_shifted_inline_inside_a_float_does_not_keep_a_decorated_paragraph_off() {
    // The decoration of the paragraph never reaches the float's content, so
    // a line-relative inline inside the float does not matter to the painter.
    let mut fixture = block_fixture("text-decoration-line:underline", |doc, root| {
        doc.append_text(root, "aa ");
        let float = span(doc, root, "display:block;float:left;width:30px");
        let raised = span(doc, float, "display:inline;vertical-align:top");
        doc.append_text(raised, "ff");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_with_a_float_child_beside_an_outer_float_is_laid_out_by_the_engine() {
    // A documented approximation: an outer float can keep the paragraph's
    // own floats lower than the line they are anchored in, which the line
    // layout does not see.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        span(doc, root, "display:block;float:left;width:30px;height:20px");
        add_sibling(doc, root, "block;float:left;width:30px");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_with_an_atomic_beside_an_outer_float_is_a_root() {
    // Only the paragraph's own floats depend on where the outer floats end;
    // an atomic inline sits in a line like text does.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        span(doc, root, "display:inline-block;width:30px;height:20px");
        add_sibling(doc, root, "block;float:left;width:30px");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn an_atomic_inline_does_not_make_its_subtree_part_of_the_paragraph() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let atomic = span(doc, root, "display:inline-block;width:30px");
        doc.append_text(atomic, "ii");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    // The atomic's text is the paragraph of the atomic itself, a root of its
    // own, not part of the outer paragraph.
    let atomic = fixture.doc.nodes[fixture.root].children[1];
    assert!(is_root(&fixture, atomic));
    assert_eq!(fixture.doc.nodes[fixture.root].ifc_boxes(), vec![atomic]);
}

#[test]
fn a_paragraph_inside_an_atomic_inline_is_a_root_of_its_own() {
    // The ancestor walk looks only for multicol, so the outer paragraph does
    // not block a paragraph that sits in one of its atomic children.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let atomic = span(doc, root, "display:inline-block");
        let middle = span(doc, atomic, "display:block");
        let inner = span(doc, middle, "display:block");
        doc.append_text(inner, "bb cc");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    let atomic = fixture.doc.nodes[fixture.root].children[1];
    let middle = fixture.doc.nodes[atomic].children[0];
    let inner = fixture.doc.nodes[middle].children[0];
    assert!(
        fixture.doc.nodes[inner]
            .flags
            .contains(NodeFlags::IS_IFC_ROOT)
    );
}

#[test]
fn a_paragraph_with_only_an_image_is_a_root() {
    // An atomic inline makes a line on its own (CSS 2.1, 9.4.2).
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_element(
            Some(root),
            "img",
            Some("display:inline;width:10px;height:10px"),
        );
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_block_child_under_a_decoration_is_a_root() {
    // A decoration propagates into an in-flow block; the block child is a
    // root of its own and its lines take the decoration from its ancestors.
    assert_is_root("text-decoration:underline", |doc, root| {
        doc.append_text(root, "aa");
        let block = span(doc, root, "display:block;height:10px");
        doc.append_text(block, "bb");
    });
}

#[test]
fn a_block_child_without_a_decoration_is_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
        let block = span(doc, root, "display:block;height:10px");
        doc.append_text(block, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn right_to_left_text_outside_the_document_is_ignored() {
    // A child that is not in the document is not laid out, so its text does
    // not make the paragraph right to left.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let b = span(doc, root, "display:inline-block;width:20px;height:10px");
        doc.append_text(b, "x");
    });
    let root = fixture.root;
    let detached = fixture.doc.append_text(root, "\u{05d0}");
    fixture.doc.nodes[detached]
        .flags
        .remove(NodeFlags::IS_IN_DOCUMENT);
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn an_inline_with_a_background_image_is_laid_out_by_the_engine() {
    // An accepted degradation: the image is not laid out across the
    // element's pieces on its lines.
    assert_is_root("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;background-image:url(x.png)");
        doc.append_text(inner, "bb");
    });
}

#[test]
fn an_inline_with_a_background_color_is_still_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let inner = span(doc, root, "display:inline;background-color:rgb(255,0,0)");
        doc.append_text(inner, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn the_root_itself_may_have_a_background_image() {
    // The root's own background is painted with its box, not with the lines.
    let mut fixture = block_fixture("background-image:url(x.png)", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_contents_child_keeps_the_paragraph_a_root() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
        let wrapper = span(doc, root, "display:contents");
        doc.append_text(wrapper, "bb");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_paragraph_with_generated_text_is_a_root() {
    // The text of ::before is laid out in the paragraph.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    let head = fixture.doc.append_element(Some(0), "style", None::<&str>);
    fixture
        .doc
        .append_text(head, r#"div::before { content: "x" }"#);
    fixture.doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

/// `aa <div css>bb</div> cc`: a block child inside the paragraph.
fn with_block_child(css: &'static str) -> impl FnOnce(&mut crate::Document, usize) {
    move |doc, root| {
        doc.append_text(root, "aa ");
        let block = doc.append_element(Some(root), "div", Some(css));
        doc.append_text(block, "bb");
        doc.append_text(root, " cc");
    }
}

#[test]
fn a_block_child_with_a_forced_page_break_is_still_a_root() {
    assert_is_a_root("", with_block_child("display:block;break-before:page"));
    assert_is_a_root("", with_block_child("display:block;break-after:page"));
}

#[test]
fn a_box_with_a_named_page_is_still_a_root() {
    assert_is_a_root("", with_block_child("display:block;page:chapter"));
}

#[test]
fn a_block_child_without_a_page_break_is_still_a_root() {
    let mut fixture = block_fixture("", with_block_child("display:block"));
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn a_page_break_inside_a_box_of_the_paragraph_is_still_a_root() {
    // Pagination breaks at the inner block on its own; the lines after the
    // box would not follow it.
    for css in [
        "display:block;break-before:page",
        "display:block;page:chapter",
    ] {
        assert_is_a_root("", move |doc, root| {
            doc.append_text(root, "aa ");
            let block = doc.append_element(Some(root), "div", Some("display:block"));
            let inner = doc.append_element(Some(block), "div", Some(css));
            doc.append_text(inner, "bb");
            doc.append_text(root, " cc");
        });
    }
}

#[test]
fn a_paragraph_that_fails_to_build_is_a_limit_error() {
    // One glyph is allowed per paragraph, so shaping "aa bb" fails after the
    // builder step succeeded. A limit is not a refusal: the layout fails with
    // the paragraph's root, and nothing is marked.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa bb");
    });
    let limits = Limits {
        max_shaped_glyphs: Some(1),
        ..Limits::default()
    };
    // The walk itself accepts the paragraph: the failure is in the shaping.
    let fonts = ahem_fonts();
    let projected = crate::layout::ifc::projection::project_ifc_builder(
        &fixture.doc,
        &fixture.cascade,
        fixture.root,
        &fonts,
        &limits,
    )
    .expect("the walk succeeds");
    assert!(
        projected
            .build(&mut shodo::LayoutContext::new(), &fonts)
            .is_err()
    );
    fixture
        .doc
        .set_font_collection_with_limits(ahem_fonts(), limits);
    let result = assign_ifc_roots(&mut fixture.doc, &fixture.cascade);
    assert!(
        matches!(result, Err(LayoutError::IfcLimitExceeded { node, .. }) if node == fixture.root),
        "{result:?}"
    );
    assert!(!is_root(&fixture, fixture.root));
    let text = fixture.doc.nodes[fixture.root].children[0];
    assert!(
        !fixture.doc.nodes[text]
            .flags
            .contains(NodeFlags::IN_IFC_SUBTREE)
    );
    assert!(fixture.doc.nodes[fixture.root].ifc.is_none());
    // The engine state is kept for the next pass.
    assert!(fixture.doc.has_font_collection());
}

#[test]
fn a_text_run_over_a_limit_fails_the_layout_with_its_root() {
    // The item budget is spent while the run is projected, before any
    // shaping: the layout fails with the text node that owns the paragraph, and
    // nothing is marked.
    let mut fixture = block_fixture("display:flex", |doc, root| {
        doc.append_text(root, "aa ");
        let contents = span(doc, root, "display:contents");
        doc.append_text(contents, "bb");
    });
    fixture.doc.set_font_collection_with_limits(
        ahem_fonts(),
        Limits {
            max_items: Some(0),
            ..Limits::default()
        },
    );
    let result = assign_ifc_roots(&mut fixture.doc, &fixture.cascade);
    let owner = fixture.doc.nodes[fixture.root].children[0];
    assert!(
        matches!(result, Err(LayoutError::IfcLimitExceeded { node, .. }) if node == owner),
        "{result:?}"
    );
    assert!(!is_root(&fixture, owner));
}

#[test]
fn a_paragraph_inside_a_float_of_a_root_is_still_a_root() {
    // The inside of a box is not part of the outer paragraph, so a paragraph
    // there is a root of its own whether or not the outer one is built first.
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa ");
        let float = span(doc, root, "display:block;float:left;width:60px");
        let inner = doc.append_element(Some(float), "div", Some("display:block"));
        doc.append_text(inner, "bb cc");
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
    let float = fixture.doc.nodes[fixture.root].children[1];
    let inner = fixture.doc.nodes[float].children[0];
    assert!(is_root(&fixture, inner));
}

/// A face that covers U+0E70 and U+0E71, which Ahem does not.
const NOTO_SANS_TEST: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/noto-sans-test/NotoSansTest-Regular.ttf"
));

/// Ahem first, then NotoSansTest: a bundled collection without system faces
/// in which some text needs the second family.
fn ahem_and_noto_fonts() -> shodo::font::FontCollection {
    bundled_collection(
        &Limits::default(),
        vec![
            BundledFace {
                family: "Ahem".to_owned(),
                bytes: AHEM.to_vec(),
            },
            BundledFace {
                family: "NotoSansTest".to_owned(),
                bytes: NOTO_SANS_TEST.to_vec(),
            },
        ],
        false,
    )
    .expect("bundled Ahem and NotoSansTest")
}

/// `n` paragraphs of Ahem text side by side under the body.
fn many_paragraphs(n: usize) -> Fixture {
    block_fixture("", |doc, root| {
        // `root` is the first paragraph; the rest follow it under the body.
        doc.append_text(root, "aa bb cc dd ee ff");
        let body = doc.parent_of(root).expect("body");
        for i in 1..n {
            let p = doc.append_element(
                Some(body),
                "div",
                Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
            );
            doc.append_text(p, format!("aa bb cc dd ee ff {i}"));
        }
    })
}

/// `n` paragraphs whose text needs the second family: Ahem has no glyph for
/// U+0E70, NotoSansTest has one.
fn many_fallback_paragraphs(n: usize) -> Fixture {
    block_fixture("font-family:Ahem,NotoSansTest", |doc, root| {
        doc.append_text(root, "aa \u{0E70} bb cc dd");
        let body = doc.parent_of(root).expect("body");
        for i in 1..n {
            let p = doc.append_element(
                Some(body),
                "div",
                Some("display:block;font-family:Ahem,NotoSansTest;font-size:10px;line-height:10px"),
            );
            doc.append_text(p, format!("aa \u{0E70} bb cc {i}"));
        }
    })
}

#[test]
fn roots_at_or_above_the_threshold_are_built_in_parallel() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_parallel_build(true);
    fixture.doc.set_ifc_parallel_threshold(8);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Parallel));
}

#[test]
fn roots_below_the_threshold_are_built_in_sequence() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_parallel_build(true);
    fixture.doc.set_ifc_parallel_threshold(9);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Sequential));
}

#[test]
fn parallel_builds_are_on_by_default() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    assert!(fixture.doc.ifc_parallel_build());
}

#[test]
fn a_document_that_turned_it_off_is_built_in_sequence() {
    // Many roots, threshold 0, but parallel builds are off.
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_parallel_threshold(0);
    fixture.doc.set_ifc_parallel_build(false);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Sequential));
}

#[test]
fn a_document_without_fonts_records_no_build() {
    let mut fixture = many_paragraphs(8);
    fixture.doc.set_ifc_parallel_build(true);
    assert!(!fixture.doc.ifc_parallel_build());
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), None);
}

/// Everything a paint pass reads from the roots: per line the text, its range
/// and both sizes, per glyph run a hash of the font bytes, the face index,
/// the glyph ids and the advances.
fn signature(mut fixture: Fixture, parallel: bool) -> Vec<(usize, Vec<String>)> {
    fixture.doc.set_ifc_parallel_build(parallel);
    fixture.doc.set_ifc_parallel_threshold(0);
    assign(&mut fixture);
    let expected = if parallel {
        IfcBuildMode::Parallel
    } else {
        IfcBuildMode::Sequential
    };
    assert_eq!(fixture.doc.ifc_last_build(), Some(expected));
    assigned_signature(&fixture)
}

fn assigned_signature(fixture: &Fixture) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    for idx in 0..fixture.doc.nodes.len() {
        if !fixture.doc.nodes[idx].is_ifc_root() {
            continue;
        }
        let root = fixture.doc.nodes[idx].ifc.as_ref().expect("root state");
        let mut cx = shodo::LayoutContext::new();
        let lines =
            root.paragraph
                .break_all(&mut cx, &root.options, 50.0, &shodo::AtomicSizes::EMPTY);
        let mut rows = Vec::new();
        for line in &lines {
            let mut row = format!(
                "{:?}|{:?}|{:x}|{:x}",
                line.text()[line.text_range()].trim_end(),
                line.text_range(),
                line.inline_size().to_bits(),
                line.block_size().to_bits(),
            );
            for fragment in line.fragments() {
                let shodo::Fragment::GlyphRun(run) = fragment else {
                    continue;
                };
                let font = run.font_data().expect("font of a run");
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(font.data.data(), &mut hasher);
                row.push_str(&format!(
                    "|font={:x}/{}",
                    std::hash::Hasher::finish(&hasher),
                    font.index
                ));
                for glyph in run.glyphs() {
                    row.push_str(&format!(",{}:{:x}", glyph.id, glyph.advance.to_bits()));
                }
            }
            rows.push(row);
        }
        out.push((idx, rows));
    }
    out
}

/// The distinct `font=` entries of a signature.
fn fonts_of(signature: &[(usize, Vec<String>)]) -> std::collections::BTreeSet<String> {
    signature
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .flat_map(|row| row.split('|'))
        .filter(|part| part.starts_with("font="))
        .map(|part| part.split(',').next().unwrap_or(part).to_owned())
        .collect()
}

#[test]
fn parallel_and_sequential_builds_give_the_same_roots() {
    let build = |parallel| {
        let mut fixture = many_paragraphs(40);
        enable(&mut fixture);
        signature(fixture, parallel)
    };
    let sequential = build(false);
    let parallel = build(true);
    assert_eq!(sequential.len(), 40);
    assert_eq!(parallel, sequential);
}

#[test]
fn parallel_and_sequential_builds_agree_when_a_fallback_family_is_needed() {
    // Ahem lacks U+0E70, so every paragraph takes the fallback branch of the
    // font matcher. The collection has no system faces, so the result cannot
    // depend on which worker asks first.
    let build = |parallel| {
        let mut fixture = many_fallback_paragraphs(40);
        fixture
            .doc
            .set_font_collection_with_limits(ahem_and_noto_fonts(), Limits::default());
        signature(fixture, parallel)
    };
    let sequential = build(false);
    let parallel = build(true);
    assert_eq!(sequential.len(), 40);
    // Both faces shape runs, so the fallback branch was taken.
    assert_eq!(
        fonts_of(&sequential).len(),
        2,
        "{:?}",
        fonts_of(&sequential)
    );
    assert_eq!(parallel, sequential);
}

/// Paragraphs in many scripts, symbols and emoji, so that most of them need a
/// fallback face from the installed fonts.
fn many_mixed_script_paragraphs(n: usize) -> Fixture {
    const SAMPLES: [&str; 12] = [
        "plain latin text",
        "日本語の段落です",
        "한국어 문단",
        "ภาษาไทย ข้อความ",
        "עברית טקסט",
        "نص عربي قصير",
        "हिन्दी पाठ",
        "Ελληνικά κείμενο",
        "Кириллица текст",
        "emoji 😀🎉 ✓ ☃",
        "math ∑ ∫ ≠ ⊕ ⌘",
        "runes ᚠᚢᚦ Ꭰ ⵣ",
    ];
    block_fixture("", |doc, root| {
        doc.append_text(root, SAMPLES[0]);
        let body = doc.parent_of(root).expect("body");
        for i in 1..n {
            let p = doc.append_element(
                Some(body),
                "div",
                Some("display:block;font-size:10px;line-height:12px"),
            );
            doc.append_text(p, format!("{} {i}", SAMPLES[i % SAMPLES.len()]));
        }
    })
}

/// A new layer of the installed fonts: nothing is loaded yet, so every
/// fallback face is loaded by whichever worker asks for it first.
fn fresh_system_fonts() -> shodo::font::FontCollection {
    let limits = Limits {
        max_faces_per_layer: None,
        max_layer_blob_bytes: None,
        ..Limits::default()
    };
    shodo::font::FontCollection::with_options(&limits, shodo::font::FontOptions::default())
}

#[test]
fn parallel_and_sequential_builds_agree_over_lazily_loaded_installed_fonts() {
    // Each build starts from a fresh system layer, so workers race to load
    // the fallback faces. The faces chosen must not depend on that order.
    let build = |parallel| {
        let mut fixture = many_mixed_script_paragraphs(48);
        fixture
            .doc
            .set_font_collection_with_limits(fresh_system_fonts(), Limits::default());
        signature(fixture, parallel)
    };
    let sequential = build(false);
    assert_eq!(sequential.len(), 48);
    for _ in 0..4 {
        assert_eq!(build(true), sequential);
    }
}

#[test]
fn what_crosses_threads_is_send() {
    fn assert_send<T: Send>() {}
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send::<Candidate>();
    assert_send::<ProjectedIfc>();
    assert_send_sync::<shodo::font::FontCollection>();
    assert_send_sync::<shodo::Paragraph>();
}

#[test]
fn a_cloned_document_keeps_the_build_policy() {
    // A probe layout runs on a clone of the document; it holds the same font
    // collection, so it may build the same way.
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_parallel_build(true);
    fixture.doc.set_ifc_parallel_threshold(8);
    assign(&mut fixture);
    let mut clone = fixture.doc.clone();
    // The record of the last build belongs to the original.
    assert_eq!(clone.ifc_last_build(), None);
    assert!(clone.ifc_parallel_build());
    assign_ifc_roots(&mut clone, &fixture.cascade).expect("assign");
    assert_eq!(clone.ifc_last_build(), Some(IfcBuildMode::Parallel));
}

#[test]
fn without_a_threshold_set_32_roots_are_needed_for_a_parallel_build() {
    let build = |n| {
        let mut fixture = many_paragraphs(n);
        enable(&mut fixture);
        fixture.doc.set_ifc_parallel_build(true);
        assign(&mut fixture);
        fixture.doc.ifc_last_build()
    };
    assert_eq!(build(31), Some(IfcBuildMode::Sequential));
    assert_eq!(build(32), Some(IfcBuildMode::Parallel));
}

#[test]
fn a_cleared_line_break_is_a_root() {
    // `clear` on a `<br>` moves the next line below the floats; the line loop
    // reads it from the paragraph.
    let mut fixture = block_fixture("", |doc, root| {
        span(doc, root, "display:block;float:left;width:10px;height:10px");
        doc.append_element(Some(root), "br", Some("display:inline;clear:both"));
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(is_root(&fixture, fixture.root));
}

#[test]
fn svg_elements_are_never_roots_and_a_form_control_lays_out_its_label() {
    // An inline SVG lays out its content by other means: text inside it (an
    // SVG <title>) is not a paragraph. A form control is an atomic box whose
    // label is a paragraph of its own.
    let mut nodes = Vec::new();
    let mut fixture = block_fixture("display:flex", |doc, root| {
        let svg = doc.append_element(Some(root), "svg", None::<&str>);
        let title = doc.append_element(Some(svg), "title", None::<&str>);
        doc.append_text(title, "Close");
        let button = doc.append_element(Some(root), "button", Some("display:inline-block"));
        doc.append_text(button, "OK");
        nodes.extend([svg, title, button]);
    });
    enable(&mut fixture);
    assign(&mut fixture);
    assert!(!is_root(&fixture, nodes[0]));
    assert!(!is_root(&fixture, nodes[1]));
    assert!(is_root(&fixture, nodes[2]));
}

#[test]
fn a_refusal_is_always_an_error() {
    use raikiri_traits::LayoutError;
    let refusal = || IfcError::Unsupported {
        node: 3,
        reason: "an internal inconsistency",
    };
    assert!(matches!(
        super::projection_error(1, refusal()),
        LayoutError::IfcUnsupported { node: 3, .. }
    ));
    assert!(matches!(
        super::projection_error(1, IfcError::InvalidNode(5)),
        LayoutError::IfcUnsupported { node: 5, .. }
    ));
}

#[test]
fn a_counter_snapshot_error_during_build_preserves_its_limit() {
    let error = super::build_error(
        17,
        IfcError::CounterSnapshots(crate::target::CounterSnapshotLimitExceeded {
            limit: 32,
            actual: 33,
        }),
    );
    assert!(matches!(
        error,
        LayoutError::CounterSnapshotLimitExceeded {
            limit: 32,
            actual: 33
        }
    ));
}

fn repeated_text_styles(styles: &[&str], repeats: usize) -> Fixture {
    repeated_text_styles_in("text-box-trim:trim-both", styles, repeats)
}

fn repeated_text_styles_in(container: &str, styles: &[&str], repeats: usize) -> Fixture {
    let mut f = block_fixture(container, |doc, root| {
        for _ in 0..repeats {
            for css in styles {
                let p = doc.append_element(Some(root), "p", Some(&format!("display:block;{css}")));
                doc.append_text(p, "i");
            }
        }
    });
    enable(&mut f);
    // Make sharing explicit, independently of cascade optimizations.
    let roots = &f.doc.nodes[f.root].children;
    let mut ids = (0..f.doc.node_count()).collect::<Vec<_>>();
    for (i, &root) in roots.iter().enumerate() {
        ids[root] = roots[i % styles.len()];
    }
    f.cascade = f.cascade.extract(&ids);
    f
}

#[test]
fn single_text_shares_a_prepared_style_and_keeps_each_owner() {
    use crate::layout::test_support::{IFC_PREPARED_STYLES, IFC_ROOT_BUILDERS, IFC_ROOT_STYLES};

    for parallel in [false, true] {
        // The two outer paragraphs can take the container's trim without
        // requiring a separate shaping style.
        for container in ["", "text-box-trim:trim-both"] {
            let mut f =
                repeated_text_styles_in(container, &["font-size:12px", "font-size:14px"], 16);
            f.doc.set_ifc_parallel_build(parallel);
            f.doc.set_ifc_parallel_threshold(2);
            IFC_ROOT_STYLES.set(0);
            IFC_PREPARED_STYLES.set(0);
            IFC_ROOT_BUILDERS.set(0);
            assign(&mut f);
            assert_eq!(IFC_ROOT_BUILDERS.get(), 0);
            assert_eq!(IFC_ROOT_STYLES.get(), 2);
            assert_eq!(IFC_PREPARED_STYLES.get(), 2);
            let roots = &f.doc.nodes[f.root].children;
            assert_eq!(roots.len(), 32);
            for &root in roots.iter() {
                let child = f.doc.nodes[root].children[0];
                let paragraph = &f.doc.nodes[root].ifc.as_ref().unwrap().paragraph;
                assert_eq!(paragraph.text(), "i");
                let mut seen = false;
                let rebound = paragraph.try_rebind_nodes(|id| {
                    assert_eq!(id, shodo::node::NodeId(child as u64));
                    seen = true;
                    Some(id)
                });
                assert!(seen && rebound.is_some());
            }
        }
    }
}

#[test]
fn single_text_reports_input_limits_before_shaping_an_earlier_root() {
    for parallel in [false, true] {
        let mut f = many_paragraphs(4);
        let body = f.doc.parent_of(f.root).unwrap();
        let later = f.doc.nodes[body].children[3];
        let child = f.doc.nodes[later].children[0];
        f.doc.set_character_data(child, &"é".repeat(16)).unwrap();
        f.doc.set_font_collection_with_limits(
            ahem_fonts(),
            Limits {
                max_shaped_glyphs: Some(1),
                max_text_bytes: Some(31),
                ..Limits::default()
            },
        );
        f.doc.set_ifc_parallel_build(parallel);
        f.doc.set_ifc_parallel_threshold(2);
        let error = assign_ifc_roots(&mut f.doc, &f.cascade).unwrap_err();
        assert!(
            matches!(error, LayoutError::IfcLimitExceeded { node, ref limit }
                if node == later && limit.contains("TextBytes") && limit.contains("actual 32")),
            "{error:?}"
        );
        assert!(!is_root(&f, f.root));
        assert!(!is_root(&f, later));
    }
}

#[test]
fn single_text_preserves_the_public_style_of_forced_breaks() {
    for (space, text) in [
        ("pre", "aa\nbb"),
        ("pre-line", "aa\nbb"),
        ("pre-wrap", "aa\nbb"),
        ("break-spaces", "aa\nbb"),
        ("normal", "aa\u{85}bb"),
        ("normal", "aa\u{2028}bb"),
        ("normal", "aa\u{2029}bb"),
    ] {
        let mut f = block_fixture("", |doc, root| {
            doc.append_text(root, text);
        });
        enable(&mut f);
        let mut first = None;
        for line in ["", "text-align:center", "text-indent:10px", ""] {
            let css = format!("display:block;font:10px Ahem;white-space:{space};{line}");
            f.doc.set_element_inline_style(f.root, Some(css.into()));
            screen_layout(&mut f.doc, 600.0).unwrap();
            let id = shape_id(&f.doc, f.root);
            assert_eq!(*first.get_or_insert(id), id);
            let lines = f.doc.nodes[f.root].ifc_lines().unwrap();
            let br = lines[0].forced_break().expect("preserved newline");
            assert_eq!(
                br.style.hanging_punctuation,
                Some(Default::default()),
                "{space} {text:?} {line}"
            );
        }
    }
}

#[test]
fn single_text_shares_the_style_with_unicode_breaks() {
    use crate::layout::test_support::IFC_PREPARED_STYLES;

    let mut f = repeated_text_styles_in("", &[""], 4);
    let roots = f.doc.nodes[f.root].children.clone();
    for (i, value) in ["a\u{85}b", "a\u{2028}b", "a\u{2029}b"]
        .into_iter()
        .enumerate()
    {
        let text = f.doc.nodes[roots[i]].children[0];
        f.doc.set_character_data(text, value).unwrap();
    }
    IFC_PREPARED_STYLES.set(0);
    assign(&mut f);
    assert_eq!(IFC_PREPARED_STYLES.get(), 1);
}

#[test]
fn single_text_reuses_shaping_but_recomputes_alignment_and_overflow() {
    let mut f = block_fixture("", |doc, root| {
        doc.append_text(root, "aa");
    });
    enable(&mut f);
    let mut first = None;
    for (align, width, expected) in [
        ("start", 200, 0.0),
        ("center", 200, 90.0),
        ("right", 200, 180.0),
        ("left", 200, 0.0),
        ("end", 160, 140.0),
        ("center", 10, 0.0),
        ("right", 10, 0.0),
        ("center", 100, 40.0),
    ] {
        let css = format!("display:block;font:10px Ahem;width:{width}px;text-align:{align}");
        f.doc.set_element_inline_style(f.root, Some(css.into()));
        screen_layout(&mut f.doc, 600.0).unwrap();
        let id = shape_id(&f.doc, f.root);
        assert_eq!(*first.get_or_insert(id), id);
        let lines = f.doc.nodes[f.root].ifc_lines().unwrap();
        assert_eq!(lines.len(), 1);
        let start = lines[0].fragments().find_map(|f| match f {
            shodo::Fragment::GlyphRun(run) => Some(run.inline_start()),
            _ => None,
        });
        assert_eq!(start, Some(expected), "{align} {width}");
    }
}

#[test]
fn single_text_reports_the_root_style_and_item_limits() {
    for (limits, expected) in [
        (
            Limits {
                max_styles: Some(0),
                ..Limits::default()
            },
            "Styles",
        ),
        (
            Limits {
                max_items: Some(0),
                ..Limits::default()
            },
            "Items",
        ),
    ] {
        let mut f = many_paragraphs(1);
        f.doc.set_font_collection_with_limits(ahem_fonts(), limits);
        let error = assign_ifc_roots(&mut f.doc, &f.cascade).unwrap_err();
        assert!(
            matches!(error, LayoutError::IfcLimitExceeded { node, ref limit }
                if node == f.root && limit.contains(expected)),
            "{error:?}"
        );
    }
}

#[test]
fn plain_text_styles_are_projected_once_per_shared_style_in_a_pass() {
    use crate::layout::test_support::IFC_ROOT_STYLES;

    let mut f = repeated_text_styles(
        &[
            "text-transform:uppercase",
            "text-indent:2px",
            "font-size:14px",
        ],
        4,
    );
    for _ in 0..2 {
        IFC_ROOT_STYLES.set(0);
        assign(&mut f);
        assert_eq!(IFC_ROOT_STYLES.get(), 3);
        let texts = line_texts(&f.doc);
        assert_eq!(texts.len(), 12);
        let trim = |i: usize| {
            f.doc.nodes[texts[i].0]
                .ifc
                .as_ref()
                .unwrap()
                .options
                .text_box_trim
        };
        use shodo::style::TextBoxTrim;
        assert_eq!(trim(0), TextBoxTrim::TrimStart);
        assert_eq!(trim(3), TextBoxTrim::None);
        assert_eq!(trim(11), TextBoxTrim::TrimEnd);
        for (i, (_, lines)) in texts.iter().enumerate() {
            assert_eq!(lines, &[if i % 3 == 0 { "I" } else { "i" }]);
        }
    }
}

#[test]
fn plain_text_styles_require_matching_language_and_vertical_context() {
    use crate::layout::test_support::IFC_ROOT_STYLES;

    let mut f = repeated_text_styles(&["text-transform:uppercase"], 6);
    let roots = f.doc.nodes[f.root].children.clone();
    for (&root, lang) in roots.iter().zip(["en", "tr", "TR", "en", "tr", "en"]) {
        f.doc.set_element_attribute(root, "lang", lang).unwrap();
    }
    f.doc.nodes[roots[3]].under_vertical_writing = true;
    f.doc.nodes[roots[5]].under_vertical_writing = true;
    IFC_ROOT_STYLES.set(0);
    assign(&mut f);
    let texts = line_texts(&f.doc);
    assert_eq!(texts.len(), 6);
    for ((_, lines), expected) in texts.iter().zip(["I", "İ", "İ", "I", "İ", "I"]) {
        assert_eq!(lines, &[expected]);
    }
    assert_eq!(IFC_ROOT_STYLES.get(), 3);
}

#[test]
fn plain_text_styles_resolve_language_once_on_a_miss() {
    use crate::layout::test_support::IFC_LANGUAGE_LOOKUPS;

    let mut f = repeated_text_styles(&["text-transform:uppercase"], 10);
    let roots = f.doc.nodes[f.root].children.clone();
    for (i, &root) in roots.iter().enumerate() {
        let lang = ["tr", "de", "en", "ja", "fr"][i % 5];
        f.doc.set_element_attribute(root, "lang", lang).unwrap();
    }
    IFC_LANGUAGE_LOOKUPS.set(0);
    assign(&mut f);
    assert_eq!(IFC_LANGUAGE_LOOKUPS.get(), roots.len());
    let texts = line_texts(&f.doc);
    for (i, (_, lines)) in texts.iter().enumerate() {
        assert_eq!(lines, &[if i % 5 == 0 { "İ" } else { "I" }]);
    }
}

#[test]
fn plain_text_styles_can_be_evicted_and_rebuilt() {
    use crate::layout::test_support::IFC_ROOT_STYLES;

    let mut f = repeated_text_styles(
        &[
            "text-transform:uppercase",
            "font-size:11px",
            "font-size:12px",
            "font-size:13px",
            "font-size:14px",
        ],
        2,
    );
    IFC_ROOT_STYLES.set(0);
    assign(&mut f);
    let texts = line_texts(&f.doc);
    assert_eq!(texts.len(), 10);
    assert_eq!(texts[5].1, ["I"]);
    assert!(IFC_ROOT_STYLES.get() > 5);
}

#[test]
fn plain_blocks_and_cells_skip_the_descendant_walk() {
    use crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS;

    let mut roots = Vec::new();
    let mut f = block_fixture("", |doc, root| {
        let block = doc.append_element(Some(root), "p", Some("display:block"));
        doc.append_text(block, "block");
        roots.push(block);
        let table = doc.append_element(Some(root), "table", Some("display:table"));
        let row = doc.append_element(Some(table), "tr", Some("display:table-row"));
        for (space, text) in [("pre", "  "), ("nowrap", "one two"), ("normal", "one two")] {
            let style = format!("display:table-cell;white-space:{space}");
            let cell = doc.append_element(Some(row), "td", Some(&style));
            doc.append_text(cell, text);
            roots.push(cell);
        }
    });
    enable(&mut f);
    IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.set(0);
    assign(&mut f);
    assert_eq!(IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.get(), 0);
    for (&root, text) in roots.iter().zip(["block", "  ", "one two", "one two"]) {
        let expected = super::super::projection::project_ifc_builder(
            &f.doc,
            &f.cascade,
            root,
            f.doc.font_collection().unwrap(),
            &Limits::default(),
        )
        .unwrap()
        .meta;
        let actual = f.doc.nodes[root].ifc.as_ref().unwrap();
        assert_eq!(actual.paragraph.text(), text);
        assert_eq!(actual.text_nowrap, expected.text_nowrap);
        assert_eq!(actual.nowrap, expected.nowrap);
    }
}

#[test]
fn split_text_keeps_its_projection_without_affecting_other_blocks() {
    use crate::layout::test_support::IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS;

    let mut f = block_fixture("", |doc, root| {
        for _ in 0..3 {
            let block = doc.append_element(Some(root), "p", Some("display:block"));
            doc.append_text(block, "abc def");
        }
    });
    enable(&mut f);
    let middle = f.doc.nodes[f.root].children[1];
    let split = f.doc.nodes[middle].children[0];
    f.doc.set_continuation_break(Some((split, 4)));
    IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.set(0);
    assign(&mut f);
    let mut cx = LayoutContext::new();
    for &root in &f.doc.nodes[f.root].children {
        let actual = f.doc.nodes[root].ifc.as_ref().unwrap();
        let lines =
            actual
                .paragraph
                .break_all(&mut cx, &actual.options, 600.0, &shodo::AtomicSizes::EMPTY);
        assert_eq!(lines.len(), if root == middle { 2 } else { 1 });
    }
    assert_eq!(IFC_CANDIDATE_BOX_MEMBERSHIP_STEPS.get(), 1);
}

#[test]
fn only_white_space_that_white_space_keeps_makes_a_root() {
    // CSS Text 3, 4.1 and CSS 2.1, 9.4.2: preserved white space forms a line
    // box, collapsible white space alone does not.
    let cases = [
        ("white-space:pre", "\n", true),
        ("white-space:pre", "  ", true),
        ("white-space:pre", "", false),
        ("white-space:pre-wrap", "\t", true),
        ("white-space:break-spaces", " ", true),
        ("white-space-collapse:preserve-spaces", " ", true),
        ("white-space:pre-line", "\n", true),
        ("white-space:pre-line", " \r ", true),
        ("white-space:pre-line", "  \t", false),
        ("white-space-collapse:discard", "\n", false),
        ("white-space:nowrap", "\n", false),
        ("", " \n\t\r\u{000c}", false),
    ];
    for (css, text, root) in cases {
        let mut fixture = block_fixture(css, |doc, root| {
            doc.append_text(root, text);
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert_eq!(is_root(&fixture, fixture.root), root, "{css} {text:?}");
    }
}

#[test]
fn hanging_punctuation_end_modes_and_combinations_keep_the_actual_ifc_path() {
    for css in [
        "force-end",
        "allow-end",
        "first last",
        "first force-end last",
        "first allow-end last",
    ] {
        let mut fixture = block_fixture(&format!("hanging-punctuation:{css}"), |doc, root| {
            let child = span(doc, root, "display:inline");
            doc.append_text(child, "aa,");
        });
        enable(&mut fixture);
        assign(&mut fixture);
        assert!(is_root(&fixture, fixture.root), "{css}");
    }
}

/// The text of each root's lines, by root, at a 50px line width.
fn line_texts(doc: &Document) -> Vec<(usize, Vec<String>)> {
    (0..doc.nodes.len())
        .filter_map(|idx| {
            let root = doc.nodes[idx].ifc.as_ref()?;
            let mut cx = shodo::LayoutContext::new();
            let lines =
                root.paragraph
                    .break_all(&mut cx, &root.options, 50.0, &shodo::AtomicSizes::EMPTY);
            let texts = lines
                .iter()
                .map(|line| line.text()[line.text_range()].trim_end().to_owned())
                .collect();
            Some((idx, texts))
        })
        .collect()
}

#[test]
fn a_document_that_keeps_its_paragraphs_reuses_them_in_the_next_pass() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Sequential));
    let built = line_texts(&fixture.doc);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
    assert_eq!(line_texts(&fixture.doc), built);
    assert_eq!(built.len(), 8);
    // The reused roots carry no lines of an earlier pass.
    assert!(
        fixture
            .doc
            .nodes
            .iter()
            .filter_map(|node| node.ifc.as_ref())
            .all(|root| root.lines.is_none())
    );
}

#[test]
fn paragraphs_are_not_kept_by_default() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    assign(&mut fixture);
    assign(&mut fixture);
    assert_ne!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
}

fn screen_layout(doc: &mut Document, width: f32) -> Result<(), LayoutError> {
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).unwrap();
    let mut page = raikiri_traits::PageBox::new();
    page.width = width;
    crate::layout_single_page(doc, &cascade, page)
}

fn shape_id(doc: &Document, root: usize) -> u64 {
    doc.nodes[root].ifc.as_ref().unwrap().paragraph.id()
}

#[test]
fn screen_inline_edits_keep_unrelated_runs_and_follow_style_changes() {
    let mut blocks = Vec::new();
    let mut fixture = block_fixture("", |doc, root| {
        for _ in 0..3 {
            let p = doc.append_element(Some(root), "p", Some("display:block"));
            doc.append_text(p, "prefix ");
            let span = doc.append_element(Some(p), "span", Some("letter-spacing:1px"));
            let inner = doc.append_element(Some(span), "i", Some("font-size:12px"));
            let text = doc.append_text(inner, "body");
            doc.append_text(p, " tail");
            blocks.push((p, span, text));
        }
    });
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let ids = |doc: &mut Document, width| {
        screen_layout(doc, width).unwrap();
        blocks
            .iter()
            .map(|&(p, _, _)| shape_id(doc, p))
            .collect::<Vec<_>>()
    };
    let original = ids(doc, 600.0);
    assert_eq!(ids(doc, 60.0), original);
    let (p, span, text) = blocks[1];
    doc.set_character_data(text, "changed").unwrap();
    let changed = ids(doc, 600.0);
    assert_eq!(original[0], changed[0]);
    assert_ne!(original[1], changed[1]);
    assert_eq!(original[2], changed[2]);
    assert_eq!(
        doc.nodes[p].ifc.as_ref().unwrap().paragraph.text(),
        "prefix changed tail"
    );
    doc.set_element_inline_style(span, Some("letter-spacing:2px".into()));
    let styled = ids(doc, 600.0);
    assert_ne!(styled[1], changed[1]);
    assert_eq!(styled[0], changed[0]);
    assert_eq!(styled, ids(doc, 600.0));
}

#[test]
fn screen_inline_hits_follow_font_changes_and_do_not_survive_a_sibling_failure() {
    let mut f = many_paragraphs(2);
    let doc = &mut f.doc;
    let root = f.root;
    let span = doc.append_element(Some(root), "span", None::<&str>);
    doc.append_text(span, "tail");
    let sibling = doc.nodes[doc.parent_of(root).unwrap()].children[1];
    let text = doc.nodes[sibling].children[0];
    let fonts = ahem_fonts();
    doc.set_font_collection_with_limits(
        fonts.clone(),
        Limits {
            max_shaped_glyphs: Some(32),
            ..Limits::default()
        },
    );
    screen_layout(doc, 600.0).unwrap();
    let original = shape_id(doc, root);
    screen_layout(doc, 200.0).unwrap();
    assert_eq!(shape_id(doc, root), original);

    fonts.register(NOTO_SANS_TEST.to_vec()).unwrap();
    screen_layout(doc, 600.0).unwrap();
    let updated = shape_id(doc, root);
    assert_ne!(updated, original);
    screen_layout(doc, 600.0).unwrap();
    assert_eq!(shape_id(doc, root), updated);

    doc.set_character_data(text, &"x".repeat(64)).unwrap();
    assert!(matches!(
        screen_layout(doc, 600.0),
        Err(LayoutError::IfcLimitExceeded { node, .. }) if node == sibling
    ));
    assert!(doc.nodes[root].ifc.is_none());
    doc.set_character_data(text, "fixed").unwrap();
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(shape_id(doc, root), updated);
    let recovered = shape_id(doc, root);
    screen_layout(doc, 600.0).unwrap();
    assert_eq!(shape_id(doc, root), recovered);

    doc.set_font_collection_with_limits(
        fonts,
        Limits {
            max_shaped_glyphs: Some(8),
            ..Limits::default()
        },
    );
    assert!(matches!(
        screen_layout(doc, 600.0),
        Err(LayoutError::IfcLimitExceeded { node, .. }) if node == root
    ));
}

#[test]
fn screen_inline_skips_only_paragraphs_that_have_generated_content() {
    let mut blocks = Vec::new();
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        ".front::before {content:'front '} .back::after {content:' back'}",
        "",
        |doc, root| {
            for _ in 0..3 {
                let p = doc.append_element(Some(root), "p", Some("display:block"));
                let span = doc.append_element(Some(p), "span", Some("display:inline"));
                doc.append_text(span, "item");
                blocks.push((p, span));
            }
        },
    );
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let ids = |doc: &mut Document| {
        screen_layout(doc, 600.0).unwrap();
        blocks
            .iter()
            .map(|&(p, _)| shape_id(doc, p))
            .collect::<Vec<_>>()
    };
    let text = |doc: &Document, i: usize| {
        doc.nodes[blocks[i].0]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph
            .text()
            .to_owned()
    };
    let initial = ids(doc);
    doc.set_element_attribute(blocks[0].0, "class", "front")
        .unwrap();
    doc.set_element_attribute(blocks[2].1, "class", "back")
        .unwrap();
    let generated = ids(doc);
    assert_eq!(text(doc, 0), "front item");
    assert_eq!(text(doc, 2), "item back");
    assert_ne!(generated[0], initial[0]);
    assert_ne!(generated[2], initial[2]);
    assert_eq!(generated[1], initial[1]);
    let same = ids(doc);
    assert_ne!(same[0], generated[0]);
    assert_ne!(same[2], generated[2]);
    assert_eq!(same[1], initial[1]);
    doc.set_element_attribute(blocks[0].0, "class", "").unwrap();
    doc.set_element_attribute(blocks[2].1, "class", "").unwrap();
    let cleared = ids(doc);
    assert_eq!(text(doc, 0), "item");
    assert_eq!(text(doc, 2), "item");
    assert_eq!(cleared[1], initial[1]);
    assert_eq!(ids(doc), cleared);
}

#[test]
fn screen_inline_recomputes_relative_offsets_and_breaks_on_a_hit() {
    let mut fixture = block_fixture("", |doc, root| {
        let span = doc.append_element(Some(root), "span", Some("position:relative;left:7px"));
        doc.append_text(span, "one two three four five six seven eight nine");
    });
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let root = fixture.root;
    let span = doc.nodes[root].children[0];
    screen_layout(doc, 700.0).unwrap();
    let before = doc.nodes[root].ifc.as_ref().unwrap();
    assert_eq!(before.relative_offset(span), Some((7.0, 0.0)));
    let old_lines = before.lines.as_ref().unwrap().lines.clone();
    let id = before.paragraph.id();

    doc.set_element_inline_style(span, Some("position:relative;left:25%".into()));
    screen_layout(doc, 100.0).unwrap();
    let after = doc.nodes[root].ifc.as_ref().unwrap();
    assert_eq!(after.paragraph.id(), id);
    let width = after.containing_width.unwrap();
    assert_eq!(after.relative_offset(span), Some((width * 0.25, 0.0)));
    assert!(after.lines.as_ref().unwrap().lines.len() > old_lines.len());
}

#[test]
fn screen_inline_boundaries_matter_even_with_identical_text_and_preorder() {
    let mut fixture = block_fixture("", |doc, root| {
        let span = doc.append_element(Some(root), "span", Some("letter-spacing:1px"));
        doc.append_text(span, "left");
        doc.append_text(root, "right");
    });
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let root = fixture.root;
    let span = doc.nodes[root].children[0];
    let right = doc.nodes[root].children[1];
    let shape = |doc: &mut Document| {
        screen_layout(doc, 100.0).unwrap();
        assert_eq!(
            doc.nodes[root].ifc.as_ref().unwrap().paragraph.text(),
            "leftright"
        );
        shape_id(doc, root)
    };
    let first = shape(doc);
    assert_eq!(first, shape(doc));
    doc.append_child(span, right).unwrap();
    let nested = shape(doc);
    assert_ne!(first, nested);
    assert_eq!(nested, shape(doc));
    doc.set_element_text_content(span, "leftright").unwrap();
    let replaced = shape(doc);
    assert_ne!(nested, replaced);
    assert_eq!(replaced, shape(doc));
}

#[test]
fn screen_inline_skips_non_text_inputs_and_variable_edges() {
    for (tag, css) in [
        ("span", "padding-left:3px"),
        ("span", "margin-right:10%"),
        ("span", "margin-left:max(0px, 1%)"),
        ("span", "display:inline-block"),
        ("span", "display:contents"),
        ("span", "float:left"),
        ("span", "position:absolute"),
        ("span", "font-variation-settings:'wght' -0"),
        ("br", ""),
        ("wbr", ""),
    ] {
        let mut fixture = block_fixture("", |doc, root| {
            doc.append_text(root, "before");
            let element = doc.append_element(Some(root), tag, Some(css));
            if tag == "span" {
                doc.append_text(element, "span");
            }
            doc.append_text(root, "after");
        });
        enable(&mut fixture);
        let doc = &mut fixture.doc;
        let root = fixture.root;
        screen_layout(doc, 600.0).unwrap();
        let initial = shape_id(doc, root);
        screen_layout(doc, 300.0).unwrap();
        assert_ne!(initial, shape_id(doc, root), "{tag} {css}");
    }
}

#[test]
fn editing_one_block_only_shapes_its_changed_text_again() {
    let mut fixture = many_paragraphs(3);
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let body = doc.parent_of(fixture.root).unwrap();
    let roots = doc.nodes[body].children.clone();
    let shape_ids = |doc: &mut Document| {
        screen_layout(doc, 600.0).unwrap();
        roots
            .iter()
            .map(|&id| shape_id(doc, id))
            .collect::<Vec<_>>()
    };
    let original = shape_ids(doc);
    let changed = doc.nodes[roots[1]].children[0];
    doc.set_character_data(changed, "changed").unwrap();
    let after = shape_ids(doc);
    assert_eq!(
        doc.nodes[roots[1]].ifc.as_ref().unwrap().paragraph.text(),
        "changed"
    );
    assert_ne!(after[1], original[1]);
    assert_eq!(after[0], original[0]);
    assert_eq!(after[2], original[2]);
}

#[test]
fn screen_table_edits_preserve_other_paragraphs_and_reflow_their_lines() {
    use crate::layout::test_support::IFC_PREPARED_INPUTS;

    for layout in ["auto", "fixed"] {
        let table = format!("display:table;width:100%;table-layout:{layout};border-spacing:0");
        let mut cells = Vec::new();
        let mut f = block_fixture(&table, |doc, root| {
            for _ in 0..3 {
                let row = doc.append_element(Some(root), "tr", Some("display:table-row"));
                for text in ["aa bb cc dd", "xx"] {
                    let cell = doc.append_element(Some(row), "td", Some("display:table-cell"));
                    doc.append_text(cell, text);
                    cells.push(cell);
                }
            }
        });
        enable(&mut f);
        let doc = &mut f.doc;
        doc.set_ifc_parallel_threshold(2);
        let render = |doc: &mut Document, width, count| {
            IFC_PREPARED_INPUTS.set(0);
            screen_layout(doc, width).unwrap();
            assert_eq!(IFC_PREPARED_INPUTS.get(), count, "{layout}");
            cells
                .iter()
                .map(|&id| shape_id(doc, id))
                .collect::<Vec<_>>()
        };
        let initial = render(doc, 400.0, 6);
        let first = cells[0];
        let wide = doc.nodes[first].ifc_lines().unwrap().to_vec();
        assert_eq!(wide.len(), 1);
        assert_eq!(render(doc, 80.0, 0), initial);
        assert!(doc.nodes[first].ifc_lines().unwrap().len() > wide.len());
        assert_eq!(render(doc, 400.0, 0), initial);
        assert_eq!(doc.nodes[first].ifc_lines().unwrap().len(), wide.len());
        let last = cells[5];
        let text = doc.nodes[last].children[0];
        doc.set_character_data(text, &"x".repeat(32)).unwrap();
        let edited = render(doc, 400.0, 1);
        assert_eq!(&edited[..5], &initial[..5]);
        assert_ne!(edited[5], initial[5]);
        let lines = doc.nodes[first].ifc_lines().unwrap();
        assert_eq!(lines.len() > 1, layout == "auto");
        assert_eq!(wide[0].text(), "aa bb cc dd");
        doc.set_element_text_content(last, "x".repeat(32)).unwrap();
        assert_ne!(text, doc.nodes[last].children[0]);
        let replaced = render(doc, 400.0, 1);
        assert_eq!(&replaced[..5], &edited[..5]);
        assert_ne!(replaced[5], edited[5]);
    }
}

#[test]
fn collapsed_cell_borders_reflow_retained_text_across_an_anonymous_cell() {
    let (mut first, mut between, mut last) = (0, 0, 0);
    let mut f = block_fixture(
        "display:table;table-layout:fixed;width:100%;border-collapse:collapse",
        |doc, root| {
            let row = doc.append_element(Some(root), "tr", Some("display:table-row"));
            first = doc.append_element(Some(row), "td", Some("display:table-cell"));
            doc.append_text(first, "aa bb cc dd");
            between = doc.append_text(row, "xx");
            last = doc.append_element(Some(row), "td", Some("display:table-cell"));
            doc.append_text(last, "yy");
        },
    );
    enable(&mut f);
    let doc = &mut f.doc;
    let render = |doc: &mut Document| {
        screen_layout(doc, 360.0).unwrap();
        assert!(doc.anonymous_cell_of(between).is_some());
        (shape_id(doc, first), shape_id(doc, last))
    };
    let original = render(doc);
    assert_eq!(doc.nodes[first].ifc_lines().unwrap().len(), 1);
    doc.set_element_inline_style(
        first,
        Some("display:table-cell;border-right:36px solid".into()),
    );
    doc.set_element_inline_style(last, Some("display:table-cell;font-size:16px".into()));
    let edited = render(doc);
    assert_eq!(edited.0, original.0);
    assert_ne!(edited.1, original.1);
    assert!(doc.nodes[first].ifc_lines().unwrap().len() > 1);
    doc.set_element_inline_style(first, Some("display:table-cell".into()));
    assert_eq!(render(doc), edited);
    assert_eq!(doc.nodes[first].ifc_lines().unwrap().len(), 1);
}

#[test]
fn screen_reuse_only_queues_new_text_inputs() {
    use crate::layout::test_support::{
        IFC_PREPARED_INPUTS, IFC_PREPARED_STYLES, IFC_ROOT_BUILDERS,
    };

    let mut fixture = many_paragraphs(64);
    enable(&mut fixture);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    let body = doc.parent_of(root).unwrap();
    let changed = doc.nodes[body].children[31];
    let text = doc.nodes[changed].children[0];
    let count = |doc: &mut Document| {
        IFC_PREPARED_INPUTS.set(0);
        IFC_PREPARED_STYLES.set(0);
        IFC_ROOT_BUILDERS.set(0);
        screen_layout(doc, 600.0).unwrap();
        assert_eq!(IFC_ROOT_BUILDERS.get(), 0);
        assert_eq!(
            IFC_PREPARED_STYLES.get() == 0,
            IFC_PREPARED_INPUTS.get() == 0
        );
        IFC_PREPARED_INPUTS.get()
    };
    assert_eq!(count(doc), 64);
    let old = shape_id(doc, changed);
    doc.set_character_data(text, "edited").unwrap();
    assert_eq!(count(doc), 1);
    assert_ne!(shape_id(doc, changed), old);
    let edited = shape_id(doc, changed);
    doc.set_element_inline_style(
        changed,
        Some("display:block;font:10px Ahem;line-height:10px;text-indent:17px".into()),
    );
    assert_eq!(count(doc), 0);
    assert_eq!(shape_id(doc, changed), edited);
}

#[test]
fn screen_reuse_observes_first_line_opacity_in_the_public_pseudo_map() {
    use raikiri_style::{ComputedValues, PseudoElem, PseudoValueArc, StyleNodeId};

    let mut f = block_fixture("", |doc, root| {
        let block = doc.append_element(Some(root), "p", Some("display:block"));
        doc.append_text(block, "line");
    });
    enable(&mut f);
    let block = f.doc.nodes[f.root].children[0];
    let mut style = ComputedValues::initial();
    style.opacity = 0.5;
    f.cascade.pseudo.insert(
        (StyleNodeId::new(f.root as u64), PseudoElem::FirstLine),
        PseudoValueArc::new(style),
    );
    assert!(!f.cascade.has_first_line_styles());
    crate::layout_single_page(&mut f.doc, &f.cascade, raikiri_traits::PageBox::new()).unwrap();
    assert_eq!(
        f.doc.nodes[block].ifc.as_ref().unwrap().first_line_opacity,
        Some(0.5)
    );
}

#[test]
fn screen_reuse_respects_descendants_of_low_level_text_nodes() {
    let mut f = block_fixture("", |doc, root| {
        let text = doc.append_text(root, "outer");
        let block = doc.append_element(Some(text), "p", Some("display:block"));
        doc.append_text(block, "inner");
    });
    enable(&mut f);
    let text = f.doc.nodes[f.root].children[0];
    let block = f.doc.nodes[text].children[0];
    screen_layout(&mut f.doc, 600.0).unwrap();
    assert!(is_root(&f, f.root));
    assert!(!is_root(&f, block));
}

#[test]
fn screen_reuse_matches_the_full_projection_for_text_block_metadata() {
    for css in [
        "text-align:right;text-indent:10%;white-space:pre-wrap",
        "overflow:hidden;white-space:nowrap;text-overflow:ellipsis;width:10px",
        "line-clamp:1;overflow:hidden;position:fixed",
        "writing-mode:vertical-rl;height:40px;direction:rtl",
    ] {
        let mut f = block_fixture(css, |doc, root| {
            doc.append_text(root, "one two three");
        });
        enable(&mut f);
        let root = f.root;
        let expected = super::super::projection::project_ifc_builder(
            &f.doc,
            &f.cascade,
            root,
            f.doc.font_collection().unwrap(),
            &Limits::default(),
        )
        .unwrap()
        .meta;
        let mut id = None;
        for width in [600.0, 100.0] {
            screen_layout(&mut f.doc, width).unwrap();
            let actual = f.doc.nodes[root].ifc.as_ref().unwrap();
            assert_eq!(
                *id.get_or_insert(actual.paragraph.id()),
                actual.paragraph.id()
            );
            assert_eq!(actual.options, expected.options);
            assert_eq!(actual.indent, expected.indent);
            assert_eq!(actual.writing_mode, expected.writing_mode);
            assert_eq!(actual.rtl, expected.rtl);
            assert_eq!(actual.fixed, expected.fixed);
            assert_eq!(actual.ellipsis, expected.ellipsis);
            assert_eq!(actual.line_clamp, expected.line_clamp);
            assert_eq!(actual.nowrap, expected.nowrap);
            assert_eq!(actual.text_nowrap, expected.text_nowrap);
        }
    }
}

#[test]
fn screen_reuse_tracks_a_moved_block_when_most_of_its_siblings_change() {
    let mut fixture = many_paragraphs(5);
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let body = doc.parent_of(fixture.root).unwrap();
    let roots = doc.nodes[body].children.clone();
    doc.set_element_inline_style(
        roots[2],
        Some("display:block;font:10px Ahem;vertical-align:3px".into()),
    );
    screen_layout(doc, 600.0).unwrap();
    let original = roots
        .iter()
        .map(|&idx| shape_id(doc, idx))
        .collect::<Vec<_>>();

    // The one hit moves before all the misses in document order and
    // remains between misses in node order. New data must follow each node.
    doc.pre_insert(body, roots[2], Some(roots[0])).unwrap();
    for i in [4, 3, 1, 0] {
        let text = doc.nodes[roots[i]].children[0];
        doc.set_character_data(text, &format!("edited {i}"))
            .unwrap();
    }
    screen_layout(doc, 600.0).unwrap();
    assert_eq!(doc.nodes[body].children[0], roots[2]);
    assert_eq!(shape_id(doc, roots[2]), original[2]);
    let moved = doc.nodes[roots[2]].layout.location.y;
    let mut updated = Vec::new();
    for (i, &root) in roots.iter().enumerate() {
        let id = shape_id(doc, root);
        updated.push(id);
        if i != 2 {
            assert_ne!(id, original[i]);
            assert_eq!(
                doc.nodes[root].ifc.as_ref().unwrap().paragraph.text(),
                format!("edited {i}")
            );
            assert!(doc.nodes[root].layout.location.y > moved);
        }
    }
    screen_layout(doc, 100.0).unwrap();
    for (&root, id) in roots.iter().zip(updated) {
        assert_eq!(shape_id(doc, root), id);
    }
}

#[test]
fn screen_reuse_keeps_the_source_identity_and_recomputes_lines() {
    let mut fixture = many_paragraphs(2);
    enable(&mut fixture);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    screen_layout(doc, 600.0).unwrap();
    let id = shape_id(doc, root);
    let wide = doc.nodes[root].ifc_lines().unwrap().to_vec();
    screen_layout(doc, 60.0).unwrap();
    assert_eq!(id, shape_id(doc, root));
    assert!(doc.nodes[root].ifc_lines().unwrap().len() > wide.len());
    let child = doc.nodes[root].children[0];
    doc.set_character_data(child, "aa  bb cc dd ee ff").unwrap();
    screen_layout(doc, 600.0).unwrap();
    let collapsed = shape_id(doc, root);
    assert_ne!(collapsed, id);
    doc.set_element_text_content(root, "aa  bb cc dd ee ff")
        .unwrap();
    assert_ne!(doc.nodes[root].children[0], child);
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(collapsed, shape_id(doc, root));
    assert_eq!(wide[0].text(), "aa bb cc dd ee ff");
}

#[test]
fn screen_reuse_preserves_the_authored_variation_bits() {
    let mut fixture = many_paragraphs(2);
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let root = fixture.root;
    let axis = |doc: &Document| {
        doc.nodes[root].ifc_lines().unwrap()[0]
            .fragments()
            .find_map(|f| match f {
                shodo::Fragment::GlyphRun(run) => Some(run.variations()[0].value.to_bits()),
                _ => None,
            })
            .unwrap()
    };
    for value in ["0", "-0", "0"] {
        doc.set_element_inline_style(
            root,
            Some(
                format!("display:block;font:10px Ahem;font-variation-settings:'TEST' {value}")
                    .into(),
            ),
        );
        screen_layout(doc, 600.0).unwrap();
        assert_eq!(axis(doc), value.parse::<f32>().unwrap().to_bits());
    }
}

#[test]
fn screen_reuse_is_dropped_with_explicit_retention_and_excludes_windows() {
    let mut fixture = many_paragraphs(2);
    enable(&mut fixture);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    doc.set_ifc_retain_paragraphs(true);
    screen_layout(doc, 600.0).unwrap();
    let first = shape_id(doc, root);
    doc.set_ifc_retain_paragraphs(false);
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(shape_id(doc, root), first);
    let mut window = doc
        .extract_continuation((0..doc.node_count()).collect())
        .unwrap();
    screen_layout(&mut window, 600.0).unwrap();
    let id = shape_id(&window, root);
    screen_layout(&mut window, 600.0).unwrap();
    assert_ne!(id, shape_id(&window, root));
}

#[test]
fn screen_reuse_does_not_cross_a_paged_layout() {
    let mut fixture = many_paragraphs(2);
    enable(&mut fixture);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    screen_layout(doc, 600.0).unwrap();
    let screen = shape_id(doc, root);
    let first_line = doc.nodes[root].ifc_lines().unwrap()[0].clone();
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).unwrap();
    let page = crate::layout::test_support::page_box_800x600();
    crate::layout_pages(doc, &cascade, page).unwrap();
    let paged = shape_id(doc, root);
    assert_ne!(screen, paged);
    assert!(doc.ifc.as_ref().unwrap().screen.is_none());
    screen_layout(doc, 600.0).unwrap();
    let current = shape_id(doc, root);
    assert_ne!(screen, current);
    assert_ne!(paged, current);
    screen_layout(doc, 220.0).unwrap();
    assert_eq!(current, shape_id(doc, root));
    assert_eq!(first_line.text(), "aa bb cc dd ee ff");
}

#[test]
fn screen_reuse_applies_the_current_indent() {
    let mut fixture = many_paragraphs(1);
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let root = fixture.root;
    let mut initial = None;
    for indent in [0, 30, 0] {
        doc.set_element_inline_style(
            root,
            Some(format!("display:block;font:10px Ahem;text-indent:{indent}px").into()),
        );
        screen_layout(doc, 600.0).unwrap();
        let id = shape_id(doc, root);
        assert_eq!(*initial.get_or_insert(id), id);
        let start = doc.nodes[root].ifc_lines().unwrap()[0]
            .fragments()
            .find_map(|f| match f {
                shodo::Fragment::GlyphRun(run) => Some(run.inline_start()),
                _ => None,
            })
            .unwrap();
        assert_eq!(start, indent as f32);
    }
}

#[test]
fn screen_reuse_reports_the_first_failed_shape_without_publishing_hits() {
    for parallel in [false, true] {
        let mut fixture = many_paragraphs(40);
        let doc = &mut fixture.doc;
        let body = doc.parent_of(fixture.root).unwrap();
        let roots = doc.nodes[body].children.clone();
        doc.set_font_collection_with_limits(
            ahem_fonts(),
            Limits {
                max_shaped_glyphs: Some(32),
                ..Limits::default()
            },
        );
        doc.set_ifc_parallel_build(parallel);
        doc.set_ifc_parallel_threshold(2);
        screen_layout(doc, 600.0).unwrap();
        let original = shape_id(doc, roots[0]);
        for index in [29, 7] {
            let child = doc.nodes[roots[index]].children[0];
            doc.set_character_data(child, &"a".repeat(64)).unwrap();
        }
        let failure = screen_layout(doc, 600.0);
        assert!(
            matches!(failure, Err(LayoutError::IfcLimitExceeded { node, .. }) if node == roots[7])
        );
        assert!(roots.iter().all(|&id| doc.nodes[id].ifc.is_none()));
        for index in [7, 29] {
            let child = doc.nodes[roots[index]].children[0];
            doc.set_character_data(child, "fixed").unwrap();
        }
        screen_layout(doc, 600.0).unwrap();
        assert_ne!(original, shape_id(doc, roots[0]));
    }
}

#[test]
fn screen_reuse_does_not_publish_a_pass_that_crossed_a_font_update() {
    let mut fixture = many_paragraphs(1);
    enable(&mut fixture);
    let fonts = fixture.doc.font_collection().unwrap().clone();
    let mut saved = ScreenParagraphs::default();
    let mut cx = LayoutContext::new();
    for pass_number in 0..3 {
        let mut pass = saved.begin(&fonts, true).unwrap();
        if pass_number == 0 {
            // The paragraph itself will be tagged with the new generation.
            fonts.register(NOTO_SANS_TEST.to_vec()).unwrap();
        }
        let source = SingleText::find(&fixture.doc, &fixture.cascade, fixture.root).unwrap();
        let projected = source
            .project(
                &fixture.doc,
                &fixture.cascade,
                &fonts,
                &Limits::default(),
                &mut TextStyles::default(),
                Some(&mut pass),
            )
            .unwrap();
        assert_eq!(projected.is_none(), pass_number == 2);
        if let Some(projected) = projected {
            let built = projected.build(&mut cx, &fonts).unwrap();
            assert!(!built.paragraph.font_is_stale());
            saved = pass.inputs.finish(&mut vec![(fixture.root, built)], &fonts);
        }
    }
}

#[test]
fn screen_reuse_scopes_generated_content_to_its_owner() {
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        ".label::before {content:attr(title)} .label::after {content:'!'}",
        "",
        |doc, root| {
            for text in ["a", "b", "c"] {
                let p = doc.append_element(Some(root), "p", Some("display:block"));
                doc.append_text(p, text);
            }
        },
    );
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let roots = doc.nodes[fixture.root].children.clone();
    let ids = |doc: &mut Document| {
        screen_layout(doc, 600.0).unwrap();
        roots.iter().map(|&i| shape_id(doc, i)).collect::<Vec<_>>()
    };
    let original = ids(doc);
    doc.set_element_attribute(roots[0], "title", "first")
        .unwrap();
    doc.set_element_attribute(roots[0], "class", "label")
        .unwrap();
    let first = ids(doc);
    assert_eq!(first[1..], original[1..]);
    assert_ne!(first[0], original[0]);
    assert_eq!(
        doc.nodes[roots[0]].ifc.as_ref().unwrap().paragraph.text(),
        "firsta!"
    );
    doc.set_element_attribute(roots[0], "title", "next")
        .unwrap();
    let text = doc.nodes[roots[1]].children[0];
    doc.set_character_data(text, "edit").unwrap();
    let second = ids(doc);
    assert_ne!(first[0], second[0]);
    assert_ne!(first[1], second[1]);
    assert_eq!(first[2], second[2]);
    assert_eq!(
        doc.nodes[roots[0]].ifc.as_ref().unwrap().paragraph.text(),
        "nexta!"
    );
    doc.set_element_attribute(roots[0], "class", "").unwrap();
    doc.set_element_attribute(roots[2], "class", "label")
        .unwrap();
    let third = ids(doc);
    assert_eq!(third[1], second[1]);
    assert_ne!(third[2], second[2]);
    assert_eq!(
        doc.nodes[roots[0]].ifc.as_ref().unwrap().paragraph.text(),
        "a"
    );
    assert_eq!(
        doc.nodes[roots[2]].ifc.as_ref().unwrap().paragraph.text(),
        "c!"
    );
    let fourth = ids(doc);
    assert_eq!(third[..2], fourth[..2]);
    assert_ne!(third[2], fourth[2]);
}

#[test]
fn screen_reuse_updates_a_counter_read_on_a_later_sibling() {
    let mut source = 0;
    let mut label = 0;
    let mut other = 0;
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        "h2::before {content:counter(n)}",
        "counter-reset:n 2",
        |doc, root| {
            source = doc.append_element(Some(root), "p", Some("display:block;counter-increment:n"));
            doc.append_text(source, "start");
            label = doc.append_element(Some(root), "h2", Some("display:block"));
            doc.append_text(label, "heading");
            other = doc.append_element(Some(root), "p", Some("display:block"));
            doc.append_text(other, "body");
        },
    );
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let layout = |doc: &mut Document, heading| {
        screen_layout(doc, 600.0).unwrap();
        assert_eq!(
            doc.nodes[label].ifc.as_ref().unwrap().paragraph.text(),
            heading
        );
        [source, label, other].map(|node| shape_id(doc, node))
    };
    let before = layout(doc, "3heading");
    doc.set_element_inline_style(source, Some("display:block;counter-increment:n 5".into()));
    let after = layout(doc, "7heading");
    assert_eq!(before[0], after[0]);
    assert_ne!(before[1], after[1]);
    assert_eq!(before[2], after[2]);
}

#[test]
fn screen_reuse_excludes_inherited_first_line_and_letter() {
    for selector in ["::first-letter", "::first-line"] {
        let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
            &format!("div{selector} {{font-size:20px}}"),
            "",
            |doc, root| {
                let p = doc.append_element(Some(root), "p", Some("display:block"));
                doc.append_text(p, "alpha");
            },
        );
        enable(&mut fixture);
        let doc = &mut fixture.doc;
        let p = doc.nodes[fixture.root].children[0];
        screen_layout(doc, 600.0).unwrap();
        let first = shape_id(doc, p);
        screen_layout(doc, 600.0).unwrap();
        assert_ne!(first, shape_id(doc, p));
    }
}

#[test]
fn screen_reuse_stops_when_a_pseudo_element_supplies_text() {
    let mut fixture = crate::layout::ifc::test_support::sheet_fixture(
        ".label::before {content:'new '}",
        "",
        |doc, root| {
            doc.append_text(root, "label");
        },
    );
    enable(&mut fixture);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    screen_layout(doc, 600.0).unwrap();
    let original = shape_id(doc, root);
    doc.set_element_attribute(root, "class", "label").unwrap();
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(shape_id(doc, root), original);
    assert!(
        doc.nodes[root]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph
            .text()
            .starts_with("new ")
    );
}

#[test]
fn screen_reuse_tracks_font_layers_generations_and_limits() {
    let mut fixture = many_paragraphs(1);
    let root = fixture.root;
    let doc = &mut fixture.doc;
    let fonts = ahem_fonts();
    doc.set_font_collection(fonts.clone());
    screen_layout(doc, 600.0).unwrap();
    let id = shape_id(doc, root);
    doc.set_font_collection(fonts.clone());
    screen_layout(doc, 600.0).unwrap();
    assert_eq!(id, shape_id(doc, root));
    fonts.register(NOTO_SANS_TEST.to_vec()).unwrap();
    screen_layout(doc, 600.0).unwrap();
    let updated = shape_id(doc, root);
    assert_ne!(updated, id);
    let other = ahem_fonts();
    doc.set_font_collection(other.clone());
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(updated, shape_id(doc, root));
    doc.set_font_collection_with_limits(
        other,
        Limits {
            max_text_bytes: Some(1),
            ..Limits::default()
        },
    );
    assert!(matches!(
        screen_layout(doc, 600.0),
        Err(LayoutError::IfcLimitExceeded { .. })
    ));
}

#[test]
fn screen_reuse_checks_inherited_language_styles_and_structure() {
    let mut fixture = many_paragraphs(3);
    enable(&mut fixture);
    let doc = &mut fixture.doc;
    let body = doc.parent_of(fixture.root).unwrap();
    let roots = doc.nodes[body].children.clone();
    let middle = roots[1];
    let last = roots[2];
    screen_layout(doc, 600.0).unwrap();
    let id = shape_id(doc, middle);
    doc.set_element_attribute(body, "lang", "tr").unwrap();
    screen_layout(doc, 600.0).unwrap();
    let changed = shape_id(doc, middle);
    assert_ne!(changed, id);
    let unchanged = shape_id(doc, last);
    doc.set_element_inline_style(middle, Some("display:block;font:20px Ahem".into()));
    screen_layout(doc, 600.0).unwrap();
    let styled = shape_id(doc, middle);
    assert_ne!(styled, changed);
    assert_eq!(shape_id(doc, last), unchanged);
    doc.append_text(middle, " more");
    screen_layout(doc, 600.0).unwrap();
    assert_ne!(shape_id(doc, middle), styled);
    assert_eq!(shape_id(doc, last), unchanged);
    assert!(
        doc.nodes[middle]
            .ifc
            .as_ref()
            .unwrap()
            .paragraph
            .text()
            .ends_with(" more")
    );
    doc.pre_remove(body, middle).unwrap();
    screen_layout(doc, 600.0).unwrap();
    assert_eq!(shape_id(doc, last), unchanged);
}

#[test]
fn turning_retention_off_drops_the_kept_paragraphs() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(false);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    assert_ne!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
}

#[test]
fn a_mutation_of_the_document_drops_the_kept_paragraphs() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    let text = fixture.doc.nodes[fixture.root].children[0];
    fixture
        .doc
        .set_character_data(text, "zz yy xx ww vv uu")
        .expect("text node");
    assign(&mut fixture);
    assert_ne!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
    let (_, lines) = line_texts(&fixture.doc)
        .into_iter()
        .find(|(idx, _)| *idx == fixture.root)
        .expect("root");
    assert_eq!(lines.first().map(String::as_str), Some("zz yy"));
}

#[test]
fn retained_paragraphs_follow_the_values_of_target_counters() {
    use crate::layout::ifc::test_support::sheet_fixture;

    let make = || {
        let mut fixture = sheet_fixture(
            "div::after {content:target-counter('#ref', page)} \
             p::after {content:target-counters('#ref', part, '.')}",
            "",
            |doc, root| {
                doc.append_text(root, "page");
                let body = doc.parent_of(root).unwrap();
                let p = doc.append_element(Some(body), "p", Some("display:block"));
                doc.append_text(p, "part");
            },
        );
        enable(&mut fixture);
        fixture
    };
    let mut fixture = make();
    fixture.doc.set_ifc_retain_paragraphs(true);
    for (page, expected, retained) in [
        (None, "page", false),
        (Some(2), "page2", false),
        (Some(2), "page2", true),
        (Some(13), "page13", false),
        (None, "page", false),
    ] {
        let values = page.map(|n| {
            let mut values = crate::TargetValues::new();
            values.insert("ref", "page", vec![n]);
            values.insert("ref", "part", vec![1, n]);
            std::sync::Arc::new(values)
        });
        fixture.doc.set_target_values(values.clone());
        assign(&mut fixture);
        let root = fixture.doc.nodes[fixture.root].ifc.as_ref().unwrap();
        assert_eq!(root.paragraph.text(), expected);
        assert_eq!(
            fixture.doc.ifc_last_build() == Some(IfcBuildMode::Retained),
            retained
        );
        let mut fresh = make();
        fresh.doc.set_target_values(values);
        assign(&mut fresh);
        assert_eq!(assigned_signature(&fixture), assigned_signature(&fresh));
    }
}

#[test]
fn another_element_cascade_builds_the_paragraphs_again() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    let rules = raikiri_style::build_rule_tree(&fixture.doc);
    fixture.cascade = raikiri_style::cascade(&fixture.doc, &rules).expect("cascade");
    assign(&mut fixture);
    assert_ne!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
}

#[test]
fn a_new_page_context_keeps_the_paragraphs() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    let page = fixture.cascade.page.clone();
    fixture.cascade.replace_page(page);
    assign(&mut fixture);
    assert_eq!(fixture.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
}

#[test]
fn a_clone_does_not_keep_the_paragraphs() {
    let mut fixture = many_paragraphs(8);
    enable(&mut fixture);
    fixture.doc.set_ifc_retain_paragraphs(true);
    assign(&mut fixture);
    let mut clone = fixture.doc.clone();
    assign_ifc_roots(&mut clone, &fixture.cascade).expect("assign");
    assert_ne!(clone.ifc_last_build(), Some(IfcBuildMode::Retained));
}

#[test]
fn retained_paragraphs_follow_both_font_generations() {
    for document_face in [false, true] {
        let make = || {
            block_fixture("font-family:'Noto Sans Test',Ahem", |doc, root| {
                doc.append_text(root, "aa \u{0e70} bb");
            })
        };
        let mut f = make();
        let shared = ahem_fonts();
        let fonts = shodo::font::FontCollection::for_document(&shared, &Limits::default());
        f.doc.set_font_collection(fonts.clone());
        f.doc.set_ifc_retain_paragraphs(true);
        assign(&mut f);
        let old = assigned_signature(&f);
        assign(&mut f);
        assert_eq!(f.doc.ifc_last_build(), Some(IfcBuildMode::Retained));

        let changed = if document_face { &fonts } else { &shared };
        changed.register(NOTO_SANS_TEST.to_vec()).unwrap();
        let mut fresh = make();
        fresh.doc.set_font_collection(fonts);
        let expected = signature(fresh, false);
        assert_ne!(old, expected);
        assign(&mut f);
        assert_eq!(assigned_signature(&f), expected);
        assert_ne!(f.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
        assign(&mut f);
        assert_eq!(f.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
    }
}

#[test]
fn transferred_paragraphs_require_the_original_font_layer() {
    let mut f = many_paragraphs(1);
    enable(&mut f);
    f.doc.set_ifc_retain_paragraphs(true);
    assign(&mut f);
    // A page placement probe hands its paragraphs to the first layout.
    let state = f.doc.ifc.as_mut().unwrap();
    let saved = state.retained.take().unwrap();
    let generation = state.fonts.generations();
    let replacement = ahem_fonts();
    assert_eq!(replacement.generations(), generation);
    f.doc.set_font_collection(replacement);
    f.doc.ifc.as_mut().unwrap().retained = Some(saved);
    assign(&mut f);
    assert_ne!(f.doc.ifc_last_build(), Some(IfcBuildMode::Retained));
}

#[test]
fn inheriting_paragraphs_without_fonts_does_nothing() {
    let f = many_paragraphs(1);
    let ids = (0..f.doc.node_count()).collect::<Vec<_>>();
    let mut next = f.doc.extract_continuation(ids.clone()).unwrap();
    let styles = f.cascade.extract(&ids);
    next.inherit_continuation_paragraphs(&styles, &f.doc, &f.cascade);
    next.inherit_continuation_spans(&styles, &f.doc, &f.cascade);
    assert!(next.ifc.is_none());
    next.set_font_collection(ahem_fonts());
    next.inherit_continuation_paragraphs(&styles, &f.doc, &f.cascade);
    next.inherit_continuation_spans(&styles, &f.doc, &f.cascade);
    assert!(next.ifc.as_ref().unwrap().window_paragraphs.is_none());
}

#[test]
fn continuation_requires_matching_source_fonts_and_limits() {
    let mut f = many_paragraphs(1);
    let fonts = ahem_fonts();
    f.doc.set_font_collection(fonts.clone());
    assign(&mut f);
    let ids = (0..f.doc.node_count()).collect::<Vec<_>>();
    let styles = f.cascade.extract(&ids);
    for spans in [false, true] {
        let shares = |source: &Document, target, limits| {
            let mut next = source.extract_continuation(ids.clone()).unwrap();
            next.set_font_collection_with_limits(target, limits);
            if spans {
                next.inherit_continuation_spans(&styles, source, &f.cascade);
            } else {
                next.inherit_continuation_paragraphs(&styles, source, &f.cascade);
            }
            next.ifc.as_ref().unwrap().window_paragraphs.is_some()
        };
        let source = f.doc.clone();
        assert!(shares(&source, fonts.clone(), Limits::default()));
        let other = ahem_fonts();
        assert_eq!(other.generations(), fonts.generations());
        assert!(!shares(&source, other, Limits::default()));
        let limits = Limits {
            max_text_bytes: Some(1),
            ..Limits::default()
        };
        assert!(!shares(&source, fonts.clone(), limits));
        let mut replaced = source;
        replaced.set_font_collection(fonts.clone());
        assert!(!shares(&replaced, fonts.clone(), Limits::default()));
    }
}

#[test]
fn continuation_rejects_a_pass_that_crossed_a_font_update() {
    let mut f = many_paragraphs(1);
    let fonts = ahem_fonts();
    f.doc.set_font_collection(fonts.clone());
    assign(&mut f);
    let mut source = f.doc.clone();
    fonts.register(NOTO_SANS_TEST.to_vec()).unwrap();
    assign(&mut f);
    // Model a paragraph stamped after registration in a pass that began
    // before it. Its own generation check alone would permit reuse.
    let root = source.nodes[f.root].ifc.as_mut().unwrap();
    root.paragraph = f.doc.nodes[f.root].ifc.as_ref().unwrap().paragraph.clone();
    assert!(!root.paragraph.font_is_stale());
    let ids = (0..source.node_count()).collect::<Vec<_>>();
    let styles = f.cascade.extract(&ids);
    let mut next = source.extract_continuation(ids).unwrap();
    next.inherit_continuation_paragraphs(&styles, &source, &f.cascade);
    next.inherit_continuation_spans(&styles, &source, &f.cascade);
    assert!(next.ifc.as_ref().unwrap().window_paragraphs.is_none());
}

#[test]
fn inherited_paragraphs_recheck_fonts_between_transfer_and_layout() {
    for spans in [false, true] {
        let mut f = many_paragraphs(1);
        let fonts = ahem_fonts();
        f.doc.set_font_collection(fonts.clone());
        assign(&mut f);
        let ids = (0..f.doc.node_count()).collect::<Vec<_>>();
        let styles = f.cascade.extract(&ids);
        let mut next = f.doc.extract_continuation(ids).unwrap();
        if spans {
            next.inherit_continuation_spans(&styles, &f.doc, &f.cascade);
        } else {
            next.inherit_continuation_paragraphs(&styles, &f.doc, &f.cascade);
        }
        let state = next.ifc.as_ref().unwrap();
        let shared = &state.window_paragraphs.as_ref().unwrap().paragraphs;
        let id = shared[f.root].as_ref().unwrap().id();
        fonts.register(NOTO_SANS_TEST.to_vec()).unwrap();
        crate::layout::apply_computed_to_style(&mut next, &styles).unwrap();
        let actual = &next.nodes[f.root].ifc.as_ref().unwrap().paragraph;
        assert!(!actual.font_is_stale());
        assert_ne!(actual.id(), id);
    }
}

#[test]
fn continuation_paragraphs_share_only_matching_text_sources() {
    let mut fixture = block_fixture("", |doc, root| {
        doc.append_text(root, "aa bb cc");
    });
    enable(&mut fixture);
    let ids = (0..fixture.doc.node_count()).collect::<Vec<_>>();
    let mut first = fixture.doc.extract_continuation(ids.clone()).unwrap();
    let cascade = fixture.cascade.extract(&ids);
    crate::layout::apply_computed_to_style(&mut first, &cascade).unwrap();
    let root = fixture.root;
    let paragraph = |doc: &Document| doc.nodes[root].ifc.as_ref().unwrap().paragraph.id();
    let mut next = fixture.doc.extract_continuation(ids.clone()).unwrap();
    let next_style = fixture.cascade.extract(&ids);
    next.inherit_continuation_paragraphs(&next_style, &first, &cascade);
    #[cfg(feature = "rendering-diagnostics")]
    let previous = crate::rendering_diagnostics::replace(Some(Default::default()));
    crate::layout::apply_computed_to_style(&mut next, &next_style).unwrap();
    #[cfg(feature = "rendering-diagnostics")]
    {
        let work = crate::rendering_diagnostics::replace(previous).unwrap();
        assert_eq!((work.paragraphs, work.shaped_chars), (0, 0));
    }
    assert_eq!(paragraph(&first), paragraph(&next));

    let mut rtl = fixture.cascade.extract(&ids);
    rtl.computed[root].direction = raikiri_style::property::Direction::Rtl;
    for seed in [&rtl, &next_style] {
        let mut restyled = fixture.doc.extract_continuation(ids.clone()).unwrap();
        restyled.inherit_continuation_paragraphs(seed, &first, &cascade);
        crate::layout::apply_computed_to_style(&mut restyled, &rtl).unwrap();
        assert_ne!(paragraph(&first), paragraph(&restyled));
    }

    let mut translated = fixture.doc.extract_continuation(ids.clone()).unwrap();
    translated
        .set_element_attribute(root, "lang", "ja")
        .unwrap();
    translated.inherit_continuation_paragraphs(&next_style, &first, &cascade);
    crate::layout::apply_computed_to_style(&mut translated, &next_style).unwrap();
    assert_ne!(paragraph(&first), paragraph(&translated));

    let mut changed = fixture.doc.extract_continuation(ids.clone()).unwrap();
    let text = changed.nodes[root].children[0];
    changed.nodes[text].data = crate::node::Node::new_text("different".into()).data;
    changed.inherit_continuation_paragraphs(&next_style, &first, &cascade);
    crate::layout::apply_computed_to_style(&mut changed, &next_style).unwrap();
    assert_eq!(
        changed.nodes[root].ifc.as_ref().unwrap().paragraph.text(),
        "different"
    );

    let mut split = fixture.doc.extract_continuation(ids).unwrap();
    split.set_continuation_break(Some((split.nodes[root].children[0], 3)));
    split.inherit_continuation_paragraphs(&next_style, &first, &cascade);
    crate::layout::apply_computed_to_style(&mut split, &next_style).unwrap();
    assert_ne!(paragraph(&first), paragraph(&split));
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_each_parallel_paragraph_once() {
    use crate::rendering_diagnostics::{LayoutWork, replace};
    let run = |parallel| {
        let mut fixture = many_paragraphs(64);
        enable(&mut fixture);
        let previous = replace(Some(LayoutWork::default()));
        let output = signature(fixture, parallel);
        (output, replace(previous).unwrap())
    };
    let sequential = run(false);
    let parallel = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(|| run(true));
    assert_eq!(parallel, sequential);
    assert_eq!(parallel.1.paragraphs, 64);
    assert_eq!(parallel.1.shaped_chars, 17 * 64 + 9 * 2 + 54 * 3);
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_block_pseudo_intrinsic_paragraphs() {
    use crate::layout::ifc::test_support::sheet_fixture;
    use crate::rendering_diagnostics::{LayoutWork, replace};

    for parallel in [false, true] {
        let mut fixture = sheet_fixture(
            "div::before { display:block; content:'前' } div::after { display:block; content:'end' }",
            "",
            |doc, root| {
                doc.append_text(root, "body");
            },
        );
        enable(&mut fixture);
        fixture.doc.set_ifc_parallel_build(parallel);
        fixture.doc.set_ifc_parallel_threshold(0);
        let previous = replace(Some(LayoutWork::default()));
        assign(&mut fixture);
        let work = replace(previous).unwrap();

        let root = fixture.doc.nodes[fixture.root].ifc.as_ref().unwrap();
        let apart = root.block_intrinsics.as_ref().unwrap();
        assert_eq!(apart.contents.len(), 2);
        assert_eq!(work.paragraphs, 4);
        let chars = root.paragraph.text().chars().count()
            + apart.paragraph.text().chars().count()
            + "前end".chars().count();
        assert_eq!(work.shaped_chars, chars as u64);
    }
}

#[test]
fn continuation_spans_require_the_complete_original_inline_input() {
    for tag in [Some("span"), Some("strong"), None] {
        check_complete_inline_input(tag);
    }
}

fn check_complete_inline_input(tag: Option<&str>) {
    let mut target = 0;
    let mut child = 0;
    let mut text = 0;
    let mut skipped = 0;
    let mut fixture = block_fixture("", |doc, root| {
        skipped = doc.append_element(Some(root), "p", Some("display:block"));
        target = doc.append_element(Some(root), "p", Some("display:block"));
        if let Some(tag) = tag {
            doc.append_text(target, "before ");
            child = doc.append_element(Some(target), tag, Some("color:red"));
            text = doc.append_text(child, "word");
            doc.append_text(target, " after");
        } else {
            child = target;
            text = doc.append_text(target, "before word after");
        }
    });
    enable(&mut fixture);
    assign(&mut fixture);
    let first = &fixture.doc;
    let original = &fixture.cascade;
    let ids: Vec<_> = (0..first.node_count())
        .filter(|&id| id != skipped)
        .collect();
    let window = || first.extract_continuation(ids.clone()).unwrap();
    let local = window().local_node_index(target).unwrap();
    let owner = window().local_node_index(text).unwrap();
    assert_ne!(owner, text);
    let seed = |doc: &mut Document, styles: &CascadeResult| {
        doc.inherit_continuation_spans(styles, first, original);
        doc.ifc.as_ref()?.window_paragraphs.as_ref()?.paragraphs[local].clone()
    };
    let styles = original.extract(&ids);
    let mut next = window();
    let shared = seed(&mut next, &styles).expect("complete inline block");
    let previous = &first.nodes[target].ifc.as_ref().unwrap().paragraph;
    assert_ne!(shared.id(), previous.id());
    assert_eq!(shared.text(), previous.text());
    crate::layout::apply_computed_to_style(&mut next, &styles).unwrap();
    let paragraph = &next.nodes[local].ifc.as_ref().unwrap().paragraph;
    assert_eq!(paragraph.id(), shared.id());
    let lines = paragraph.break_all(
        &mut shodo::LayoutContext::new(),
        &Default::default(),
        45.,
        &shodo::AtomicSizes::EMPTY,
    );
    assert!(lines.len() > 1);
    assert!(lines.iter().flat_map(|line| line.fragments()).any(|fragment| {
        matches!(fragment, shodo::Fragment::GlyphRun(run) if run.node() == Some(shodo::node::NodeId(owner as u64)))
    }));

    let mut split = window();
    split.set_continuation_break(Some((owner, 2)));
    assert!(seed(&mut split, &styles).is_none());
    let mut changed = window();
    changed.nodes[owner].data = crate::node::Node::new_text("else".into()).data;
    assert!(seed(&mut changed, &styles).is_none());
    let mut translated = window();
    let inline = translated.local_node_index(child).unwrap();
    translated
        .set_element_attribute(inline, "lang", "ja")
        .unwrap();
    assert!(seed(&mut translated, &styles).is_none());
    let mut restyled = original.extract(&ids);
    restyled.computed[inline].direction = raikiri_style::property::Direction::Rtl;
    assert!(seed(&mut window(), &restyled).is_none());
    let mut partial = ids.clone();
    partial.pop();
    let mut truncated = first.extract_continuation(partial.clone()).unwrap();
    assert!(seed(&mut truncated, &original.extract(&partial)).is_none());
}

#[test]
fn continuation_spans_require_a_window_and_a_mapped_block() {
    let append_block = |doc: &mut Document, root| {
        let block = doc.append_element(Some(root), "p", Some("display:block"));
        doc.append_text(block, "before ");
        let child = span(doc, block, "color:red");
        doc.append_text(child, "word");
        block
    };
    let mut mapped = 0;
    let mut omitted = 0;
    let mut fixture = block_fixture("", |doc, root| {
        mapped = append_block(doc, root);
        omitted = append_block(doc, root);
    });
    enable(&mut fixture);
    assign(&mut fixture);
    let first = &fixture.doc;
    let styles = &fixture.cascade;
    let mut copy = first.extract_nodes(&(0..first.node_count()).collect::<Vec<_>>());
    copy.inherit_continuation_spans(styles, first, styles);
    assert!(copy.ifc.as_ref().unwrap().window_paragraphs.is_none());

    // Recreating the omitted block at the same index gives it no source mapping.
    let mut window = first.extract_continuation((0..omitted).collect()).unwrap();
    let added = append_block(&mut window, fixture.root);
    assert_eq!(added, omitted);
    window.inherit_continuation_spans(styles, first, styles);
    let state = window.ifc.as_ref().unwrap();
    let shared = &state.window_paragraphs.as_ref().unwrap().paragraphs;
    assert!(shared[mapped].is_some());
    assert!(shared[added].is_none());
}
