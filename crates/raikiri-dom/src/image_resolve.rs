//! Pre-layout `<img>` intrinsic-size resolution.
//!
//! Runs once before taffy layout, writes results onto [`crate::node::Node`], so the taffy
//! leaf-measure closures (`crate::layout::dispatch`) stay synchronous flat reads
//! with no new integration logic into taffy's own trait surface. Each pass
//! reconciles the current result, including clearing stale sizes for removed
//! or invalid `src` values. A changed intrinsic size marks layout caches dirty
//! even when the caller reuses the same cascade generation.
//!
//! Two kinds of node are *not* visited, and so keep whatever value they
//! already held: nodes outside the rendered flat tree (a detached
//! `<template>` contents fragment and other inert subtrees), which are
//! skipped before the reset; and — once a resolve fails — every node after
//! the failing one, since a resolver `Err` is terminal and returns
//! immediately.

use raikiri_traits::{ReplacedResolver, ResolverError, ResolverRequest};
use url::Url;

use raikiri_style::MediaContext;

use crate::document::{DEFAULT_CANVAS_SIZE, Document};
use crate::image_geometry::DEFAULT_OBJECT_SIZE;
use crate::image_source::image_source;
use crate::node::NodeData;

/// [`resolve_images_in`] without a base URL, in the default print context.
#[cfg(test)]
pub(crate) fn resolve_images(
    document: &mut Document,
    resolver: &dyn ReplacedResolver,
) -> Result<(), ResolverError> {
    resolve_images_with_base(document, resolver, None)
}

/// [`resolve_images_in`] in the default print context.
#[cfg(test)]
pub(crate) fn resolve_images_with_base(
    document: &mut Document,
    resolver: &dyn ReplacedResolver,
    base_url: Option<&Url>,
) -> Result<(), ResolverError> {
    resolve_images_in(document, resolver, base_url, &MediaContext::default())
}

