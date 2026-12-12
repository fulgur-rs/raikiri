//! Rewriting an inline `style` reserializes each kept declaration token by
//! token. Blocks in a value nest without limit in the source, so the rewrite
//! has to stop at a fixed depth instead of following them all.

use crate::{
    MAX_CSS_NESTING, SvgDocument, SvgRootStyle, SvgViewport, append_inline_declarations,
    strip_inline_style_properties,
};

/// Far more nested blocks than any thread stack can follow one frame each.
const DEEP: usize = 200_000;

fn deep_value() -> String {
    format!("{}{}", "(".repeat(DEEP), ")".repeat(DEEP))
}

fn nested_value(depth: usize) -> String {
    format!("{}1{}", "calc(".repeat(depth), ")".repeat(depth))
}

#[test]
fn a_deeply_nested_declaration_is_left_out_of_the_rewritten_style() {
    let style = format!("fill:red;foo:{};stroke:blue", deep_value());
    assert_eq!(
        strip_inline_style_properties(&style, &["width"]),
        "fill:red;stroke:blue"
    );
}

#[test]
fn a_declaration_up_to_the_nesting_limit_is_kept() {
    let value = nested_value(MAX_CSS_NESTING - 1);
    let style = format!("width:1px;stroke-width:{value}");
    assert_eq!(
        strip_inline_style_properties(&style, &["width"]),
        format!("stroke-width:{value}")
    );
}

#[test]
fn a_declaration_past_the_nesting_limit_is_left_out() {
    let style = format!("stroke-width:{};fill:red", nested_value(MAX_CSS_NESTING));
    assert_eq!(strip_inline_style_properties(&style, &[]), "fill:red");
}

#[test]
fn the_nesting_limit_counts_blocks_of_every_kind() {
    let mixed = format!("{}{}", "([{".repeat(DEEP / 3), "}])".repeat(DEEP / 3));
    let style = format!("foo:{mixed};fill:red");
    assert_eq!(strip_inline_style_properties(&style, &[]), "fill:red");
}

fn deep_svg(style_on: &str) -> String {
    // simplecss stops reading at the deep value, so `opacity` comes first.
    let style = format!("opacity:0.5;foo:{}", deep_value());
    match style_on {
        "root" => format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1' style='{style}'>\
             <rect width='1' height='1'/></svg>"
        ),
        _ => format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>\
             <rect width='1' height='1' style='{style}'/></svg>"
        ),
    }
}

#[test]
fn a_root_style_with_deep_nesting_is_drawn_at_another_size() {
    let document = SvgDocument::parse(deep_svg("root").as_bytes()).unwrap();
    let image = document
        .rasterize(
            SvgViewport {
                width: 50.0,
                height: 50.0,
            },
            SvgRootStyle::default(),
            None,
        )
        .unwrap();
    assert_eq!((image.width, image.height), (50, 50));
}

#[test]
fn an_element_style_with_deep_nesting_is_drawn_under_host_opacity() {
    let document = SvgDocument::parse(deep_svg("element").as_bytes()).unwrap();
    let image = document
        .rasterize(
            SvgViewport {
                width: 1.0,
                height: 1.0,
            },
            SvgRootStyle {
                opacity: 0.5,
                neutralize_root_opacity: true,
                ..SvgRootStyle::default()
            },
            None,
        )
        .unwrap();
    assert_eq!((image.width, image.height), (1, 1));
}

#[test]
fn overrides_still_follow_a_style_whose_deep_declaration_was_left_out() {
    let style = format!("foo:{}", deep_value());
    let retained = strip_inline_style_properties(&style, &["width"]);
    assert_eq!(
        append_inline_declarations(&retained, "width:1px"),
        "width:1px"
    );
}
