use super::*;
use crate::layout::PositionedLines;
use crate::layout::ifc::test_support::{Fixture, block_fixture, sheet_fixture};
use crate::layout::layout_single_page;
use crate::layout::test_support::{page_box_800x600, with_ahem};

fn element(doc: &mut Document, parent: usize, tag: &str, style: &str) -> usize {
    doc.append_element(Some(parent), tag, Some(style))
}

/// `<tag style="{style}">{text}</tag>` under `parent`.
fn text_element(doc: &mut Document, parent: usize, tag: &str, style: &str, text: &str) -> usize {
    let id = element(doc, parent, tag, style);
    doc.append_text(id, text);
    id
}

fn ruby(doc: &mut Document, parent: usize) -> usize {
    element(doc, parent, "ruby", "display:ruby")
}

fn rb(doc: &mut Document, parent: usize, text: &str) -> usize {
    text_element(doc, parent, "rb", "display:ruby-base", text)
}

fn rt(doc: &mut Document, parent: usize, text: &str) -> usize {
    text_element(doc, parent, "rt", "display:ruby-text;font-size:5px", text)
}

/// The text of the nodes in `ids`, with white space shown as `_`.
fn text_of(doc: &Document, cascade: &CascadeResult, ids: &[usize]) -> String {
    texts(doc, cascade, ids)
        .into_iter()
        .map(|id| doc.nodes[id].text_content().unwrap_or_default().to_owned())
        .collect::<String>()
        .replace(' ', "_")
}

/// A part as `rb(text)` for an element or `(text)` for an anonymous box,
/// with `+tail` when intra-level white space follows it.
fn describe_part(doc: &Document, cascade: &CascadeResult, part: &Part) -> String {
    let tag = part
        .element
        .and_then(|id| doc.nodes[id].tag_name())
        .unwrap_or_default();
    let tail = if part.tail.is_empty() { "" } else { "+tail" };
    format!("{tag}({}){tail}", text_of(doc, cascade, &part.children))
}

/// One line per segment: `gap | bases | level; level`.
fn describe(doc: &Document, cascade: &CascadeResult, plan: &Plan) -> Vec<String> {
    plan.segments
        .iter()
        .map(|segment| {
            let parts = |parts: &[Part]| {
                parts
                    .iter()
                    .map(|part| describe_part(doc, cascade, part))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let levels = segment
                .levels
                .iter()
                .map(|level| {
                    let tag = level
                        .container
                        .and_then(|id| doc.nodes[id].tag_name())
                        .unwrap_or_default();
                    format!("{tag}[{}]", parts(&level.annotations))
                })
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "{}|{}|{levels}",
                text_of(doc, cascade, &segment.gap),
                parts(&segment.bases)
            )
        })
        .collect()
}

fn plan_of(build: impl FnOnce(&mut Document, usize)) -> Vec<String> {
    let mut container = 0;
    let fixture = block_fixture("", |doc, root| {
        container = ruby(doc, root);
        build(doc, container);
    });
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    describe(&fixture.doc, &fixture.cascade, &plan)
}

#[test]
fn bases_pair_with_the_annotations_after_them() {
    let plan = plan_of(|doc, ruby| {
        doc.append_text(ruby, "漢");
        rt(doc, ruby, "かん");
        doc.append_text(ruby, " ");
        rb(doc, ruby, "字");
        rt(doc, ruby, "じ");
    });
    assert_eq!(plan, ["|(漢)|[rt(かん)]", "_|rb(字)|[rt(じ)]"]);
}

#[test]
fn consecutive_annotations_form_one_level_and_containers_their_own() {
    let plan = plan_of(|doc, ruby| {
        rb(doc, ruby, "a");
        rb(doc, ruby, "b");
        rt(doc, ruby, "x");
        doc.append_text(ruby, " ");
        rt(doc, ruby, "y");
        let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
        doc.append_text(rtc, "z");
    });
    assert_eq!(plan, ["|rb(a) rb(b)|[rt(x)+tail rt(y)]; rtc[(z)]"]);
}

#[test]
fn white_space_between_bases_is_kept_and_before_annotations_dropped() {
    let plan = plan_of(|doc, ruby| {
        doc.append_text(ruby, " ");
        rb(doc, ruby, "a");
        doc.append_text(ruby, " ");
        rb(doc, ruby, "b");
        doc.append_text(ruby, " ");
        rt(doc, ruby, "x");
        doc.append_text(ruby, " ");
    });
    assert_eq!(plan, ["|rb(a)+tail rb(b)|[rt(x)]"]);
}

#[test]
fn text_containers_split_their_runs_into_annotations() {
    let plan = plan_of(|doc, ruby| {
        rb(doc, ruby, "a");
        rb(doc, ruby, "b");
        let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
        doc.append_text(rtc, " ");
        rt(doc, rtc, "x");
        doc.append_text(rtc, " ");
        rt(doc, rtc, "y");
        doc.append_text(rtc, "z ");
        let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
        rt(doc, rtc, "w");
        doc.append_text(rtc, " ");
    });
    assert_eq!(
        plan,
        ["|rb(a) rb(b)|rtc[rt(x)+tail rt(y) (z_)]; rtc[rt(w)]"]
    );
}

#[test]
fn base_containers_add_their_bases() {
    let plan = plan_of(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        rb(doc, rbc, "a");
        doc.append_text(rbc, " ");
        rb(doc, rbc, "b");
        doc.append_text(rbc, "c");
        rt(doc, ruby, "x");
        doc.append_text(ruby, "d");
    });
    assert_eq!(plan, ["|rb(a)+tail rb(b) (c)|[rt(x)]", "|(d)|"]);
}

#[test]
fn base_containers_are_segments_of_their_own() {
    let plan = plan_of(|doc, ruby| {
        rb(doc, ruby, "a");
        let first = element(doc, ruby, "rbc", "display:ruby-base-container");
        rb(doc, first, "b");
        let second = element(doc, ruby, "rbc", "display:ruby-base-container");
        rb(doc, second, "c");
        let level = element(doc, ruby, "rtc", "display:ruby-text-container");
        rt(doc, level, "x");
        rb(doc, ruby, "d");
    });
    assert_eq!(plan, ["|rb(a)|", "|rb(b)|", "|rb(c)|rtc[rt(x)]", "|rb(d)|"]);
}

#[test]
fn inline_content_nested_rubies_and_floats_stay_plain() {
    let mut container = 0;
    let fixture = block_fixture("", |doc, root| {
        container = ruby(doc, root);
        let span = element(doc, container, "span", "display:inline");
        doc.append_text(span, "a");
        element(doc, span, "i", "float:left");
        let inner = ruby(doc, container);
        rb(doc, inner, "b");
        rt(doc, inner, "y");
        rt(doc, container, "x");
    });
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    assert_eq!(
        describe(&fixture.doc, &fixture.cascade, &plan),
        ["|(aby)|[rt(x)]"]
    );
    // The float is anchored where it is in the base, not after the segment.
    assert!(plan.out_of_flow.is_empty(), "{:?}", plan.out_of_flow);
}

#[test]
fn display_contents_content_stays_plain() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let contents = element(doc, container, "span", "display:contents");
        ids.0 = doc.append_text(contents, "a");
        let annotation = rt(doc, container, "x");
        ids.1 = doc.nodes[annotation].children[0];
    });
    let container = fixture.doc.nodes[fixture.root].children[0];
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    assert_eq!(
        describe(&fixture.doc, &fixture.cascade, &plan),
        ["|(a)|[rt(x)]"]
    );
    let runs = runs(fixture);
    let base = runs.iter().find(|run| run.0 == ids.0).expect("base");
    let annotation = runs.iter().find(|run| run.0 == ids.1).expect("annotation");
    assert!(annotation.1 && !base.1);
    assert!(annotation.2.1 < base.2.1, "{runs:?}");
}

#[test]
fn display_contents_white_space_is_white_space_between_parts() {
    let plan = plan_of(|doc, ruby| {
        let contents = element(doc, ruby, "span", "display:contents");
        doc.append_text(contents, " ");
        rb(doc, ruby, "a");
        rt(doc, ruby, "x");
    });
    assert_eq!(plan, ["|rb(a)|[rt(x)]"]);
}

#[test]
fn inline_boxes_in_annotations_have_pieces_over_their_bases() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let outer = ruby(doc, root);
        let inner = ruby(doc, outer);
        ids.0 = text_element(doc, inner, "rb", "display:ruby-base", "a");
        let nested = element(doc, inner, "rt", "display:ruby-text;font-size:5px");
        text_element(doc, nested, "b", "background:red", "y");
        let annotation = element(doc, outer, "rt", "display:ruby-text;font-size:5px");
        ids.1 = text_element(doc, annotation, "span", "background:red", "x");
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
    let span = pieces
        .iter()
        .find(|piece| piece.node == ids.1)
        .expect("annotation piece");
    assert_eq!(span.line, 0);
    assert!(span.border_box.width > 0.0, "{span:?}");
    let base = pieces
        .iter()
        .find(|piece| piece.node == ids.0)
        .expect("base piece");
    assert!(
        span.border_box.y + span.border_box.height <= base.border_box.y,
        "{pieces:?}"
    );
    assert_eq!(
        pieces
            .iter()
            .filter(|piece| doc.nodes[piece.node].tag_name() == Some("b"))
            .count(),
        1,
        "{pieces:?}"
    );
}

