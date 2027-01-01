use super::*;
use crate::layout::dispatch::block_flow::context::BlockFormattingContext;
use crate::layout::ifc::projection::project_ifc;
use crate::layout::ifc::test_support::{ahem_fonts, block_fixture};
use crate::layout::protocol::FloatDirection;
use raikiri_layout_geometry::Size;
use raikiri_layout_style::values::Clear;
use shodo::limits::Limits;

fn root_of(css: &str, text: &str) -> (IfcRoot, LayoutContext) {
    // Ahem at 10px: an explicit line-height keeps these tests about breaking,
    // not about how `normal` resolves.
    let css = format!("line-height:10px;{css}");
    let fixture = block_fixture(&css, |doc, root| {
        doc.append_text(root, text);
    });
    let mut cx = LayoutContext::new();
    let projected = project_ifc(
        &fixture.doc,
        &fixture.cascade,
        fixture.root,
        &mut cx,
        &ahem_fonts(),
        &Limits::default(),
    )
    .expect("project");
    (IfcRoot::new(projected), cx)
}

#[test]
fn indent_resolves_against_the_content_width() {
    use raikiri_style::ComputedTextIndent as I;
    use raikiri_style::property::CalcLengthPercentage;
    assert_eq!(resolve_indent(I::Px(7.0), 200.0), 7.0);
    assert_eq!(resolve_indent(I::Percent(10.0), 200.0), 20.0);
    assert_eq!(
        resolve_indent(
            I::Calc(CalcLengthPercentage {
                percent: 10.0,
                px: 3.0
            }),
            200.0
        ),
        23.0
    );
}

#[test]
fn break_lines_sums_the_line_advances() {
    let (root, mut cx) = root_of("", "aaaa bbbb cccc");
    // Ahem at 10px: every character is 10px wide and the line is 10px tall.
    let lines = break_lines(&root, &mut cx, 50.0);
    assert_eq!(lines.lines.len(), 3);
    assert_eq!(lines.height, 30.0);
    assert_eq!(lines.width, 50.0);
}

#[test]
fn break_lines_uses_vertical_writing_mode_and_inline_extent() {
    let (root, mut cx) = root_of("writing-mode:vertical-rl", "aaaa bbbb cccc");
    let lines = break_lines(&root, &mut cx, 30.0);

    assert_eq!(lines.width, 30.0);
    assert_eq!(lines.lines.len(), 3);
    assert!(lines.lines.iter().all(|line| {
        line.writing_mode() == WritingMode::VerticalRl && line.block_size() == 10.0
    }));
}

#[test]
fn intrinsic_widths_are_the_longest_word_and_the_whole_line() {
    let (root, mut cx) = root_of("", "aaaa bbbbbb cc");
    assert_eq!(intrinsic_widths(&root, &mut cx), (60.0, 140.0));
}

#[test]
fn text_indent_moves_the_first_line_break() {
    let (root, mut cx) = root_of("text-indent:20px", "aaaa bbbb");
    // 50 - 20 leaves 30px for the first line, so "aaaa" no longer fits.
    let lines = break_lines(&root, &mut cx, 50.0);
    assert_eq!(lines.lines.len(), 2);
}

#[test]
fn first_baseline_is_the_alphabetic_baseline_of_line_one() {
    let (root, mut cx) = root_of("", "aa");
    let lines = break_lines(&root, &mut cx, 100.0);
    // Ahem ascent is 0.8em.
    assert_eq!(first_baseline(&lines), Some(8.0));
}

#[test]
fn last_baseline_adds_the_offset_of_the_last_line() {
    let (root, mut cx) = root_of("", "aaaa bbbb");
    let lines = break_lines(&root, &mut cx, 50.0);
    assert_eq!(lines.lines.len(), 2);
    // `Line::baseline` is relative to its own line; the second line starts
    // 10px below the first.
    assert_eq!(last_baseline(&lines), Some(18.0));
}

/// Text, size and block offset of every line.
fn shape_of(lines: &[shodo::Line]) -> Vec<(String, f32, f32, f32)> {
    lines
        .iter()
        .map(|line| {
            (
                line.text()[line.text_range()].trim_end().to_owned(),
                line.inline_size(),
                line.block_size(),
                line.block_offset(),
            )
        })
        .collect()
}

