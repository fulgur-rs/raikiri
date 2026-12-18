//! Text next to the float that starts a page after a forced break. The
//! positions are the ones Chromium prints for the same documents.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults, WarningKind};

/// Ahem's ascent is 0.8em, which puts the top of a 20px glyph 16px above the
/// baseline.
const ASCENT: f32 = 16.0;

/// A forced break after a 30px block.
const BREAK: &str = "<div style='break-after:page;height:30px'>a</div>";
/// The same break after a 10px block, for a float that starts the first page.
const SHORT_BREAK: &str = "<div style='break-after:page;height:10px'>a</div>";
/// Two lines of two words, or four lines when something narrows them.
const TEXT: &str = "XX XX XX XX";

fn float(side: &str, width: u32, height: u32) -> String {
    format!("<div style='float:{side};width:{width}px;height:{height}px'></div>")
}

/// Resources with the Ahem font.
fn ahem() -> RenderResources<'static> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    RenderResources::new().fonts(fonts)
}

/// The layout of `body` on 100px square pages, in 20px Ahem.
fn lay_out(body: &str) -> DocumentLayout {
    let resources = ahem();
    let html = format!(
        "<!doctype html><style>@page{{size:100px 100px;margin:0}}\
         body{{margin:0;font:20px/30px Ahem}}</style><body>{body}</body>"
    );
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    result
}

/// The page, left edge and top of every line of text but the lead-in `a`.
fn lines(body: &str) -> Vec<(u32, f32, f32)> {
    let result = lay_out(body);
    let mut lines = Vec::new();
    for index in 0..4 {
        let Some(page) = result.page(index) else {
            continue;
        };
        for run in page.text_runs() {
            if run.text.trim_end() != "a" {
                lines.push((index, run.origin.0, run.origin.1 - ASCENT));
            }
        }
    }
    lines
}

#[test]
fn text_wraps_beside_the_float_that_starts_a_page() {
    // The float is 50px tall, so the first two 30px lines are beside it and
    // the third is below it.
    let left = lines(&format!(
        "{BREAK}{}<div>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(left, [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)]);
    let right = lines(&format!(
        "{BREAK}{}<div>{TEXT}</div>",
        float("right", 40, 50)
    ));
    assert_eq!(right, [(1, 0.0, 5.0), (1, 0.0, 35.0), (1, 0.0, 65.0)]);
    // Without the float the same text fills the lines.
    let none = lines(&format!("{BREAK}<div>{TEXT}</div>"));
    assert_eq!(none, [(1, 0.0, 5.0), (1, 0.0, 35.0)]);
}

#[test]
fn a_second_float_on_the_new_page_lines_up_beside_the_first() {
    let two = lines(&format!(
        "{BREAK}{}{}<div>{TEXT}</div>",
        float("left", 30, 50),
        float("left", 30, 40)
    ));
    assert_eq!(two, [(1, 60.0, 5.0), (1, 60.0, 35.0), (1, 0.0, 65.0)]);
}

#[test]
fn floats_of_the_earlier_page_do_not_narrow_text_beside_the_new_float() {
    // The 60px float stays on page 0. On page 1 only the 20px float is
    // beside the first line, so the second line is as wide as the page.
    let left_then_left = lines(&format!(
        "{}{SHORT_BREAK}{}<div>{TEXT}</div>",
        float("left", 40, 60),
        float("left", 40, 20)
    ));
    assert_eq!(
        left_then_left,
        [(1, 40.0, 5.0), (1, 0.0, 35.0), (1, 0.0, 65.0)]
    );
    let right_then_left = lines(&format!(
        "{}{SHORT_BREAK}{}<div>{TEXT}</div>",
        float("right", 40, 60),
        float("left", 40, 50)
    ));
    assert_eq!(
        right_then_left,
        [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)]
    );
    let left_then_right = lines(&format!(
        "{}{SHORT_BREAK}{}<div>{TEXT}</div>",
        float("left", 40, 60),
        float("right", 40, 50)
    ));
    assert_eq!(
        left_then_right,
        [(1, 0.0, 5.0), (1, 0.0, 35.0), (1, 0.0, 65.0)]
    );
    // With no float of its own on the new page the text is not narrowed by
    // the earlier one either.
    let earlier_only = lines(&format!(
        "{}{SHORT_BREAK}<div>{TEXT}</div>",
        float("left", 40, 60)
    ));
    assert_eq!(earlier_only, [(1, 0.0, 5.0), (1, 0.0, 35.0)]);
}

#[test]
fn text_in_any_box_after_the_page_start_float_wraps_beside_it() {
    let beside = [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)];
    let f = float("left", 40, 50);
    let bodies = [
        // Text directly in the body.
        format!("{BREAK}{f}{TEXT}"),
        // A box inside a box.
        format!("{BREAK}{f}<div><div>{TEXT}</div></div>"),
        // The float inside the box that follows the break.
        format!("{BREAK}<div>{f}<p style='margin:0'>{TEXT}</p></div>"),
        // A short box ahead of the text, which reaches beside the float.
        format!("{BREAK}{f}<div>XX</div><div>XX XX XX</div>"),
    ];
    for body in bodies {
        assert_eq!(lines(&body), beside, "{body}");
    }
    // The same with a float on the earlier page too.
    let e = float("left", 40, 60);
    let bodies = [
        format!("{e}{SHORT_BREAK}{f}{TEXT}"),
        format!("{e}{SHORT_BREAK}{f}<div><div>{TEXT}</div></div>"),
        format!("{e}{SHORT_BREAK}<div>{f}<p style='margin:0'>{TEXT}</p></div>"),
    ];
    for body in bodies {
        assert_eq!(lines(&body), beside, "{body}");
    }
}