#[test]
fn annotation_boxes_keep_their_place_in_tree_order() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "a");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        ids.0 = text_element(doc, annotation, "span", "background:red", "x");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        ids.1 = text_element(doc, annotation, "span", "background:red", "y");
        ids.2 = text_element(doc, root, "span", "background:blue", "b");
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
    let order: Vec<usize> = pieces
        .iter()
        .map(|piece| piece.node)
        .filter(|&node| [ids.0, ids.1, ids.2].contains(&node))
        .collect();
    assert_eq!(order, [ids.0, ids.1, ids.2], "{pieces:?}");
}

#[test]
fn content_without_a_ruby_mapping_falls_back() {
    let unplain: [fn(&mut Document, usize); 2] = [
        // A nested ruby that is not plain.
        |doc, ruby| {
            let inner = element(doc, ruby, "ruby", "display:ruby");
            let base = rb(doc, inner, "a");
            element(doc, base, "rtc", "display:ruby-text-container");
        },
        // A text container in a base.
        |doc, ruby| {
            let base = rb(doc, ruby, "a");
            element(doc, base, "rtc", "display:ruby-text-container");
        },
    ];
    for build in unplain {
        let mut container = 0;
        let fixture = block_fixture("", |doc, root| {
            container = ruby(doc, root);
            build(doc, container);
        });
        assert!(plan(&fixture.doc, &fixture.cascade, container).is_none());
    }
}

#[test]
fn inline_generated_content_is_planned() {
    for sheet in [
        "ruby::before { content: 'g' }",
        "ruby::after { content: 'g' }",
        "rb::before { content: 'g' }",
        "rt::after { content: 'g' }",
    ] {
        let mut container = 0;
        let fixture = sheet_fixture(sheet, "", |doc, root| {
            container = ruby(doc, root);
            rb(doc, container, "a");
            rt(doc, container, "x");
        });
        assert!(
            plan(&fixture.doc, &fixture.cascade, container).is_some(),
            "{sheet}"
        );
    }
}

#[test]
fn generated_content_that_no_ruby_box_takes_falls_back() {
    for sheet in [
        "rt::after { content: 'g'; display: block }",
        "rb::before { content: 'g'; display: ruby-text }",
        "rt::before { content: 'g'; display: ruby-base }",
        "ruby { ruby-position: inter-character } rt::before { content: url(a.png) }",
        "ruby { ruby-position: inter-character } \
         ruby::after { content: url(a.png); display: ruby-text }",
    ] {
        let mut container = 0;
        let fixture = sheet_fixture(sheet, "", |doc, root| {
            container = ruby(doc, root);
            rb(doc, container, "a");
            rt(doc, container, "x");
        });
        assert!(
            plan(&fixture.doc, &fixture.cascade, container).is_none(),
            "{sheet}"
        );
    }
}

#[test]
fn ruby_internal_atomic_and_image_generated_content_is_planned() {
    for sheet in [
        "ruby::before { content: 'g'; display: ruby-base }",
        "ruby::after { content: 'g'; display: ruby-text }",
        "rb::before { content: 'g'; display: inline-block }",
        "rt::before { content: url(a.png) }",
        "ruby { ruby-position: inter-character } rt::before { content: 'g' }",
    ] {
        let mut container = 0;
        let fixture = sheet_fixture(sheet, "", |doc, root| {
            container = ruby(doc, root);
            rb(doc, container, "a");
            rt(doc, container, "x");
        });
        assert!(
            plan(&fixture.doc, &fixture.cascade, container).is_some(),
            "{sheet}"
        );
    }
}

#[test]
fn the_first_letter_continues_after_annotations_in_the_base_text() {
    let mut text = 0;
    let fixture = sheet_fixture("div::first-letter { font-size: 20px }", "", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "(");
        rt(doc, container, "x");
        text = doc.append_text(root, "AB");
    });
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // `A` completes the first letter at 20px; `B` follows it at 10px.
    assert_eq!(xs.len(), 2, "{runs:?}");
    assert_eq!(xs[1] - xs[0], 20.0, "{runs:?}");
}

#[test]
fn generated_content_of_an_annotation_does_not_take_the_first_letter() {
    let mut text = 0;
    let fixture = sheet_fixture(
        "div::first-letter { font-size: 20px } rt::before { content: 'y' }",
        "",
        |doc, root| {
            let container = ruby(doc, root);
            rb(doc, container, "(");
            rt(doc, container, "x");
            text = doc.append_text(root, "AB");
        },
    );
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // The annotation's `y` is not base text, so `A` still completes the
    // first letter at 20px and `B` follows it at 10px.
    assert_eq!(xs.len(), 2, "{runs:?}");
    assert_eq!(xs[1] - xs[0], 20.0, "{runs:?}");
}

#[test]
fn annotations_of_an_unplanned_ruby_complete_the_first_letter() {
    let mut text = 0;
    let fixture = sheet_fixture(
        "div::first-letter { font-size: 20px } rt::after { content: 'y'; display: inline-block }",
        "",
        |doc, root| {
            let container = ruby(doc, root);
            rb(doc, container, "(");
            rt(doc, container, "x");
            text = doc.append_text(root, "AB");
        },
    );
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // Generated content keeps the ruby inline, so the visible `x` completes
    // the first letter and `AB` stays one run.
    assert_eq!(xs.len(), 1, "{runs:?}");
}

#[test]
fn annotations_outside_a_ruby_complete_the_first_letter() {
    let mut text = 0;
    let fixture = sheet_fixture("div::first-letter { font-size: 20px }", "", |doc, root| {
        let wrapper = element(doc, root, "span", "");
        doc.append_text(wrapper, "(");
        rt(doc, wrapper, "x");
        text = doc.append_text(root, "AB");
    });
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // Without a ruby container the annotation stays in the text stream, so
    // its `x` completes the first letter and `AB` stays one run.
    assert_eq!(xs.len(), 1, "{runs:?}");
}

#[test]
fn a_forced_break_in_an_annotation_keeps_the_first_letter() {
    let mut text = 0;
    let fixture = sheet_fixture("div::first-letter { font-size: 20px }", "", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "(");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        element(doc, annotation, "br", "");
        doc.append_text(annotation, "x");
        text = doc.append_text(root, "AB");
    });
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // `A` completes the first letter at 20px; `B` follows it at 10px.
    assert_eq!(xs.len(), 2, "{runs:?}");
    assert_eq!(xs[1] - xs[0], 20.0, "{runs:?}");
}

#[test]
fn bases_of_rubies_in_annotations_are_annotation_text() {
    let mut text = 0;
    let fixture = sheet_fixture("div::first-letter { font-size: 20px }", "", |doc, root| {
        let container = ruby(doc, root);
        element(doc, container, "rb", "display:ruby-base");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        let nested = ruby(doc, annotation);
        rb(doc, nested, "y");
        rt(doc, nested, "z");
        text = doc.append_text(root, "AB");
    });
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // The nested base `y` is annotation text: `A` is the first letter.
    assert_eq!(xs.len(), 2, "{runs:?}");
    assert_eq!(xs[1] - xs[0], 20.0, "{runs:?}");
}

#[test]
fn a_forced_break_in_a_base_ends_the_first_letter() {
    let mut text = 0;
    let fixture = sheet_fixture("div::first-letter { font-size: 20px }", "", |doc, root| {
        let container = ruby(doc, root);
        let base = element(doc, container, "rb", "display:ruby-base");
        element(doc, base, "br", "");
        text = doc.append_text(base, "AB");
        rt(doc, container, "x");
    });
    let runs = runs(fixture);
    let xs: Vec<f32> = runs
        .iter()
        .filter(|run| run.0 == text)
        .map(|run| run.2.0)
        .collect();
    // `A` is on the second formatted line: no first letter splits `AB`.
    assert_eq!(xs, [0.0], "{runs:?}");
}

#[test]
fn annotation_text_owns_the_line_it_is_placed_over() {
    let mut text = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "a");
        let annotation = rt(doc, container, "x");
        text = doc.nodes[annotation].children[0];
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = doc.ifc_text_lines(text).expect("annotation lines");
    assert_eq!(lines.root, root);
    assert_eq!(
        lines.lines.iter().map(|line| line.line).collect::<Vec<_>>(),
        [0]
    );
    let by_node = doc.ifc_text_lines_by_node(root);
    assert_eq!(by_node.get(&text), Some(&lines));
}

#[test]
fn display_contents_wrappers_pass_ruby_parts_to_the_container() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let outer = element(doc, container, "span", "display:contents");
        let contents = element(doc, outer, "span", "display:contents");
        ids.0 = doc.append_text(contents, "a");
        let annotation = rt(doc, contents, "x");
        ids.1 = doc.nodes[annotation].children[0];
    });
    let container = fixture.doc.nodes[fixture.root].children[0];
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_some());
    let runs = runs(fixture);
    let base = runs.iter().find(|run| run.0 == ids.0).expect("base");
    let annotation = runs.iter().find(|run| run.0 == ids.1).expect("annotation");
    assert!(annotation.1 && !base.1);
    assert!(annotation.2.1 < base.2.1, "{runs:?}");
}

