//! Percentage padding and margins of the items of a flex container whose
//! inline size is `auto` and is settled from its items: an inline-level or
//! floated container in a vertical writing mode, and a horizontal
//! `inline-flex` with items in another writing mode.
//!
//! The percentages refer to the inline size of the containing block, the flex
//! container. While the container measures its items for its fit-content size
//! they count as zero; once that size is settled, the items are laid out with
//! the percentages resolved against it, even where that makes them overflow
//! the container (CSS Sizing 3 §5.2). A floated container in a vertical
//! block shrinks to fit the room the block offers, as an inline-level one
//! does in its line. The text is Ahem at 10px, so `aaaa` is 40px long and
//! `bb` 20px. The expected border boxes are the ones Chromium lays out for the
//! same markup, in an 800px by 600px viewport with a body margin of 8px.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// Two items with percentage padding.
const ITEMS: &str = "<div id=a style='padding:10%'>aaaa</div><div id=b style='padding:5%'>bb</div>";

/// The border box `(x, y, width, height)` of every element with an `id` when
/// `body` is laid out on an 800px by 600px page.
fn boxes(body: &str) -> Vec<(String, [f32; 4])> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }}</style>{body}"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), [rect.x, rect.y, rect.width, rect.height]))
        })
        .collect()
}

/// Check that every `(id, expected box)` of `expected` is laid out as given.
fn assert_boxes(body: &str, expected: &[(&str, [f32; 4])]) {
    let actual = boxes(body);
    for &(id, want) in expected {
        let got = actual
            .iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("no fragment for #{id} in {body}"))
            .1;
        assert!(
            got.iter()
                .zip(want)
                .all(|(got, want)| (got - want).abs() < 0.01),
            "#{id} is {got:?}, expected {want:?} for {body}"
        );
    }
}

/// The boxes of `ITEMS` in a 60px tall row: `aaaa` takes 6px of padding on
/// each side and `bb` 3px, so they overflow the container that their content
/// alone sized. `x` is the left edge of the items.
fn overflowing_items(x: f32) -> [(&'static str, [f32; 4]); 2] {
    [("a", [x, x, 22.0, 52.0]), ("b", [x, x + 52.0, 22.0, 26.0])]
}

#[test]
fn a_vertical_inline_flex_container_resolves_the_padding_of_its_items_against_its_fit_content_height()
 {
    for mode in ["vertical-lr", "vertical-rl"] {
        let body = format!(
            "<div style='writing-mode:{mode}'><span id=o style='display:inline-flex'>{ITEMS}</span></div>"
        );
        let [a, b] = overflowing_items(8.0);
        assert_boxes(&body, &[("o", [8.0, 8.0, 22.0, 60.0]), a, b]);
    }
    // The room of the line does not change the size the content gives it.
    let [a, b] = overflowing_items(8.0);
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr;height:50px'><span id=o style='display:inline-flex'>{ITEMS}</span></div>"
        ),
        &[("o", [8.0, 8.0, 22.0, 60.0]), a, b],
    );
    // A text run is an anonymous item, and a percentage margin resolves the
    // same way.
    assert_boxes(
        "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex'>\
         <div id=a style='padding:10%'>aaaa</div>bb</span></div>",
        &[("o", [8.0, 8.0, 22.0, 60.0]), ("a", [8.0, 8.0, 22.0, 52.0])],
    );
    assert_boxes(
        "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex'>\
         <div id=a style='margin:10%'>aaaa</div><div id=b style='padding:5%'>bb</div></span></div>",
        &[
            ("o", [8.0, 8.0, 22.0, 60.0]),
            ("a", [14.0, 14.0, 10.0, 40.0]),
            ("b", [8.0, 60.0, 22.0, 26.0]),
        ],
    );
}

#[test]
fn the_padding_of_the_items_refers_to_the_content_box_and_the_limits_of_the_container() {
    // The padding and border of the container take 10px of its 70px.
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex;\
             padding:3px;border:2px solid'>{ITEMS}</span></div>"
        ),
        &[
            ("o", [8.0, 8.0, 32.0, 70.0]),
            ("a", [13.0, 13.0, 22.0, 52.0]),
            ("b", [13.0, 65.0, 22.0, 26.0]),
        ],
    );
    // A `max-height` limits the container to 50px, and the padding refers to
    // that.
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex;\
             max-height:50px'>{ITEMS}</span></div>"
        ),
        &[
            ("o", [8.0, 8.0, 20.0, 50.0]),
            ("a", [8.0, 8.0, 20.0, 50.0]),
            ("b", [8.0, 58.0, 20.0, 25.0]),
        ],
    );
    // The items no longer fit in one line once their padding is resolved.
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex;\
             flex-wrap:wrap'>{ITEMS}</span></div>"
        ),
        &[
            ("o", [8.0, 8.0, 38.0, 60.0]),
            ("a", [8.0, 8.0, 22.0, 52.0]),
            ("b", [30.0, 8.0, 16.0, 26.0]),
        ],
    );
}

