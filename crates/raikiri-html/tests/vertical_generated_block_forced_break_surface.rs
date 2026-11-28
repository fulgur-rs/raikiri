//! A block-level `::before` or `::after` of a paragraph in a vertical
//! document forces a page break with `break-before: page` or
//! `break-after: page` between the paragraph's lines, as one in a horizontal
//! document does. The pages of a vertical document follow its block axis,
//! the physical x axis: `vertical-rl` content continues on the next page from
//! the right edge, `vertical-lr` content from the left edge. The page counts
//! and box positions are the ones Chromium prints for the same documents
//! (`page.pdf` with the page size taken from `@page`).

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The border boxes of the element `#v` on each page of `body` laid out on
/// 200px square pages with 10px Ahem lines, as `page:x,width`.
fn paragraph_pieces(body: &str) -> Vec<String> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:200px 200px;margin:0}}\
         body{{margin:0;font:10px/10px Ahem}}</style>{body}"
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
    let mut pieces = Vec::new();
    for (index, page) in result.pages().enumerate() {
        let dom = page.dom();
        for fragment in page.fragments() {
            if dom.attr(fragment.node(), "id") == Some("v") {
                let rect = fragment.rect();
                pieces.push(format!("{index}:{},{}", rect.x, rect.width));
            }
        }
    }
    pieces
}

#[test]
fn a_block_before_breaks_the_page_after_itself_in_a_vertical_rl_document() {
    // Chromium prints X on the first page and AA in the rightmost column of
    // the second one.
    for css in ["width: 4px", ""] {
        assert_eq!(
            paragraph_pieces(&format!(
                "<style>html{{writing-mode:vertical-rl}}\
                 #v::before{{content:'X';display:block;{css};break-after:page}}</style>\
                 <div id=v>AA</div>"
            )),
            ["0:0,200", "1:190,10"],
            "{css}"
        );
    }
}

#[test]
fn a_block_after_breaks_the_page_before_itself_in_a_vertical_rl_document() {
    // Chromium prints AA on the first page and Y on the second, 5px in from
    // the right edge with its block-start margin.
    assert_eq!(
        paragraph_pieces(
            "<style>html{writing-mode:vertical-rl}\
             #v::after{content:'Y';display:block;break-before:page;margin-right:5px}</style>\
             <div id=v>AA</div>"
        ),
        ["0:0,200", "1:185,15"]
    );
}

#[test]
fn a_block_before_breaks_the_page_after_itself_in_a_vertical_lr_document() {
    // Chromium prints X 7px in from the left edge of the first page, and the
    // lines after it from the left edge of the second.
    assert_eq!(
        paragraph_pieces(
            "<style>html{writing-mode:vertical-lr}\
             #v::before{content:'X';display:block;margin-left:7px;break-after:page}</style>\
             <div id=v>AA CC</div>"
        ),
        ["0:7,193", "1:0,10"]
    );
}

#[test]
fn a_vertical_paragraph_in_a_horizontal_document_is_not_broken() {
    // An orthogonal flow is monolithic: Chromium prints the paragraph and the
    // block after it on one page.
    assert_eq!(
        paragraph_pieces(
            "<style>#v::after{content:'';display:block;width:4px;break-after:page}\
             #v::before{content:'X';display:block;break-after:page}</style>\
             <div id=v style='writing-mode:vertical-rl;height:60px'>AA</div><div>BB</div>"
        ),
        ["0:0,24"]
    );
}

#[test]
fn a_vertical_body_of_a_horizontal_document_is_not_broken() {
    // Paint containment keeps the body's writing mode from the root, so the
    // document stays horizontal and the vertical body is an orthogonal flow
    // printed on one page.
    assert_eq!(
        paragraph_pieces(
            "<style>body{writing-mode:vertical-rl;contain:paint;height:60px}\
             #v::before{content:'X';display:block;break-after:page}</style>\
             <div id=v>AA</div><div>BB</div>"
        ),
        ["0:10,20"]
    );
}

#[test]
fn a_block_before_breaks_the_page_in_a_document_whose_lines_run_from_the_bottom() {
    // Chromium prints X on the first page and AA at the bottom of the
    // second, in the column the block axis starts from.
    for (mode, expected) in [
        ("vertical-rl;direction:rtl", ["0:0,200", "1:190,10"]),
        ("sideways-lr", ["0:0,200", "1:0,10"]),
    ] {
        assert_eq!(
            paragraph_pieces(&format!(
                "<style>html{{writing-mode:{mode}}}\
                 #v::before{{content:'X';display:block;break-after:page}}</style>\
                 <div id=v>AA</div>"
            )),
            expected,
            "{mode}"
        );
    }
}