#[test]
fn display_contents_wrappers_pass_ruby_parts_to_internal_containers() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let bases = element(doc, container, "rbc", "display:ruby-base-container");
        let contents = element(doc, bases, "span", "display:contents");
        let base = rb(doc, contents, "a");
        let annotations = element(doc, container, "rtc", "display:ruby-text-container");
        let contents = element(doc, annotations, "span", "display:contents");
        let annotation = rt(doc, contents, "x");
        ids = (
            doc.nodes[base].children[0],
            doc.nodes[annotation].children[0],
        );
    });
    let container = fixture.doc.nodes[fixture.root].children[0];
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_some());
    let runs = runs(fixture);
    let base = runs.iter().find(|run| run.0 == ids.0).expect("base");
    let annotation = runs.iter().find(|run| run.0 == ids.1).expect("annotation");
    assert!(annotation.1 && !base.1);
    assert!(annotation.2.1 < base.2.1, "{runs:?}");
}

#[test]
fn out_of_flow_boxes_in_contents_wrappers_stay_in_their_base() {
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let contents = element(doc, container, "span", "display:contents");
        let base = element(doc, contents, "span", "");
        doc.append_text(base, "a");
        element(doc, base, "span", "position:absolute");
        rt(doc, contents, "x");
        rb(doc, contents, "b");
        rt(doc, contents, "y");
    });
    let container = fixture.doc.nodes[fixture.root].children[0];
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    assert_eq!(plan.segments.len(), 2);
    // The box is anchored in its base, not between segments.
    assert!(plan.out_of_flow.is_empty(), "{:?}", plan.out_of_flow);
}

#[test]
fn a_segment_without_text_keeps_its_forced_break() {
    let mut text = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        element(doc, container, "br", "");
        text = doc.append_text(root, "c");
    });
    let container = fixture.doc.nodes[fixture.root].children[0];
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_some());
    let runs = runs(fixture);
    let after = runs.iter().find(|run| run.0 == text).expect("text");
    // The break inside the ruby moves `c` to the second line.
    assert!(after.2.1 > 20.0, "{runs:?}");
}

#[test]
fn skipped_children_are_left_out() {
    let plan = plan_of(|doc, ruby| {
        rb(doc, ruby, "a");
        element(doc, ruby, "rb", "display:none");
        doc.append_comment(Some(ruby), "c");
        rt(doc, ruby, "x");
    });
    assert_eq!(plan, ["|rb(a)|[rt(x)]"]);
}

#[test]
fn annotation_levels_map_their_visibility_and_position() {
    assert_eq!(
        visibility(Visibility::Hidden),
        shodo::RubyVisibility::Hidden
    );
    assert_eq!(
        visibility(Visibility::Collapse),
        shodo::RubyVisibility::Collapse
    );
    assert_eq!(
        visibility(Visibility::Visible),
        shodo::RubyVisibility::Visible
    );
    assert_eq!(position(RubyPosition::Over), shodo::RubyPosition::Over);
    assert_eq!(position(RubyPosition::Under), shodo::RubyPosition::Under);
    assert_eq!(
        position(RubyPosition::InterCharacter),
        shodo::RubyPosition::InterCharacter
    );
}

/// A run's text owner, whether it is an annotation, and its first glyph's
/// position.
type Run = (usize, bool, (f32, f32));

/// Lay the paragraph out and return its runs.
fn runs(fixture: Fixture) -> Vec<Run> {
    lay_out(fixture).1
}

/// Lay the paragraph out and return the document with the runs of `runs`.
fn lay_out(fixture: Fixture) -> (Document, Vec<Run>) {
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = PositionedLines::new(&doc, &cascade, root, None).expect("lines");
    let runs = lines
        .lines()
        .flat_map(|line| {
            line.runs
                .iter()
                .filter_map(|run| {
                    let glyph = run.glyphs.first()?;
                    Some((run.owner, run.annotation.is_some(), (glyph.x, glyph.y)))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    (doc, runs)
}

#[test]
fn annotation_runs_keep_their_place_in_tree_order() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let base = rb(doc, container, "a");
        let annotation = rt(doc, container, "x");
        ids.0 = doc.nodes[base].children[0];
        ids.1 = doc.nodes[annotation].children[0];
        ids.2 = doc.append_text(root, "b");
    });
    let runs = runs(fixture);
    let order: Vec<usize> = runs.iter().map(|run| run.0).collect();
    assert_eq!(order, [ids.0, ids.1, ids.2], "{runs:?}");
}

#[test]
fn annotation_levels_over_one_base_keep_their_tree_order() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:40px", |doc, root| {
        let container = ruby(doc, root);
        let base = rb(doc, container, "a");
        let over = element(doc, container, "rtc", "display:ruby-text-container");
        let first = rt(doc, over, "x");
        let under = element(
            doc,
            container,
            "rtc",
            "display:ruby-text-container;ruby-position:under",
        );
        let second = rt(doc, under, "y");
        ids = (
            doc.nodes[base].children[0],
            doc.nodes[first].children[0],
            doc.nodes[second].children[0],
        );
    });
    let runs = runs(fixture);
    let order: Vec<usize> = runs.iter().map(|run| run.0).collect();
    assert_eq!(order, [ids.0, ids.1, ids.2], "{runs:?}");
}

#[test]
fn annotation_runs_follow_their_bases_in_reordered_lines() {
    let mut ids = (0, 0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        ids.3 = doc.append_text(root, "\u{5D2}");
        let container = ruby(doc, root);
        let base = rb(doc, container, "\u{5D0}");
        let annotation = rt(doc, container, "x");
        ids.0 = doc.nodes[base].children[0];
        ids.1 = doc.nodes[annotation].children[0];
        ids.2 = doc.append_text(root, "\u{5D1}");
    });
    let runs = runs(fixture);
    let order: Vec<usize> = runs.iter().map(|run| run.0).collect();
    // The right-to-left text is reordered, so the text after the ruby comes
    // first; the annotation still paints right after its base.
    assert_eq!(order, [ids.2, ids.0, ids.1, ids.3], "{runs:?}");
}

#[test]
fn nested_annotation_runs_keep_their_place_in_tree_order() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aaaa");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        let nested = ruby(doc, annotation);
        let base = rb(doc, nested, "p");
        let inner = rt(doc, nested, "q");
        ids.0 = doc.nodes[base].children[0];
        ids.1 = doc.nodes[inner].children[0];
        ids.2 = doc.append_text(annotation, "s");
    });
    let runs = runs(fixture);
    let order: Vec<usize> = runs
        .iter()
        .map(|run| run.0)
        .filter(|node| [ids.0, ids.1, ids.2].contains(node))
        .collect();
    assert_eq!(order, [ids.0, ids.1, ids.2], "{runs:?}");
}

#[test]
fn nested_annotation_boxes_keep_their_place_in_tree_order() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aaaa");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        let nested = ruby(doc, annotation);
        rb(doc, nested, "p");
        let inner = element(doc, nested, "rt", "display:ruby-text");
        ids.0 = text_element(doc, inner, "span", "background:red", "q");
        ids.1 = text_element(doc, annotation, "span", "background:blue", "s");
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
    let order: Vec<usize> = pieces
        .iter()
        .map(|piece| piece.node)
        .filter(|&node| [ids.0, ids.1].contains(&node))
        .collect();
    assert_eq!(order, [ids.0, ids.1], "{pieces:?}");
}

#[test]
fn word_break_opportunities_stay_in_the_base_text() {
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let base = rb(doc, container, "aa");
        element(doc, base, "wbr", "");
        doc.append_text(base, "bb");
        rt(doc, container, "x");
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = doc.nodes[root].ifc_lines().expect("lines");
    let text: String = lines[0]
        .text()
        .chars()
        .filter(|ch| !matches!(*ch, '\u{2066}'..='\u{2069}'))
        .collect();
    assert!(text.contains("aa\u{200B}bb"), "{text:?}");
}

#[test]
fn annotations_sit_over_their_bases() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let base = rb(doc, container, "aa");
        let annotation = rt(doc, container, "xx");
        ids = (
            doc.nodes[base].children[0],
            doc.nodes[annotation].children[0],
        );
    });
    let runs = runs(fixture);
    let base = runs.iter().find(|run| run.0 == ids.0).expect("base run");
    let annotation = runs.iter().find(|run| run.0 == ids.1).expect("annotation");
    assert!(!base.1);
    assert!(annotation.1);
    assert!(annotation.2.1 < base.2.1, "{runs:?}");
}

/// Whether a ruby container with the content `build` adds is laid out as
/// ruby rather than left to the ordinary inline path.
fn is_planned(build: impl FnOnce(&mut Document, usize)) -> bool {
    is_planned_with("display:ruby", build)
}

/// Like [`is_planned`], with the style `style` on the ruby container.
fn is_planned_with(style: &str, build: impl FnOnce(&mut Document, usize)) -> bool {
    let mut container = 0;
    let fixture = block_fixture("", |doc, root| {
        container = element(doc, root, "ruby", style);
        build(doc, container);
    });
    plan(&fixture.doc, &fixture.cascade, container).is_some()
}

/// The first glyph of every run of a ruby container with the content `build`
/// adds, as whether it is an annotation and where it is.
fn glyph_positions(build: impl FnOnce(&mut Document, usize)) -> Vec<(bool, (f32, f32))> {
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        build(doc, container);
    });
    runs(fixture)
        .into_iter()
        .map(|(_, annotation, position)| (annotation, position))
        .collect()
}

