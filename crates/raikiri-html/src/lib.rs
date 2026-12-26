//! raikiri-html — HTML document entry points.
//!
//! - Parser layer: html5ever wrapper ([`RaikiriTreeSink`]) with the [`parse()`] /
//!   [`parse_with_sink`] entry points that produce a pre-cascade
//!   [`UncascadedDocument`].
//! - XHTML: [`parse_xhtml`] builds the same document by streaming the input
//!   through an XML parser, preserving self-closing elements and namespaces.
//! - Document layer: [`parse_html`] / [`parse_html_with_limits`] /
//!   [`parse_html_with_resources`] assemble a cascaded [`HtmlDocument`], and
//!   [`parse_xhtml_with_resources`] does the same for XHTML;
//!   [`build_cascaded`] and friends expose the cascade orchestration.
//! - Layout layer: [`layout`] returns an owned [`DocumentLayout`] with
//!   borrowed [`Page`] and [`Fragment`] views for drawing consumers.
//! - Inline layout: paragraphs are laid out by the shodo inline engine with
//!   the installed fonts, or with a font set built by
//!   [`FontCollectionBuilder`] and passed with [`RenderResources::fonts`].

#![forbid(unsafe_code)]

mod attribute_limit;
mod cascade;
mod css_urls;
mod document;
mod document_layout;
mod document_parse;
mod element_hooks;
mod fetch;
mod font_collection;
mod import;
mod input;
mod open_elements;
pub use import::expand_live_stylesheet_imports;
mod parse;
mod render;
mod resources;
mod sink;
mod svg_fonts;
mod svg_rendering;
mod types;
pub mod ua;
mod xhtml;

// cov:ignore: public re-export declarations have no executable body
pub use cascade::{
    build_cascaded, build_cascaded_for_page, build_cascaded_with_consumer_properties,
    build_cascaded_with_media_context, build_cascaded_with_media_context_for_page,
    build_cascaded_with_media_context_for_page_and_consumer_properties,
    build_cascaded_with_options, build_rule_tree, build_rule_tree_with_consumer_properties,
    build_rule_tree_with_limits,
};
pub use document::HtmlDocument;
// cov:ignore: these type/function re-exports have no executable code; API integration tests and rustdoc verify them.
#[cfg(feature = "streaming-diagnostics")]
pub use document_layout::StreamingDiagnostics;
pub use document_layout::{
    Anchor, AnchorIndex, ClipKind, ColumnRule, DecorationKind, DecorationLine, DecorationStyle,
    DeferredGlyph, DeferredSlot, DeferredValue, DocumentLayout, DomView, FontBlob, FontId, FontRef,
    FontVariation, Fragment, FragmentKind, GeneratedBox, GeneratedImageId, GeneratedKind, Glyph,
    ImageContent, InlineSvg, LayoutOptions, LayoutStatus, LineBox, Link, MarginBox,
    MarginBoxBackgroundImage, MarginBoxBorder, MarginBoxRunning, MarginBoxText, OverflowClip, Page,
    PageGeometry, PageMode, PaintEvent, PlacedImage, PlacedRunningElement, PositionedGlyphRun,
    RasterImage, RepeatKind, RootBox, RunSource, RunningElementLayout, Synthesis, Tag, TextLineId,
    TextShadow, layout,
};
// cov:ignore: these public streaming re-exports have no executable body.
pub use document_layout::{
    PageCountRunningElement, PageSink, StreamPage, StreamStatus, StreamSummary, StreamingLayout,
    TableTextCell, TableTextRows,
};
pub use document_parse::{parse_html, parse_html_with_limits};
pub use font_collection::{
    BundledFont, FontCollectionBuildError, FontCollectionBuilder, MAX_BUNDLED_FONT_BYTES,
    RenderFonts,
};
// cov:ignore: public re-exports have no executable body; API tests and rustdoc resolve them.
pub use parse::{
    effective_document_base_url, parse, parse_fragment, parse_fragment_with_limits, parse_with_sink,
};
#[doc(hidden)]
// Lets a caller that runs its own pagination lay later pages of another
// content width out again the way `layout` does.
pub use render::continuation::{Continuation, ContinuationInputs, continue_at_page_widths};
pub use resources::RenderSvgImages;
pub use resources::parse_xhtml_with_resources;
#[cfg(feature = "cache-accounting-diagnostics")]
pub use resources::{CacheAccountingCase, CacheAccountingProbe, CacheAccountingResult};
pub use resources::{
    DEFAULT_MAX_AGGREGATE_RESOURCE_BYTES, DEFAULT_MAX_RESOURCE_BYTES, RenderResources,
    ResourceLimits, parse_html_with_resources,
};
pub use sink::RaikiriTreeSink;
pub use svg_fonts::PageSvgFonts;
pub use svg_rendering::SvgRendering;
pub use types::{ParseOptions, StylesheetPart, StylesheetSource, UncascadedDocument};
pub use ua::MINIMAL_UA_CSS;
pub use xhtml::parse_xhtml;

