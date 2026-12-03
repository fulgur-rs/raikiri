use super::*;

#[test]
fn contents_named_strings_public_html_page_start() {
    for prefix in [
        "<span style='display:contents'></span>",
        "<div style='display:contents'><span style='display:contents'></span></div>",
    ] {
        let document = dom(&format!(
            "<style>@page{{size:300px 200px;margin:40px;@top-left{{content:'V:' string(title,start)}}}}body{{margin:0;font:10px/10px serif}}h2{{margin:0;string-set:title content(text)}}</style><body>{prefix}<h2>A1</h2><h2>A2</h2></body>"
        ));
        let out = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        assert_eq!(out.page_count(), 1);
        let boxes = out.page(0).unwrap().margin_boxes();
        assert_eq!(boxes[0].content, "V:A1", "{prefix}");
    }
}

#[test]
fn contents_named_strings_loaded_generated_image_keeps_single_page_entry() {
    for pseudo in ["before", "after"] {
        let document = dom(&format!(
            "<style>@page{{size:300px 200px;margin:40px}}body{{margin:0}}h2{{margin:0;string-set:title content(text)}}.c::{pseudo}{{content:url(data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%2210%22%20height=%2210%22/%3E)}}</style><body><span class=c style='display:contents'></span><h2>A1</h2></body>"
        ));
        let out = completed(
            layout(
                &document,
                PageDefaults::default(),
                LayoutConfig::default(),
                LayoutOptions::new(),
            )
            .unwrap(),
        );
        let page = out.page(0).unwrap();
        assert!(
            page.paint_order_for_text_runs(&page.text_runs())
                .iter()
                .any(|event| matches!(event, crate::PaintEvent::GeneratedImage(_))),
            "{pseudo}"
        );
        let source = out.running_source();
        let index = raikiri_dom::RunningIndex::build_single_page(source.document, source.cascade);
        assert_eq!(
            index.select_string("title", raikiri_style::property::StringFetchMode::Start, 0),
            None,
            "{pseudo}"
        );
    }
}

/// The text `string(title, <fetch>)` shows in the top-left margin box of the
/// only page of `body`, where every `h2` sets `title` to its text.
fn first_page_string(css: &str, body: &str, fetch: &str) -> String {
    let document = dom(&format!(
        "<style>@page{{size:300px 200px;margin:40px;@top-left{{content:'V:' string(title,{fetch})}}}}body{{margin:0;font:10px/10px serif}}h2{{margin:0;string-set:title content(text)}}{css}</style><body>{body}</body>"
    ));
    let out = completed(
        layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new(),
        )
        .unwrap(),
    );
    assert_eq!(out.page_count(), 1);
    out.page(0).unwrap().margin_boxes()[0].content.to_string()
}

#[test]
fn generated_content_before_the_first_assignment_keeps_start_from_picking_it() {
    let image = "url(data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%2210%22%20height=%2210%22/%3E)";
    let wrapper = "<span class=c style='display:contents'></span>";
    let tail = "<h2>A1</h2><h2>A2</h2>";
    let inside_wrapper = "<span class=c style='display:contents'><h2>A1</h2><h2>A2</h2></span>";
    let inside_box = "<div class=c><h2>A1</h2><h2>A2</h2></div>";
    // (css, body, what `start` shows): the entry value of the first page is
    // empty, so a box that comes first on the page is only picked when
    // nothing rendered, generated content included, precedes it.
    let cases = [
        (
            ".c::before{content:'before'}".to_string(),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        (
            ".c::after{content:'after'}".to_string(),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        (
            ".c::before{content:'before'}".to_string(),
            format!("<div class=c></div>{tail}"),
            "V:",
        ),
        (
            ".c::after{content:'after'}".to_string(),
            format!("<div class=c></div>{tail}"),
            "V:",
        ),
        (
            ".c::before{content:'before';padding:0 2px}".to_string(),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        // A list marker on the page is no generated content of its own here;
        // the item's text comes first.
        (
            ".c::before{content:'before'}".to_string(),
            format!("<ul><li>item</li></ul>{tail}"),
            "V:",
        ),
        (
            ".c::before{content:'before';display:block}".to_string(),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        (
            format!(".c::before{{content:{image}}}"),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        (
            format!(".c::after{{content:{image}}}"),
            format!("{wrapper}{tail}"),
            "V:",
        ),
        // The order with the children: `::before` comes before them,
        // `::after` after.
        (
            ".c::before{content:'before'}".to_string(),
            inside_wrapper.to_string(),
            "V:",
        ),
        (
            ".c::after{content:'after'}".to_string(),
            inside_wrapper.to_string(),
            "V:A1",
        ),
        (
            ".c::before{content:'before'}".to_string(),
            inside_box.to_string(),
            "V:",
        ),
        (
            ".c::after{content:'after'}".to_string(),
            inside_box.to_string(),
            "V:A1",
        ),
        // The first letter of the box comes from its `::before`.
        (
            ".c::before{content:'x'}.c::first-letter{color:red}".to_string(),
            inside_box.to_string(),
            "V:",
        ),
        (
            ".c::before{content:'x';display:block}.c::first-letter{color:red}".to_string(),
            inside_box.to_string(),
            "V:",
        ),
        // Controls: nothing generated, or generated content that is not rendered.
        (String::new(), format!("{wrapper}{tail}"), "V:A1"),
        (
            ".c::before{content:none}".to_string(),
            format!("{wrapper}{tail}"),
            "V:A1",
        ),
        (
            ".c::before{content:'before';display:none}".to_string(),
            format!("{wrapper}{tail}"),
            "V:A1",
        ),
    ];
    let mut wrong = Vec::new();
    for (css, body, expected) in &cases {
        let shown = first_page_string(css, body, "start");
        if shown != *expected {
            wrong.push(format!("{css} {body}: {shown:?}, expected {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn generated_content_at_the_top_of_a_later_page_keeps_start_on_the_entry_value() {
    // The first page is filled by `A1` and a 110px box; the `::before` of a
    // `display: contents` wrapper opens the second page, ahead of `B1`.
    let body = "<h2>A1</h2><div style='height:110px'></div>\
                <span class=c style='display:contents'></span><h2>B1</h2>";
    for (css, starts_page_two) in [
        (".c::before{content:'x';display:block}", "V:A1"),
        (".c::before{content:'x'}", "V:A1"),
        (".c::after{content:'x'}", "V:A1"),
        ("", "V:B1"),
    ] {
        let shown = |fetch: &str| {
            let document = dom(&format!(
                "<style>@page{{size:300px 200px;margin:40px;@top-left{{content:'V:' string(title,{fetch})}}}}body{{margin:0;font:10px/10px serif}}h2{{margin:0;string-set:title content(text)}}{css}</style><body>{body}</body>"
            ));
            let out = completed(
                layout(
                    &document,
                    PageDefaults::default(),
                    LayoutConfig::default(),
                    LayoutOptions::new(),
                )
                .unwrap(),
            );
            assert_eq!(out.page_count(), 2, "{css}");
            (0..2)
                .map(|page| {
                    out.page(page).unwrap().margin_boxes()[0]
                        .content
                        .to_string()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shown("start"), ["V:A1", starts_page_two], "{css}");
        // The other keywords do not look at what precedes the assignment.
        assert_eq!(shown("first"), ["V:A1", "V:B1"], "{css}");
        assert_eq!(shown("last"), ["V:A1", "V:B1"], "{css}");
        assert_eq!(shown("first-except"), ["V:", "V:"], "{css}");
    }
}