#[test]
fn padding_around_the_text_beside_the_page_start_float_is_kept() {
    let padded = lines(&format!(
        "{BREAK}{}<div style='padding:0 5px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    // Inside the 5px padding only one word fits beside the float, and the
    // lines below the float start at the padding edge.
    assert_eq!(
        padded,
        [
            (1, 40.0, 5.0),
            (1, 40.0, 35.0),
            (2, 5.0, 5.0),
            (2, 5.0, 35.0)
        ]
    );
}

#[test]
fn a_box_that_clears_the_page_start_float_goes_below_it() {
    let f = float("left", 40, 50);
    // Below the 50px float only one 30px line fits on the page, which the
    // block with two lines does not allow, so it moves to the next page.
    let below = [(2, 0.0, 5.0), (2, 0.0, 35.0)];
    for clear in ["left", "both"] {
        let body = format!("{BREAK}{f}<div style='clear:{clear}'>{TEXT}</div>");
        assert_eq!(lines(&body), below, "clear: {clear}");
        let body = format!(
            "{}{SHORT_BREAK}{f}<div style='clear:{clear}'>{TEXT}</div>",
            float("left", 40, 60)
        );
        assert_eq!(lines(&body), below, "clear: {clear} after a float");
    }
    // A float on the other side is not cleared.
    let right = lines(&format!("{BREAK}{f}<div style='clear:right'>{TEXT}</div>"));
    assert_eq!(right, [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)]);
}

#[test]
fn a_page_start_float_that_clears_still_clears_the_earlier_float() {
    let cleared = lines(&format!(
        "{}{SHORT_BREAK}<div style='float:left;width:40px;height:20px;clear:left'></div>\
         <div>{TEXT}</div>",
        float("left", 40, 60)
    ));
    assert_eq!(cleared, [(1, 40.0, 5.0), (1, 0.0, 35.0), (1, 0.0, 65.0)]);
}

#[test]
fn a_formatting_context_box_sits_beside_the_page_start_float() {
    // Its lines are as narrow as the room beside the float. The float ends
    // on that page, so the part of the box on the next page is laid out at
    // full width again, as in Chromium: the last two words share a line.
    let beside = [(1, 40.0, 5.0), (1, 40.0, 35.0), (2, 0.0, 5.0)];
    let boxed = format!("<div style='overflow:hidden'>{TEXT}</div>");
    let body = format!("{BREAK}{}{boxed}", float("left", 40, 50));
    assert_eq!(lines(&body), beside);
    let body = format!(
        "{}{SHORT_BREAK}{}{boxed}",
        float("left", 40, 60),
        float("left", 40, 50)
    );
    assert_eq!(lines(&body), beside);
    // The text of a box nested in it is laid out again with it.
    let nested = format!("<div style='overflow:hidden'><div>{TEXT}</div></div>");
    let body = format!("{BREAK}{}{nested}", float("left", 40, 50));
    assert_eq!(lines(&body), beside);
    // On a narrower page the box goes on at that page's full width.
    let narrower = "<style>@page :right{margin-right:20px}</style>";
    let body = format!("{narrower}{BREAK}{}{boxed}", float("left", 40, 50));
    assert_eq!(
        lines(&body),
        [
            (1, 40.0, 5.0),
            (1, 40.0, 35.0),
            (2, 0.0, 5.0),
            (2, 0.0, 35.0)
        ]
    );
    // Beside a right float the box starts at the left edge on both pages.
    let body = format!("{BREAK}{}{boxed}", float("right", 40, 50));
    assert_eq!(lines(&body), [(1, 0.0, 5.0), (1, 0.0, 35.0), (2, 0.0, 5.0)]);
    // A second float on the page the first box goes on to narrows the next
    // box there, which goes on at full width on the page after.
    let body = format!("{BREAK}{0}{boxed}{0}{boxed}", float("left", 40, 50));
    assert_eq!(
        lines(&body),
        [
            (1, 40.0, 5.0),
            (1, 40.0, 35.0),
            (2, 0.0, 5.0),
            (2, 40.0, 35.0),
            (2, 40.0, 65.0),
            (3, 0.0, 5.0),
        ]
    );
}

#[test]
fn boxes_beside_ended_floats_are_laid_out_again_on_eight_pages_at_most() {
    // Each box goes on to the next page, where its last line comes before
    // the next float and box. The first eight of those lines are laid out
    // again at full width; the ninth keeps the width beside its float, and
    // the layout says so once.
    let boxed = format!("<div style='overflow:hidden'>{TEXT}</div>");
    let pair = format!("{}{boxed}", float("left", 40, 50));
    let result = lay_out(&format!("{BREAK}{}", pair.repeat(10)));
    let first_lines: Vec<f32> = (2..result.page_count())
        .filter_map(|index| {
            let page = result.page(index)?;
            let first = page.text_runs().first()?.origin.0;
            Some(first)
        })
        .collect();
    assert_eq!(
        first_lines[..9],
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 40.0]
    );
    let limits = result
        .warnings()
        .iter()
        .filter(|warning| matches!(warning.kind, WarningKind::FloatRelayoutLimitReached))
        .count();
    assert_eq!(limits, 1);
    // Content left as placed for another reason is no warning: a body that
    // paints its own background cannot leave the float out of a copy.
    let result = lay_out(&format!(
        "<style>html{{background:white}}body{{background:silver}}</style>{BREAK}{pair}"
    ));
    let first = result
        .page(2)
        .and_then(|page| Some(page.text_runs().first()?.origin.0));
    assert_eq!(first, Some(40.0));
    assert!(result.warnings().is_empty());
    // A narrower page is still laid out again for its width, beside the
    // float it keeps: its two words no longer share a line.
    let result = lay_out(&format!(
        "<style>@page :right{{margin-right:20px}}html{{background:white}}\
         body{{background:silver}}</style>{BREAK}{pair}"
    ));
    let lines: Vec<f32> = result
        .page(2)
        .map(|page| page.text_runs().iter().map(|run| run.origin.0).collect())
        .unwrap_or_default();
    assert_eq!(lines, [40.0, 40.0]);
}