/// Walks every element in `document`'s arena, resolves the intrinsic size of
/// each `<img>` via `resolver`, and stores the result on each node (see
/// [`crate::node::Node::image_intrinsic_size`]).
///
/// The image's source is chosen from its `srcset`, a `<source>` of its
/// `<picture>`, or its `src` (see [`image_source`]), with `media_context` as
/// the environment for `media` and `sizes`. The natural size the resolver
/// gives is divided by the density the chosen candidate was written for.
///
/// Only nodes that are part of the rendered flat tree are visited —
/// [`crate::node::Node::is_in_document`] gates the walk, so an `<img>`
/// inside a detached `<template>` contents fragment (or any other inert
/// subtree) never reaches `resolver.resolve()`, and therefore never triggers
/// the fetch behind it, for an element that is never laid out or painted.
/// Membership is decided
/// by that flag rather than by a tag-name test, per this crate's module
/// doc "Flat tree membership". The caller owns flag freshness
/// ([`Document::mark_in_document_flags`]);
/// [`crate::layout::layout_single_page_with_resolver`] refreshes them
/// immediately before calling here.
///
/// A relative source resolves against `base_url`, which also becomes the
/// document's base URL, so paint resolves the relative `url()` values of
/// computed styles the same way. An `<img>` whose source does not resolve is
/// left with `image_intrinsic_size = None`.
///
/// # Errors
/// [`ResolverError`] — propagated verbatim from the first
/// `resolver.resolve()` that fails, which also ends the walk. A resolver
/// `Err` is terminal by contract (see
/// [`raikiri_traits::ReplacedResolver`]): graceful degradation is the
/// Consumer's to express, as `Ok(ResolvedIntrinsic::new(intrinsic,
/// ResolveDisposition::Fallback { .. }))`. This pass therefore treats
/// a `Fallback` disposition exactly like `Ok` — it still uses the returned
/// `intrinsic` — and never substitutes a fallback of its own by swallowing
/// an `Err`.
pub(crate) fn resolve_images_in(
    document: &mut Document,
    resolver: &dyn ReplacedResolver,
    base_url: Option<&Url>,
    media_context: &MediaContext,
) -> Result<(), ResolverError> {
    if let Some(base_url) = base_url {
        document.set_base_url(Some(base_url.clone()));
    }
    let sources: Vec<_> = document
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.is_in_document() && node.tag_name() == Some("img"))
        .map(|(id, _)| {
            let source = image_source(document, id, media_context)
                .map(|source| (source.url.to_owned(), source.density));
            (id, source)
        })
        .collect();
    let mut intrinsic_size_changed = false;
    document.resolved_image_urls.clear();
    let result = (|| {
        for (id, source) in sources {
            let key = image_source_key(&document.nodes[id]);
            let selected = document.selected_image_urls.get(&id).cloned();
            let NodeData::Element(element) = &mut document.nodes[id].data else {
                continue;
            };
            let previous_size = element.image_intrinsic_size;
            let next_size = if let Some((src, density)) = source {
                let url = selected
                    .filter(|(selected_for, _)| {
                        *selected_for == src && element.attribute("src") == Some(src.as_str())
                    })
                    .map(|(_, url)| url)
                    .or_else(|| Url::parse(&src).ok())
                    .or_else(|| base_url.and_then(|base| base.join(&src).ok()));
                if let Some(url) = url {
                    document
                        .resolved_image_urls
                        .insert(id, (key, url.clone(), density));
                    match resolver.resolve(ResolverRequest::new(&url)) {
                        Ok(resolved) => Some(divide_by_density(resolved.intrinsic, density)),
                        Err(error) => {
                            if previous_size.is_some() {
                                element.image_intrinsic_size = None;
                                intrinsic_size_changed = true;
                            }
                            return Err(error);
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if previous_size != next_size {
                element.image_intrinsic_size = next_size;
                intrinsic_size_changed = true;
            }
        }
        Ok(())
    })();
    if intrinsic_size_changed {
        document.invalidate_layout_cache();
    }
    result
}

/// The natural size of an image written for `density` image pixels per CSS
/// px. The ratio stays the image's own.
fn divide_by_density(
    intrinsic: raikiri_traits::IntrinsicBox,
    density: f32,
) -> raikiri_traits::IntrinsicBox {
    let mut natural = intrinsic;
    natural.width /= density;
    natural.height /= density;
    natural
}

/// What an image's resolved URL was chosen from: its `src` and `srcset`. A
/// change to either leaves the URL stale until images are resolved again.
pub(crate) fn image_source_key(node: &crate::node::Node) -> String {
    let src = node.attribute("src");
    let srcset = node.attribute("srcset");
    match (src, srcset) {
        (src, None) => src.unwrap_or_default().to_owned(),
        (src, Some(srcset)) => format!("{}\u{0}{srcset}", src.unwrap_or_default()),
    }
}

/// Populate CSS-defaulted layout sizes for outermost inline SVG roots.
///
/// This reads only the root's namespace-qualified DOM metadata; SVG parsing and
/// rasterization remain in `raikiri-svg` at paint time. Missing or unsupported
/// natural dimensions use the CSS default object size so a parse failure can
/// still reach paint and be reported there.
pub(crate) fn resolve_inline_svg_intrinsic_sizes(document: &mut Document) {
    let mut changed = false;
    for node in &mut document.nodes {
        let is_inline_svg_root = node.is_inline_svg_root();
        // A text control's natural size comes from a pass after this one.
        let is_text_control = node.is_html_text_control();
        let NodeData::Element(element) = &mut node.data else {
            continue;
        };
        let next_size = if is_inline_svg_root {
            let attr = |name: &str| element.attribute(name);
            let width = attr("width").and_then(parse_absolute_svg_length);
            let height = attr("height").and_then(parse_absolute_svg_length);
            let ratio = match (width, height) {
                (Some(width), Some(height)) => positive_svg_ratio(width, height),
                _ => attr("viewBox").and_then(parse_svg_view_box_ratio),
            };
            let (default_width, default_height) = default_svg_object_size(width, height, ratio);
            let mut intrinsic = raikiri_traits::IntrinsicBox::new(default_width, default_height);
            intrinsic.aspect_ratio = ratio;
            Some(intrinsic)
        } else if element.tag_name.as_str() == "img"
            || sets_natural_size_itself(&element.tag_name)
            || is_text_control
        {
            // The resolver sizes an image, and a later pass the others.
            element.image_intrinsic_size
        } else {
            None
        };
        if element.image_intrinsic_size != next_size {
            element.image_intrinsic_size = next_size;
            changed = true;
        }
    }
    if changed {
        document.invalidate_layout_cache();
    }
}

/// Parses an SVG root `width`/`height` as a `<number>` or an absolute
/// `<length>` in CSS px, rejecting anything the CSS tokenizer does not read
/// as exactly one such token (so `10 px` and `10.px` are not lengths).
fn parse_absolute_svg_length(value: &str) -> Option<f32> {
    let mut input = cssparser::ParserInput::new(value);
    let mut parser = cssparser::Parser::new(&mut input);
    let (number, factor) = match parser.next().ok()? {
        cssparser::Token::Number { value, .. } => (*value, 1.0_f64),
        cssparser::Token::Dimension { value, unit, .. } => (*value, svg_length_unit_px(unit)?),
        _ => return None,
    };
    parser.expect_exhausted().ok()?;
    let value = f64::from(number) * factor;
    (value.is_finite() && value > 0.0 && value <= f32::MAX as f64).then_some(value as f32)
}

/// The size of one absolute length `unit` in CSS px.
fn svg_length_unit_px(unit: &str) -> Option<f64> {
    [
        ("px", 1.0_f64),
        ("in", 96.0),
        ("cm", 96.0 / 2.54),
        ("mm", 96.0 / 25.4),
        ("q", 96.0 / 101.6),
        ("pt", 96.0 / 72.0),
        ("pc", 16.0),
    ]
    .into_iter()
    .find_map(|(name, factor)| unit.eq_ignore_ascii_case(name).then_some(factor))
}

fn parse_svg_view_box_ratio(value: &str) -> Option<f32> {
    let mut values = value
        .split(|character: char| character.is_ascii_whitespace() || character == ',')
        .filter(|part| !part.is_empty())
        .map(str::parse::<f32>);
    let _x = values.next()?.ok()?;
    let _y = values.next()?.ok()?;
    let width = values.next()?.ok()?;
    let height = values.next()?.ok()?;
    if values.next().is_some() {
        return None;
    }
    positive_svg_ratio(width, height)
}

fn positive_svg_ratio(width: f32, height: f32) -> Option<f32> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ratio = width / height;
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

fn default_svg_object_size(
    width: Option<f32>,
    height: Option<f32>,
    ratio: Option<f32>,
) -> (f32, f32) {
    const DEFAULT_WIDTH: f32 = DEFAULT_OBJECT_SIZE.0;
    const DEFAULT_HEIGHT: f32 = DEFAULT_OBJECT_SIZE.1;
    match (width, height, ratio) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some(ratio)) => (width, width / ratio),
        (None, Some(height), Some(ratio)) => (height * ratio, height),
        (None, None, Some(ratio)) => {
            let width = DEFAULT_WIDTH.min(DEFAULT_HEIGHT * ratio);
            (width, width / ratio)
        }
        (Some(width), None, _) => (width, DEFAULT_HEIGHT),
        (None, Some(height), _) => (DEFAULT_WIDTH, height),
        _ => (DEFAULT_WIDTH, DEFAULT_HEIGHT),
    }
}

/// Populate intrinsic sizes for HTML `<canvas>` elements (HTML Standard §4.12.5).
///
/// Reads the width/height content attributes with their 300×150 defaults
/// (see [`Document::canvas_size`]) and stores the result as the element's
/// `image_intrinsic_size`, the same slot `<img>` resolution uses. Layout's
/// leaf measurement then sizes an `auto` canvas to its bitmap dimensions,
/// and the aspect ratio preserves the bitmap shape under `object-fit`.
/// Unlike `<img>`, no network fetch is involved: the bitmap itself lives in
/// [`crate::node::CanvasBitmap`] and is painted directly.
pub(crate) fn resolve_canvas_intrinsic_sizes(document: &mut Document) {
    let mut changed = false;
    for node in &mut document.nodes {
        if !node.is_in_document() {
            continue;
        }
        let NodeData::Element(element) = &mut node.data else {
            continue;
        };
        if !element.tag_name.eq_ignore_ascii_case("canvas") {
            continue;
        }
        let is_html = element
            .namespace
            .as_deref()
            .is_none_or(|ns| ns == "http://www.w3.org/1999/xhtml");
        if !is_html {
            continue;
        }
        // The parser is an associated function, so calling it does not
        // borrow the document while its nodes are iterated mutably.
        let parse_dim = |name: &str, default: u32| -> f32 {
            element
                .attribute(name)
                .and_then(Document::parse_canvas_dimension)
                .unwrap_or(default) as f32
        };
        let width = parse_dim("width", DEFAULT_CANVAS_SIZE.0);
        let height = parse_dim("height", DEFAULT_CANVAS_SIZE.1);
        let ratio = if width > 0.0 && height > 0.0 {
            let ratio = width / height;
            (ratio.is_finite() && ratio > 0.0).then_some(ratio)
        } else {
            None
        };
        let mut intrinsic = raikiri_traits::IntrinsicBox::new(width, height);
        intrinsic.aspect_ratio = ratio;
        if element.image_intrinsic_size != Some(intrinsic) {
            element.image_intrinsic_size = Some(intrinsic);
            changed = true;
        }
    }
    if changed {
        document.invalidate_layout_cache();
    }
}

/// Whether a pass of this module that runs after the inline SVG one gives the
/// elements named `tag` their natural size, which that pass must leave alone.
fn sets_natural_size_itself(tag: &str) -> bool {
    matches!(tag, "canvas" | "iframe" | "video" | "embed")
}

/// Populate the natural size of embedded content that has no natural
/// dimensions of its own: an `<iframe>`, a `<video>` and an `<embed>` are
/// replaced elements that take the 300x150 default object size (CSS 2.1
/// §10.3.2, CSS Images 3 §4.3). None of them has a natural ratio, so a stated
/// height does not give them a width.
///
/// An `<img>` with no source and no alternative text is a replaced element
/// with no content: a 0x0 natural size. It is a box of zero width wherever it
/// goes, where a block-level image without a size would otherwise fill its
/// parent. With alternative text it shows that text instead, and an image that
/// names a source, even an empty one, is left to the resolver.
pub(crate) fn resolve_default_object_sizes(document: &mut Document) {
    let mut sizes = Vec::new();
    for (id, node) in document.nodes.iter().enumerate() {
        if !node.is_in_document() {
            continue;
        }
        let NodeData::Element(element) = &node.data else {
            continue;
        };
        let tag = element.tag_name.as_str();
        let next = match tag {
            "iframe" | "video" | "embed" => {
                let (width, height) = DEFAULT_OBJECT_SIZE;
                Some(raikiri_traits::IntrinsicBox::new(width, height))
            }
            // Without a source the resolver has nothing to size, so this pass
            // decides, unless a size was stated from outside: nothing to show
            // is no size, and text to show is left to flow.
            "img"
                if !names_a_source(document, node, element)
                    && element
                        .image_intrinsic_size
                        .is_none_or(|size| size == raikiri_traits::IntrinsicBox::new(0.0, 0.0)) =>
            {
                (!has_alt_text(element)).then(|| raikiri_traits::IntrinsicBox::new(0.0, 0.0))
            }
            _ => continue,
        };
        let is_html = element
            .namespace
            .as_deref()
            .is_none_or(|ns| ns == "http://www.w3.org/1999/xhtml");
        if is_html && element.image_intrinsic_size != next {
            sizes.push((id, next));
        }
    }
    if sizes.is_empty() {
        return;
    }
    for (id, size) in sizes {
        if let NodeData::Element(element) = &mut document.nodes[id].data {
            element.image_intrinsic_size = size;
        }
    }
    document.invalidate_layout_cache();
}

/// Whether an `<img>` names a source to load: a `src`, even an empty one, a
/// `srcset` with something in it, or a `<picture>` to take one from, which this
/// pass does not read.
fn names_a_source(
    document: &Document,
    node: &crate::node::Node,
    element: &crate::node::ElementData,
) -> bool {
    element.attribute("src").is_some()
        || element
            .attribute("srcset")
            .is_some_and(|set| !set.trim().is_empty())
        || node
            .parent
            .and_then(|parent| document.nodes[parent].tag_name())
            .is_some_and(|tag| tag == "picture")
}

/// Whether an `<img>` has alternative text, which it shows in place of an image.
fn has_alt_text(element: &crate::node::ElementData) -> bool {
    element
        .attribute("alt")
        .is_some_and(|alt| !alt.trim().is_empty())
}

#[cfg(test)]
mod tests;