#[test]
fn a_floated_flex_container_in_a_vertical_block_shrinks_to_fit_and_resolves_the_padding_of_its_items()
 {
    for height in [300, 50] {
        let body = format!(
            "<div style='writing-mode:vertical-lr;height:{height}px'><div id=o style='display:flex;\
             float:left'>{ITEMS}</div></div>"
        );
        let [a, b] = overflowing_items(8.0);
        assert_boxes(&body, &[("o", [8.0, 8.0, 22.0, 60.0]), a, b]);
    }
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr;height:300px'><div id=o style='display:flex;\
             float:left;margin:7px 3px'>{ITEMS}</div></div>"
        ),
        &[
            ("o", [11.0, 15.0, 22.0, 60.0]),
            ("a", [11.0, 15.0, 22.0, 52.0]),
            ("b", [11.0, 67.0, 22.0, 26.0]),
        ],
    );
    // A column container is as tall as its widest item, which the padding of
    // the items then widens.
    assert_boxes(
        &format!(
            "<div style='writing-mode:vertical-lr;height:300px'><div id=o style='display:flex;\
             flex-direction:column;float:left'>{ITEMS}</div></div>"
        ),
        &[
            ("o", [8.0, 8.0, 32.0, 40.0]),
            ("a", [8.0, 8.0, 18.0, 40.0]),
            ("b", [26.0, 8.0, 14.0, 40.0]),
        ],
    );
    // In a room shorter than its max-content height of 160px, the float is
    // as tall as the room allows, but no shorter than its min-content height.
    assert_boxes(
        "<div style='writing-mode:vertical-lr;height:50px'><div id=o style='display:flex;\
         float:left'><div id=a>aaaa aaaa aaaa</div><div id=b>bb</div></div></div>",
        &[
            ("o", [8.0, 8.0, 30.0, 60.0]),
            ("a", [8.0, 8.0, 30.0, 40.0]),
            ("b", [8.0, 48.0, 30.0, 20.0]),
        ],
    );
}

#[test]
fn a_grid_item_resolves_its_padding_against_its_grid_area() {
    // The column tracks are sized with the padding counted as zero, and the
    // padding then refers to the 40px of the area, which the item stretches
    // to.
    for container in [
        "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-grid;grid-auto-flow:column'>",
        "<div style='writing-mode:vertical-lr;height:300px'><div id=o style='display:grid;grid-auto-flow:column;float:left'>",
    ] {
        let close = if container.contains("<span") {
            "</span></div>"
        } else {
            "</div></div>"
        };
        assert_boxes(
            &format!("{container}{ITEMS}{close}"),
            &[
                ("o", [8.0, 8.0, 18.0, 60.0]),
                ("a", [8.0, 8.0, 18.0, 40.0]),
                ("b", [8.0, 48.0, 18.0, 20.0]),
            ],
        );
    }
}

#[test]
fn an_item_in_another_writing_mode_resolves_its_padding_against_the_inline_size_of_the_container() {
    // A vertical item of a horizontal container: 10% of the 30px width.
    for item in [
        "<div id=a style='writing-mode:vertical-lr;padding:10%'>aaaa</div>",
        "<div id=a style='writing-mode:vertical-lr;padding:10%'><div>aaaa</div></div>",
    ] {
        assert_boxes(
            &format!(
                "<span id=o style='display:inline-flex'>{item}<div id=b style='padding:5%'>bb</div></span>"
            ),
            &[
                ("o", [8.0, 8.0, 30.0, 46.0]),
                ("a", [8.0, 8.0, 16.0, 46.0]),
                ("b", [24.0, 8.0, 23.0, 46.0]),
            ],
        );
    }
    // A horizontal item of a vertical container: 10% of the 30px height.
    assert_boxes(
        "<div style='writing-mode:vertical-lr'><span id=o style='display:inline-flex'>\
         <div id=a style='writing-mode:horizontal-tb;padding:10%'>aaaa</div>\
         <div id=b style='padding:5%'>bb</div></span></div>",
        &[
            ("o", [8.0, 8.0, 46.0, 30.0]),
            ("a", [8.0, 8.0, 46.0, 16.0]),
            ("b", [8.0, 24.0, 46.0, 23.0]),
        ],
    );
}
