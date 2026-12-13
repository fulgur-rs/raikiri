//! `tref` was dropped from SVG 2 and browsers draw nothing for it. The
//! parser would copy the whole text of the element it names once per `tref`,
//! so the reference of each `tref` is left out before the parser sees the
//! document. The element itself stays, for selectors to match.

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
fn a_tref_still_counts_for_selectors() {
    // The root color keeps the selectors unfrozen, so the parser matches
    // them against the source with the `tref` in it.
    let source = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8' color='black'>\
                  <style>tref + tspan { fill: red }</style><text id='t'>B</text>\
                  <text x='0' y='8' font-family='Ahem' font-size='8'>\
                  <tref href='#t'/><tspan>A</tspan></text></svg>";
    let image = SvgDocument::parse(source.as_bytes())
        .unwrap()
        .rasterize_with_fonts(
            SvgViewport {
                width: 8.0,
                height: 8.0,
            },
            SvgRootStyle::default(),
            Some(&Ahem),
            1.0,
            None,
        )
        .unwrap();
    let at = ((4 * image.width + 4) * 4) as usize;
    assert_eq!(&image.rgba[at..at + 4], &[255, 0, 0, 255]);
}

/// Draws `source`, 8px square, with the Ahem face.
fn rasterize(source: &str) -> DecodedImage {
    SvgDocument::parse(source.as_bytes())
        .unwrap()
        .rasterize_with_fonts(
            SvgViewport {
                width: 8.0,
                height: 8.0,
            },
            SvgRootStyle::default(),
            Some(&Ahem),
            1.0,
            None,
        )
        .unwrap()
}

#[test]
fn selectors_on_the_reference_of_a_tref_still_match() {
    // The root color keeps the selectors unfrozen for the drawing, yet a
    // selector that reads the reference left out of the parser's source
    // still matches as it does on the document as written, and as it does
    // in the exported source.
    for (selector, fill) in [
        ("tref[href] + tspan", [255, 0, 0, 255]),
        ("tref[href='#t'] + tspan", [255, 0, 0, 255]),
        ("tref[href='#other'] + tspan", [0, 0, 0, 255]),
        ("tref:not([href]) + tspan", [0, 0, 0, 255]),
    ] {
        let source = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8' color='black'>\
             <style>{selector} {{ fill: red }}</style><text id='t'>B</text>\
             <text x='0' y='8' font-family='Ahem' font-size='8'>\
             <tref href='#t'/><tspan>A</tspan></text></svg>"
        );
        let image = rasterize(&source);
        let at = ((4 * image.width + 4) * 4) as usize;
        assert_eq!(&image.rgba[at..at + 4], &fill, "{selector}");
    }
}

#[test]
fn exported_source_has_no_tref_reference() {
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
    assert!(source.contains("<tref"), "{source}");
    assert!(!source.contains("href"), "{source}");
}

#[test]
fn only_the_references_of_svg_trefs_are_left_out() {
    let source = "<svg xmlns='http://www.w3.org/2000/svg' \
                  xmlns:xlink='http://www.w3.org/1999/xlink' xmlns:o='urn:other'><text>\
                  <tref xlink:href='#a' x='1' href='#b'><tref href='#c'/></tref>\
                  <tspan href='#d'/><o:tref href='#e'/><tref o:href='#f'/></text></svg>";
    assert_eq!(
        crate::without_tref_links(source).unwrap(),
        "<svg xmlns='http://www.w3.org/2000/svg' \
         xmlns:xlink='http://www.w3.org/1999/xlink' xmlns:o='urn:other'><text>\
         <tref  x='1' ><tref /></tref>\
         <tspan href='#d'/><o:tref href='#e'/><tref o:href='#f'/></text></svg>"
    );
    // With no default namespace, an unprefixed element is in none, and the
    // parser takes it for an SVG element.
    let unprefixed = "<s:svg xmlns:s='http://www.w3.org/2000/svg'><s:text>\
                      <tref href='#a'/>z</s:text></s:svg>";
    assert_eq!(
        crate::without_tref_links(unprefixed).unwrap(),
        "<s:svg xmlns:s='http://www.w3.org/2000/svg'><s:text><tref />z</s:text></s:svg>"
    );
}

#[test]
fn source_that_only_mentions_tref_is_kept_as_it_is() {
    for source in [
        "<svg xmlns='http://www.w3.org/2000/svg' id='notref'><text>tref</text></svg>",
        "<svg xmlns='http://www.w3.org/2000/svg'><text><tref/></text></svg>",
    ] {
        assert!(matches!(
            crate::without_tref_links(source).unwrap(),
            std::borrow::Cow::Borrowed(kept) if kept == source
        ));
    }
}

#[test]
fn unreadable_source_with_a_tref_is_refused() {
    assert!(matches!(
        crate::without_tref_links("<svg><text><tref href='#a'></text>"),
        Err(crate::SvgError::InvalidDocument(_))
    ));
}

#[test]
fn selectors_on_a_tref_reference_match_below_the_svg_1_1_doctype() {
    let image = rasterize(
        "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \
         \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\
         <svg xmlns='http://www.w3.org/2000/svg' width='8' height='8' color='black'>\
         <style>tref[href] + tspan { fill: red }</style><text id='t'>B</text>\
         <text x='0' y='8' font-family='Ahem' font-size='8'>\
         <tref href='#t'/><tspan>A</tspan></text></svg>",
    );
    let at = ((4 * image.width + 4) * 4) as usize;
    assert_eq!(&image.rgba[at..at + 4], &[255, 0, 0, 255]);
}
