//! Rewriting an inline `style` reserializes each kept declaration token by
//! token. Blocks in a value nest without limit in the source, so the rewrite
//! stops at a fixed depth instead of following them all. The SVG parser stops
//! reading a style at a value nested that deep, so the rewrite leaves that
//! declaration and the ones after it out, and the document draws the same
//! whether its styles are rewritten or not.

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
fn a_deeply_nested_declaration_ends_the_rewritten_style() {
    let style = format!("fill:red;foo:{};stroke:blue", deep_value());
    assert_eq!(
        strip_inline_style_properties(&style, &["width"]),
        "fill:red"
    );
}

#[test]
fn deeply_nested_blocks_left_open_end_the_rewritten_style() {
    let style = format!("fill:red;foo:{}", "(".repeat(DEEP));
    assert_eq!(
        strip_inline_style_properties(&style, &["width"]),
        "fill:red"
    );
}

#[test]
fn a_declaration_up_to_the_nesting_limit_is_kept() {
    let value = nested_value(MAX_CSS_NESTING - 1);
    let style = format!("width:1px;stroke-width:{value};fill:red");
    assert_eq!(
        strip_inline_style_properties(&style, &["width"]),
        format!("stroke-width:{value};fill:red")
    );
}

#[test]
fn a_declaration_past_the_nesting_limit_ends_the_rewritten_style() {
    let style = format!(
        "fill:red;stroke-width:{};stroke:blue",
        nested_value(MAX_CSS_NESTING)
    );
    assert_eq!(strip_inline_style_properties(&style, &[]), "fill:red");
}

#[test]
fn an_invalid_declaration_is_left_out_and_the_rest_kept() {
    // A string ends, bad, at a newline.
    for invalid in ["fill red", "foo:'a\n", "foo:url(a b)", "foo:(('a\n))"] {
        let style = format!("stroke:blue;{invalid};fill:red");
        assert_eq!(
            strip_inline_style_properties(&style, &[]),
            "stroke:blue;fill:red",
            "{invalid:?}"
        );
    }
}

#[test]
fn the_nesting_limit_counts_blocks_of_every_kind() {
    let mixed = format!("{}{}", "([{".repeat(DEEP / 3), "}])".repeat(DEEP / 3));
    let style = format!("fill:red;foo:{mixed}");
    assert_eq!(strip_inline_style_properties(&style, &[]), "fill:red");
}

#[test]
fn overrides_still_follow_a_style_cut_at_a_deep_declaration() {
    let style = format!("foo:{}", deep_value());
    let retained = strip_inline_style_properties(&style, &["width"]);
    assert_eq!(
        append_inline_declarations(&retained, "width:1px"),
        "width:1px"
    );
}

fn root_styled(style: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8' style='{style}'>\
         <rect width='8' height='8'/></svg>"
    )
}

fn rect_styled(style: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'>\
         <rect width='8' height='8' style='{style}'/></svg>"
    )
}

/// Draws `source` in a square box of `size`, under host opacity that the
/// caller composites itself when `neutralize_opacity` is set, and returns
/// the first pixel.
fn first_pixel(source: &str, size: f32, neutralize_opacity: bool) -> [u8; 4] {
    let image = SvgDocument::parse(source.as_bytes())
        .unwrap()
        .rasterize(
            SvgViewport {
                width: size,
                height: size,
            },
            SvgRootStyle {
                opacity: if neutralize_opacity { 0.5 } else { 1.0 },
                neutralize_root_opacity: neutralize_opacity,
                ..SvgRootStyle::default()
            },
            None,
        )
        .unwrap();
    image.rgba[..4].try_into().unwrap()
}

#[test]
fn a_root_style_with_deep_nesting_is_drawn_at_another_size() {
    let source = root_styled(&format!("foo:{}", deep_value()));
    assert_eq!(first_pixel(&source, 16.0, false)[3], 255);
}

#[test]
fn an_element_style_with_deep_nesting_is_drawn_under_host_opacity() {
    // The opacity rewrite only touches an element that declares `opacity`,
    // and the SVG parser stops reading at the deep value, so it comes first.
    let source = rect_styled(&format!("opacity:1;foo:{}", deep_value()));
    assert_eq!(first_pixel(&source, 8.0, true)[3], 255);
}

#[test]
fn a_rewritten_style_draws_as_the_original_does() {
    for depth in [MAX_CSS_NESTING - 1, MAX_CSS_NESTING, 2_000] {
        let value = nested_value(depth);

        let source = root_styled(&format!("foo:{value};fill:red"));
        assert_eq!(
            first_pixel(&source, 16.0, false),
            first_pixel(&source, 8.0, false),
            "root style resized, depth {depth}"
        );

        let source = rect_styled(&format!("opacity:1;foo:{value};fill:red"));
        assert_eq!(
            first_pixel(&source, 8.0, true),
            first_pixel(&source, 8.0, false),
            "element style under host opacity, depth {depth}"
        );
    }
}
