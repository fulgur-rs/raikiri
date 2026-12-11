//! `tref` was dropped from SVG 2 and browsers draw nothing for it. The
//! parser would copy the whole text of the element it names once per `tref`,
//! so the element is left out before the parser sees the document.

use std::sync::Arc;

use crate::{SvgDocument, SvgFontRequest, SvgFontSource, SvgRootStyle, SvgViewport};
use raikiri_traits::DecodedImage;
use raikiri_traits::vector::FontFace;

const AHEM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/Ahem.ttf"));

/// Gives every request the Ahem face, in which each letter is a full square.
struct Ahem;

impl SvgFontSource for Ahem {
    fn select(&self, _request: &SvgFontRequest) -> Option<FontFace> {
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(AHEM);
        Some(FontFace::new(data, 0))
    }

    fn fallback(&self, _request: &SvgFontRequest, _ch: char) -> Option<FontFace> {
        None
    }
}

/// Draws `text_content` inside a `text` element at the origin, with a
/// letter `A` defined out of sight under the id `t`.
fn draw(text_content: &str) -> DecodedImage {
    let source = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='16' height='8'><defs><text id='t'>A</text></defs>\
         <text x='0' y='8' font-family='Ahem' font-size='8'>{text_content}</text></svg>"
    );
    SvgDocument::parse(source.as_bytes())
        .unwrap()
        .rasterize_with_fonts(
            SvgViewport {
                width: 16.0,
                height: 8.0,
            },
            SvgRootStyle::default(),
            Some(&Ahem),
            1.0,
            None,
        )
        .unwrap()
}

fn alpha(image: &DecodedImage, x: u32, y: u32) -> u8 {
    image.rgba[((y * image.width + x) * 4 + 3) as usize]
}

#[test]
fn a_tref_draws_nothing() {
    for tref in ["<tref xlink:href='#t'/>", "<tref href='#t'/>"] {
        let image = draw(tref);
        assert!(
            image.rgba.iter().all(|&byte| byte == 0),
            "{tref} drew the text it names"
        );
    }
}

#[test]
fn the_text_around_a_tref_is_still_drawn() {
    let image = draw("<tref href='#t'>B</tref>A");
    // The letter after the left-out tref is the first one on the line.
    assert_eq!(alpha(&image, 4, 4), 255);
    assert_eq!(alpha(&image, 12, 4), 0);
}

#[test]
fn a_tref_in_a_prefixed_svg_namespace_draws_nothing() {
    let image = draw("<s:tref xmlns:s='http://www.w3.org/2000/svg' href='#t'/>");
    assert!(image.rgba.iter().all(|&byte| byte == 0));
}

#[test]
fn exported_source_has_no_tref() {
    let svg = SvgDocument::parse(
        b"<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'>\
          <text id='t'>A</text><text><tref href='#t'/></text></svg>",
    )
    .unwrap();
    let source = svg
        .styled_source(
            SvgViewport {
                width: 8.0,
                height: 8.0,
            },
            SvgRootStyle::default(),
        )
        .unwrap();
    assert!(!source.contains("tref"), "{source}");
}

#[test]
fn nested_and_unprefixed_trefs_are_left_out_and_foreign_ones_kept() {
    let source = "<svg xmlns='http://www.w3.org/2000/svg'><text>\
                  <tref href='#a'><tref href='#b'/></tref>x\
                  <o:tref xmlns:o='urn:other'/>y</text></svg>";
    assert_eq!(
        crate::without_trefs(source).unwrap(),
        "<svg xmlns='http://www.w3.org/2000/svg'><text>\
         x<o:tref xmlns:o='urn:other'/>y</text></svg>"
    );
    // With no default namespace, an unprefixed element is in none, and the
    // parser takes it for an SVG element.
    let unprefixed = "<s:svg xmlns:s='http://www.w3.org/2000/svg'><s:text>\
                      <tref href='#a'/>z</s:text></s:svg>";
    assert_eq!(
        crate::without_trefs(unprefixed).unwrap(),
        "<s:svg xmlns:s='http://www.w3.org/2000/svg'><s:text>z</s:text></s:svg>"
    );
}

#[test]
fn source_that_only_mentions_tref_is_kept_as_it_is() {
    let source = "<svg xmlns='http://www.w3.org/2000/svg' id='notref'><text>tref</text></svg>";
    assert!(matches!(
        crate::without_trefs(source).unwrap(),
        std::borrow::Cow::Borrowed(kept) if kept == source
    ));
}

#[test]
fn unreadable_source_with_a_tref_is_refused() {
    assert!(matches!(
        crate::without_trefs("<svg><text><tref href='#a'></text>"),
        Err(crate::SvgError::InvalidDocument(_))
    ));
}
