//! Parses, cascades, lays out, paints and encodes one page of arbitrary
//! HTML with the default limits.
//!
//! An `Err` is an accepted outcome; a panic, abort, timeout or memory use
//! past the libFuzzer `-rss_limit_mb` is a finding.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use raikiri::{FontCollectionBuilder, RenderFonts, html_to_png_with_render_fonts};

const AHEM: &[u8] = include_bytes!("../../crates/raikiri-dom/tests/data/text-autospace/Ahem.ttf");

fn fonts() -> RenderFonts {
    static FONTS: OnceLock<RenderFonts> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            FontCollectionBuilder::new()
                .font_bytes("Ahem", AHEM.to_vec())
                .build()
                .expect("Ahem builds a font set")
        })
        .clone()
}

fuzz_target!(|data: &[u8]| {
    let _ = html_to_png_with_render_fonts(data, fonts());
});
