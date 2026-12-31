//! Document layer and `@font-face` registration.
//!
//! Each document gets its own layer on top of the shared one. `@font-face`
//! rules are registered only there, so one document's faces are never visible
//! to another. Faces are registered under the authored family name, which
//! makes rewriting computed `font-family` lists unnecessary.

use crate::fonts::{FONT_SIZE_CAP, FontFaceApplyReport, FontFaceLoader, web_font_decode_bound};
use raikiri_style::{
    FontFaceRegistry, FontFaceRule, FontFaceSource, FontFaceStyle, FontFaceWeight,
};
use shodo::font::{FontCollection, FontError, FontFaceDescriptor, FontSource};
use shodo::limits::{LimitKind, Limits};
use shodo::style::FontStyle;
use std::collections::HashSet;

/// A fresh, empty document layer over `shared`.
pub(crate) fn document_layer(shared: &FontCollection, limits: &Limits) -> FontCollection {
    FontCollection::for_document(shared, limits)
}

fn descriptor(rule: &FontFaceRule) -> FontFaceDescriptor {
    let (low, high) = match rule.weight {
        FontFaceWeight::Bold => (700.0, 700.0),
        FontFaceWeight::Number(value) => (value, value),
        FontFaceWeight::Range(low, high) => (low, high),
        // `normal`, and any descriptor added later, take the initial weight.
        _ => (400.0, 400.0),
    };
    let style = match rule.style {
        FontFaceStyle::Italic => FontStyle::Italic,
        FontFaceStyle::Oblique => FontStyle::Oblique(14.0),
        _ => FontStyle::Normal,
    };
    FontFaceDescriptor {
        family: rule.family.to_string(),
        weight: (low, high),
        style,
        unicode_ranges: rule.unicode_range.clone(),
        ascent_override: rule.ascent_override,
        descent_override: rule.descent_override,
        line_gap_override: rule.line_gap_override,
        ..FontFaceDescriptor::default()
    }
}

/// The bytes [`register_font_faces`] may copy and decode for `url()` sources
/// that end up not registering. A source is charged only the first time it
/// fails, so ordinary documents stay far below it; it bounds documents that
/// name one cached body under many spellings, each of which would otherwise
/// copy it again.
pub(crate) const MAX_FAILED_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

/// What a rejected registration says about where its source can be tried.
///
/// `Layer` stops further `url()` loads, and is given only for the layer's face
/// count, which registrations never lower.
enum Rejection {
    /// The bytes themselves were refused: no rule can register them.
    Bytes,
    /// This rule's descriptor was refused, whatever its source.
    Descriptor,
    /// The layer is full: no later `url()` source can register.
    Layer,
}

fn rejection(error: &FontError) -> Rejection {
    match error {
        FontError::Malformed(what) if *what == INVALID_DESCRIPTOR => Rejection::Descriptor,
        FontError::Limit(limit) => match limit.kind {
            // The layer's descriptor bytes are checked with this rule's
            // added, so a shorter descriptor may still fit.
            LimitKind::FontDescriptorBytes | LimitKind::LayerDescriptorBytes => {
                Rejection::Descriptor
            }
            LimitKind::FacesPerLayer => Rejection::Layer,
            // The layer's blob bytes only grow, so a body that does not fit
            // now never will; every other limit is a property of the font.
            _ => Rejection::Bytes,
        },
        _ => Rejection::Bytes,
    }
}

/// The message the font library gives for a descriptor it does not accept.
const INVALID_DESCRIPTOR: &str = "invalid CSS font descriptor";