#[test]
fn an_annotation_in_a_base_container_sits_over_an_empty_base_of_its_own() {
    let improper = glyph_positions(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        doc.append_text(rbc, "B");
        rt(doc, rbc, "A");
    });
    // An anonymous ruby container wraps the annotation, whose base is empty.
    let wrapped = glyph_positions(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        doc.append_text(rbc, "B");
        let inner = self::ruby(doc, rbc);
        doc.append_text(inner, "\u{200B}");
        rt(doc, inner, "A");
    });
    let find = |positions: &[(bool, (f32, f32))], annotation: bool| {
        positions
            .iter()
            .find(|glyph| glyph.0 == annotation)
            .copied()
            .expect("run")
    };
    let (base, annotation) = (find(&improper, false), find(&improper, true));
    assert_eq!(base, find(&wrapped, false), "{improper:?} {wrapped:?}");
    assert_eq!(annotation, find(&wrapped, true), "{improper:?} {wrapped:?}");
    // The annotation is over its own base, which follows the base text and is
    // empty, so it is above the line and past the base text.
    assert!(annotation.1.1 < base.1.1, "{improper:?}");
    assert!(annotation.1.0 > base.1.0, "{improper:?}");
}

#[test]
fn consecutive_improper_annotations_each_get_a_base() {
    // The x of the last annotation, with `separator` between the two in the
    // source. The white space is preserved so that it takes room.
    let last_annotation_x = |separator: &str| {
        let positions = glyph_positions(|doc, ruby| {
            let rbc = element(
                doc,
                ruby,
                "rbc",
                "display:ruby-base-container;white-space:pre",
            );
            doc.append_text(rbc, "B");
            rt(doc, rbc, "A");
            if !separator.is_empty() {
                doc.append_text(rbc, separator);
            }
            rt(doc, rbc, "C");
        });
        let annotations: Vec<_> = positions.iter().filter(|glyph| glyph.0).collect();
        let (first, last) = (annotations[0], annotations[annotations.len() - 1]);
        assert!(first.1.0 < last.1.0, "{positions:?}");
        last.1.0
    };
    // White space between annotations is intra-level white space: it keeps a
    // column of its own, which pushes the second annotation along.
    assert!(last_annotation_x(" ") > last_annotation_x(""));
}

#[test]
fn nodes_that_render_nothing_do_not_end_a_run_of_improper_annotations() {
    // The annotations are in an inline box, whose children are walked as they
    // are; the hidden box is one of them.
    let positions = |hidden: bool| {
        glyph_positions(|doc, ruby| {
            let span = element(doc, ruby, "span", "display:inline");
            doc.append_text(span, "B");
            rt(doc, span, "A");
            if hidden {
                element(doc, span, "span", "display:none");
            }
            rt(doc, span, "C");
        })
    };
    assert_eq!(positions(true), positions(false));
}

#[test]
fn display_contents_does_not_end_a_run_of_improper_annotations() {
    // Two annotations in an inline box, each after preserved white space, and
    // each optionally in a `display: contents` box, which generates no box of
    // its own.
    let positions = |wrap: [bool; 2]| {
        glyph_positions(|doc, ruby| {
            let span = element(doc, ruby, "span", "display:inline;white-space:pre");
            doc.append_text(span, "B");
            for (wrapped, text) in wrap.into_iter().zip(["A", "C"]) {
                let parent = if wrapped {
                    element(doc, span, "span", "display:contents")
                } else {
                    span
                };
                doc.append_text(parent, " ");
                rt(doc, parent, text);
            }
        })
    };
    let plain = positions([false, false]);
    for wrap in [[true, false], [false, true], [true, true]] {
        assert_eq!(positions(wrap), plain, "{wrap:?}");
    }
}

#[test]
fn out_of_flow_boxes_do_not_end_a_run_of_improper_annotations() {
    // An absolutely positioned box between two annotations takes no part in
    // the line, so the annotations stay consecutive.
    let positions = |out_of_flow: bool| {
        glyph_positions(|doc, ruby| {
            let span = element(doc, ruby, "span", "display:inline");
            doc.append_text(span, "B");
            rt(doc, span, "A");
            if out_of_flow {
                element(doc, span, "span", "position:absolute");
            }
            rt(doc, span, "C");
        })
    };
    assert_eq!(positions(true), positions(false));
}

#[test]
fn text_between_improper_annotations_ends_their_run() {
    let positions = glyph_positions(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        doc.append_text(rbc, "B");
        rt(doc, rbc, "A");
        doc.append_text(rbc, "C");
        rt(doc, rbc, "D");
    });
    let x = |annotation: bool| -> Vec<f32> {
        positions
            .iter()
            .filter(|glyph| glyph.0 == annotation)
            .map(|glyph| glyph.1.0)
            .collect()
    };
    let (bases, annotations) = (x(false), x(true));
    assert_eq!((bases.len(), annotations.len()), (2, 2), "{positions:?}");
    let (b, c, a, d) = (bases[0], bases[1], annotations[0], annotations[1]);
    // Each annotation is over an empty base of its own: the first after `B`
    // and before `C`, the second after `C`.
    assert!(b < a && a <= c && c < d, "{positions:?}");
}

#[test]
fn improper_annotations_stay_plain_wherever_inline_content_goes() {
    // In a base, in an inline box of a base, in an annotation, and between
    // the bases of a base container.
    assert!(is_planned(|doc, ruby| {
        let base = rb(doc, ruby, "a");
        rt(doc, base, "x");
        rt(doc, ruby, "y");
    }));
    assert!(is_planned(|doc, ruby| {
        let base = rb(doc, ruby, "a");
        let span = element(doc, base, "span", "display:inline");
        rt(doc, span, "x");
        rt(doc, ruby, "y");
    }));
    assert!(is_planned(|doc, ruby| {
        rb(doc, ruby, "a");
        let annotation = rt(doc, ruby, "y");
        rt(doc, annotation, "x");
    }));
    assert!(is_planned(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        rb(doc, rbc, "a");
        rt(doc, rbc, "x");
        rb(doc, rbc, "b");
    }));
    // An improper annotation with content that is not plain falls back.
    assert!(!is_planned(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        let annotation = rt(doc, rbc, "x");
        element(doc, annotation, "rtc", "display:ruby-text-container");
    }));
}

#[test]
fn inter_character_annotations_keep_their_glyphs_upright() {
    let mut text = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = element(
            doc,
            root,
            "ruby",
            "display:ruby;ruby-position:inter-character",
        );
        rb(doc, container, "aa");
        let annotation = rt(doc, container, "xx");
        text = doc.nodes[annotation].children[0];
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = PositionedLines::new(&doc, &cascade, root, None).expect("lines");
    let run = lines
        .lines()
        .flat_map(|line| line.runs)
        .find(|run| run.owner == text)
        .expect("annotation run");
    // The annotation's vertical line is turned beside the base, and its
    // upright glyphs turn back with it to stand upright in the paragraph.
    let axes = run.glyph_transform();
    assert_eq!(
        (axes.inline_x, axes.inline_y, axes.block_x, axes.block_y),
        (1.0, 0.0, 0.0, 1.0),
        "{axes:?}"
    );
}

#[test]
fn annotations_take_their_position_from_the_annotation_container() {
    let mut ids = (0, 0, 0, 0);
    let fixture = block_fixture("line-height:40px", |doc, root| {
        let over = element(doc, root, "ruby", "display:ruby;ruby-position:over");
        let base = rb(doc, over, "a");
        let annotation = text_element(
            doc,
            over,
            "rt",
            "display:ruby-text;font-size:5px;ruby-position:under",
            "x",
        );
        ids.0 = doc.nodes[base].children[0];
        ids.1 = doc.nodes[annotation].children[0];
        let under = element(doc, root, "ruby", "display:ruby;ruby-position:over");
        let base = rb(doc, under, "b");
        let container = element(
            doc,
            under,
            "rtc",
            "display:ruby-text-container;ruby-position:under",
        );
        let annotation = text_element(
            doc,
            container,
            "rt",
            "display:ruby-text;font-size:5px;ruby-position:over",
            "y",
        );
        ids.2 = doc.nodes[base].children[0];
        ids.3 = doc.nodes[annotation].children[0];
    });
    let runs = runs(fixture);
    let y = |id: usize| runs.iter().find(|run| run.0 == id).expect("run").2.1;
    // A `ruby-text` box's own position is ignored; an explicit container's
    // applies.
    assert!(y(ids.1) < y(ids.0), "{runs:?}");
    assert!(y(ids.3) > y(ids.2), "{runs:?}");
}

#[test]
fn intra_level_white_space_takes_the_style_of_its_parent() {
    let mut text = 0;
    let fixture = block_fixture("line-height:40px", |doc, root| {
        let container = ruby(doc, root);
        text_element(
            doc,
            container,
            "rb",
            "display:ruby-base;font-size:30px",
            "a",
        );
        doc.append_text(container, " ");
        let base = rb(doc, container, "b");
        rt(doc, container, "x");
        rt(doc, container, "y");
        text = doc.nodes[base].children[0];
    });
    let runs = runs(fixture);
    let x = runs.iter().find(|run| run.0 == text).expect("base").2.0;
    // `a` is 30px wide and the white space after it 10px, at the font size
    // of the ruby, not of the base before it.
    assert_eq!(x, 40.0, "{runs:?}");
}

#[test]
fn hidden_annotations_draw_only_their_visible_descendants() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let outer = ruby(doc, root);
        let inner = ruby(doc, outer);
        rb(doc, inner, "a");
        let nested = rt(doc, inner, "y");
        let hidden = text_element(doc, outer, "rt", "display:ruby-text;visibility:hidden", "x");
        let visible = text_element(doc, hidden, "span", "visibility:visible", "v");
        ids = (
            doc.nodes[nested].children[0],
            doc.nodes[hidden].children[0],
            doc.nodes[visible].children[0],
        );
    });
    let runs = runs(fixture);
    assert!(runs.iter().any(|run| run.0 == ids.0 && run.1), "{runs:?}");
    assert!(!runs.iter().any(|run| run.0 == ids.1), "{runs:?}");
    assert!(runs.iter().any(|run| run.0 == ids.2 && run.1), "{runs:?}");
}

