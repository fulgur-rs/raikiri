//! An `inline-block` `::before` or `::after` with text content is an atomic
//! inline of its own: its `width`, `height`, `line-height`, edges and
//! `vertical-align` size it and place it on the line, as they do an
//! `inline-block` element.
//!
//! The expected border boxes were recorded from Chromium for the same markup
//! in an 800px by 600px viewport, with the body margin of 8px and Ahem lines
//! 10px tall.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// A border box `(x, y, width, height)`.
type Rect = (f32, f32, f32, f32);

/// The border boxes of the first fragments of the elements with the `ids`
/// in `body` on the first page.
fn border_boxes(body: &str, ids: &[&str]) -> Vec<Rect> {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 8px; font: 10px/10px Ahem }} div {{ box-sizing: border-box }}</style>{body}"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(result) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("expected a complete layout");
    };
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    ids.iter()
        .map(|id| {
            page.fragments()
                .find(|fragment| dom.attr(fragment.node(), "id") == Some(*id))
                .map(|fragment| {
                    let rect = fragment.rect();
                    (rect.x, rect.y, rect.width, rect.height)
                })
                .unwrap_or_else(|| panic!("a fragment for #{id}"))
        })
        .collect()
}

#[test]
fn an_inline_block_pseudo_element_with_text_is_sized_as_its_own_box() {
    #[rustfmt::skip]
    let cases: &[(&str, &[(&str, Rect)])] = &[
        (r#"<style>.s::before{display:inline-block;content:"zz";width:30px}</style><div id=d style="line-height:20px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("r", (8.0, 13.0, 40.0, 10.0)), ("x", (48.0, 13.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";height:40px}</style><div id=d><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 40.0)), ("r", (8.0, 8.0, 30.0, 10.0)), ("x", (38.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";line-height:30px}</style><div id=d><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 30.0)), ("r", (8.0, 18.0, 30.0, 10.0)), ("x", (38.0, 18.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz zz";width:25px}</style><div id=d><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("r", (8.0, 18.0, 35.0, 10.0)), ("x", (43.0, 18.0, 10.0, 10.0))]),
        (r#"<style>.s::after{display:inline-block;content:"zz";padding:3px;border:2px solid;margin:0 4px}</style><div id=d><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("r", (8.0, 13.0, 48.0, 10.0)), ("x", (56.0, 13.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px;height:25px}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 25.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px;vertical-align:top;height:25px}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 25.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::after{display:inline-block;content:"zzzz zzzz";width:50%}</style><div id=d style="width:100px">a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 100.0, 20.0)), ("x", (18.0, 18.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";text-align:right;width:40px}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("x", (58.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"z";font-size:20px;line-height:20px}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("x", (38.0, 16.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px}</style><div id=d><div id=x>block</div></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("x", (8.0, 18.0, 784.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zzz zzz zzz"}</style><div id=d style="width:60px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 60.0, 40.0)), ("r", (8.0, 28.0, 60.0, 20.0)), ("x", (18.0, 38.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";position:relative;left:5px;top:3px;width:30px}</style><div id=d><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("r", (8.0, 8.0, 40.0, 10.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px}</style><div id=d><div id=x>block</div>tail<span id=y>y</span></div>"#, &[("d", (8.0, 8.0, 784.0, 30.0)), ("x", (8.0, 18.0, 784.0, 10.0)), ("y", (48.0, 28.0, 10.0, 10.0))]),
        (r#"<style>#d::after{display:inline-block;content:"zz";width:30px}</style><div id=d><div id=x>block</div>tail<span id=y>y</span></div>"#, &[("d", (8.0, 8.0, 784.0, 20.0)), ("x", (8.0, 8.0, 784.0, 10.0)), ("y", (48.0, 18.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px}</style><div id=d style="columns:2;width:200px">a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 200.0, 10.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zzzz";width:30px;overflow:hidden}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 12.0)), ("x", (48.0, 10.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px;margin-left:10%}</style><div id=d style="width:200px">a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 200.0, 10.0)), ("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:counter(c) "z";counter-increment:c}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("x", (38.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::first-letter{color:red}#d::before{display:inline-block;content:"zz";width:30px}</style><div id=d>ab<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("x", (58.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px}</style><div id=d style="direction:rtl;width:100px">a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 100.0, 10.0)), ("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>li::before{display:inline-block;content:"zz";width:30px}</style><ul style="margin:0;padding:0 0 0 20px"><li id=d>a<span id=x>x</span></li></ul>"#, &[("d", (28.0, 8.0, 764.0, 10.0)), ("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px}</style><table><tr><td id=d>a<span id=x>x</span></td></tr></table>"#, &[("d", (10.0, 10.0, 52.0, 12.0)), ("x", (51.0, 11.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:"zz";width:30px;float:left}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>#d::before{display:inline-block;content:""}</style><div id=d>a<span id=x>x</span></div>"#, &[("d", (8.0, 8.0, 784.0, 10.0)), ("x", (18.0, 8.0, 10.0, 10.0))]),
    ];
    assert_cases(cases);
}

/// Percentages in the padding and insets of a pseudo-element that a box of
/// its own holds (an atomic `inline-block`, a float, or a flex or grid item)
/// refer to the pseudo-element's containing block, which holds that box, and
/// not to the box itself (CSS Box 4 §4.1, CSS Positioned Layout 3 §3.1).
#[test]
fn a_pseudo_element_in_a_box_of_its_own_resolves_percentages_against_its_containing_block() {
    #[rustfmt::skip]
    let cases: &[(&str, &[(&str, Rect)])] = &[
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-left:10%}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 70.0, 10.0)), ("x", (78.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding:5%;width:50px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 28.0, 100.0, 10.0)), ("x", (108.0, 28.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-right:calc(10% + 5px)}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 75.0, 10.0)), ("x", (83.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";position:relative;left:10%;width:30px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 40.0, 10.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";position:relative;top:50%;height:20px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 30.0, 10.0)), ("x", (38.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-left:min(10%,20px)}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 50.0, 10.0)), ("x", (58.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-left:10%;width:30px}</style><div style="width:400px"><span style="display:inline-block;width:100px"><span class=s id=r>a</span><span id=x>x</span></span></div>"#, &[("r", (8.0, 8.0, 50.0, 10.0)), ("x", (58.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-left:10%;width:30px}</style><div style="width:400px;display:flex"><div style="width:200px"><span class=s id=r>a</span><span id=x>x</span></div></div>"#, &[("r", (8.0, 8.0, 60.0, 10.0)), ("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";position:relative;left:50%;width:30px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 40.0, 10.0)), ("x", (48.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz zz";padding-left:10%;width:30px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 18.0, 80.0, 10.0)), ("x", (88.0, 18.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";margin-left:10%;width:30px}</style><div style="width:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 80.0, 10.0)), ("x", (88.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{display:inline-block;content:"zz";padding-left:10%}</style><div style="width:400px;float:left"><span class=s id=r>a</span><span id=x>x</span></div>"#, &[("r", (8.0, 8.0, 70.0, 10.0)), ("x", (78.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{content:"zz";padding-left:10%}</style><div class=s style="width:400px;display:flex"><span id=x>x</span></div>"#, &[("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{content:"zz";padding-left:10%;width:30px}</style><div class=s style="width:400px;display:flex"><span id=x>x</span></div>"#, &[("x", (78.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{float:left;content:"zz";padding-left:10%}</style><div class=s style="width:400px"><span id=x>x</span></div>"#, &[("x", (68.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{float:left;content:"zz";padding-left:10%;width:30px}</style><div class=s style="width:400px"><span id=x>x</span></div>"#, &[("x", (78.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{float:right;content:"zz";padding:5%}</style><div class=s style="width:400px"><span id=x>x</span><div id=y style="height:5px"></div></div>"#, &[("x", (8.0, 8.0, 10.0, 10.0)), ("y", (8.0, 18.0, 400.0, 5.0))]),
        (r#"<style>.s::before{float:left;content:"zz";padding-left:calc(10% + 3px)}</style><div class=s style="width:400px"><span id=x>x</span></div>"#, &[("x", (71.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{content:"zz";padding:5%}</style><div class=s style="width:400px;display:grid;grid-template-columns:auto 1fr"><span id=x>x</span></div>"#, &[("x", (28.0, 8.0, 380.0, 12.0))]),
        (r#"<style>.s::before{content:"zz";padding-left:10%;flex:1}</style><div class=s style="width:400px;display:flex"><span id=x>x</span></div>"#, &[("x", (398.0, 8.0, 10.0, 10.0))]),
        (r#"<style>.s::before{content:"zz";padding-left:10%}</style><div class=s style="writing-mode:vertical-lr;height:400px;display:flex"><span id=x>x</span></div>"#, &[("x", (8.0, 28.0, 50.0, 10.0))]),
    ];
    assert_cases(cases);
}

/// Check the border boxes of `cases`, each markup with the boxes Chromium
/// gives its elements.
fn assert_cases(cases: &[(&str, &[(&str, Rect)])]) {
    for &(body, expected) in cases {
        let ids = expected.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let actual = border_boxes(body, &ids);
        for ((id, want), got) in expected.iter().zip(actual) {
            let close = [
                want.0 - got.0,
                want.1 - got.1,
                want.2 - got.2,
                want.3 - got.3,
            ]
            .iter()
            .all(|delta| delta.abs() < 0.01);
            assert!(close, "#{id} in {body}: expected {want:?}, got {got:?}");
        }
    }
}

/// On vertical lines an `inline-block` pseudo-element with a percentage
/// padding stays an inline box of its element's paragraph, where the padding
/// resolves against the height of the block: the element runs 70px down its
/// line, as in Chromium.
#[test]
fn a_pseudo_element_on_vertical_lines_keeps_its_percentage_padding() {
    let body = r#"<style>.s::before{display:inline-block;content:"zz";padding-top:10%}</style><div style="writing-mode:vertical-lr;height:400px"><span class=s id=r>a</span><span id=x>x</span></div>"#;
    let [r, x] = border_boxes(body, &["r", "x"])[..] else {
        unreachable!("two boxes");
    };
    assert_eq!((r.1, r.3, x.1), (8.0, 70.0, 78.0), "{body}");
}