#[test]
fn text_beside_the_page_start_float_in_a_paragraph_with_inline_content() {
    // Text beside the blocks makes the parent a paragraph that places its
    // blocks and floats itself. The `a` is not reported: it stands for the
    // text that is there to make the parent such a paragraph.
    let beside = [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)];
    let f = float("left", 40, 50);
    let e = float("left", 40, 60);
    let bodies = [
        format!("{BREAK}{f}<div>{TEXT}</div>a"),
        format!("a{BREAK}{f}<div>{TEXT}</div>"),
        // Floats of the earlier page on either side.
        format!("{e}{SHORT_BREAK}{f}<div>{TEXT}</div>a"),
        format!(
            "{}{SHORT_BREAK}{f}<div>{TEXT}</div>a",
            float("right", 40, 60)
        ),
        // The page-start float clears the earlier float, the box after it
        // does not.
        format!("{e}{SHORT_BREAK}{f}<div style='clear:right'>{TEXT}</div>a"),
    ];
    for body in bodies {
        assert_eq!(lines(&body), beside, "{body}");
    }
    // A short box and a line of text ahead of the second box.
    let two = lines(&format!(
        "{e}{SHORT_BREAK}{f}<div>XX</div>a<div>XX XX</div>"
    ));
    assert_eq!(two, [(1, 40.0, 5.0), (1, 0.0, 65.0)]);
    // A box that clears the float goes below it.
    for clear in ["left", "both"] {
        let body = format!("{e}{SHORT_BREAK}{f}<div style='clear:{clear}'>{TEXT}</div>a");
        assert_eq!(
            lines(&body),
            [(2, 0.0, 5.0), (2, 0.0, 35.0)],
            "clear: {clear}"
        );
    }
    // A box that establishes a formatting context sits beside the float.
    let boxed = format!("{e}{SHORT_BREAK}{f}<div style='overflow:hidden'>{TEXT}</div>a");
    let on_page_one: Vec<_> = lines(&boxed)
        .into_iter()
        .filter(|&(page, _, _)| page <= 1)
        .collect();
    assert_eq!(on_page_one, [(1, 40.0, 5.0), (1, 40.0, 35.0)]);
}