// Types that appear in the signatures above, re-exported so a consumer that
// depends only on this crate (plus `raikiri-dom` / `raikiri-traits`) can name
// them without depending on the style or text-layout implementation crates.
pub use raikiri_style::{
    CascadeResult, ComputedValues, ConsumerPropertyGrammar, ConsumerPropertyRegistration,
    Declaration, MediaContext, MediaType, Origin, PageBleed, PageCascadeResult, PageContextQuery,
    PageMarginBoxCascadeResult, PageMarginBoxSlot, PageMarks, PageOrientation, PageRotation,
    PageSize, PageSizeKeyword,
};
// `PageCascadeResult` (see `Page::page_style`) reports declarations keyed and
// valued by these.
pub use raikiri_style::property::{PropertyKey, PropertyValue};
// Resource loading fetches images only for the top this many background
// layers of a box, so a painter drawing backgrounds itself draws no more.
pub use raikiri_style::MAX_PAINTED_BACKGROUND_LAYERS;
// `Page::running_element` selects with the `element()` keyword.
pub use raikiri_style::property::StringFetchMode;

/// The computed-value types read from [`ComputedValues`] (for example through
/// `Page::computed`), named in the computed layer so a painter can annotate
/// every field it reads without depending on the style crate.
pub mod computed {
    pub use raikiri_style::computed_api::*;
}
pub use shodo::font::FontCollection;

/// Used image geometry that Raikiri's own painter applies, for painters that
/// draw background images themselves.
pub mod image_geometry {
    // cov:ignore: re-exports have no executable code or lcov record.
    pub use raikiri_dom::image_geometry::{
        BackgroundTiles, BorderImageGeometry, BorderImagePart, DeviceGrid,
        background_image_dimensions, background_tiles, border_image_geometry,
        border_image_geometry_on_device_pixels, rounded_background_tile_size,
    };
}

pub use raikiri_traits::PaintClip; // cov:ignore: type-only re-export has no executable code or lcov record.
pub use raikiri_traits::{
    ConsumerPropertyEvent, ConsumerPropertyObserver, LayoutConfig, LayoutConfigBuilder, NodeId,
    NodeKind, PageDefaults, PaintInsets, PaintRect, PaintTransform, RenderError, RenderWarning,
    WarningKind,
};

#[cfg(test)]
mod document_tests;

#[cfg(test)]
#[allow(clippy::needless_lifetimes, clippy::collapsible_if)]
mod tests;

pub use parse::refresh_stylesheets;

mod running_cache_diagnostics;
#[cfg(feature = "running-cache-diagnostics")]
#[doc(hidden)]
// cov:ignore: public re-exports have no executable coverage mapping.
pub use running_cache_diagnostics::{
    RunningCacheWork, begin_running_cache_diagnostics, finish_running_cache_diagnostics,
};

#[cfg(feature = "rendering-diagnostics")]
pub mod rendering_diagnostics;