#[test]
fn place_lines_matches_break_all_without_floats() {
    for (text, width) in [
        ("aaaa bbbb cccc", 50.0_f32),
        ("aaaa bbbb cccc", 100.0),
        ("aaaa bbbb cccc", 500.0),
        ("aa bb cc dd ee ff", 35.0),
    ] {
        let (root, mut cx) = root_of("", text);
        let mut options = root.options;
        options.text_indent.length = resolve_indent(root.indent, width);
        let expected = root
            .paragraph
            .break_all(&mut cx, &options, width, &AtomicSizes::EMPTY);
        let placed = place_lines(
            &root.paragraph,
            &options,
            &mut cx,
            &AtomicSizes::EMPTY,
            width,
            super::IfcAxes::new(root.writing_mode, shodo::geometry::Direction::Ltr),
            None,
            |_, _| LineSpace {
                inline_start: 0.0,
                inline_size: width,
            },
        );
        assert_eq!(
            shape_of(&placed.lines),
            shape_of(&expected),
            "{text} @ {width}"
        );
        assert_eq!(placed.width, width);
        assert_eq!(
            placed.height,
            expected.iter().map(|l| l.block_size()).sum::<f32>()
        );
    }
}

#[test]
fn place_lines_asks_for_the_space_at_each_line_offset() {
    let (root, mut cx) = root_of("", "aaaa bbbb cccc");
    let mut asked = Vec::new();
    let placed = place_lines(
        &root.paragraph,
        &root.options,
        &mut cx,
        &AtomicSizes::EMPTY,
        50.0,
        super::IfcAxes::new(root.writing_mode, shodo::geometry::Direction::Ltr),
        None,
        |y, height| {
            asked.push(y);
            let _ = height;
            LineSpace {
                inline_start: 0.0,
                inline_size: 50.0,
            }
        },
    );
    assert_eq!(placed.lines.len(), 3);
    // Every line is laid out at its own block offset (0, 10, 20), and the
    // space is asked again for the height the line turned out to have.
    for offset in [0.0, 10.0, 20.0] {
        assert!(asked.contains(&offset), "{asked:?}");
    }
}

/// A 100px wide context with a left float (30x10 at the top) and a right float
/// (20x30 starting at y=10).
fn two_floats() -> BlockFormattingContext {
    let mut bfc = BlockFormattingContext::new();
    {
        let mut ctx = bfc.root_block_context();
        ctx.set_width(100.0);
        ctx.place_floated_box(
            Size {
                width: 30.0,
                height: 10.0,
            },
            0.0,
            FloatDirection::Left,
            Clear::None,
            false,
        );
        ctx.place_floated_box(
            Size {
                width: 20.0,
                height: 30.0,
            },
            10.0,
            FloatDirection::Right,
            Clear::None,
            false,
        );
    }
    bfc
}

#[test]
fn line_space_reads_the_segment_at_a_line() {
    let mut bfc = two_floats();
    let ctx = bfc.root_block_context();
    // Only the left float is active at y=0..5.
    assert_eq!(
        line_space(&ctx, 0.0, 0.0, 100.0, 0.0, 5.0),
        LineSpace {
            inline_start: 30.0,
            inline_size: 70.0
        }
    );
    // Below both floats the line has the whole width.
    assert_eq!(
        line_space(&ctx, 0.0, 0.0, 100.0, 50.0, 10.0),
        LineSpace {
            inline_start: 0.0,
            inline_size: 100.0
        }
    );
}

#[test]
fn line_space_intersects_the_segments_a_line_spans() {
    let mut bfc = two_floats();
    let ctx = bfc.root_block_context();
    // A 10px line at y=5 spans the left float (until y=10) and the right float
    // (from y=10): it is narrowed by both.
    assert_eq!(
        line_space(&ctx, 0.0, 0.0, 100.0, 5.0, 10.0),
        LineSpace {
            inline_start: 30.0,
            inline_size: 50.0
        }
    );
    // At y=20 only the right float remains.
    assert_eq!(
        line_space(&ctx, 0.0, 0.0, 100.0, 20.0, 10.0),
        LineSpace {
            inline_start: 0.0,
            inline_size: 80.0
        }
    );
}

#[test]
fn line_space_is_relative_to_the_content_box_and_never_wider_than_it() {
    let mut bfc = two_floats();
    let ctx = bfc.root_block_context();
    // A content box that starts 10px in and is 60px wide: the left float still
    // covers 30px of the context, so 20px of this box; the right float does not
    // reach it.
    assert_eq!(
        line_space(&ctx, 10.0, 0.0, 60.0, 0.0, 5.0),
        LineSpace {
            inline_start: 20.0,
            inline_size: 40.0
        }
    );
}