#[test]
fn the_margin_above_the_box_after_the_page_start_float_is_kept() {
    // The 10px margin above the text stays at the top of the page, so every
    // line is 10px lower than without it and the third line ends at the bottom
    // edge of the page.
    let left = lines(&format!(
        "{BREAK}{}<div style='margin-top:10px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(left, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
    let right = lines(&format!(
        "{BREAK}{}<div style='margin-top:10px'>{TEXT}</div>",
        float("right", 40, 50)
    ));
    assert_eq!(right, [(1, 0.0, 15.0), (1, 0.0, 45.0), (1, 0.0, 75.0)]);
    // The margin of the box below a break with no float is kept the same way.
    let none = lines(&format!("{BREAK}<div style='margin-top:10px'>{TEXT}</div>"));
    assert_eq!(none, [(1, 0.0, 15.0), (1, 0.0, 45.0)]);
}

#[test]
fn the_margin_is_kept_whichever_box_carries_it() {
    let float = float("left", 40, 50);
    let expected = [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)];
    // A margin above and below the box.
    let both = lines(&format!(
        "{BREAK}{float}<div style='margin:10px 0'>{TEXT}</div>"
    ));
    assert_eq!(both, expected);
    // A box whose child holds the text.
    let wrapped = lines(&format!(
        "{BREAK}{float}<div style='margin-top:10px'><div>{TEXT}</div></div>"
    ));
    assert_eq!(wrapped, expected);
    // The block before the break has a smaller margin below it than the box
    // after the float has above it.
    let smaller = lines(&format!(
        "<div style='break-after:page;height:30px;margin-bottom:5px'>a</div>\
         {float}<div style='margin-top:10px'>{TEXT}</div>"
    ));
    assert_eq!(smaller, expected);
    // The break is forced after a box nested in the block before the float,
    // or after the block itself.
    for before in [
        "<div><div style='break-after:page;height:30px'>a</div></div>",
        "<div><div><div style='break-after:page;height:30px'>a</div></div></div>",
        "<div style='break-after:page'><div style='height:30px'>a</div></div>",
    ] {
        let nested = lines(&format!(
            "{before}{float}<div style='margin-top:10px'>{TEXT}</div>"
        ));
        assert_eq!(nested, expected, "{before}");
    }
}

#[test]
fn a_larger_margin_below_the_block_before_the_break_does_not_stay_with_the_box() {
    // The 30px margin below the block before the break collapses with the 10px
    // above the box into 30px. The break truncates it, and the box keeps the
    // 10px of its own, as it does when no float sits between them.
    let before = "<div style='break-after:page;height:30px;margin-bottom:30px'>a</div>";
    let left = lines(&format!(
        "{before}{}<div style='margin-top:10px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(left, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
    let right = lines(&format!(
        "{before}{}<div style='margin-top:10px'>{TEXT}</div>",
        float("right", 40, 50)
    ));
    assert_eq!(right, [(1, 0.0, 15.0), (1, 0.0, 45.0), (1, 0.0, 75.0)]);
    // A box with no margin of its own starts at the top of the page.
    let none = lines(&format!(
        "{before}{}<div>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(none, [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)]);
    // The block before the break sits in a wrapper, or the box has a child
    // that holds the text and the margin.
    let wrapped = lines(&format!(
        "<div>{before}</div>{}<div style='margin-top:10px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(wrapped, left);
    let child = lines(&format!(
        "{before}{}<div><div style='margin-top:10px'>{TEXT}</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(child, left);
}

#[test]
fn a_line_the_floats_put_below_themselves_stays_there_when_the_margin_is_kept() {
    // The two floats leave no room for a word beside them, so the first line
    // goes below them, 50px down, whatever margin sits above the box.
    let before = "<div style='break-after:page;height:30px;margin-bottom:30px'>a</div>";
    let lines = lines(&format!(
        "{before}{}{}<div style='margin-top:10px'>{TEXT}</div>",
        float("left", 40, 50),
        float("left", 40, 50)
    ));
    assert_eq!(lines, [(1, 0.0, 55.0), (2, 0.0, 5.0)]);
}

#[test]
fn a_child_the_float_puts_below_itself_stays_below_it_when_the_margin_is_kept() {
    // A child that clears the float, or a formatting context box too wide to
    // sit beside it, goes below the float's lower edge at 50px whatever the
    // 10px above the box holding it is.
    let before = "<div style='break-after:page;height:30px;margin-bottom:30px'>a</div>";
    for child in [
        "<div style='clear:left'>XX XX</div>",
        "<div style='display:flow-root;width:90px'>XX</div>",
    ] {
        let lines = lines(&format!(
            "{before}{}<div style='margin-top:10px'>{child}</div>",
            float("left", 40, 50)
        ));
        assert_eq!(lines, [(1, 0.0, 55.0)], "{child}");
    }
}

#[test]
fn the_margin_is_kept_above_a_box_holding_several_paragraphs() {
    let lines = lines(&format!(
        "<div style='break-after:page;height:30px;margin-bottom:30px'>a</div>{}\
         <div style='margin-top:10px'><div>XX</div><div>XX XX</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(lines, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
}

#[test]
fn an_empty_box_after_the_float_does_not_move_the_text_to_another_page() {
    // The 10px-tall box keeps its margin, and the text below it breaks after
    // its first line instead of moving to the next page whole.
    let lines = lines(&format!(
        "{BREAK}{}<div style='margin-top:10px;height:10px'></div>\
         <div style='margin-top:15px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(lines, [(1, 40.0, 40.0), (1, 0.0, 70.0), (2, 0.0, 5.0)]);
}

#[test]
fn the_break_after_a_float_is_ignored() {
    // The float and the text beside it stay on the page of the block before
    // them, and the third line starts the next page.
    let lead = "<div style='height:40px'>a</div>";
    for (side, css) in [
        ("left", "break-after:page"),
        ("left", "break-after:always"),
        ("left", ""),
    ] {
        let body = format!(
            "{lead}<div style='float:{side};width:40px;height:50px;{css}'></div><div>{TEXT}</div>"
        );
        assert_eq!(
            lines(&body),
            [(0, 40.0, 45.0), (0, 40.0, 75.0), (1, 0.0, 5.0)],
            "{side} {css}"
        );
    }
    let right = format!(
        "{lead}<div style='float:right;width:40px;height:50px;break-after:page'></div>\
         <div>{TEXT}</div>"
    );
    assert_eq!(
        lines(&right),
        [(0, 0.0, 45.0), (0, 0.0, 75.0), (1, 0.0, 5.0)]
    );
    // After a forced break, the float that names one starts the page the break
    // opened and does not open another.
    for side in ["left", "right"] {
        let x = if side == "left" { 40.0 } else { 0.0 };
        let body = format!(
            "{BREAK}<div style='float:{side};width:40px;height:50px;break-after:page'></div>\
             <div>{TEXT}</div>"
        );
        assert_eq!(
            lines(&body),
            [(1, x, 5.0), (1, x, 35.0), (1, 0.0, 65.0)],
            "{side}"
        );
    }
}

#[test]
fn a_box_that_breaks_before_it_sits_beside_the_page_start_float() {
    // The break before the box is the one the block before the float forced,
    // so it does not open another page.
    for (side, x) in [("left", 40.0), ("right", 0.0)] {
        for break_before in ["page", "always"] {
            let body = format!(
                "{BREAK}{}<div style='break-before:{break_before}'>{TEXT}</div>",
                float(side, 40, 50)
            );
            assert_eq!(
                lines(&body),
                [(1, x, 5.0), (1, x, 35.0), (1, 0.0, 65.0)],
                "{side} {break_before}"
            );
        }
    }
    // Its margin stays above it, as for a box with no break of its own.
    let margin = lines(&format!(
        "{BREAK}{}<div style='break-before:page;margin-top:10px'>{TEXT}</div>",
        float("left", 40, 50)
    ));
    assert_eq!(margin, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
}

#[test]
fn a_break_before_the_first_box_in_a_wrapper_is_the_break_the_float_took() {
    // A break before the first box inside a wrapper is the wrapper's own, so
    // the wrapper starts the page beside the float and no page is added, one
    // wrapper deep or two.
    for (side, x) in [("left", 40.0), ("right", 0.0)] {
        for wrapper in ["<div>{}</div>", "<div><div>{}</div></div>"] {
            let inner = format!("<div style='break-before:page'>{TEXT}</div>");
            let body = format!(
                "{BREAK}{}{}",
                float(side, 40, 50),
                wrapper.replace("{}", &inner)
            );
            assert_eq!(
                lines(&body),
                [(1, x, 5.0), (1, x, 35.0), (1, 0.0, 65.0)],
                "{side} {wrapper}"
            );
        }
    }
    // A break before the wrapper's second box is a break of its own: the text
    // goes to a page after the float's.
    let second = lines(&format!(
        "{BREAK}{}<div><div style='height:10px'></div>\
         <div style='break-before:page'>{TEXT}</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(second, [(2, 0.0, 5.0), (2, 0.0, 35.0)]);
    // Its margin stays above the first box, and the boxes after it follow it
    // beside the float.
    let margin = lines(&format!(
        "{BREAK}{}<div><div style='break-before:page;margin-top:10px'>{TEXT}</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(margin, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
    let nested = lines(&format!(
        "{BREAK}{}<div><div><div style='break-before:page;margin-top:10px'>{TEXT}</div></div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(nested, [(1, 40.0, 15.0), (1, 40.0, 45.0), (1, 0.0, 75.0)]);
    let siblings = lines(&format!(
        "{BREAK}{}<div><div style='break-before:page'>XX XX</div><div>XX XX</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(siblings, [(1, 40.0, 5.0), (1, 40.0, 35.0), (1, 0.0, 65.0)]);
    // The wrapper's own generated content comes before the first box, so a
    // break before that box is a break of its own.
    let generated = lines(&format!(
        "<style>.wrap::before{{content:'x'}}</style>{BREAK}{}\
         <div class=wrap><div style='break-before:page'>{TEXT}</div></div>",
        float("left", 40, 50)
    ));
    assert_eq!(generated, [(1, 40.0, 5.0), (2, 0.0, 5.0), (2, 0.0, 35.0)]);
}

/// The page, left edge, top and height of every fragment of the boxes whose
/// `style` attribute starts with `style`.
fn fragments_styled(body: &str, style: &str) -> Vec<(u32, f32, f32, f32)> {
    let html = format!(
        "<!doctype html><style>@page{{size:100px 100px;margin:0}}\
         body{{margin:0;font:20px/30px Ahem}}</style><body>{body}</body>"
    );
    let resources = ahem();
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    let mut boxes = Vec::new();
    for index in 0..4 {
        let Some(page) = result.page(index) else {
            continue;
        };
        let dom = page.dom();
        for fragment in page.fragments() {
            if dom
                .attr(fragment.node(), "style")
                .is_some_and(|value| value.starts_with(style))
            {
                let rect = fragment.rect();
                boxes.push((index, rect.x, rect.y, rect.height));
            }
        }
    }
    boxes
}

#[test]
fn the_page_start_float_beside_text_of_its_own_paragraph_moves_once() {
    // The float and the text after it make one paragraph with the block
    // before the break. Both start the next page, and the float is moved
    // there only once: it is whole at the top of the page.
    let body = format!("{BREAK}{}{TEXT}", float("left", 40, 50));
    assert_eq!(fragments_styled(&body, "float:"), [(1, 0.0, 0.0, 50.0)]);
    let body = format!(
        "<div style='display:flow-root'>{BREAK}{}{TEXT}</div>",
        float("left", 40, 50)
    );
    assert_eq!(fragments_styled(&body, "float:"), [(1, 0.0, 0.0, 50.0)]);
}

#[test]
fn the_box_around_text_after_a_forced_break_continues_on_the_next_page() {
    // The box holds the block before the break and the text after it in one
    // paragraph. Its first fragment runs to the page end and the second one
    // holds the three 30px lines, which the float narrows.
    let body = format!(
        "<div style='display:flow-root;width:100px'>{BREAK}{}{TEXT}</div>",
        float("left", 40, 50)
    );
    assert_eq!(
        fragments_styled(&body, "display:flow-root"),
        [(0, 0.0, 0.0, 100.0), (1, 0.0, 0.0, 90.0)]
    );
    let body = format!("<div style='display:flow-root;width:100px'>{BREAK}{TEXT}</div>");
    assert_eq!(
        fragments_styled(&body, "display:flow-root"),
        [(0, 0.0, 0.0, 100.0), (1, 0.0, 0.0, 60.0)]
    );
}

#[test]
fn text_beside_two_left_floats_is_narrowed_by_the_taller_second_float() {
    // The first float is 40px wide and 30px tall, and the second one sits
    // beside it (x 40 to 60) and is 50px tall. The second line starts below
    // the first float's bottom edge but is still beside the second float, so
    // it keeps starting at 60px until that float ends.
    let floats = format!("{}{}", float("left", 40, 30), float("left", 20, 50));
    let text = format!("<div style='margin-top:10px'>{TEXT}</div>");
    assert_eq!(
        lines(&format!("{BREAK}{floats}{text}")),
        [(1, 60.0, 15.0), (1, 60.0, 45.0), (1, 0.0, 75.0)]
    );
    // The same without the break: the first page starts with the floats.
    assert_eq!(
        lines(&format!("{floats}{text}")),
        [(0, 60.0, 15.0), (0, 60.0, 45.0), (0, 0.0, 75.0)]
    );
    // The same in the middle of a page, after a 20px block.
    assert_eq!(
        lines(&format!(
            "<div style='height:20px'>a</div>{floats}<div>{TEXT}</div>"
        )),
        [(0, 60.0, 25.0), (0, 60.0, 55.0), (1, 0.0, 5.0)]
    );
}

#[test]
fn text_beside_a_left_and_a_taller_right_float_is_narrowed_by_both() {
    // The floats sit on opposite sides. The first line is beside both and
    // starts at 40px; the second one is below the left float but still beside
    // the taller right float, so only its right edge is narrowed.
    let floats = format!("{}{}", float("left", 40, 30), float("right", 20, 50));
    let text = format!("<div style='margin-top:10px'>{TEXT}</div>");
    assert_eq!(
        lines(&format!("{BREAK}{floats}{text}")),
        [(1, 40.0, 15.0), (1, 0.0, 45.0), (1, 0.0, 75.0)]
    );
}

#[test]
fn a_float_taller_than_a_page_goes_on_at_the_left_edge_of_the_next_page() {
    // The second float sits beside the first one, which ends on the first
    // page. Its part on the next page starts at the left edge, as Chromium
    // places it.
    let block = |text: &str| format!("<div style='height:40px;width:40px'>{text}</div>");
    let body = format!(
        "<div style='float:left'>{}</div>\
         <div style='float:left;break-inside:avoid'>{}{}{}</div>",
        block("a"),
        block("b"),
        block("c"),
        block("d"),
    );
    let result = lay_out(&body);
    let runs: Vec<(u32, String, f32)> = (0..result.page_count())
        .flat_map(|index| {
            let page = result.page(index).unwrap();
            page.text_runs()
                .iter()
                .map(|run| (index, run.text.trim_end().to_owned(), run.origin.0))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        runs,
        [
            (0, "a".to_owned(), 0.0),
            (0, "b".to_owned(), 40.0),
            (0, "c".to_owned(), 40.0),
            (1, "d".to_owned(), 0.0),
        ]
    );
}
