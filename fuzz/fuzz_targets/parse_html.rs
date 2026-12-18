//! Parses and cascades arbitrary HTML with the default limits.
//!
//! Faster than `render_html`, so it explores the tokenizer, tree builder,
//! CSS parser and cascade more deeply. An `Err` is an accepted outcome.
//!
//! Uses a bundled font so the cascade never loads system fonts: fontconfig
//! keeps process-lifetime caches that LeakSanitizer would report.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use raikiri_html::{FontCollectionBuilder, RenderFonts, RenderResources, parse_html_with_resources};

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
    let resources = RenderResources::new().fonts(fonts());
    let _ = parse_html_with_resources(data, &resources);
});