#[test]
fn text_overflow_ellipsis_truncates_only_overflowing_horizontal_lines() {
    let truncated = |css: &str, text: &str| {
        let (root, mut cx) = root_of(css, text);
        let mut lines = break_lines(&root, &mut cx, 50.0);
        apply_text_overflow(&root, &mut lines, &mut cx, 50.0);
        lines
            .lines
            .iter()
            .map(|line| {
                line.fragments()
                    .filter_map(|fragment| match fragment {
                        shodo::Fragment::GlyphRun(run) => Some(run.is_ellipsis()),
                        _ => None,
                    })
                    .any(|ellipsis| ellipsis)
            })
            .collect::<Vec<_>>()
    };
    let nowrap = "white-space:nowrap;overflow:hidden;text-overflow:ellipsis";
    assert_eq!(truncated(nowrap, "aaaaaaaaaa"), vec![true]);
    assert_eq!(truncated(nowrap, "aaaa"), vec![false]);
    // The second line fits; only the long word overflows.
    assert_eq!(
        truncated("overflow:hidden;text-overflow:ellipsis", "aaaaaaaa bb"),
        vec![true, false]
    );
    // Visible overflow and `clip` leave the lines alone.
    assert_eq!(
        truncated("white-space:nowrap;text-overflow:ellipsis", "aaaaaaaaaa"),
        vec![false]
    );
    assert_eq!(
        truncated("white-space:nowrap;overflow:hidden", "aaaaaaaaaa"),
        vec![false]
    );
    // Vertical lines are not truncated.
    assert_eq!(
        truncated(&format!("{nowrap};writing-mode:vertical-rl"), "aaaaaaaaaa"),
        vec![false]
    );
}

#[test]
fn rebreaking_lines_preserves_inside_marker_image_dimensions() {
    struct Pixels;
    impl raikiri_traits::ImagePixelSource for Pixels {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                8,
                8,
                [255, 0, 0, 255].repeat(64),
            )))
        }
    }
    let mut fixture = block_fixture(
        "display:list-item;list-style:inside url(https://images.test/marker.png)",
        |doc, root| {
            doc.append_text(root, "body");
        },
    );
    fixture
        .doc
        .prepare_list_marker_images(&fixture.cascade, &Pixels, None);
    let mut cx = LayoutContext::new();
    let projected = project_ifc(
        &fixture.doc,
        &fixture.cascade,
        fixture.root,
        &mut cx,
        &ahem_fonts(),
        &Limits::default(),
    )
    .unwrap();
    let root = IfcRoot::new(projected);
    for width in [100.0, 120.0] {
        let lines = break_lines(&root, &mut cx, width);
        let atomic = lines
            .lines
            .iter()
            .flat_map(|line| line.fragments())
            .find_map(|fragment| match fragment {
                shodo::Fragment::Atomic(atomic) => Some(atomic),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            (
                atomic.border_rect.inline_size,
                atomic.border_rect.block_size
            ),
            (8.0, 8.0)
        );
    }
}

#[test]
fn outside_marker_leading_keeps_the_following_line_advance() {
    let (mut root, mut cx) = root_of("", "aaaa bbbb");
    root.outside_marker_height = Some(30.0);
    let lines = break_lines(&root, &mut cx, 50.0);
    assert_eq!(lines.lines.len(), 2);
    assert_eq!(first_baseline(&lines), Some(30.0));
    assert_eq!(last_baseline(&lines), Some(40.0));
    assert_eq!(lines.lines[0].block_size(), 32.0);
    assert_eq!(lines.lines[1].block_size(), 10.0);
    assert_eq!(lines.height, 42.0);
}

#[test]
fn break_lines_shares_the_leading_around_ruby_annotations() {
    // The second line's annotation reaches over its edge into the leading
    // under the first line: 10px glyphs on 30px lines leave 10px there.
    let fixture = block_fixture("line-height:30px", |doc, root| {
        doc.append_text(root, "a");
        doc.append_element(Some(root), "br", None::<&str>);
        let ruby = doc.append_element(Some(root), "ruby", Some("display:ruby;font-size:20px"));
        doc.append_text(ruby, "XX");
        let rt = doc.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:10px"));
        doc.append_text(rt, "YY");
    });
    let mut cx = LayoutContext::new();
    let projected = project_ifc(
        &fixture.doc,
        &fixture.cascade,
        fixture.root,
        &mut cx,
        &ahem_fonts(),
        &Limits::default(),
    )
    .expect("project");
    let lines = break_lines(&IfcRoot::new(projected), &mut cx, 100.0);
    assert_eq!(lines.lines.len(), 2);
    let (first, second) = (&lines.lines[0], &lines.lines[1]);
    let shared = annotation_borrow(first, second, WritingMode::HorizontalTb);
    assert!(shared > 0.0);
    assert_eq!(
        second.block_offset(),
        first.block_offset() + first.block_size() - shared
    );
    assert_eq!(lines.height, 63.0);
}