#[test]
fn rubies_with_anonymous_parts_and_intra_level_spaces_lay_out() {
    let mut ids = Vec::new();
    let fixture = block_fixture("line-height:20px", |doc, root| {
        doc.append_text(root, "a");
        let container = ruby(doc, root);
        element(doc, container, "i", "float:left;width:5px;height:5px");
        doc.append_text(container, " b ");
        let span = element(doc, container, "span", "position:relative;left:1px");
        doc.append_text(span, "c");
        doc.append_text(container, " ");
        doc.append_element(Some(container), "br", Some("display:inline"));
        let rtc = element(doc, container, "rtc", "display:ruby-text-container");
        rt(doc, rtc, "x");
        doc.append_text(rtc, " ");
        rt(doc, rtc, "y");
        doc.append_text(container, " ");
        let base = rb(doc, container, "d");
        ids.push(doc.nodes[base].children[0]);
    });
    let runs = runs(fixture);
    assert!(runs.iter().any(|run| run.0 == ids[0] && !run.1), "{runs:?}");
    assert!(runs.iter().filter(|run| run.1).count() >= 2, "{runs:?}");
}

#[test]
fn positioned_annotations_are_set_aside() {
    let mut ids = Vec::new();
    let fixture = block_fixture("", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "a");
        rt(doc, container, "x");
        ids.push(text_element(
            doc,
            container,
            "rt",
            "display:ruby-text;position:absolute",
            "y",
        ));
        let rtc = element(doc, container, "rtc", "display:ruby-text-container");
        ids.push(text_element(
            doc,
            rtc,
            "rt",
            "display:ruby-text;position:absolute",
            "z",
        ));
        let rbc = element(doc, container, "rbc", "display:ruby-base-container");
        ids.push(text_element(
            doc,
            rbc,
            "rb",
            "display:ruby-base;position:absolute",
            "b",
        ));
        rb(doc, rbc, "c");
        ids.insert(0, container);
    });
    let container = ids.remove(0);
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    assert_eq!(plan.out_of_flow, [(1, ids[0]), (1, ids[1]), (2, ids[2])]);
    assert_eq!(
        describe(&fixture.doc, &fixture.cascade, &plan),
        ["|rb(a)|[rt(x)]; rtc[]", "|rb(c)|"]
    );
}

#[test]
fn out_of_flow_boxes_are_anchored_between_segments_in_source_order() {
    let mut ids = Vec::new();
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        ids.push(container);
        ids.push(element(
            doc,
            container,
            "i",
            "float:left;width:5px;height:5px",
        ));
        doc.append_text(container, "a");
        rt(doc, container, "x");
        ids.push(element(doc, container, "i", "position:absolute"));
        doc.append_text(container, "b");
        let inner = ruby(doc, container);
        rb(doc, inner, "c");
        ids.push(element(doc, inner, "i", "position:absolute"));
        rt(doc, container, "y");
        ids.push(element(
            doc,
            container,
            "i",
            "float:right;width:5px;height:5px",
        ));
    });
    let container = ids.remove(0);
    let plan = plan(&fixture.doc, &fixture.cascade, container).expect("plain ruby");
    // The box in the nested ruby is anchored in the content of that ruby.
    assert_eq!(plan.out_of_flow, [(0, ids[0]), (1, ids[1]), (2, ids[3])]);
    let runs = runs(fixture);
    assert!(runs.iter().filter(|run| run.1).count() >= 2, "{runs:?}");
}

#[test]
fn deeply_nested_content_falls_back() {
    let mut container = 0;
    let fixture = block_fixture("", |doc, root| {
        container = ruby(doc, root);
        let mut parent = element(doc, container, "rb", "display:ruby-base");
        for _ in 0..=MAX_DEPTH {
            parent = element(doc, parent, "span", "display:inline");
        }
        doc.append_text(parent, "a");
    });
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_none());
}

#[test]
fn deeply_nested_annotation_content_falls_back_without_overflowing_the_stack() {
    let mut container = 0;
    let fixture = block_fixture("", |doc, root| {
        container = ruby(doc, root);
        let rbc = element(doc, container, "rbc", "display:ruby-base-container");
        // An improper annotation holding a chain of inline elements far
        // deeper than the planner follows.
        let mut parent = rt(doc, rbc, "");
        for _ in 0..50_000 {
            parent = element(doc, parent, "span", "display:inline");
        }
        doc.append_text(parent, "a");
    });
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_none());
}

/// The number of lines of a paragraph of two ruby segments, `aa` over `x`
/// and `bb` over `y`, laid out with a continuation break at the text that
/// `at` picks from the gap text, the second base's text and its offset.
fn lines_with_break(at: impl FnOnce(usize, usize) -> (usize, u32)) -> usize {
    let mut texts = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aa");
        rt(doc, container, "x");
        let gap = doc.append_text(container, "  ");
        let base = rb(doc, container, "bb");
        rt(doc, container, "y");
        texts = (gap, doc.nodes[base].children[0]);
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_continuation_break(Some(at(texts.0, texts.1)));
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    PositionedLines::new(&doc, &cascade, root, None)
        .expect("lines")
        .lines()
        .count()
}

#[test]
fn continuation_breaks_start_lines_at_segments_and_in_the_line_text() {
    assert_eq!(lines_with_break(|_, base| (base, 0)), 2);
    assert_eq!(lines_with_break(|gap, _| (gap, 0)), 2);
    assert_eq!(lines_with_break(|gap, _| (gap, 1)), 2);
    // A base is not broken inside.
    assert_eq!(lines_with_break(|_, base| (base, 1)), 1);
}

#[test]
fn segments_without_text_are_left_out() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        element(doc, container, "rb", "display:ruby-base");
        element(doc, container, "rt", "display:ruby-text");
        doc.append_text(container, " ");
        let base = rb(doc, container, "a");
        let annotation = rt(doc, container, "x");
        ids = (
            doc.nodes[base].children[0],
            doc.nodes[annotation].children[0],
        );
    });
    let runs = runs(fixture);
    assert!(runs.iter().any(|run| run.0 == ids.0 && !run.1), "{runs:?}");
    assert!(runs.iter().any(|run| run.0 == ids.1 && run.1), "{runs:?}");
}

#[test]
fn containers_skip_what_renders_nothing_and_split_text_runs() {
    let plan = plan_of(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        doc.append_comment(Some(rbc), "c");
        rb(doc, rbc, "a");
        let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
        doc.append_comment(Some(rtc), "c");
        rt(doc, rtc, "x");
        doc.append_text(rtc, "z");
        rt(doc, rtc, "y");
    });
    assert_eq!(plan, ["|rb(a)|rtc[rt(x) (z) rt(y)]"]);
}

#[test]
fn spaced_bases_text_containers_and_nested_annotations_lay_out() {
    let mut ids = Vec::new();
    let fixture = block_fixture("line-height:40px", |doc, root| {
        let container = ruby(doc, root);
        element(doc, container, "i", "position:absolute");
        let first = rb(doc, container, "a");
        doc.append_comment(Some(first), "c");
        doc.append_text(container, " ");
        rb(doc, container, "b");
        rt(doc, container, "x");
        rt(doc, container, "y");
        let rtc = element(doc, container, "rtc", "display:ruby-text-container");
        ids.push(doc.append_text(rtc, "w"));
        let annotation = element(doc, container, "rt", "display:ruby-text");
        let hidden = text_element(
            doc,
            annotation,
            "span",
            "display:inline;visibility:hidden",
            "h",
        );
        ids.push(doc.nodes[hidden].children[0]);
        let inner = ruby(doc, annotation);
        rb(doc, inner, "v");
        let nested = rt(doc, inner, "n");
        ids.push(doc.nodes[nested].children[0]);
    });
    let runs = runs(fixture);
    assert!(runs.iter().any(|run| run.0 == ids[0] && run.1), "{runs:?}");
    assert!(!runs.iter().any(|run| run.0 == ids[1]), "{runs:?}");
    assert!(runs.iter().any(|run| run.0 == ids[2] && run.1), "{runs:?}");
}

#[test]
fn rubies_that_lay_out_their_own_content_keep_their_annotations_over_the_bases() {
    for extra in [
        "display:flex",
        "position:relative",
        "float",
        "logical float",
    ] {
        let mut ids = (0, 0, 0);
        let root_style = if extra.contains("float") { "" } else { extra };
        let fixture = block_fixture(&format!("line-height:20px;{root_style}"), |doc, root| {
            let style = match extra {
                "display:flex" => "display:ruby;line-height:20px",
                "float" => "display:ruby;line-height:20px;float:left",
                "logical float" => "display:ruby;line-height:20px;float:inline-start",
                _ => "display:ruby;line-height:20px;position:absolute",
            };
            let container = element(doc, root, "ruby", style);
            let base = rb(doc, container, "aa");
            let annotation = rt(doc, container, "xx");
            ids = (
                container,
                doc.nodes[base].children[0],
                doc.nodes[annotation].children[0],
            );
        });
        let (mut doc, cascade) = (fixture.doc, fixture.cascade);
        layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
        let lines = PositionedLines::new(&doc, &cascade, ids.0, None).expect("ruby root");
        let runs: Vec<_> = lines
            .lines()
            .flat_map(|line| {
                line.runs
                    .iter()
                    .map(|run| (run.owner, run.annotation.is_some(), run.glyphs[0].y))
                    .collect::<Vec<_>>()
            })
            .collect();
        let base = runs.iter().find(|run| run.0 == ids.1).expect("base");
        let annotation = runs.iter().find(|run| run.0 == ids.2).expect("annotation");
        assert!(!base.1 && annotation.1, "{extra}: {runs:?}");
        assert!(annotation.2 < base.2, "{extra}: {runs:?}");
    }
}

