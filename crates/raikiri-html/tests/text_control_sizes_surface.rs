//! Text entry controls (`<input>` in a typed-text state and `<textarea>`)
//! take their natural size from their attributes and their font, with the
//! user agent's padding and border around it. Where each box falls is what
//! Chromium 158 lays out for the same documents with the same Ahem face.
use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The id and border box of every box with an id in `body`, laid out on one
/// page 800px wide with a 10px Ahem face, as `id:x,y,width,height`.
fn boxes(body: &str) -> String {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 10px/10px Ahem }} \
         input, textarea {{ font: 10px Ahem }}</style>{body}"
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
    let dom = page.dom();
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some(format!(
                "{id}:{},{},{},{}",
                rect.x, rect.y, rect.width, rect.height
            ))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn inputs_are_size_characters_wide_and_one_line_high_on_the_baseline() {
    // Twenty 10px characters with 1px 2px padding and a 2px border; the text
    // shares the baseline of the line around it.
    assert_eq!(
        boxes("<div id=r>x<input id=a>y</div>"),
        "r:0,0,800,16 a:10,0,208,16"
    );
    assert_eq!(
        boxes("<div id=r>x<input id=a size=5 value=abcd type=email>y</div>"),
        "r:0,0,800,16 a:10,0,58,16"
    );
    // A border-box input keeps its natural size, and an authored width is
    // that of the content box.
    assert_eq!(
        boxes(
            "<div id=r>x<input id=a style='box-sizing:border-box'><input id=b style='width:50px'></div>"
        ),
        "r:0,0,800,16 a:10,0,208,16 b:218,0,58,16"
    );
    // A taller line or box centers the text, which keeps the baseline.
    assert_eq!(
        boxes(
            "<div id=r>x<input id=a style='line-height:20px'><input id=b style='height:40px'></div>"
        ),
        "r:0,0,800,46 a:10,10,208,26 b:218,0,208,46"
    );
}

#[test]
fn the_line_of_an_input_is_centered_in_its_content_box() {
    // The text sits between the padding and the border on each side, so the
    // baseline follows the top edges; `x` is laid out on the same baseline.
    assert_eq!(
        boxes("<div id=r><span id=x>x</span><input id=a style='padding-top:10px'></div>"),
        "r:0,0,800,25 x:0,12,10,10 a:10,0,208,25"
    );
    assert_eq!(
        boxes("<div id=r><span id=x>x</span><input id=a style='padding-bottom:10px'></div>"),
        "r:0,0,800,25 x:0,3,10,10 a:10,0,208,25"
    );
    // The line is never shorter than a `normal` one, and an input that clips
    // or scrolls keeps the baseline of its text.
    for style in ["line-height:0", "line-height:5px", "overflow:hidden"] {
        assert_eq!(
            boxes(&format!(
                "<div id=r><span id=x>x</span><input id=a style='{style}'></div>"
            )),
            "r:0,0,800,16 x:0,3,10,10 a:10,0,208,16",
            "{style}"
        );
    }
}

#[test]
fn flex_and_grid_items_align_with_the_line_of_an_input() {
    assert_eq!(
        boxes(
            "<div style=\"display:flex;align-items:baseline\"><input id=i>\
             <span id=s style=\"font:20px/20px Ahem\">X</span></div>"
        ),
        "i:0,5,208,16 s:208,0,20,20"
    );
    assert_eq!(
        boxes(
            "<div style=\"display:grid;grid-template-columns:auto auto;\
             align-items:baseline;justify-content:start\"><input id=i style=\"height:40px\">\
             <span id=s style=\"font:20px/20px Ahem\">X</span></div>"
        ),
        "i:0,0,208,46 s:208,10,20,20"
    );
    assert_eq!(
        boxes(
            "<div style=\"display:inline-flex;align-items:baseline\">\
             <input id=i style=\"padding:7px 1px\"><span id=s>X</span></div>"
        ),
        "i:0,0,206,28 s:206,9,10,10"
    );
}

#[test]
fn a_layout_contained_input_sits_on_its_bottom_edge() {
    assert_eq!(
        boxes("<div id=r>x<input id=a style=\"contain:layout\">y</div>"),
        "r:0,0,800,18 a:10,0,208,16"
    );
    assert_eq!(
        boxes(
            "<div id=r>x<input id=a style=\"contain:content;height:30px;padding-top:9px\">y</div>"
        ),
        "r:0,0,800,46 a:10,0,208,44"
    );
}

#[test]
fn the_baseline_of_a_vertical_input_follows_its_line_over_edge() {
    for (mode, expected) in [
        (
            "vertical-rl;text-orientation:sideways",
            "r:0,0,16,218 x:3,0,10,10 a:0,10,16,208",
        ),
        ("sideways-lr", "r:0,0,16,218 x:3,208,10,10 a:0,0,16,208"),
    ] {
        assert_eq!(
            boxes(&format!(
                "<div id=r style='writing-mode:{mode}'><span id=x>x</span><input id=a></div>"
            )),
            expected,
            "{mode}"
        );
    }
    for mode in ["vertical-rl", "vertical-lr"] {
        assert_eq!(
            boxes(&format!(
                "<div id=r style='writing-mode:{mode};text-orientation:sideways'><span id=x>x</span><input id=a style='padding-left:10px'></div>"
            )),
            "r:0,0,25,218 x:12,0,10,10 a:0,10,25,208",
            "{mode}"
        );
    }
}

