//! Intrinsic sizing keywords (`min-content`, `max-content`, `fit-content`) on
//! the `min-height`, `max-height`, `min-width` and `max-width` of a multicol
//! container (CSS Sizing 3 §5.1). Browsers resolve the block-axis keywords
//! against the block size of the columns at the height the container has.
//!
//! The expected pieces are the ones Chromium gives the same markup in an 800px
//! by 600px viewport with the body margin of 8px and 10px Ahem text: each is
//! the left, top, width and height of a client rectangle of the element.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// One piece of a box: its left, top, width and height.
type Piece = (f32, f32, f32, f32);

/// The pieces of each element with an `id` on the only page.
fn pieces_of(body: &str) -> Vec<(String, Piece)> {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }} div {{ box-sizing: border-box }}</style>{body}"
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
    let page = result.page(0).expect("page");
    let dom = page.dom();
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), (rect.x, rect.y, rect.width, rect.height)))
        })
        .collect()
}

/// Lays out `body` and checks the pieces of each element in `expected`,
/// all of them and in order.
fn check(label: &str, body: &str, expected: &[(&str, &[Piece])]) {
    let pieces = pieces_of(body);
    for &(id, rects) in expected {
        let got: Vec<Piece> = pieces
            .iter()
            .filter(|(name, _)| name == id)
            .map(|(_, rect)| *rect)
            .collect();
        assert!(
            got.len() == rects.len()
                && got.iter().zip(rects).all(|(got, rect)| {
                    (got.0 - rect.0).abs() <= 0.05
                        && (got.1 - rect.1).abs() <= 0.05
                        && (got.2 - rect.2).abs() <= 0.05
                        && (got.3 - rect.3).abs() <= 0.05
                }),
            "{label}: #{id} has pieces {got:?}, expected {rects:?}"
        );
    }
}

#[test]
fn a_minimum_content_maximum_height_holds_a_stated_height_to_the_balanced_columns() {
    check(
        "mc-max-min",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:min-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 50.0)]),
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
    check(
        "max-max",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:max-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 50.0)]),
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
    check(
        "max-fit",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:fit-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 50.0)]),
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
    check(
        "max-min-text",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:min-content'>x<br>x<br>x<br>x<br>x</div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 30.0)]),
            ("after", &[(8.0, 38.0, 784.0, 5.0)]),
        ],
    );
    check(
        "max-min-span",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:min-content'><div id=a style='height:40px'></div><div id=s style='column-span:all;height:10px'></div><div id=c style='height:20px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 40.0)]),
            ("a", &[(8.0, 8.0, 100.0, 20.0), (108.0, 8.0, 100.0, 20.0)]),
            ("s", &[(8.0, 28.0, 200.0, 10.0)]),
            ("c", &[(8.0, 38.0, 100.0, 10.0), (108.0, 38.0, 100.0, 10.0)]),
            ("after", &[(8.0, 48.0, 784.0, 5.0)]),
        ],
    );
    check(
        "max-min-count1",
        "<div id=m style='column-width:300px;width:200px;height:200px;max-height:min-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 100.0)]),
            ("a", &[(8.0, 8.0, 200.0, 100.0)]),
            ("after", &[(8.0, 108.0, 784.0, 5.0)]),
        ],
    );
}

#[test]
fn a_content_keyword_minimum_height_of_an_automatic_height_container_is_its_balanced_columns() {
    check(
        "mc-min-max",
        "<div id=m style='columns:2;width:200px;column-gap:0;min-height:max-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 50.0)]),
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
}

#[test]
fn sequentially_filled_columns_take_the_stated_height_as_their_extent() {
    check(
        "max-min-auto",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:min-content;column-fill:auto'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 200.0)]),
            ("a", &[(8.0, 8.0, 100.0, 100.0)]),
            ("after", &[(8.0, 208.0, 784.0, 5.0)]),
        ],
    );
    check(
        "mc-max-fit",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:200px;max-height:fit-content;column-fill:auto'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 200.0)]),
            ("a", &[(8.0, 8.0, 100.0, 100.0)]),
            ("after", &[(8.0, 208.0, 784.0, 5.0)]),
        ],
    );
}