/// Project `fixture` under every item budget from none to 63 and without one:
/// the paragraph holds the `expected` text or the budget is reported.
fn assert_item_budget(fixture: &Fixture, expected: &[&str]) {
    let fonts = crate::layout::ifc::test_support::ahem_fonts();
    for max_items in (0..64).map(Some).chain([None]) {
        let limits = Limits {
            max_items,
            ..Limits::default()
        };
        match crate::layout::ifc::projection::project_ifc(
            &fixture.doc,
            &fixture.cascade,
            fixture.root,
            &mut shodo::LayoutContext::new(),
            &fonts,
            &limits,
        ) {
            Ok(projected) => {
                let text = projected.paragraph.text();
                assert!(
                    expected.iter().all(|part| text.contains(part)),
                    "{max_items:?}: {text:?}"
                );
            }
            Err(IfcError::Limit(_)) => {}
            Err(error) => panic!("{max_items:?}: {error}"),
        }
    }
}

#[test]
fn ruby_segments_are_kept_or_report_the_item_budget() {
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aa");
        rb(doc, container, "bb");
        rt(doc, container, "x");
        rt(doc, container, "y");
    });
    assert_item_budget(&fixture, &["aa", "bb"]);
}

#[test]
fn atomic_inlines_in_ruby_report_the_item_budget() {
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let base = rb(doc, container, "aa");
        inline_block(doc, base, 5, 5);
        let annotation = rt(doc, container, "x");
        inline_block(doc, annotation, 5, 5);
    });
    assert_item_budget(&fixture, &["aa"]);
}

#[test]
fn annotations_take_their_base_direction_from_their_own_style() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aaaa");
        let annotation = element(
            doc,
            container,
            "rt",
            "display:ruby-text;font-size:5px;direction:rtl",
        );
        ids.0 = doc.append_text(annotation, "x");
        ids.1 = doc.append_text(annotation, "\u{5D0}");
    });
    let runs: Vec<_> = runs(fixture).into_iter().filter(|run| run.1).collect();
    let order: Vec<usize> = runs.iter().map(|run| run.0).collect();
    // A right-to-left line lists its runs from its right end, where the
    // left-to-right text that starts the annotation sits.
    assert_eq!(order, [ids.0, ids.1], "{runs:?}");
    assert!(runs[1].2.0 < runs[0].2.0, "{runs:?}");
}

#[test]
fn plaintext_annotations_take_their_base_direction_from_their_text() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aaaa");
        let annotation = element(
            doc,
            container,
            "rt",
            "display:ruby-text;font-size:5px;unicode-bidi:plaintext",
        );
        ids.0 = doc.append_text(annotation, "\u{5D0}");
        ids.1 = doc.append_text(annotation, "x");
    });
    let runs = runs(fixture);
    let x = |id: usize| runs.iter().find(|run| run.0 == id).expect("run").2.0;
    // The first strong character is right-to-left, so the annotation is
    // right-to-left and the text after it sits to its left.
    assert!(x(ids.1) < x(ids.0), "{runs:?}");
}

#[test]
fn relatively_positioned_base_containers_move_their_bases() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let bases = element(
            doc,
            container,
            "rbc",
            "display:ruby-base-container;position:relative;left:20px",
        );
        let base = rb(doc, bases, "a");
        let annotations = element(doc, container, "rtc", "display:ruby-text-container");
        let annotation = rt(doc, annotations, "x");
        ids = (
            doc.nodes[base].children[0],
            doc.nodes[annotation].children[0],
        );
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = PositionedLines::new(&doc, &cascade, root, None).expect("lines");
    let offsets: Vec<_> = lines
        .lines()
        .flat_map(|line| {
            line.runs
                .iter()
                .map(|run| (run.owner, run.offset))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(offsets.contains(&(ids.0, (20.0, 0.0))), "{offsets:?}");
    assert!(offsets.contains(&(ids.1, (0.0, 0.0))), "{offsets:?}");
}

#[test]
fn annotation_runs_keep_their_reading_order() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "aaaa");
        let annotation = element(
            doc,
            container,
            "rt",
            "display:ruby-text;font-size:5px;direction:rtl",
        );
        ids.0 = doc.append_text(annotation, "x");
        ids.1 = doc.append_text(annotation, "y");
    });
    let runs: Vec<_> = runs(fixture).into_iter().filter(|run| run.1).collect();
    let order: Vec<usize> = runs.iter().map(|run| run.0).collect();
    // Left-to-right text in a right-to-left annotation is drawn left to
    // right, and its runs still come in reading order.
    assert_eq!(order, [ids.0, ids.1], "{runs:?}");
    assert!(runs[0].2.0 < runs[1].2.0, "{runs:?}");
}

#[test]
fn white_space_in_collapsed_annotation_containers_collapses() {
    let mut after = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        rb(doc, container, "a");
        rb(doc, container, "b");
        let level = element(
            doc,
            container,
            "rtc",
            "display:ruby-text-container;visibility:collapse;font-size:50px;white-space:pre",
        );
        rt(doc, level, "x");
        doc.append_text(level, " ");
        rt(doc, level, "y");
        after = doc.append_text(root, "z");
    });
    let runs = runs(fixture);
    let z = runs.iter().find(|run| run.0 == after).expect("text").2;
    // The collapsed level takes no room, its white space included: the
    // text after the ruby follows its two bases on a line of its own height.
    assert_eq!(z, (20.0, 13.0), "{runs:?}");
}

#[test]
fn floated_rubies_take_their_first_letter() {
    let (mut container, mut text) = (0, 0);
    let fixture = sheet_fixture("ruby::first-letter { font-size: 20px }", "", |doc, root| {
        container = element(doc, root, "ruby", "display:ruby;float:left");
        let base = rb(doc, container, "AB");
        rt(doc, container, "x");
        text = doc.nodes[base].children[0];
    });
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    let lines = PositionedLines::new(&doc, &cascade, container, None).expect("lines");
    let xs: Vec<f32> = lines
        .lines()
        .flat_map(|line| {
            line.runs
                .iter()
                .filter(|run| run.owner == text)
                .filter_map(|run| run.glyphs.first().map(|glyph| glyph.x))
                .collect::<Vec<_>>()
        })
        .collect();
    // A floated ruby is a block container, so its `::first-letter` sets `A`
    // at 20px before `B`.
    assert_eq!(xs.len(), 2, "{xs:?}");
    assert_eq!(xs[1] - xs[0], 20.0, "{xs:?}");
}

#[test]
fn deeply_nested_display_contents_wrappers_fall_back() {
    for (wrappers, planned) in [(MAX_DEPTH - 1, true), (MAX_DEPTH + 1, false)] {
        let mut container = 0;
        let fixture = block_fixture("", |doc, root| {
            container = ruby(doc, root);
            let mut parent = container;
            for _ in 0..wrappers {
                parent = element(doc, parent, "span", "display:contents");
            }
            rb(doc, parent, "a");
            rt(doc, parent, "x");
        });
        assert_eq!(
            plan(&fixture.doc, &fixture.cascade, container).is_some(),
            planned,
            "{wrappers} wrappers"
        );
    }
}

#[test]
fn a_box_in_a_positioned_ruby_base_container_is_placed_against_its_bases() {
    let (mut base, mut child) = (0, 0);
    let fixture = block_fixture("line-height:20px;width:200px", |doc, root| {
        doc.append_text(root, "aaaa ");
        let outer = ruby(doc, root);
        let rbc = element(
            doc,
            outer,
            "rbc",
            "display:ruby-base-container;position:relative",
        );
        base = rb(doc, rbc, "bb");
        child = element(
            doc,
            base,
            "span",
            "position:absolute;width:10px;height:10px;left:50%",
        );
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600()).expect("layout");
    // The container has no box and no piece; it spans its base.
    let pieces = doc.nodes[root].ifc_inline_boxes().expect("pieces");
    let piece = pieces.iter().find(|piece| piece.node == base).unwrap();
    assert_eq!(piece.border_box.width, 20.0, "{piece:?}");
    let located = doc.nodes[child].layout.location.x;
    assert_eq!(located, piece.border_box.x + 10.0);
}

/// An inline-block of `width` × `height` px with no content.
fn inline_block(doc: &mut Document, parent: usize, width: u32, height: u32) -> usize {
    element(
        doc,
        parent,
        "span",
        &format!("display:inline-block;width:{width}px;height:{height}px"),
    )
}

/// The border box of the box `id` as `(x, y, width, height)`.
fn border_box(doc: &Document, id: usize) -> (f32, f32, f32, f32) {
    let layout = doc.nodes[id].layout;
    (
        layout.location.x,
        layout.location.y,
        layout.size.width,
        layout.size.height,
    )
}

#[test]
fn atomic_inlines_in_a_base_stay_on_the_baseline_under_their_annotation() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let base = element(doc, container, "rb", "display:ruby-base");
        ids.0 = doc.append_text(base, "a");
        ids.1 = inline_block(doc, base, 20, 30);
        let annotation = rt(doc, container, "x");
        ids.2 = doc.nodes[annotation].children[0];
    });
    let (doc, runs) = lay_out(fixture);
    let run = |id: usize| runs.iter().find(|run| run.0 == id).expect("run").2;
    let atomic = border_box(&doc, ids.1);
    assert_eq!((atomic.2, atomic.3), (20.0, 30.0), "{atomic:?}");
    // The box follows the base text on its baseline, and the annotation is
    // over the box.
    assert_eq!(atomic.1 + atomic.3, run(ids.0).1, "{atomic:?} {runs:?}");
    assert!(atomic.0 > run(ids.0).0, "{atomic:?} {runs:?}");
    assert!(run(ids.2).1 < atomic.1, "{atomic:?} {runs:?}");
}

