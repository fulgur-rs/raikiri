//! External-consumer coverage for page-margin boxes that show an image with
//! `content: url()` (CSS Content 3 §2.2): the render pipeline loads the image
//! and the box lays it out in its line.

use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, LayoutOptions, LayoutStatus, MarginBox, Page,
    PageMarginBoxSlot, RenderResources, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults, RenderWarning, ResourceKind, WarningKind};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));

/// A 20x10 red PNG.
const RED: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAKCAIAAAA7N+mxAAAAFUlEQVR4nGP4z8BANiJf56jmEaMZADFExzl02osRAAAAAElFTkSuQmCC";
/// A 30x15 blue PNG.
const BLUE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAB4AAAAPCAIAAAB82OjLAAAAGklEQVR4nGNgYPhPMzRq9KjRo0aPGj3SjAYAkEnATh6FXQYAAAAASUVORK5CYII=";

fn lay_out(css: &str, body: &str) -> DocumentLayout {
    let html = format!(
        r#"<!doctype html><style>
          @page {{ size: 300px 200px; margin: 40px }}
          html {{ font: 10px/10px Ahem }}
          body, p {{ margin: 0 }}
          {css}
        </style>{body}"#
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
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
    result
}

fn top_left(page: &Page<'_>) -> MarginBox {
    page.margin_boxes()
        .into_iter()
        .find(|margin_box| margin_box.slot == PageMarginBoxSlot::TopLeft)
        .expect("a top-left margin box")
}

/// The URL and border box of each content image of `margin_box`.
fn images(margin_box: &MarginBox) -> Vec<(String, [f32; 4])> {
    margin_box
        .content_images
        .iter()
        .map(|image| {
            let rect = image.rect;
            (image.url.clone(), [rect.x, rect.y, rect.width, rect.height])
        })
        .collect()
}

#[test]
fn a_margin_box_lays_out_its_image_at_the_size_of_the_image() {
    let layout = lay_out(
        &format!("@page {{ @top-left {{ content: 'ab' url({RED}); vertical-align: top }} }}"),
        "<p>body</p>",
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(margin_box.content, "ab");
    // The image is 20x10 and follows the 20px of 'ab'.
    assert_eq!(
        images(&margin_box),
        [(RED.to_owned(), [60.0, 0.0, 20.0, 10.0])]
    );
}

#[test]
fn a_margin_box_whose_image_cannot_be_loaded_shows_the_rest_of_its_content() {
    let layout = lay_out(
        "@page { @top-left { content: 'ab' url(data:image/png;base64,AAAA); vertical-align: top } }",
        "<p>body</p>",
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(margin_box.content, "ab");
    assert!(margin_box.content_images.is_empty());
    assert!(margin_box.text.is_some());
}

#[test]
fn each_page_lays_out_the_images_of_its_own_margin_boxes() {
    // The first page shows the red image and the second page the blue one,
    // which only the second page's margin boxes name.
    let layout = lay_out(
        &format!(
            "@page {{ @top-left {{ content: url({BLUE}); vertical-align: top }} }} \
             @page :first {{ @top-left {{ content: url({RED}); vertical-align: top }} }}"
        ),
        "<p style='break-after: page'>one</p><p>two</p>",
    );
    let pages: Vec<_> = layout.pages().collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(
        images(&top_left(&pages[0])),
        [(RED.to_owned(), [40.0, 0.0, 20.0, 10.0])]
    );
    assert_eq!(
        images(&top_left(&pages[1])),
        [(BLUE.to_owned(), [40.0, 0.0, 30.0, 15.0])]
    );
}

#[test]
fn pages_laid_out_again_at_their_own_width_show_the_images_of_their_margin_boxes() {
    // The first page has a wide left margin, so the pages after it are wider
    // than the first and are laid out again in a copy of the document.
    let words = (0..60)
        .map(|index| format!("w{index:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let layout = lay_out(
        &format!(
            "@page {{ size: 400px 200px; margin: 20px; \
               @top-left {{ content: url({RED}); vertical-align: top }} }} \
             @page :first {{ margin-left: 220px }}"
        ),
        &format!("<p>{words}</p>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    assert!(pages.len() >= 2, "{} pages", pages.len());
    for page in &pages {
        assert_eq!(
            images(&top_left(page)).len(),
            1,
            "page {} shows the image",
            page.index()
        );
    }
}

/// The warnings that say a margin box has no image for one of its `content`
/// images, as the URL they name and their text.
fn unloaded_image_warnings(layout: &DocumentLayout) -> Vec<(Option<String>, String)> {
    layout
        .warnings()
        .iter()
        .filter(|warning| warning.details.starts_with("margin box content image"))
        .map(|warning: &RenderWarning| {
            let WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                url,
            } = &warning.kind
            else {
                panic!("an image fallback, got {:?}", warning.kind);
            };
            (
                url.as_ref().map(ToString::to_string),
                warning.details.clone(),
            )
        })
        .collect()
}

#[test]
fn an_image_that_loads_is_not_reported() {
    let layout = lay_out(
        &format!(
            "@page {{ @top-left {{ content: url({RED}) }} @top-right {{ content: url({BLUE}) }} }}"
        ),
        "<p>body</p>",
    );
    assert_eq!(unloaded_image_warnings(&layout), []);
}

#[test]
fn an_image_that_cannot_be_decoded_is_reported_once_however_many_boxes_show_it() {
    const BROKEN: &str = "data:image/png;base64,AAAA";
    let layout = lay_out(
        &format!(
            "@page {{ @top-left {{ content: url({BROKEN}) }} @top-right {{ content: url({BROKEN}) }} \
               @bottom-left {{ content: url({BROKEN}) 'x' }} }} \
             @page :first {{ @top-left {{ content: url({BROKEN}) }} }}"
        ),
        "<p style='break-after: page'>one</p><p>two</p>",
    );
    // The payload of a data URL is not repeated in the warning.
    assert_eq!(
        unloaded_image_warnings(&layout),
        [(
            Some(BROKEN.to_owned()),
            "margin box content image (a data: URL) could not be loaded or has no size; \
             it represents nothing"
                .to_owned()
        )]
    );
}

#[test]
fn an_image_that_cannot_be_fetched_is_named_by_its_url_without_the_query() {
    // Without a network provider nothing can be fetched. The two spellings
    // differ only in a query, which a warning does not show, so they are one
    // image to the reader.
    let layout = lay_out(
        "@page { @top-left { content: url(https://images.test/dir/logo.png?token=secret) \
           url(https://images.test/dir/logo.png?v=2) url(https://images.test/other.png) } }",
        "<p>body</p>",
    );
    assert_eq!(
        unloaded_image_warnings(&layout),
        [
            (
                Some("https://images.test/dir/logo.png".to_owned()),
                "margin box content image \"https://images.test/dir/logo.png\" could not be loaded \
                 or has no size; it represents nothing"
                    .to_owned()
            ),
            (
                Some("https://images.test/other.png".to_owned()),
                "margin box content image \"https://images.test/other.png\" could not be loaded \
                 or has no size; it represents nothing"
                    .to_owned()
            ),
        ]
    );
}

#[test]
fn an_image_whose_url_cannot_be_resolved_is_named_by_its_authored_text() {
    // The document has no base URL, so a relative URL names nothing.
    let layout = lay_out(
        "@page { @top-left { content: url(img/logo.png?token=secret#part) url('') \
           url(//user:pw@images.test/logo.png) } }",
        "<p>body</p>",
    );
    assert_eq!(
        unloaded_image_warnings(&layout),
        [
            (
                None,
                "margin box content image \"img/logo.png\" has a URL that cannot be resolved; \
                 it represents nothing"
                    .to_owned()
            ),
            (
                None,
                "margin box content image \"\" has a URL that cannot be resolved; \
                 it represents nothing"
                    .to_owned()
            ),
            (
                None,
                "margin box content image \"(withheld: may carry credentials)\" has a URL that \
                 cannot be resolved; it represents nothing"
                    .to_owned()
            ),
        ]
    );
}

#[test]
fn an_image_after_text_at_the_text_limit_still_shows() {
    let long = "a".repeat(5000);
    let layout = lay_out(
        &format!(
            "h1 {{ string-set: title content(); margin: 0 }} \
             @page {{ @top-left {{ content: string(title) 'tail' url({RED}) }} }}"
        ),
        &format!("<h1>{long}</h1>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(
        margin_box.content.len(),
        raikiri_dom::MAX_GENERATED_TEXT_BYTES
    );
    assert!(!margin_box.content.ends_with("tail"));
    assert_eq!(images(&margin_box).len(), 1);
}

#[test]
fn a_counter_after_text_at_the_text_limit_is_left_out() {
    let long = "a".repeat(5000);
    let layout = lay_out(
        "h1 { string-set: title content(); margin: 0 } \
         @page { @top-left { content: string(title) counter(page) } }",
        &format!("<h1>{long}</h1>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(
        margin_box.content,
        "a".repeat(raikiri_dom::MAX_GENERATED_TEXT_BYTES)
    );
}

#[test]
fn a_counter_that_does_not_fit_is_left_out_whole_and_ends_the_text() {
    // One byte is left, and the page number in `cjk-decimal` takes three:
    // the counter is not cut, and the literal after it adds nothing.
    let long = "a".repeat(raikiri_dom::MAX_GENERATED_TEXT_BYTES - 1);
    let layout = lay_out(
        "h1 { string-set: title content(); margin: 0 } \
         @page { @top-left { content: string(title) counter(page, cjk-decimal) \"x\" } }",
        &format!("<h1>{long}</h1>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(margin_box.content, long);
}

#[test]
fn text_after_a_cut_item_is_left_out_so_the_text_stays_a_prefix() {
    // The named string fills all but two bytes, so the three-byte dash is
    // left out. The short items after it must not fill those two bytes: a
    // counter, a literal and a quote all add nothing.
    let long = "a".repeat(raikiri_dom::MAX_GENERATED_TEXT_BYTES - 2);
    let layout = lay_out(
        "h1 { string-set: title content(); margin: 0 } \
         @page { @top-left { content: string(title) \"\\2014\" counter(page) \"1\" open-quote } }",
        &format!("<h1>{long}</h1>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(margin_box.content, long);
}

#[test]
fn text_after_a_full_named_string_is_left_out() {
    // The heading's dash does not fit, so the named string is full: the
    // literal after `string()` must not fill the room.
    let long = "a".repeat(raikiri_dom::MAX_GENERATED_TEXT_BYTES - 1);
    let layout = lay_out(
        "h1 { string-set: title content(); margin: 0 } \
         @page { @top-left { content: string(title) \"1\" } }",
        &format!("<h1>{long}&#x2014;</h1>"),
    );
    let pages: Vec<_> = layout.pages().collect();
    let margin_box = top_left(&pages[0]);
    assert_eq!(margin_box.content, long);
}
