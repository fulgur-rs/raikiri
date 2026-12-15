//! A restyle that changes only `transform` or `opacity` keeps the layout:
//! painting the kept layout with the new cascade draws what a fresh layout
//! draws, and every other change asks for a new layout.

use anyrender::{PaintScene, Scene};
use kurbo::Affine;
use raikiri_html::{ParseOptions, UncascadedDocument, build_cascaded, parse};
use raikiri_style::CascadeResult;
use raikiri_traits::PageBox;

const WIDTH: u32 = 120;
const HEIGHT: u32 = 90;

const PAGE: &str = "<style>body{margin:0}\
    #card{position:absolute;left:10px;top:10px;width:40px;height:30px;background:teal;\
    border-radius:6px;box-shadow:0 4px 8px rgba(0,0,0,.5)}\
    #text{position:absolute;left:60px;top:40px;width:50px;height:30px;background:orange}</style>\
    <div id=card style='transform:translateX(5px) rotate(5deg);opacity:.8'></div>\
    <div id=text style='transform:scale(1.1);opacity:.5'>Hi</div>";

fn page_box() -> PageBox {
    let mut page_box = PageBox::new();
    page_box.width = WIDTH as f32;
    page_box.height = HEIGHT as f32;
    page_box
}

/// The parsed page, laid out, with the cascade it was laid out with.
fn laid_out(html: &str) -> (UncascadedDocument, CascadeResult) {
    let mut document = parse(html.as_bytes(), &ParseOptions::new()).expect("parse");
    let cascade = build_cascaded(&document).expect("cascade");
    raikiri_dom::layout_single_page(&mut document.dom, &cascade, page_box()).expect("layout");
    (document, cascade)
}

fn element(document: &UncascadedDocument, id: &str) -> usize {
    (0..document.dom.node_count())
        .find(|node| document.dom.element_attribute(*node, "id") == Some(id))
        .expect("element")
}

/// Set the style attributes of the elements with the given ids and cascade
/// again.
fn restyle(document: &mut UncascadedDocument, styles: &[(&str, &str)]) -> CascadeResult {
    for (id, style) in styles {
        let node = element(document, id);
        document
            .dom
            .set_element_attribute(node, "style", *style)
            .expect("style attribute");
    }
    build_cascaded(document).expect("cascade")
}

fn raster(document: &UncascadedDocument, cascade: &CascadeResult) -> Vec<u8> {
    let mut scene = Scene::new();
    raikiri_paint::paint_single_page(&mut scene, &document.dom, cascade, page_box())
        .expect("paint");
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        WIDTH,
        HEIGHT,
    )
}

#[test]
fn transform_and_opacity_changes_keep_the_layout() {
    let (mut document, before) = laid_out(PAGE);
    let first = raster(&document, &before);
    let styles = [
        (
            "card",
            "transform:translate(30px,12px) rotate(-20deg);transform-origin:0 0;opacity:.3",
        ),
        ("text", "transform:scale(.7);opacity:.9"),
    ];
    let after = restyle(&mut document, &styles);
    assert!(document.dom.keep_layout_for_restyle(&before, &after));
    let kept = raster(&document, &after);
    assert_ne!(kept, first, "the restyle moves and fades the boxes");

    // A fresh layout of the same restyled page draws the same pixels.
    let (mut fresh, fresh_before) = laid_out(PAGE);
    let fresh_after = restyle(&mut fresh, &styles);
    raikiri_dom::layout_single_page(&mut fresh.dom, &fresh_after, page_box()).expect("layout");
    assert!(kept == raster(&fresh, &fresh_after));
    drop(fresh_before);

    // The kept layout serves the next restyle too.
    let again = restyle(
        &mut document,
        &[("card", "transform:translateY(3px);opacity:.6")],
    );
    assert!(document.dom.keep_layout_for_restyle(&after, &again));
}

#[test]
fn changes_layout_reads_need_a_new_layout() {
    for (id, style) in [
        // Geometry.
        (
            "card",
            "transform:translateX(5px) rotate(5deg);opacity:.8;width:41px",
        ),
        // A transform appears or goes away: the box becomes or stops being a
        // containing block.
        ("card", "opacity:.8"),
        // Opacity reaches 1: the box stops painting as a group.
        ("card", "transform:translateX(5px) rotate(5deg);opacity:1"),
        // Any other property, even one only paint reads.
        ("text", "transform:scale(1.1);opacity:.5;color:red"),
    ] {
        let (mut document, before) = laid_out(PAGE);
        let after = restyle(&mut document, &[(id, style)]);
        assert!(
            !document.dom.keep_layout_for_restyle(&before, &after),
            "{id} {style}"
        );
    }
}

#[test]
fn the_root_and_multicol_documents_need_a_new_layout() {
    let (mut document, before) =
        laid_out("<html id=root style='transform:scale(.9);opacity:.5'><p>Hi</p></html>");
    let after = restyle(&mut document, &[("root", "transform:scale(.8);opacity:.5")]);
    assert!(!document.dom.keep_layout_for_restyle(&before, &after));

    let (mut document, before) =
        laid_out("<div style='columns:2'><p id=p style='transform:scale(.9)'>Hi</p></div>");
    let after = restyle(&mut document, &[("p", "transform:scale(.8)")]);
    assert!(!document.dom.keep_layout_for_restyle(&before, &after));
    // Opacity alone still keeps it.
    let (mut document, before) =
        laid_out("<div style='columns:2'><p id=p style='opacity:.5'>Hi</p></div>");
    let after = restyle(&mut document, &[("p", "opacity:.4")]);
    assert!(document.dom.keep_layout_for_restyle(&before, &after));
}

#[test]
fn only_the_cascade_the_document_was_laid_out_with_is_compared() {
    let (mut document, before) = laid_out(PAGE);
    let after = restyle(
        &mut document,
        &[("card", "transform:rotate(1deg);opacity:.8")],
    );
    // `after` is not the cascade of the current layout.
    assert!(!document.dom.keep_layout_for_restyle(&after, &after));
    // A difference outside the element styles.
    let mut other = after.clone();
    other.authored_writing_modes.push(None);
    assert!(!document.dom.keep_layout_for_restyle(&before, &other));
    // A tree change.
    let body = element(&document, "card");
    let text = document.dom.create_detached_text("more");
    document.dom.pre_insert(body, text, None).expect("insert");
    let grown = build_cascaded(&document).expect("cascade");
    assert!(!document.dom.keep_layout_for_restyle(&before, &grown));
}

#[test]
fn paginated_documents_need_a_new_layout() {
    // A cascade equal to the one of the layout keeps a single-page layout.
    let (mut document, before) = laid_out(PAGE);
    let same = build_cascaded(&document).expect("cascade");
    assert!(document.dom.keep_layout_for_restyle(&before, &same));

    // Pages project paint state from the cascade they were placed with.
    let mut document = parse(PAGE.as_bytes(), &ParseOptions::new()).expect("parse");
    let before = build_cascaded(&document).expect("cascade");
    let pages = raikiri_dom::layout_pages(&mut document.dom, &before, page_box()).expect("pages");
    document
        .dom
        .project_pages(&before, page_box(), &pages, &[])
        .expect("projection");
    let same = build_cascaded(&document).expect("cascade");
    assert!(!document.dom.keep_layout_for_restyle(&before, &same));
}