#[test]
fn a_minimum_keyword_height_keeps_a_shorter_stated_height() {
    check(
        "min-min",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:10px;min-height:min-content'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 200.0, 10.0)]),
            (
                "a",
                &[
                    (8.0, 8.0, 100.0, 10.0),
                    (108.0, 8.0, 100.0, 10.0),
                    (208.0, 8.0, 100.0, 10.0),
                    (308.0, 8.0, 100.0, 10.0),
                    (408.0, 8.0, 100.0, 10.0),
                    (508.0, 8.0, 100.0, 10.0),
                    (608.0, 8.0, 100.0, 10.0),
                    (708.0, 8.0, 100.0, 10.0),
                    (808.0, 8.0, 100.0, 10.0),
                    (908.0, 8.0, 100.0, 10.0),
                ],
            ),
            ("after", &[(8.0, 18.0, 784.0, 5.0)]),
        ],
    );
    check(
        "min-max-pad",
        "<div id=m style='columns:2;width:200px;column-gap:0;height:10px;min-height:max-content;padding:5px;box-sizing:content-box'><div id=a style='height:100px'></div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 210.0, 20.0)]),
            (
                "a",
                &[
                    (13.0, 13.0, 100.0, 10.0),
                    (113.0, 13.0, 100.0, 10.0),
                    (213.0, 13.0, 100.0, 10.0),
                    (313.0, 13.0, 100.0, 10.0),
                    (413.0, 13.0, 100.0, 10.0),
                    (513.0, 13.0, 100.0, 10.0),
                    (613.0, 13.0, 100.0, 10.0),
                    (713.0, 13.0, 100.0, 10.0),
                    (813.0, 13.0, 100.0, 10.0),
                    (913.0, 13.0, 100.0, 10.0),
                ],
            ),
            ("after", &[(8.0, 28.0, 784.0, 5.0)]),
        ],
    );
}

#[test]
fn width_keywords_bound_a_multicol_container() {
    check(
        "w-max-min",
        "<div id=m style='columns:2;column-gap:10px;width:300px;max-width:min-content'><div id=a>xxx xx</div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 70.0, 20.0)]),
            ("a", &[(8.0, 8.0, 30.0, 20.0)]),
            ("after", &[(8.0, 28.0, 784.0, 5.0)]),
        ],
    );
    check(
        "w-min-max",
        "<div id=m style='columns:2;column-gap:10px;width:10px;min-width:max-content'><div id=a>xxx xx</div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 130.0, 10.0)]),
            ("a", &[(8.0, 8.0, 60.0, 10.0)]),
            ("after", &[(8.0, 18.0, 784.0, 5.0)]),
        ],
    );
    check(
        "w-max-fit",
        "<div id=m style='column-width:50px;column-gap:10px;max-width:fit-content'><div id=a>xxx xx xxxxxxx</div></div><div id=after style='height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 50.0, 30.0)]),
            ("a", &[(8.0, 8.0, 50.0, 30.0)]),
            ("after", &[(8.0, 38.0, 784.0, 5.0)]),
        ],
    );
    check(
        "w-min-min-float",
        "<div style='width:20px'><div id=m style='float:left;columns:3;column-gap:5px;min-width:min-content'><div id=a>xxx xx</div></div></div><div id=after style='clear:both;height:5px'></div>",
        &[
            ("m", &[(8.0, 8.0, 100.0, 20.0)]),
            ("a", &[(8.0, 8.0, 30.0, 20.0)]),
            ("after", &[(8.0, 28.0, 784.0, 5.0)]),
        ],
    );
}

#[test]
fn boxes_inside_the_columns_resolve_their_keywords_on_the_unbroken_height() {
    check(
        "child-min",
        "<div style='columns:2;width:200px;column-gap:0;height:60px;column-fill:auto'><div id=a style='height:10px;min-height:max-content;background:red'><div id=b style='height:100px'></div></div></div><div id=after style='height:5px'></div>",
        &[
            ("a", &[(8.0, 8.0, 100.0, 60.0), (108.0, 8.0, 100.0, 40.0)]),
            ("b", &[(8.0, 8.0, 100.0, 60.0), (108.0, 8.0, 100.0, 40.0)]),
            ("after", &[(8.0, 68.0, 784.0, 5.0)]),
        ],
    );
    check(
        "child-max",
        "<div style='columns:2;width:200px;column-gap:0;height:60px;column-fill:auto'><div id=a style='height:200px;max-height:min-content;background:red'><div id=b style='height:100px'></div></div></div><div id=after style='height:5px'></div>",
        &[
            ("a", &[(8.0, 8.0, 100.0, 60.0), (108.0, 8.0, 100.0, 40.0)]),
            ("b", &[(8.0, 8.0, 100.0, 60.0), (108.0, 8.0, 100.0, 40.0)]),
            ("after", &[(8.0, 68.0, 784.0, 5.0)]),
        ],
    );
    check(
        "child-max-bal",
        "<div style='columns:2;width:200px;column-gap:0'><div id=a style='height:200px;max-height:max-content;background:red'><div id=b style='height:100px'></div></div></div><div id=after style='height:5px'></div>",
        &[
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("b", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
    check(
        "child-min-bal",
        "<div style='columns:2;width:200px;column-gap:0'><div id=a style='height:10px;min-height:fit-content;background:red'><div id=b style='height:100px'></div></div></div><div id=after style='height:5px'></div>",
        &[
            ("a", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("b", &[(8.0, 8.0, 100.0, 50.0), (108.0, 8.0, 100.0, 50.0)]),
            ("after", &[(8.0, 58.0, 784.0, 5.0)]),
        ],
    );
}
