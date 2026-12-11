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