#[test]
fn textareas_are_cols_characters_and_a_scrollbar_wide_and_rows_lines_high() {
    // The bottom margin edge sits on the baseline: the textarea scrolls.
    assert_eq!(
        boxes("<div id=r>x<textarea id=a></textarea>y</div>"),
        "r:0,0,800,28 a:10,0,221,26"
    );
    // Its text is not laid out: the size is the attributes' alone.
    assert_eq!(
        boxes(
            "<div id=r><textarea id=a rows=3 cols=10 style='display:block'>hello world, hello world</textarea></div>"
        ),
        "r:0,0,800,36 a:0,0,121,36"
    );
    assert_eq!(
        boxes("<div id=r><textarea id=a style='line-height:20px'></textarea></div>"),
        "r:0,0,800,48 a:0,0,221,46"
    );
}

#[test]
fn an_authored_contained_size_replaces_the_textarea_size() {
    // Size containment of its own keeps the natural size; a
    // `contain-intrinsic-size` of the author's takes its place.
    assert_eq!(
        boxes(
            "<div id=r><textarea id=a style='display:block;contain:size;contain-intrinsic-size:40px 30px'></textarea></div>"
        ),
        "r:0,0,800,36 a:0,0,46,36"
    );
    assert_eq!(
        boxes("<div id=r><textarea id=a style='display:block;contain:size'></textarea></div>"),
        "r:0,0,800,26 a:0,0,221,26"
    );
    assert_eq!(
        boxes(
            "<div id=r><textarea id=a style='display:block;contain:inline-size;contain-intrinsic-size:40px 30px'></textarea></div>"
        ),
        "r:0,0,800,26 a:0,0,46,26"
    );
}

#[test]
fn block_level_floated_and_cell_controls_keep_their_natural_width() {
    assert_eq!(
        boxes(
            "<div id=r style='width:300px'><input id=a style='display:block'><textarea id=b style='display:block'></textarea></div>"
        ),
        "r:0,0,300,42 a:0,0,208,16 b:0,16,221,26"
    );
    assert_eq!(
        boxes("<div id=r style='width:300px'><input id=a style='float:left'>text</div>"),
        "r:0,0,300,10 a:0,0,208,16"
    );
    assert_eq!(
        boxes("<div id=r style='width:min-content'><input id=a></div>"),
        "r:0,0,208,16 a:0,0,208,16"
    );
    assert_eq!(
        boxes("<table id=r><tr><td id=c><input id=a></table>"),
        "r:0,0,214,22 c:2,2,210,18 a:3,3,208,16"
    );
    // A row flex item does not shrink below its natural width.
    assert_eq!(
        boxes("<div id=r style='display:flex;width:100px'><input id=a></div>"),
        "r:0,0,100,16 a:0,0,208,16"
    );
}

#[test]
fn stretched_controls_fill_their_area() {
    assert_eq!(
        boxes("<div id=r style='display:grid;width:300px'><input id=a></div>"),
        "r:0,0,300,16 a:0,0,300,16"
    );
    assert_eq!(
        boxes(
            "<div id=r style='display:flex;flex-direction:column;width:300px'><input id=a></div>"
        ),
        "r:0,0,300,16 a:0,0,300,16"
    );
    assert_eq!(
        boxes(
            "<div id=r style='position:relative;width:300px;height:50px'><input id=a style='position:absolute;left:0;right:0'></div>"
        ),
        "r:0,0,300,50 a:0,0,300,16"
    );
    assert_eq!(
        boxes("<div id=r style='width:300px'><input id=a style='width:50%'></div>"),
        "r:0,0,300,16 a:0,0,158,16"
    );
}

#[test]
fn vertical_controls_run_their_characters_down() {
    assert_eq!(
        boxes("<div id=r style='writing-mode:vertical-rl'>x<input id=a>y</div>"),
        "r:0,0,16,228 a:0,10,16,208"
    );
    assert_eq!(
        boxes("<div id=r style='writing-mode:vertical-rl'><textarea id=a></textarea></div>"),
        "r:0,0,26,221 a:0,0,26,221"
    );
}

#[test]
fn number_inputs_ignore_size() {
    assert_eq!(
        boxes(
            "<input id=a type=number><br><input id=b type=NUMBER size=5><br>\
             <input id=c type=number size=1><br><input id=d type=tel size=5>"
        ),
        "a:0,0,208,16 b:0,16,208,16 c:0,32,208,16 d:0,48,58,16"
    );
}

#[test]
fn hidden_inputs_are_not_rendered() {
    assert_eq!(
        boxes("<div id=r>x<input id=b type=hidden>y</div>"),
        "r:0,0,800,10"
    );
}