#[test]
fn an_atomic_inline_alone_in_a_base_is_annotated() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        ids.0 = inline_block(doc, container, 20, 30);
        let annotation = rt(doc, container, "x");
        ids.1 = doc.nodes[annotation].children[0];
    });
    let (doc, runs) = lay_out(fixture);
    let atomic = border_box(&doc, ids.0);
    assert_eq!((atomic.2, atomic.3), (20.0, 30.0), "{atomic:?}");
    let annotation = runs.iter().find(|run| run.0 == ids.1).expect("annotation");
    assert!(
        annotation.1 && annotation.2.1 < atomic.1,
        "{atomic:?} {runs:?}"
    );
}

/// A ruby with an atomic inline in its annotation over the base text "aa",
/// in a paragraph that runs in `direction`: the box and the base text's first
/// glyph.
fn annotation_atomic(direction: &str) -> (f32, (f32, f32, f32, f32), (f32, f32)) {
    let mut ids = (0, 0);
    let fixture = block_fixture(
        &format!("line-height:20px;direction:{direction}"),
        |doc, root| {
            let container = ruby(doc, root);
            let base = rb(doc, container, "aa");
            ids.0 = doc.nodes[base].children[0];
            let annotation = rt(doc, container, "");
            ids.1 = inline_block(doc, annotation, 10, 10);
        },
    );
    let root = fixture.root;
    let (doc, runs) = lay_out(fixture);
    let base = runs.iter().find(|run| run.0 == ids.0).expect("base").2;
    (
        doc.nodes[root].layout.size.width,
        border_box(&doc, ids.1),
        base,
    )
}

#[test]
fn atomic_inlines_in_an_annotation_are_placed_over_their_base() {
    let (_, atomic, base) = annotation_atomic("ltr");
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    // The box is above the base text and centered over its two 10px glyphs.
    assert!(atomic.1 + atomic.3 <= base.1, "{atomic:?} {base:?}");
    assert_eq!(atomic.0, base.0 + 5.0, "{atomic:?} {base:?}");
}

#[test]
fn atomic_inlines_in_an_annotation_follow_a_right_to_left_base() {
    let (width, atomic, base) = annotation_atomic("rtl");
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    // The base text runs from the right edge, and the box is centered over it.
    assert!(atomic.1 + atomic.3 <= base.1, "{atomic:?} {base:?}");
    assert_eq!(atomic.0, width - 20.0 + 5.0, "{atomic:?} {width}");
}

#[test]
fn atomic_inlines_in_inter_character_annotations_stay_plain() {
    // The annotation's line is turned beside its base, which a box in it does
    // not follow.
    let planned = |position: &str, atomic: bool, in_container: bool| {
        let mut container = 0;
        let fixture = block_fixture("", |doc, root| {
            container = element(
                doc,
                root,
                "ruby",
                &format!("display:ruby;ruby-position:{position}"),
            );
            rb(doc, container, "a");
            let annotations = if in_container {
                element(
                    doc,
                    container,
                    "rtc",
                    "display:ruby-text-container;ruby-position:inter-character",
                )
            } else {
                container
            };
            let annotation = rt(doc, annotations, "x");
            if atomic {
                inline_block(doc, annotation, 5, 5);
            }
        });
        plan(&fixture.doc, &fixture.cascade, container).is_some()
    };
    assert!(planned("inter-character", false, false));
    assert!(!planned("inter-character", true, false));
    assert!(planned("over", false, true));
    assert!(!planned("over", true, true));
    assert!(planned("over", true, false));
}

#[test]
fn atomic_inlines_alone_on_both_sides_of_a_pairing_are_planned() {
    // An atomic inline has no text, and shodo does not take an annotation of
    // boxes over bases of boxes for a repeat of them.
    assert!(is_planned(|doc, ruby| {
        inline_block(doc, ruby, 5, 5);
        let annotation = rt(doc, ruby, "");
        inline_block(doc, annotation, 5, 5);
    }));
    // The text of a box is a paragraph of its own, and white space is not text.
    assert!(is_planned(|doc, ruby| {
        let base = rb(doc, ruby, " ");
        text_element(doc, base, "span", "display:inline-block", "t");
        let annotation = rt(doc, ruby, " ");
        text_element(doc, annotation, "span", "display:inline-block", "t");
    }));
    // An annotation that has no base of its own gets an empty one.
    assert!(is_planned(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        let annotation = rt(doc, rbc, "");
        inline_block(doc, annotation, 5, 5);
    }));
}

#[test]
fn an_atomic_annotation_is_stacked_over_an_atomic_base() {
    let mut ids = (0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        ids.0 = inline_block(doc, container, 25, 75);
        let annotation = rt(doc, container, "");
        ids.1 = inline_block(doc, annotation, 25, 25);
    });
    let (doc, _) = lay_out(fixture);
    let (base, annotation) = (border_box(&doc, ids.0), border_box(&doc, ids.1));
    assert_eq!((base.2, base.3), (25.0, 75.0), "{base:?}");
    assert_eq!((annotation.2, annotation.3), (25.0, 25.0), "{annotation:?}");
    // The annotation is over the base and centered on it, not beside it.
    assert!(
        annotation.1 + annotation.3 <= base.1,
        "{annotation:?} {base:?}"
    );
    assert_eq!(annotation.0, base.0, "{annotation:?} {base:?}");
}

#[test]
fn atomic_inlines_in_a_nested_annotation_are_placed_over_their_base() {
    let mut ids = (0, 0, 0);
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        let outer = rb(doc, container, "aaaa");
        let annotation = element(doc, container, "rt", "display:ruby-text;font-size:5px");
        let nested = ruby(doc, annotation);
        let base = rb(doc, nested, "p");
        let inner = rt(doc, nested, "");
        ids.0 = doc.nodes[outer].children[0];
        ids.1 = doc.nodes[base].children[0];
        ids.2 = inline_block(doc, inner, 10, 10);
    });
    let (doc, runs) = lay_out(fixture);
    let run = |id: usize| runs.iter().find(|run| run.0 == id).expect("run").2;
    let atomic = border_box(&doc, ids.2);
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    // The box is over the nested base, which is over the outer one.
    assert!(atomic.1 + atomic.3 <= run(ids.1).1, "{atomic:?} {runs:?}");
    assert!(run(ids.1).1 < run(ids.0).1, "{atomic:?} {runs:?}");
    assert!(
        atomic.0 < run(ids.1).0 + 5.0 && atomic.0 + 10.0 > run(ids.1).0,
        "{atomic:?} {runs:?}"
    );
}

#[test]
fn an_atomic_inline_in_a_ruby_without_annotations_stays_in_the_line() {
    let mut atomic = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        doc.append_text(root, "a");
        let container = ruby(doc, root);
        atomic = inline_block(doc, container, 20, 30);
    });
    let (doc, _) = lay_out(fixture);
    let atomic = border_box(&doc, atomic);
    // The box follows the text before the ruby.
    assert_eq!(
        (atomic.0, atomic.2, atomic.3),
        (10.0, 20.0, 30.0),
        "{atomic:?}"
    );
}

/// A vertical ruby with an atomic inline in its annotation over the base text
/// "aa", in a 100px wide and 100px high paragraph in `mode`: the box.
fn vertical_annotation_atomic(mode: &str, direction: &str) -> (f32, f32, f32, f32) {
    let mut atomic = 0;
    let fixture = block_fixture(
        &format!(
            "line-height:20px;writing-mode:{mode};direction:{direction};width:100px;height:100px"
        ),
        |doc, root| {
            let container = ruby(doc, root);
            rb(doc, container, "aa");
            let annotation = rt(doc, container, "");
            atomic = inline_block(doc, annotation, 10, 10);
        },
    );
    let (doc, _) = lay_out(fixture);
    border_box(&doc, atomic)
}

#[test]
fn atomic_inlines_in_vertical_ruby_are_planned() {
    let planned = |mode: &str| {
        let mut container = 0;
        let fixture = block_fixture(&format!("writing-mode:{mode}"), |doc, root| {
            container = ruby(doc, root);
            rb(doc, container, "a");
            let annotation = rt(doc, container, "x");
            inline_block(doc, annotation, 5, 5);
        });
        plan(&fixture.doc, &fixture.cascade, container).is_some()
    };
    assert!(planned("horizontal-tb"));
    assert!(planned("vertical-rl"));
    assert!(planned("vertical-lr"));
}