#[test]
fn line_clamp_drops_the_lines_past_the_clamp_point() {
    let clamped = |css: &str, cap: Option<f32>, perform: bool| {
        let (root, mut cx) = root_of(css, "aaaa bbbb cccc dddd");
        let mut lines = break_lines(&root, &mut cx, 50.0);
        let dropped = clamp_lines(&root, &mut lines, &mut cx, 50.0, cap, perform);
        let ellipsis = lines
            .lines
            .iter()
            .map(|line| {
                line.fragments().any(|fragment| {
                    matches!(fragment, shodo::Fragment::GlyphRun(run) if run.is_ellipsis())
                })
            })
            .collect::<Vec<_>>();
        (dropped, lines.height, ellipsis)
    };
    // Two lines are kept; the last of them ends in the block ellipsis.
    assert_eq!(
        clamped("line-clamp:2", None, true),
        (true, 20.0, vec![false, true])
    );
    // Measuring drops the lines but places no ellipsis.
    assert_eq!(
        clamped("line-clamp:2", None, false),
        (true, 20.0, vec![false, false])
    );
    assert_eq!(
        clamped("line-clamp:3 no-ellipsis", None, true),
        (true, 30.0, vec![false, false, false])
    );
    // `auto` keeps the lines that end within the maximum height, at least one.
    assert_eq!(
        clamped("line-clamp:auto", Some(25.0), true),
        (true, 20.0, vec![false, true])
    );
    assert_eq!(
        clamped("line-clamp:auto", Some(5.0), true),
        (true, 10.0, vec![true])
    );
    // Without a maximum height `auto` keeps every line, as do fewer lines than
    // the count, `none` and the legacy `-webkit-line-clamp` without a box.
    for (css, cap) in [
        ("line-clamp:auto", None),
        ("line-clamp:4", None),
        ("line-clamp:none", None),
        ("-webkit-line-clamp:2", None),
    ] {
        assert_eq!(
            clamped(css, cap, true),
            (false, 40.0, vec![false; 4]),
            "{css}"
        );
    }
}

#[test]
fn line_clamp_ellipsis_follows_the_last_wrap_opportunity_that_leaves_room() {
    let (root, mut cx) = root_of("line-clamp:1", "aa bb cc dd");
    // "aa bb" fills the first line; with the ellipsis it breaks after "aa".
    let mut lines = break_lines(&root, &mut cx, 50.0);
    assert!(clamp_lines(&root, &mut lines, &mut cx, 50.0, None, true));
    let line = &lines.lines[0];
    let texts = line
        .fragments()
        .filter_map(|fragment| match fragment {
            shodo::Fragment::GlyphRun(run) if !run.is_ellipsis() => Some(run.text_range()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(texts.iter().all(|range| range.end <= 3), "{texts:?}");
    assert!(line.inline_size() <= 50.0 + 0.01);
}

#[test]
fn line_clamp_auto_clamps_at_a_definite_height_too() {
    let clamped = |height: Option<f32>, cap: Option<f32>| {
        let (mut root, mut cx) = root_of("line-clamp:auto", "aaaa bbbb cccc dddd");
        root.definite_height = height;
        let mut lines = break_lines(&root, &mut cx, 50.0);
        clamp_lines(&root, &mut lines, &mut cx, 50.0, cap, true);
        (lines.lines.len(), lines.height)
    };
    assert_eq!(clamped(Some(25.0), None), (2, 20.0));
    // The smaller of the definite height and the maximum height wins.
    assert_eq!(clamped(Some(35.0), Some(15.0)), (1, 10.0));
    assert_eq!(clamped(Some(15.0), Some(35.0)), (1, 10.0));
    assert_eq!(clamped(None, None), (4, 40.0));
}

#[test]
fn line_clamp_keeps_the_breaks_of_lines_beside_floats() {
    let (root, mut cx) = root_of("line-clamp:1", "aa bb cc dd");
    let mut lines = break_lines(&root, &mut cx, 50.0);
    lines.beside_floats = true;
    let before = lines.lines[0].break_token();
    assert!(clamp_lines(&root, &mut lines, &mut cx, 50.0, None, false));
    // The line is not broken again with room for the ellipsis.
    assert_eq!(lines.lines[0].break_token(), before);
}

#[test]
fn line_clamp_trims_the_block_end_of_the_last_line_shown() {
    let clamped = |trim: &str| {
        let css = format!("line-clamp:2;line-height:30px;text-box-trim:{trim}");
        let (root, mut cx) = root_of(&css, "aaaa bbbb cccc dddd");
        let mut lines = break_lines(&root, &mut cx, 50.0);
        clamp_lines(&root, &mut lines, &mut cx, 50.0, None, true);
        lines.height
    };
    assert_eq!(clamped("none"), 60.0);
    // Ahem's descent is 2px under a baseline 18px down the 30px line.
    assert_eq!(clamped("trim-end"), 50.0);
    assert_eq!(clamped("trim-both"), 40.0);
}
