//! Multicolumn paint projections preserve the producer's column placement.

use raikiri_html::{
    ClipKind, DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, PaintEvent,
    RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(body: &str, css: &str) -> DocumentLayout {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:180px 160px;margin:0}}body{{margin:0;font:20px/20px Ahem}}p{{margin:0}}.mc{{width:100px;column-count:2;column-gap:20px;orphans:1;widows:1}}{css}</style>{body}"
    );
    let parsed = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(document) = layout(
        &parsed,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("completed layout")
    };
    document
}

fn rules(document: &DocumentLayout) -> Vec<(f32, f32, f32, f32)> {
    let page = document.page(0).unwrap();
    page.paint_order()
        .iter()
        .filter_map(|event| match event {
            PaintEvent::ColumnRule(rule) => {
                Some((rule.rect.x, rule.rect.y, rule.rect.width, rule.rect.height))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn public_wide_rule_is_below_the_owners_outside_text_marker() {
    for overflow in ["", "overflow:hidden"] {
        let document = lay_out(
            "<div class=mc><p>A<br>B<br>C<br>D</p></div>",
            &format!(
                ".mc{{display:list-item;list-style-position:outside;margin-left:40px;height:40px;column-rule:200px solid red;{overflow}}}.mc::marker{{content:'X';color:blue}}"
            ),
        );
        let page = document.page(0).unwrap();
        let runs = page.text_runs();
        let marker = runs.iter().find(|run| run.text == "X").unwrap();
        assert_eq!(marker.origin, (20.0, 16.0));
        let events = page.paint_order_for_text_runs(&runs);
        let rule_index = events
            .iter()
            .position(|event| matches!(event, PaintEvent::ColumnRule(_)))
            .unwrap();
        let marker_index = events
            .iter()
            .position(|event| matches!(event, PaintEvent::TextLine(line) if *line == marker.line))
            .unwrap();
        assert!(rule_index < marker_index);
        let mut clips = 0;
        for event in &events {
            match event {
                PaintEvent::PushClip(_, _) => clips += 1,
                PaintEvent::PopClip => clips -= 1,
                PaintEvent::TextLine(line) if *line == marker.line => {
                    assert_eq!(clips, usize::from(!overflow.is_empty()));
                }
                _ => {}
            }
        }
        assert_eq!(clips, 0);
    }
}

#[test]
fn public_rules_are_literal_gap_rectangles_and_do_not_move_text() {
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div><p>E</p>",
        ".mc{column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(49.0, 0.0, 2.0, 40.0)]);
    let page = document.page(0).unwrap();
    let runs = page.text_runs();
    let events = page.paint_order_for_text_runs(&runs);
    let index = events
        .iter()
        .position(|event| matches!(event, PaintEvent::ColumnRule(_)))
        .unwrap();
    assert!(
        events[..index]
            .iter()
            .any(|event| matches!(event, PaintEvent::Box(_)))
    );
    assert!(
        !events[..index]
            .iter()
            .any(|event| matches!(event, PaintEvent::TextLine(_)))
    );
    assert_eq!(
        runs.iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [
            ("A", (0.0, 16.0)),
            ("B", (0.0, 36.0)),
            ("C", (60.0, 16.0)),
            ("D", (60.0, 36.0)),
            ("E", (0.0, 56.0)),
        ]
    );
}

#[test]
fn public_rules_use_content_insets_and_the_full_fixed_column_height() {
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div>",
        ".mc{height:60px;padding:4px 5px;border:1px solid black;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(55.0, 5.0, 2.0, 60.0)]);
}

#[test]
fn public_rules_do_not_adjoin_empty_columns() {
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div>",
        ".mc{width:160px;column-count:3;height:40px;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(49.0, 0.0, 2.0, 40.0)]);
    let document = lay_out(
        "<div class=mc>A</div>",
        ".mc{height:60px;column-rule:2px solid red}",
    );
    assert!(rules(&document).is_empty());
}

#[test]
fn public_rules_of_an_rtl_container_sit_in_the_gaps_after_each_column_to_the_left() {
    // Two 40px columns around a 20px gap: the gap is the same as for a
    // left-to-right container.
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div>",
        ".mc{direction:rtl;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(49.0, 0.0, 2.0, 40.0)]);
    // The first column is at the right edge, so the gap between the two used
    // columns of three is the right one.
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div>",
        ".mc{direction:rtl;width:160px;column-count:3;height:40px;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(109.0, 0.0, 2.0, 40.0)]);
}

#[test]
fn relative_content_offsets_do_not_change_column_occupancy() {
    // An atomic inline cannot be split, so it stays in the first column
    // wherever the offset puts it and there is nothing to draw a rule between.
    let document = lay_out(
        "<div class=mc><span style='display:inline-block;width:20px;height:20px;position:relative;left:60px;background:blue'></span></div>",
        ".mc{height:20px;column-rule:2px solid red}",
    );
    assert!(rules(&document).is_empty());
    // A block of the same height is split between the two balanced columns,
    // the offset does not change that, and the rule sits between the pieces.
    let document = lay_out(
        "<div class=mc><div style='height:20px;position:relative;left:60px;background:blue'></div></div>",
        ".mc{height:20px;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(49.0, 0.0, 2.0, 20.0)]);
    // The shifted block still fills the first column, so the next one starts
    // the second column and the rule sits between them as without the offset.
    let document = lay_out(
        "<div class=mc><div style='height:20px;position:relative;left:60px;background:blue'></div><div style='height:20px;background:lime'></div></div>",
        ".mc{height:20px;column-rule:2px solid red}",
    );
    assert_eq!(rules(&document), [(49.0, 0.0, 2.0, 20.0)]);
}

#[test]
fn foundational_relative_offsets_preserve_the_flow_column_slots() {
    for inset in [
        "left:60px",
        "right:-60px",
        "left:60%",
        "left:calc(30% + 30px)",
    ] {
        let body = format!(
            "<div class=mc><div style='height:40px;min-width:40px;position:relative;{inset};background:blue'><br></div><div style='height:40px;min-width:40px;background:lime'><br></div></div>"
        );
        let document = lay_out(&body, ".mc{height:20px;column-rule:2px solid red}");
        // Each 40px box is sliced at the end of a 20px column, as Chromium
        // slices it, so the two fill four columns, two of them overflow
        // columns, with a rule between each pair.
        assert_eq!(
            rules(&document),
            [
                (49.0, 0.0, 2.0, 20.0),
                (109.0, 0.0, 2.0, 20.0),
                (169.0, 0.0, 2.0, 20.0)
            ],
            "{inset}"
        );
    }
}

#[test]
fn public_rule_slices_respect_page_margins_on_every_page() {
    let letters = (b'A'..=b'Z')
        .map(|letter| (letter as char).to_string())
        .collect::<Vec<_>>()
        .join("<br>");
    let document = lay_out(
        &format!("<div class=mc>{letters}</div>"),
        "@page{margin:20px}.mc{height:260px;column-rule:2px solid red}",
    );
    assert_eq!(document.page_count(), 3);
    // Each page's columns are a row of their own, whose rule starts its
    // pattern at the top of the page's columns.
    for (page_index, height) in [(0, 120.0), (1, 120.0), (2, 20.0)] {
        let page = document.page(page_index).unwrap();
        let rules = page
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::ColumnRule(rule) => Some(rule),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(rules.len(), 1);
        assert_eq!(
            rules[0].rect,
            raikiri_traits::PaintRect::new(69.0, 20.0, 2.0, height)
        );
        assert_eq!(rules[0].pattern_origin, 20.0);
        assert_eq!(rules[0].pattern_height, height);
    }
}

#[test]
fn public_rule_is_inside_owner_opacity_and_overflow_but_outside_its_columns() {
    let document = lay_out(
        "<div class=mc>A<br>B<br>C<br>D</div>",
        ".mc{height:40px;opacity:.5;overflow:hidden;column-rule:160px solid red}",
    );
    let page = document.page(0).unwrap();
    let mut opacity = Vec::new();
    let mut clips = Vec::new();
    let mut found = 0;
    for event in page.paint_order() {
        match event {
            PaintEvent::PushOpacity(alpha) => opacity.push(alpha),
            PaintEvent::PopOpacity => {
                opacity.pop().unwrap();
            }
            PaintEvent::PushClip(clip, kind) => clips.push((clip, kind)),
            PaintEvent::PopClip => {
                clips.pop().unwrap();
            }
            PaintEvent::ColumnRule(rule) => {
                found += 1;
                assert_eq!(opacity, [0.5]);
                assert_eq!(
                    rule.rect,
                    raikiri_traits::PaintRect::new(-30.0, 0.0, 160.0, 40.0)
                );
                assert!(
                    clips
                        .iter()
                        .any(|(clip, kind)| matches!(kind, ClipKind::Overflow)
                            && clip.rect == raikiri_traits::PaintRect::new(0.0, 0.0, 100.0, 40.0))
                );
                assert!(
                    !clips
                        .iter()
                        .any(|(_, kind)| matches!(kind, ClipKind::Fragmentainer))
                );
            }
            _ => {}
        }
    }
    assert_eq!(found, 1);
    assert!(clips.is_empty());
    assert!(opacity.is_empty());
}

#[test]
fn rule_slices_start_their_pattern_on_each_page() {
    let letters = (b'A'..=b'Z')
        .map(|letter| (letter as char).to_string())
        .collect::<Vec<_>>()
        .join("<br>");
    let document = lay_out(
        &format!("<div class=mc>{letters}</div>"),
        ".mc{height:260px;column-rule:2px dashed red}",
    );
    assert_eq!(document.page_count(), 2);
    // The lines fill the columns page by page, so each page's columns are a
    // row with a rule of its own, down to the end of the definite height.
    for (page_index, height) in [(0, 160.0), (1, 100.0)] {
        let page = document.page(page_index).unwrap();
        let rules = page
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::ColumnRule(rule) => Some(rule),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(rules.len(), 1);
        assert_eq!(
            rules[0].rect,
            raikiri_traits::PaintRect::new(49.0, 0.0, 2.0, height)
        );
        assert_eq!(rules[0].pattern_origin, 0.0);
        assert_eq!(rules[0].pattern_height, height);
    }
}

#[test]
fn hidden_or_off_page_rules_do_not_emit_public_commands() {
    for style in ["visibility:hidden", "position:relative;top:160px"] {
        let document = lay_out(
            "<div class=mc>A<br>B<br>C<br>D</div>",
            &format!(".mc{{height:40px;column-rule:2px solid red;{style}}}"),
        );
        assert!(rules(&document).is_empty());
    }
}

#[test]
fn a_nested_container_continued_in_the_next_outer_column_draws_rules_in_each_row() {
    let document = lay_out(
        "<div class=mc><p>W</p><div class=inner><p>A<br>B<br>C<br>D<br>E<br>F</p></div></div>",
        ".mc{width:160px;height:60px;column-fill:auto}.inner{columns:2;column-gap:10px;column-rule:2px solid}",
    );
    // The first row is below W, the second at the top of the next outer
    // column, each with a rule between its two columns.
    assert_eq!(
        rules(&document),
        [(34.0, 20.0, 2.0, 40.0), (124.0, 0.0, 2.0, 20.0)]
    );
}

#[test]
fn column_properties_do_not_apply_to_flex_grid_or_table_boxes() {
    for display in [
        "flex",
        "inline-flex",
        "grid",
        "inline-grid",
        "table",
        "inline-table",
    ] {
        let document = lay_out(
            "<div class=mc><p>A</p><p>B</p><p>C</p><p>D</p></div>",
            &format!(".mc{{display:{display};columns:2;column-rule:4px solid red}}"),
        );
        // A flex container draws its column rule in the gaps between its
        // items (CSS Gaps 1); none of these boxes makes columns of its own.
        let expected = if display.ends_with("flex") { 3 } else { 0 };
        assert_eq!(rules(&document).len(), expected, "{display}");
    }
}

#[test]
fn a_definite_height_container_breaks_paragraphs_between_its_columns() {
    // Paragraphs fill the columns as the lines of one paragraph do, padding
    // or not.
    for css in [".mc{height:40px}", ".mc{height:40px;padding:5px}"] {
        let placements = |body: &str| {
            let document = lay_out(
                &format!("<div class=mc style='column-rule:2px solid red'>{body}</div>"),
                css,
            );
            let runs: Vec<_> = document
                .page(0)
                .unwrap()
                .text_runs()
                .iter()
                .map(|run| (run.text.to_owned(), run.origin))
                .collect();
            (runs, rules(&document))
        };
        let paragraphs = placements("<p>A</p><p>B</p><p>C</p><p>D</p>");
        assert_eq!(paragraphs, placements("<p>A<br>B<br>C<br>D</p>"), "{css}");
        let inset = if css.contains("padding") { 5.0 } else { 0.0 };
        assert_eq!(
            paragraphs.0[2],
            ("C".to_owned(), (60.0 + inset, 16.0 + inset)),
            "{css}"
        );
        assert_eq!(
            paragraphs.1,
            vec![(49.0 + inset, inset, 2.0, 40.0)],
            "{css}"
        );
    }
}

#[test]
fn paragraphs_past_the_last_column_sit_in_overflow_columns() {
    // CSS Multi-column Layout 1, 8.2: content that does not fit in the
    // columns of a definite-height container continues in columns after
    // them, outside the container.
    for css in [".mc{height:30px}", ".mc{max-height:30px}"] {
        let document = lay_out(
            "<div class=mc><p>A</p><p>B</p><p>C<br>D<br>E</p></div>",
            css,
        );
        let runs: Vec<_> = document
            .page(0)
            .unwrap()
            .text_runs()
            .iter()
            .map(|run| (run.text.to_owned(), run.origin))
            .collect();
        assert_eq!(
            runs,
            [
                ("A", (0.0, 16.0)),
                ("B", (60.0, 16.0)),
                ("C", (120.0, 16.0)),
                ("D", (180.0, 16.0)),
                ("E", (240.0, 16.0))
            ]
            .map(|(text, origin)| (text.to_owned(), origin)),
            "{css}"
        );
    }
}

#[test]
fn right_to_left_paragraphs_keep_their_column_progression() {
    let runs = |body: &str| {
        let document = lay_out(
            &format!("<div class=mc>{body}</div>"),
            ".mc{height:40px;direction:rtl}",
        );
        document
            .page(0)
            .unwrap()
            .text_runs()
            .iter()
            .map(|run| (run.text.to_owned(), run.origin))
            .collect::<Vec<_>>()
    };
    let paragraphs = runs("<p>A</p><p>B</p><p>C</p><p>D</p>");
    let first = paragraphs.iter().find(|(text, _)| text == "A").unwrap().1;
    let last = paragraphs.iter().find(|(text, _)| text == "D").unwrap().1;
    // Columns progress from right to left, so later paragraphs never sit
    // right of earlier ones.
    assert!(last.0 <= first.0, "{paragraphs:?}");
}

#[test]
fn a_paragraph_broken_between_columns_hands_its_end_to_the_next_one() {
    let runs = |body: &str| {
        let document = lay_out(&format!("<div class=mc>{body}</div>"), ".mc{height:40px}");
        document
            .page(0)
            .unwrap()
            .text_runs()
            .iter()
            .map(|run| (run.text.to_owned(), run.origin))
            .collect::<Vec<_>>()
    };
    let expected = |placements: &[(&str, (f32, f32))]| {
        placements
            .iter()
            .map(|&(text, origin)| (text.to_owned(), origin))
            .collect::<Vec<_>>()
    };
    // Each paragraph starts where the one before it ends, and lines past the
    // last column continue in overflow columns.
    assert_eq!(
        runs("<p>A<br>B<br>C<br>D<br>E</p><p>F</p>"),
        expected(&[
            ("A", (0.0, 16.0)),
            ("B", (0.0, 36.0)),
            ("C", (60.0, 16.0)),
            ("D", (60.0, 36.0)),
            ("E", (120.0, 16.0)),
            ("F", (120.0, 36.0)),
        ])
    );
    assert_eq!(
        runs("<p>X</p><p>A<br>B<br>C<br>D<br>E</p>"),
        expected(&[
            ("X", (0.0, 16.0)),
            ("A", (0.0, 36.0)),
            ("B", (60.0, 16.0)),
            ("C", (60.0, 36.0)),
            ("D", (120.0, 16.0)),
            ("E", (120.0, 36.0)),
        ])
    );
    assert_eq!(
        runs("<p>A<br>B<br>C<br>D<br>E</p>"),
        expected(&[
            ("A", (0.0, 16.0)),
            ("B", (0.0, 36.0)),
            ("C", (60.0, 16.0)),
            ("D", (60.0, 36.0)),
            ("E", (120.0, 16.0)),
        ])
    );
}

#[test]
fn a_relatively_positioned_paragraph_is_offset_once() {
    let document = lay_out(
        "<div class=mc><p style='position:relative;left:10px'>A</p><p>B</p></div>",
        ".mc{height:40px}",
    );
    let runs: Vec<_> = document
        .page(0)
        .unwrap()
        .text_runs()
        .iter()
        .map(|run| (run.text.to_owned(), run.origin))
        .collect();
    // The columns are balanced rather than filled in turn: each paragraph is
    // one column of the two, and the offset moves only the first.
    assert_eq!(
        runs,
        [("A", (10.0, 16.0)), ("B", (60.0, 16.0))].map(|(text, origin)| (text.to_owned(), origin))
    );
}

#[test]
fn a_paragraph_the_planner_declines_still_hands_its_end_to_the_next_one() {
    // A right-to-left paragraph is broken between the columns line by line
    // rather than by the paragraph planner; the next one still follows it.
    let document = lay_out(
        "<div class=mc><p style='direction:rtl'>A<br>B<br>C<br>D<br>E</p><p>F</p></div>",
        ".mc{height:40px}",
    );
    let runs: Vec<_> = document
        .page(0)
        .unwrap()
        .text_runs()
        .iter()
        .map(|run| (run.text.to_owned(), run.origin))
        .collect();
    assert_eq!(runs[4], ("E".to_owned(), (140.0, 16.0)));
    assert_eq!(runs[5], ("F".to_owned(), (120.0, 36.0)));
}

#[test]
fn a_relative_box_in_a_column_keeps_its_text_where_it_is_painted() {
    // Text sits where its glyphs are painted, which is where the same box
    // sits when a margin moves it, or the run is left out.
    let runs = |body: &str| {
        let document = lay_out(
            &format!("<div class=mc{body}</div>"),
            ".mc{height:40px;column-fill:auto}.mc2{column-count:2;height:20px;column-fill:auto}",
        );
        document
            .page(0)
            .unwrap()
            .text_runs()
            .iter()
            .map(|run| (run.text.to_owned(), run.origin))
            .collect::<Vec<_>>()
    };
    let text = "A<br>B<br>C<br>D";
    // The container, a paragraph it places and a box below the box it
    // places move the text for good.
    for (shifted, control) in [
        (
            format!(" style='position:relative;left:5px'><div><p>{text}</p></div>"),
            format!(" style='margin-left:5px'><div><p>{text}</p></div>"),
        ),
        (
            format!("><p style='position:relative;left:5px'>{text}</p>"),
            format!(" style='margin-left:5px'><p>{text}</p>"),
        ),
        (
            format!("><div><div style='position:relative;left:5px'><p>{text}</p></div></div>"),
            format!(" style='margin-left:5px'><div><div><p>{text}</p></div></div>"),
        ),
    ] {
        let expected = runs(&control);
        assert_eq!(expected.len(), 4, "{control}");
        assert_eq!(runs(&shifted), expected, "{shifted}");
    }
    // A box a column places, or a column container inside it, moves with
    // the clip of its column; its text is left out rather than misplaced.
    for (shifted, control) in [
        (
            format!("><div style='position:relative;left:5px'><p>{text}</p></div>"),
            format!(" style='margin-left:5px'><div><p>{text}</p></div>"),
        ),
        (
            format!("><div style='position:relative;left:5px;width:40px'><p>{text}</p></div>"),
            format!(" style='margin-left:5px'><div style='width:40px'><p>{text}</p></div>"),
        ),
        (
            format!(
                "><div style='position:relative;left:5px'><div class=mc2><p>{text}</p></div></div>"
            ),
            format!(" style='margin-left:5px'><div><div class=mc2><p>{text}</p></div></div>"),
        ),
    ] {
        let placed = runs(&shifted);
        assert!(placed.is_empty() || placed == runs(&control), "{shifted}");
    }
}

#[test]
fn a_wrapper_with_a_width_in_a_right_to_left_container_reports_its_text_at_the_column_edges() {
    let runs = |body: &str, css: &str| {
        lay_out(body, css)
            .page(0)
            .unwrap()
            .text_runs()
            .iter()
            .map(|run| (run.text.to_owned(), run.origin))
            .collect::<Vec<_>>()
    };
    let placed = runs(
        "<div class=mc><div style='width:30px'><p>A<br>B<br>C<br>D</p></div></div>",
        ".mc{height:40px;column-fill:auto;direction:rtl}",
    );
    let control = runs(
        "<div style='position:absolute;direction:rtl;left:70px;top:0;width:30px'><p>A<br>B</p></div><div style='position:absolute;direction:rtl;left:10px;top:0;width:30px'><p>C<br>D</p></div>",
        "",
    );
    assert_eq!(control.len(), 4);
    assert_eq!(placed, control);
}

#[test]
fn an_atomic_inline_in_a_column_reports_its_box_and_text_in_that_column() {
    let document = lay_out(
        "<div class=mc style='height:40px'><p>A<br>B<br><span style='display:inline-block;vertical-align:top;width:15px;height:20px'>X</span>C<br>D</p></div>",
        "",
    );
    let page = document.page(0).unwrap();
    let dom = page.dom();
    let boxes: Vec<_> = page
        .fragments()
        .filter(|fragment| {
            fragment.kind() == raikiri_html::FragmentKind::Box
                && dom.local_name(fragment.node()) == Some("span")
        })
        .map(|fragment| {
            let rect = fragment.rect();
            (rect.x, rect.y, rect.width, rect.height)
        })
        .collect();
    assert_eq!(boxes, [(60.0, 0.0, 15.0, 20.0)]);
    assert_eq!(
        page.text_runs()
            .iter()
            .map(|run| (run.text, run.origin))
            .collect::<Vec<_>>(),
        [
            ("A", (0.0, 16.0)),
            ("B", (0.0, 36.0)),
            ("C", (75.0, 16.0)),
            ("D", (60.0, 36.0)),
            ("X", (60.0, 16.0)),
        ]
    );
}

#[test]
fn a_page_whose_lines_fill_one_column_has_no_rule() {
    let letters = (b'A'..=b'I')
        .map(|letter| (letter as char).to_string())
        .collect::<Vec<_>>()
        .join("<br>");
    let document = lay_out(
        &format!("<div style='height:80px'></div><div class=mc>{letters}</div>"),
        ".mc{orphans:2;widows:2;column-rule:2px solid red}",
    );
    assert_eq!(document.page_count(), 2);
    let page_rules = |index| {
        document
            .page(index)
            .unwrap()
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::ColumnRule(rule) => Some(rule.rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        page_rules(0),
        [raikiri_traits::PaintRect::new(49.0, 80.0, 2.0, 80.0)]
    );
    assert!(page_rules(1).is_empty());
}

#[test]
fn public_rules_of_wrapped_rows_cross_each_row_between_its_used_columns() {
    // Rows of 20px columns 10px apart: the rule of each row is as long as
    // the row, and the last row, with content in one column, has none.
    let document = lay_out(
        "<div class=mc><div style='height:85px'></div></div>",
        ".mc{column-height:20px;row-gap:10px;column-fill:auto;column-rule:2px solid red}",
    );
    assert_eq!(
        rules(&document),
        [(49.0, 0.0, 2.0, 20.0), (49.0, 30.0, 2.0, 20.0)]
    );
    // Rules stop at spanners, and the balanced last row is as long as its
    // columns.
    let document = lay_out(
        "<div class=mc><div style='height:10px'></div><div style='column-span:all;height:5px'></div><div style='height:20px'></div></div>",
        ".mc{column-height:20px;row-gap:10px;column-rule:2px solid red}",
    );
    assert_eq!(
        rules(&document),
        [(49.0, 0.0, 2.0, 5.0), (49.0, 10.0, 2.0, 10.0)]
    );
    // Rows with no two used columns side by side have no rule, though the
    // columns they use follow one another across the rows and spanners.
    let document = lay_out(
        "<div class=mc><div style='height:15px;contain:size'></div><div style='column-span:all;height:5px'></div><div style='height:15px;contain:size'></div></div>",
        ".mc{height:60px;column-height:20px;row-gap:10px;column-fill:auto;column-rule:2px solid red}",
    );
    assert!(rules(&document).is_empty());
}

#[test]
fn rows_broken_across_outer_columns_draw_their_rules_in_the_outer_column_that_holds_them() {
    // Rows of 40px columns 10px apart in outer columns 100px high: the
    // third row moves to the next outer column, and the rule of the row it
    // leaves runs to the end of the outer column, as in Chromium.
    let document = lay_out(
        "<div class=outer><div class=rows><div style='height:240px'></div></div></div>",
        ".outer{columns:2;column-gap:20px;width:220px;height:100px;column-fill:auto}\
         .rows{columns:2;gap:10px;column-height:40px;column-fill:auto;column-rule:4px solid red}",
    );
    assert_eq!(
        rules(&document),
        [
            (48.0, 0.0, 4.0, 40.0),
            (48.0, 50.0, 4.0, 50.0),
            (168.0, 0.0, 4.0, 40.0)
        ]
    );
}