#[test]
fn atomic_inlines_in_a_vertical_rl_annotation_are_centered_beside_their_base() {
    // The box is centered along the 20px of base text, and sits across the
    // right edge of the line, the line-over side, as a box in a horizontal
    // annotation sits across the top edge (5px past it, at y = -5).
    let atomic = vertical_annotation_atomic("vertical-rl", "ltr");
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    assert_eq!((atomic.0, atomic.1), (95.0, 5.0), "{atomic:?}");
}

#[test]
fn atomic_inlines_in_a_vertical_lr_annotation_are_centered_beside_their_base() {
    // The line-over side is the right edge, at the end of a block axis that
    // runs from the left: the box sits across the line's right edge at 20px.
    let atomic = vertical_annotation_atomic("vertical-lr", "ltr");
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    assert_eq!((atomic.0, atomic.1), (15.0, 5.0), "{atomic:?}");
}

#[test]
fn atomic_inlines_in_a_vertical_annotation_follow_a_right_to_left_base() {
    // The base text runs up from the bottom edge, and the box is centered on
    // it.
    let atomic = vertical_annotation_atomic("vertical-rl", "rtl");
    assert_eq!((atomic.2, atomic.3), (10.0, 10.0), "{atomic:?}");
    assert_eq!((atomic.0, atomic.1), (95.0, 85.0), "{atomic:?}");
}

/// Move the node `id` to the end of the children of `parent`.
fn move_to(doc: &mut Document, parent: usize, id: usize) {
    doc.append_child(parent, id).expect("move the box");
}

/// The ruby content that `place` builds around a box of 20 × 30 px with
/// `display`, as the box and the runs of the laid-out paragraph.
fn block_in_ruby(
    display: &str,
    place: fn(&mut Document, usize, usize),
) -> ((f32, f32, f32, f32), Vec<Run>) {
    let mut id = 0;
    let fixture = block_fixture("line-height:20px", |doc, root| {
        let container = ruby(doc, root);
        id = element(
            doc,
            container,
            "div",
            &format!("display:{display};width:20px;height:30px"),
        );
        place(doc, container, id);
    });
    let (doc, runs) = lay_out(fixture);
    (border_box(&doc, id), runs)
}

#[test]
fn a_block_level_box_in_ruby_content_is_laid_out_as_an_inline_block() {
    // Where the box goes: it is the ruby's own child, or it moves into a base,
    // an inline box of a base, an annotation, or a base of a base container.
    let places: [fn(&mut Document, usize, usize); 6] = [
        |doc, ruby, _| {
            rt(doc, ruby, "x");
        },
        |doc, ruby, id| {
            let base = rb(doc, ruby, "a");
            move_to(doc, base, id);
            rt(doc, ruby, "x");
        },
        |doc, ruby, id| {
            let base = rb(doc, ruby, "a");
            let span = element(doc, base, "span", "display:inline");
            move_to(doc, span, id);
            rt(doc, ruby, "x");
        },
        |doc, ruby, id| {
            rb(doc, ruby, "a");
            let annotation = rt(doc, ruby, "x");
            move_to(doc, annotation, id);
        },
        |doc, ruby, id| {
            rb(doc, ruby, "a");
            let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
            let annotation = rt(doc, rtc, "x");
            move_to(doc, annotation, id);
        },
        |doc, ruby, id| {
            let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
            let base = rb(doc, rbc, "a");
            move_to(doc, base, id);
            rt(doc, ruby, "x");
        },
    ];
    for (index, place) in places.into_iter().enumerate() {
        let block = block_in_ruby("block", place);
        assert_eq!(block, block_in_ruby("inline-block", place), "place {index}");
        assert_eq!((block.0.2, block.0.3), (20.0, 30.0), "place {index}");
    }
}

#[test]
fn a_block_level_box_in_ruby_content_keeps_the_ruby_planned() {
    let mut container = 0;
    let mut id = 0;
    let fixture = block_fixture("", |doc, root| {
        container = ruby(doc, root);
        let base = rb(doc, container, "a");
        let span = element(doc, base, "span", "display:inline");
        id = element(doc, span, "div", "display:block");
        rt(doc, container, "x");
    });
    assert!(plan(&fixture.doc, &fixture.cascade, container).is_some());
    assert_eq!(
        box_kind(&fixture.cascade, &fixture.doc, id),
        Some(IfcBoxKind::Atomic)
    );
}

#[test]
fn a_block_level_box_outside_ruby_content_stays_a_block() {
    let mut ids = (0, 0);
    let fixture = block_fixture("", |doc, root| {
        // A block in an inline box that is not in a ruby, and one in a ruby's
        // sibling.
        let span = element(doc, root, "span", "display:inline");
        ids.0 = element(doc, span, "div", "display:block");
        ids.1 = element(doc, root, "div", "display:block");
        let container = ruby(doc, root);
        rb(doc, container, "a");
    });
    for id in [ids.0, ids.1] {
        assert_eq!(
            box_kind(&fixture.cascade, &fixture.doc, id),
            Some(IfcBoxKind::Block)
        );
    }
}

#[test]
fn a_misparented_base_or_base_container_is_an_inline_box() {
    // The ruby with `tag` boxes in a base, in a text container and in an
    // inline box of a base, as the first glyph of each of its runs.
    let layout = |tag: &str, display: &str| {
        glyph_positions(|doc, ruby| {
            let style = format!("display:{display}");
            let base = rb(doc, ruby, "A");
            text_element(doc, base, tag, &style, "B");
            doc.append_text(base, "C");
            rt(doc, ruby, "x");
            let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
            doc.append_text(rtc, "T");
            text_element(doc, rtc, tag, &style, "R");
            doc.append_text(rtc, "U");
            let base = rb(doc, ruby, "D");
            let span = element(doc, base, "span", "display:inline");
            text_element(doc, span, tag, &style, "E");
            rt(doc, ruby, "y");
        })
    };
    for (tag, display) in [("rb", "ruby-base"), ("rbc", "ruby-base-container")] {
        assert_eq!(layout(tag, display), layout("span", "inline"), "{display}");
    }
}

#[test]
fn a_misparented_base_keeps_the_ruby_planned() {
    assert!(is_planned(|doc, ruby| {
        let base = rb(doc, ruby, "a");
        rb(doc, base, "b");
        rt(doc, ruby, "x");
    }));
    assert!(is_planned(|doc, ruby| {
        rb(doc, ruby, "a");
        let rtc = element(doc, ruby, "rtc", "display:ruby-text-container");
        rb(doc, rtc, "b");
    }));
    assert!(is_planned(|doc, ruby| {
        let rbc = element(doc, ruby, "rbc", "display:ruby-base-container");
        let inner = element(doc, rbc, "rbc", "display:ruby-base-container");
        rb(doc, inner, "a");
        rt(doc, ruby, "x");
    }));
}

#[test]
fn a_block_level_box_with_an_auto_width_shrinks_to_fit_in_ruby_content() {
    let lay = |display: &str| {
        let mut id = 0;
        let fixture = block_fixture("line-height:20px", |doc, root| {
            let container = ruby(doc, root);
            rb(doc, container, "a");
            id = text_element(doc, container, "div", &format!("display:{display}"), "text");
            rt(doc, container, "x");
        });
        let (doc, runs) = lay_out(fixture);
        (border_box(&doc, id), runs)
    };
    let block = lay("block");
    assert_eq!(block, lay("inline-block"));
    // Four glyphs wide, not the width of the paragraph.
    assert!(block.0.2 > 0.0 && block.0.2 < 400.0, "{block:?}");
}

#[test]
fn a_block_level_box_in_an_inter_character_annotation_falls_back() {
    // An atomic inline in an annotation that is turned beside its base does
    // not follow the turn, and a block is one now.
    assert!(!is_planned_with(
        "display:ruby;ruby-position:inter-character",
        |doc, ruby| {
            rb(doc, ruby, "a");
            let annotation = rt(doc, ruby, "x");
            element(doc, annotation, "div", "display:block");
        }
    ));
    assert!(is_planned_with(
        "display:ruby;ruby-position:over",
        |doc, ruby| {
            rb(doc, ruby, "a");
            let annotation = rt(doc, ruby, "x");
            element(doc, annotation, "div", "display:block");
        }
    ));
}

#[test]
fn generated_content_of_a_contents_box_in_a_container_is_content_of_the_container() {
    // The `::before` of a `display: contents` box takes the box's place
    // with its children: an anonymous annotation in a text container, an
    // anonymous base in a base container.
    for container_tag in ["rtc", "rbc"] {
        let mut container = 0;
        let fixture = sheet_fixture("b::before { content: 'g' }", "", |doc, root| {
            container = ruby(doc, root);
            if container_tag == "rtc" {
                rb(doc, container, "a");
                let rtc = element(doc, container, "rtc", "display:ruby-text-container");
                let wrapper = element(doc, rtc, "b", "display:contents");
                rt(doc, wrapper, "x");
            } else {
                let rbc = element(doc, container, "rbc", "display:ruby-base-container");
                let wrapper = element(doc, rbc, "b", "display:contents");
                rb(doc, wrapper, "a");
                rt(doc, container, "x");
            }
        });
        let plan = plan(&fixture.doc, &fixture.cascade, container).expect(container_tag);
        let parts: usize = plan
            .segments
            .iter()
            .map(|segment| {
                segment.bases.len()
                    + segment
                        .levels
                        .iter()
                        .map(|level| level.annotations.len())
                        .sum::<usize>()
            })
            .sum();
        assert_eq!(parts, 3, "{container_tag}");
    }
}