/// Register the faces of `faces` into `document_fonts`.
///
/// Rules are visited in family-name order and sources in author order; the
/// first source that registers wins and the rest are not fetched. A `url()`
/// source is fetched through `loader`, size-capped, and decoded from a
/// WOFF/WOFF2 container to sfnt first. A `local()` source resolves against the
/// shared layer by full name or PostScript name (CSS Fonts 4 §4.3), not by
/// family name. Unavailable, oversized, undecodable, or rejected sources only
/// leave the family in [`FontFaceApplyReport::skipped`].
///
/// Every `url()` source costs a copy of its bytes and a decode, even when the
/// loader serves it from a cache, so the work is bounded per call. A source
/// whose bytes were refused once (missing, oversized, undecodable, or
/// rejected by the font library) is not loaded again for another rule; a
/// rule whose descriptor is refused tries no more sources; once the layer is
/// full, no more `url()` sources are loaded; and once the bytes spent on
/// sources that did not register pass [`MAX_FAILED_SOURCE_BYTES`], the
/// remaining `url()` sources are skipped.
///
/// `font-stretch` is not passed on yet; the descriptor keeps its initial
/// width.
pub(crate) fn register_font_faces(
    document_fonts: &FontCollection,
    faces: &FontFaceRegistry,
    loader: &dyn FontFaceLoader,
) -> FontFaceApplyReport {
    let mut report = FontFaceApplyReport::default();
    let mut unusable = HashSet::new();
    let mut failed_bytes = 0u64;
    let mut layer_full = false;
    let mut ordered: Vec<_> = faces.iter().collect();
    ordered.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    for (family, rule) in ordered {
        let descriptor = descriptor(rule);
        for source in &rule.src {
            match source {
                FontFaceSource::Local(name) => {
                    let sources = vec![FontSource::Local(name.to_string())];
                    if document_fonts
                        .register_sources(descriptor.clone(), sources)
                        .is_ok()
                    {
                        report.aliased.push((family.to_string(), name.to_string()));
                        break;
                    }
                }
                FontFaceSource::Url { url, .. } => {
                    // An empty or fragment-only URL names no font: resolved
                    // against the document base it would fetch the document.
                    let trimmed = url.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    if layer_full
                        || failed_bytes >= MAX_FAILED_SOURCE_BYTES
                        || unusable.contains(url.as_str())
                    {
                        continue;
                    }
                    let Some(source) = loader.load_shared(url.as_str()) else {
                        unusable.insert(url.as_str());
                        continue;
                    };
                    let bytes = source.bytes();
                    let loaded = bytes.len() as u64;
                    if loaded > FONT_SIZE_CAP {
                        unusable.insert(url.as_str());
                        failed_bytes = failed_bytes.saturating_add(loaded);
                        continue;
                    }
                    // A WOFF/WOFF2 decode writes up to the declared sfnt size,
                    // whether or not it succeeds; a plain sfnt is not copied.
                    let spent = loaded.saturating_add(web_font_decode_bound(bytes));
                    let Some(decoded) = source.decode() else {
                        unusable.insert(url.as_str());
                        failed_bytes = failed_bytes.saturating_add(spent);
                        continue;
                    };
                    match document_fonts.register_shared_face(decoded, 0, descriptor.clone()) {
                        Ok(_) => {
                            report.applied.push(family.to_string());
                            break;
                        }
                        Err(error) => {
                            failed_bytes = failed_bytes.saturating_add(spent);
                            match rejection(&error) {
                                Rejection::Bytes => {
                                    unusable.insert(url.as_str());
                                }
                                Rejection::Descriptor => break,
                                Rejection::Layer => layer_full = true,
                            }
                        }
                    }
                }
                // A source kind added later never resolves here.
                _ => continue,
            }
        }
    }
    report.applied.sort();
    report.applied.dedup();
    report.aliased.sort();
    report.aliased.dedup();
    let mut skipped: Vec<String> = faces
        .iter()
        .map(|(family, _)| family.to_string())
        .filter(|family| {
            !report.applied.contains(family)
                && !report.aliased.iter().any(|(face, _)| face == family)
        })
        .collect();
    skipped.sort();
    skipped.dedup();
    report.skipped = skipped;
    report
}

#[cfg(test)]
mod tests;
