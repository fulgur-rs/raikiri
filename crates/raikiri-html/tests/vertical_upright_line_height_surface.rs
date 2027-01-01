//! In a vertical writing mode, `line-height: normal` sizes a line of upright
//! text from the font's horizontal ascent plus descent, the same as a line
//! that sets its text sideways, rather than from its em box: Blink centers
//! that height on the central baseline. Where each paragraph falls is what
//! Chromium lays out for the same document.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The x position and width of every paragraph with an id in `body`, laid
/// out in a vertical-rl block on one 800px by 600px page in 20px Noto Sans
/// Test (ascent 1em, descent 0.2em, no line gap).
fn columns(body: &str) -> Vec<(String, [i32; 2])> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Noto Sans Test",
            include_bytes!("data/NotoSansTest-Regular.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:800px 600px;margin:0}} body{{margin:0;font:20px 'Noto Sans Test'}} p{{margin:0}}</style><body><div style='writing-mode:vertical-rl'>{body}</div></body>"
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
    let page = result.page(0).unwrap();
    page.fragments()
        .filter_map(|fragment| {
            let id = page.dom().attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((
                id.to_owned(),
                [rect.x, rect.width].map(|value| value.round() as i32),
            ))
        })
        .collect()
}

#[test]
fn upright_and_sideways_lines_take_the_same_normal_line_height() {
    // A sideways line and an upright-only line are both 24px (20px ascent
    // plus 4px descent), and a 56px upright line is 67px, as in Chromium.
    let expected = [("m", [91, 24]), ("u", [67, 24]), ("s", [0, 67])]
        .map(|(id, rect)| (id.to_owned(), rect))
        .to_vec();
    assert_eq!(
        columns(
            "<p id=m>Abc def</p><p id=u style='text-orientation:upright'>Abc</p><p id=s style='font-size:56px;text-orientation:upright'>Ab</p>"
        ),
        expected
    );
}
