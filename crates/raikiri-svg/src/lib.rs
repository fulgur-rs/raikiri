//! Static SVG parsing, bounded rasterization and vector scenes.
//!
//! `SvgDocument::rasterize` draws pixels; `SvgDocument::scene` builds the
//! same picture as resolution independent paint commands
//! ([`raikiri_traits::vector`]). Backend types stay private to this crate. SVG
//! references that could read local files, issue requests, or recursively load
//! data URLs are rejected.
//!
//! The crate bundles no fonts and decodes no pictures. Text and `<image>`
//! elements are drawn only by `SvgDocument::scene_with_resources`, in the
//! faces of the [`SvgFontSource`] and with the pictures of the
//! [`SvgImageSource`] it is given; the raster path leaves text out and does
//! not accept a document with pictures. A document may carry `<image>`
//! references only when it is parsed with `SvgDocument::parse_with_images`.

#![forbid(unsafe_code)]

use raikiri_traits::DecodedImage;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

mod clip_outline;
mod clip_shape;
mod css;
mod drawing;
mod filter_source;
mod filters;
mod fonts;
mod image_hrefs;
mod images;
mod reference_graph;
mod scene;
mod transform_box;

pub use clip_outline::{ClipPathOutline, clip_path_outline};
pub use fonts::{SvgFontFamily, SvgFontRequest, SvgFontSource, SvgFontStyle};
pub use images::{SvgImageAccess, SvgImageSource};
pub use scene::{SvgSceneError, SvgSceneFeature, SvgSceneLimit};

const DEFAULT_MAX_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_INITIAL_PARSE_XML_BYTES: u64 = 32 * 1024 * 1024;
const MAX_INITIAL_PARSE_XML_NODES: u32 = 1_000_000;
const MAX_INITIAL_PARSE_XML_DEPTH: usize = 128;
const MAX_INITIAL_PARSE_EXPANDED_NODES: usize = 1_000_000;
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// Natural dimensions and ratio declared by an SVG source.
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(hidden)]
pub struct SvgIntrinsicSize {
    /// Absolute natural width in CSS pixels, when present.
    pub width: Option<f32>,
    /// Absolute natural height in CSS pixels, when present.
    pub height: Option<f32>,
    /// Intrinsic width-to-height ratio, when present.
    pub aspect_ratio: Option<f32>,
}

/// The concrete CSS viewport used to prepare or rasterize an SVG.
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(hidden)]
pub struct SvgViewport {
    /// CSS pixel width.
    pub width: f32,
    /// CSS pixel height.
    pub height: f32,
}

/// Host styles passed into an SVG image or inline SVG root.
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(hidden)]
pub struct SvgRootStyle {
    /// The inherited CSS `color`, in straight RGBA8.
    pub inherited_color: [u8; 4],
    /// Host computed opacity. It is assigned to the SVG root while inherited
    /// opacity declarations are resolved. If root opacity is neutralized, the
    /// caller must composite this opacity around the raster and its box
    /// decorations together. The raster backend removes root opacity after its
    /// 8-bit pass, so small rounding differences are possible. Otherwise this
    /// opacity is applied once to the completed raster.
    pub opacity: f32,
    /// Remove the SVG root group's opacity from the raster when the caller
    /// composites the computed opacity around the SVG and its box decorations.
    /// Source-only preparation retains this opacity for inheritance; see
    /// [`SvgDocument::styled_source`].
    pub neutralize_root_opacity: bool,
    /// The host controls the SVG root's `background-color`, including when it
    /// computes to transparent, so omit the source background from the raster.
    pub host_controls_root_background: bool,
    /// The host applies the SVG root's `filter` around the raster, so the
    /// root's own filter, from any of its declarations, is left out of it.
    pub host_controls_root_filter: bool,
    /// Whether the host computed visibility permits painting the root. A root
    /// that is not visible still lets a descendant that sets
    /// `visibility: visible` itself paint when rasterized.
    pub visible: bool,
}

impl Default for SvgRootStyle {
    fn default() -> Self {
        Self {
            inherited_color: [0, 0, 0, 255],
            opacity: 1.0,
            neutralize_root_opacity: false,
            host_controls_root_background: false,
            host_controls_root_filter: false,
            visible: true,
        }
    }
}

/// Resolved font properties inherited by a standalone SVG root.
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct SvgRootFont<'a> {
    /// Finite non-negative font size in CSS pixels.
    pub size: f32,
    /// CSS family candidate list, preserving all fallback names.
    pub family: &'a str,
    /// Finite absolute weight in the inclusive range 1 to 1000.
    pub weight: f32,
    /// CSS `font-style` keyword: `normal`, `italic` or `oblique`.
    pub style: &'a str,
}

/// Resolved declarations for one element of the original SVG source.
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct SvgElementStyle<'a> {
    /// Zero-based element preorder index, counting the root as index zero.
    /// The root is styled separately, so it may be included here only with
    /// painting declarations (`fill`, `stroke`, `fill-opacity`,
    /// `stroke-opacity`, `stroke-width`, `fill-rule`, `clip-rule`,
    /// `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`,
    /// `stroke-dasharray` and `stroke-dashoffset`), which its root style does
    /// not carry; its descendants inherit them from it.
    pub element_index: usize,
    /// Resolved CSS declarations for color, display, opacity, visibility,
    /// font size, family, weight or style, and for the painting properties
    /// named above. Preserve literal `inherit` when a declaration must inherit
    /// through an instantiated `use` subtree.
    pub declarations: &'a str,
}

/// Host-resolved root and descendant styles of an inline SVG.
///
/// Resolve presentation attributes and author CSS before building this value;
/// see [`SvgDocument::styled_source_with_resolved_styles`] for how each part
/// is applied.
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct SvgResolvedStyles<'a> {
    /// The root's resolved `color`, in straight RGBA8.
    pub root_color: [u8; 4],
    /// The root's resolved font.
    pub font: SvgRootFont<'a>,
    /// Resolved declarations of the descendants.
    pub elements: &'a [SvgElementStyle<'a>],
}

#[derive(Clone, Copy, Default)]
struct SourceRootStyle<'a> {
    color: Option<[u8; 4]>,
    font: Option<(f32, &'a str)>,
    font_face: Option<(f32, &'a str)>,
    visible: Option<bool>,
    elements: &'a [SvgElementStyle<'a>],
}

/// What one rasterization is asked for.
struct RasterRequest<'a> {
    viewport: SvgViewport,
    root_style: SvgRootStyle,
    source_style: Option<SourceRootStyle<'a>>,
    /// The faces text is set in, `None` to leave text out.
    fonts: Option<&'a dyn SvgFontSource>,
    /// Device pixels per CSS pixel of `viewport`.
    device_scale: f32,
    max_output_bytes: Option<u64>,
    css_pixel_scale: bool,
    /// The work this picture draws from together with others, if any.
    shared_work: Option<&'a SvgWorkBudget>,
}

/// The sources a vector scene draws on beyond the document: the fonts of its
/// text and the pictures of its `<image>` elements.
///
/// Without a source the matching content is left out, as a broken picture or
/// a font nobody has leaves it out of HTML.
#[derive(Clone, Copy, Default)]
#[doc(hidden)]
pub struct SvgResources<'a> {
    fonts: Option<&'a dyn SvgFontSource>,
    images: Option<&'a dyn SvgImageSource>,
}

impl<'a> SvgResources<'a> {
    /// No sources: no text and no pictures.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets text in the faces of `fonts`.
    pub fn with_fonts(mut self, fonts: &'a dyn SvgFontSource) -> Self {
        self.fonts = Some(fonts);
        self
    }

    /// Draws `<image>` elements with the pictures of `images`.
    pub fn with_images(mut self, images: &'a dyn SvgImageSource) -> Self {
        self.images = Some(images);
        self
    }
}

/// A budget the filters of a document can exceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgFilterBudget {
    /// Pixels one filter holds at once, in its layer and its results.
    Pixels,
    /// Pixel operations over all the filters of the picture.
    Work,
    /// Elements one `<filter>` holds, which the parser reads in a time that
    /// grows with their square.
    Elements,
    /// The largest number a filter primitive writes in the `x`, `y`, `width`
    /// or `height` of its subregion, whatever the unit. `usvg` multiplies it
    /// by the size of a region in `objectBoundingBox` units, and panics when
    /// the product overflows.
    SubregionNumber,
    /// How far from the origin the subregion of a filter primitive reaches
    /// on the canvas, in device pixels. `resvg` holds it in 32-bit integers
    /// and panics when it does not fit.
    SubregionReach,
}

/// A budget drawing a document on the raster path can exceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgDrawBudget {
    /// Pixel operations over all the shapes, layers and pattern tiles of the
    /// picture.
    Work,
    /// Bytes of the layers, clip and mask buffers and pattern tiles that are
    /// alive at once.
    HeldBytes,
    /// Pixel operations left in the `SvgWorkBudget` the picture shares
    /// with others.
    SharedWork,
}

impl SvgDrawBudget {
    fn name(self) -> &'static str {
        match self {
            Self::Work => "pixel operations",
            Self::HeldBytes => "bytes held at once",
            Self::SharedWork => "pixel operations of the shared budget",
        }
    }
}

/// Pixel operations that several pictures draw from together.
///
/// Each picture is held to budgets of its own, but nothing in one picture
/// bounds how many pictures a caller draws. A caller that draws the pictures
/// of one untrusted document, or draws the same picture again because it
/// could not keep it, shares one of these among them: each raster drawn
/// through `SvgDocument::rasterize_sharing_work` takes the work its checks
/// count for it before anything is drawn, and a picture that asks for more
/// than is left is refused and spends what is left, so the pictures after it
/// are refused before they are parsed into a tree.
#[derive(Debug)]
#[doc(hidden)]
pub struct SvgWorkBudget {
    left: std::sync::atomic::AtomicU64,
}

impl SvgWorkBudget {
    /// A budget of `work` pixel operations.
    pub const fn new(work: u64) -> Self {
        Self {
            left: std::sync::atomic::AtomicU64::new(work),
        }
    }

    /// The pixel operations not spent yet.
    pub fn left(&self) -> u64 {
        self.left.load(Ordering::Relaxed)
    }

    /// Takes `work` pixel operations from the budget, or, when fewer are
    /// left, takes what is left and fails.
    pub fn spend(&self, work: u64) -> Result<(), SvgError> {
        #[allow(deprecated, reason = "Atomic::try_update is unstable on Rust 1.89")]
        let before = self
            .left
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                Some(left.saturating_sub(work))
            })
            .unwrap_or_else(|left| left);
        if work > before {
            return Err(SvgError::DrawLimitExceeded {
                budget: SvgDrawBudget::SharedWork,
                requested: work,
                limit: before,
            });
        }
        Ok(())
    }
}

impl SvgFilterBudget {
    fn name(self) -> &'static str {
        match self {
            Self::Pixels => "pixels",
            Self::Work => "pixel operations",
            Self::Elements => "elements",
            Self::SubregionNumber => "as the number of a subregion",
            Self::SubregionReach => "pixels of subregion reach",
        }
    }
}

/// SVG parsing, viewport, or allocation failure.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum SvgError {
    /// The source is not a supported SVG document.
    InvalidDocument(String),
    /// The encoded SVG source exceeds the parser input cap.
    InputLimitExceeded {
        /// Number of input bytes.
        bytes: u64,
        /// Maximum permitted input bytes.
        limit: u64,
    },
    /// The SVG source contains too many XML nodes.
    XmlNodeLimitExceeded {
        /// First node count beyond the limit.
        nodes: u64,
        /// Maximum permitted XML nodes.
        limit: u64,
    },
    /// A parser allocation heuristic would reserve beyond the bounded marker count.
    XmlPreallocationLimitExceeded {
        /// Source byte used by the parser's capacity estimate.
        marker: char,
        /// Number of marker bytes found in the source.
        occurrences: u64,
        /// Maximum permitted marker count.
        limit: u64,
    },
    /// The SVG source nests XML elements beyond the parser depth cap.
    XmlDepthLimitExceeded {
        /// First depth beyond the limit.
        depth: usize,
        /// Maximum permitted depth.
        limit: usize,
    },
    /// The document contains a DTD other than the inert SVG 1.1 public declaration.
    UnsupportedDoctype,
    /// An SVG resource reference would access a resource outside this file.
    ExternalReference,
    /// The document has `<image>` references, which only a vector scene
    /// draws. The raster path would leave them out of the picture.
    UnsupportedImages,
    /// The filters of the document would ask for more memory or time than a
    /// picture may use.
    FilterLimitExceeded {
        /// What the filters ask too much of.
        budget: SvgFilterBudget,
        /// The amount the filters ask for.
        requested: u64,
        /// The most that is permitted.
        limit: u64,
    },
    /// Drawing the document would ask for more memory or time than a picture
    /// may use.
    DrawLimitExceeded {
        /// What drawing asks too much of.
        budget: SvgDrawBudget,
        /// The amount drawing asks for.
        requested: u64,
        /// The most that is permitted.
        limit: u64,
    },
    /// The requested viewport is zero, negative, non-finite, or out of range.
    InvalidViewport,
    /// The host opacity is not a finite CSS opacity value.
    InvalidOpacity,
    /// The checked raster size exceeds the configured output limit.
    OutputLimitExceeded {
        /// Requested output bytes.
        bytes: u64,
        /// Maximum permitted output bytes.
        limit: u64,
    },
    /// The bounded output buffer could not be allocated.
    AllocationFailed,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDocument(message) => write!(f, "invalid SVG document: {message}"),
            Self::InputLimitExceeded { bytes, limit } => {
                write!(
                    f,
                    "SVG input is {bytes} bytes, exceeding the {limit}-byte limit"
                )
            }
            Self::XmlNodeLimitExceeded { nodes, limit } => {
                write!(
                    f,
                    "SVG XML has {nodes} nodes, exceeding the {limit}-node limit"
                )
            }
            Self::XmlPreallocationLimitExceeded {
                marker,
                occurrences,
                limit,
            } => write!(
                f,
                "SVG XML contains {occurrences} '{marker}' markers, exceeding the {limit}-marker preallocation limit"
            ),
            Self::XmlDepthLimitExceeded { depth, limit } => {
                write!(f, "SVG XML depth {depth} exceeds the {limit}-element limit")
            }
            Self::UnsupportedDoctype => f.write_str("SVG documents with a DOCTYPE are unsupported"),
            Self::ExternalReference => {
                f.write_str("SVG resource references outside the document are disabled")
            }
            Self::UnsupportedImages => {
                f.write_str("SVG images are drawn by vector scenes only, not by the raster path")
            }
            Self::FilterLimitExceeded {
                budget,
                requested,
                limit,
            } => write!(
                f,
                "SVG filters ask for {requested} {}, exceeding the limit of {limit}",
                budget.name()
            ),
            Self::DrawLimitExceeded {
                budget,
                requested,
                limit,
            } => write!(
                f,
                "drawing the SVG asks for {requested} {}, exceeding the limit of {limit}",
                budget.name()
            ),
            Self::InvalidViewport => f.write_str("invalid SVG raster viewport"),
            Self::InvalidOpacity => f.write_str("invalid SVG host opacity"),
            Self::OutputLimitExceeded { bytes, limit } => {
                write!(
                    f,
                    "SVG output is {bytes} bytes, exceeding the {limit}-byte limit"
                )
            }
            Self::AllocationFailed => f.write_str("could not allocate SVG raster output"),
        }
    }
}

impl std::error::Error for SvgError {}

/// Parsed SVG source whose raster backend remains private to this crate.
#[derive(Debug)]
#[doc(hidden)]
pub struct SvgDocument {
    tree: Option<usvg::Tree>,
    tree_size: (f32, f32),
    source: String,
    intrinsic: SvgIntrinsicSize,
    has_view_box: bool,
    root_has_color: bool,
    /// Whether the document has `<image>` references beyond fragments.
    has_images: bool,
    /// The references the document was parsed to allow. The parser's image
    /// resolver holds every reference it is handed to the same rule, so a
    /// reference the parse-time check did not see is still never asked for.
    image_access: SvgImageAccess,
}

impl SvgDocument {
    /// Parses and validates a UTF-8 SVG document within fixed input-byte,
    /// XML-node, use-expansion, and element-depth limits.
    ///
    /// Every `<image>` reference that is not a fragment is rejected; see
    /// [`Self::parse_with_images`] to allow some.
    pub fn parse(data: &[u8]) -> Result<Self, SvgError> {
        Self::parse_with_images(data, SvgImageAccess::None)
    }

    /// Like [`Self::parse`], allowing the `<image>` references that `access`
    /// names. Any other reference is rejected with
    /// [`SvgError::ExternalReference`], so a host that allows nothing but
    /// `data:` URLs is never asked for a URL.
    ///
    /// The pictures are drawn by [`Self::scene_with_resources`] only. The raster path and
    /// the prepared source of [`Self::styled_source`] reject a document that
    /// has them, with [`SvgError::UnsupportedImages`] and
    /// [`SvgError::ExternalReference`].
    pub fn parse_with_images(data: &[u8], access: SvgImageAccess) -> Result<Self, SvgError> {
        if data.len() as u64 > MAX_INITIAL_PARSE_XML_BYTES {
            return Err(SvgError::InputLimitExceeded {
                bytes: data.len() as u64,
                limit: MAX_INITIAL_PARSE_XML_BYTES,
            });
        }
        let source = std::str::from_utf8(data)
            .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
        let normalized = without_svg11_public_doctype(source)?;
        preflight_initial_svg_xml(source)?;
        // Validate placement in the original XML, then keep DTD-free source
        // for every subsequent parser pass. No DTD resource is ever loaded.
        let xml = roxmltree::Document::parse_with_options(
            source,
            roxmltree::ParsingOptions {
                allow_dtd: matches!(normalized, std::borrow::Cow::Owned(_)),
                nodes_limit: MAX_INITIAL_PARSE_XML_NODES,
                ..Default::default()
            },
        )
        .map_err(|error| match error {
            roxmltree::Error::NodesLimitReached => SvgError::XmlNodeLimitExceeded {
                nodes: u64::from(MAX_INITIAL_PARSE_XML_NODES) + 1,
                limit: u64::from(MAX_INITIAL_PARSE_XML_NODES),
            },
            error => SvgError::InvalidDocument(error.to_string()),
        })?;
        let root = xml.root_element();
        if root.tag_name().name() != "svg"
            || root
                .tag_name()
                .namespace()
                .is_some_and(|ns| ns != SVG_NAMESPACE)
        {
            return Err(SvgError::InvalidDocument(
                "document root is not an SVG element".to_owned(),
            ));
        }
        let has_images = check_image_references(root, access)?;
        check_filters(root)?;

        let intrinsic = intrinsic_size(root);
        let has_view_box = root
            .attribute("viewBox")
            .and_then(parse_view_box_ratio)
            .is_some();
        let root_has_color = root.attribute("color").is_some();
        preflight_initial_svg_selectors(&xml)?;
        reference_graph::check_resource_references(&xml)?;
        let tree = parse_tree(&normalized)?;
        let tree_size = tree.size();
        if !tree_size.width().is_finite()
            || !tree_size.height().is_finite()
            || tree_size.width() <= 0.0
            || tree_size.height() <= 0.0
        {
            return Err(SvgError::InvalidDocument(
                "SVG has no positive renderable size".to_owned(),
            ));
        }

        Ok(Self {
            tree_size: (tree.size().width(), tree.size().height()),
            tree: Some(tree),
            source: normalized.into_owned(),
            intrinsic,
            has_view_box,
            root_has_color,
            has_images,
            image_access: access,
        })
    }

    /// Drops the initial backend tree for a source-only resource cache.
    ///
    /// Scene and raster misses parse the validated source again. A shared
    /// document is copied without its backend tree; existing callers retain
    /// their original document. Calling this on an already compact document
    /// preserves its allocation identity.
    #[doc(hidden)]
    pub fn into_source_only(mut self: std::sync::Arc<Self>) -> std::sync::Arc<Self> {
        if self.tree.is_none() {
            return self;
        }
        if let Some(document) = std::sync::Arc::get_mut(&mut self) {
            document.tree = None;
            return self;
        }
        std::sync::Arc::new(Self {
            tree: None,
            tree_size: self.tree_size,
            source: self.source.clone(),
            intrinsic: self.intrinsic,
            has_view_box: self.has_view_box,
            root_has_color: self.root_has_color,
            has_images: self.has_images,
            image_access: self.image_access,
        })
    }

    /// Retained source allocation and fixed document/Arc storage, excluding
    /// allocator overhead. Returns `None` when a backend tree is still kept:
    /// its allocations cannot be bounded by the source length.
    #[doc(hidden)]
    pub fn source_only_retained_bytes(&self) -> Option<u64> {
        self.tree.is_none().then(|| {
            self.source.capacity() as u64
                + std::mem::size_of::<Self>() as u64
                + (2 * std::mem::size_of::<usize>()) as u64
        })
    }

    /// Returns the source's natural dimensions and ratio without CSS defaults.
    pub fn intrinsic_size(&self) -> SvgIntrinsicSize {
        self.intrinsic
    }

    /// Prepares SVG source for the resolved CSS viewport and host style.
    ///
    /// No pixels are allocated. When `neutralize_root_opacity` is set, the
    /// source retains the host's root opacity so an SVG parser can resolve
    /// explicit `inherit` values. A vector consumer must remove only the
    /// resolved root group's opacity after parsing, then composite the host
    /// box and SVG together with that opacity.
    /// `root_style.visible` controls rasterization only; a vector consumer
    /// handles the host's visibility before drawing this source.
    /// External resource references, CSS imports and XML stylesheet processing
    /// instructions are rejected before source is exported. SVG navigation
    /// links and same-document fragment references remain available.
    /// Style rules with selectors in the subset this crate matches are frozen
    /// to the elements they match in the original source and emitted with
    /// equal specificity in their original cascade order. CSS at-rules, and
    /// style rules with any other selector, follow the frozen rules in source
    /// order without interpretation. Those style rules are wrapped in
    /// `@media all`, and retained CSS that a SimpleCSS-based renderer would
    /// not skip as one unit, such as a rule with a brace inside a string, is
    /// removed. Retained CSS therefore does not keep its original order or
    /// specificity relative to frozen rules. A stylesheet without frozen rules
    /// is kept as written. The vector consumer determines which retained CSS
    /// it supports.
    pub fn styled_source(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
    ) -> Result<String, SvgError> {
        self.styled_source_impl(viewport, root_style, SourceRootStyle::default())
    }

    /// Prepares source with the host cascade's effective SVG root color.
    ///
    /// Resolve root presentation attributes and author CSS before passing
    /// `root_color`. Selector matches are frozen before replacing root color
    /// declarations; descendant colors and explicit inheritance are preserved.
    /// Other preparation rules match [`Self::styled_source`].
    pub fn styled_source_with_root_color(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        root_color: [u8; 4],
    ) -> Result<String, SvgError> {
        self.styled_source_impl(
            viewport,
            root_style,
            SourceRootStyle {
                color: Some(root_color),
                ..SourceRootStyle::default()
            },
        )
    }

    /// Prepares source with resolved root color and font inheritance.
    ///
    /// `font_size` is a finite non-negative CSS pixel size; `font_family` is a
    /// CSS family list. Resolve presentation attributes and author CSS first.
    /// Original selector matches and descendant font declarations are preserved.
    pub fn styled_source_with_root_color_and_font(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        root_color: [u8; 4],
        font_size: f32,
        font_family: &str,
    ) -> Result<String, SvgError> {
        if !valid_root_font(font_size, font_family) {
            return Err(SvgError::InvalidDocument(
                "invalid SVG root font style".into(),
            ));
        }
        self.styled_source_impl(
            viewport,
            root_style,
            SourceRootStyle {
                color: Some(root_color),
                font: Some((font_size, font_family)),
                ..SourceRootStyle::default()
            },
        )
    }

    /// Prepares source with the host's resolved root color, font and visibility.
    ///
    /// Resolve presentation attributes and author CSS before calling this
    /// method. Original selector matches are frozen before root overrides.
    /// Descendant declarations, including explicit visibility and font
    /// overrides, are preserved. Unlike [`Self::styled_source`], this method
    /// applies `root_style.visible` to the source root, so a hidden root can
    /// still contain visible descendants.
    pub fn styled_source_with_resolved_root_style(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        root_color: [u8; 4],
        font: SvgRootFont<'_>,
    ) -> Result<String, SvgError> {
        self.styled_source_with_resolved_styles(viewport, root_style, root_color, font, &[])
    }

    /// Prepares source with host-cascaded root and descendant declarations.
    ///
    /// Element indices refer to the original source before selector freezing.
    /// Existing declarations for an overridden property are scoped away from
    /// that element; other declarations and original selector matches survive.
    /// Declaration parsing, generated source and selector work share the
    /// ordinary source preparation budget. External references are rejected.
    pub fn styled_source_with_resolved_styles(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        root_color: [u8; 4],
        font: SvgRootFont<'_>,
        elements: &[SvgElementStyle<'_>],
    ) -> Result<String, SvgError> {
        let source_style = resolved_source_style(
            root_style,
            SvgResolvedStyles {
                root_color,
                font,
                elements,
            },
        )?;
        self.styled_source_impl(viewport, root_style, source_style)
    }

    fn styled_source_impl(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        source_style: SourceRootStyle<'_>,
    ) -> Result<String, SvgError> {
        if !viewport.width.is_finite()
            || !viewport.height.is_finite()
            || viewport.width <= 0.0
            || viewport.height <= 0.0
        {
            return Err(SvgError::InvalidViewport);
        }
        if !root_style.opacity.is_finite() || !(0.0..=1.0).contains(&root_style.opacity) {
            return Err(SvgError::InvalidOpacity);
        }
        reject_exported_external_references(&self.source)?;
        let source = self.prepare_source(viewport, root_style, source_style, true)?;
        if !source_style.elements.is_empty() {
            reject_exported_external_references(&source)?;
        }
        // The consumer's SVG parser would expand a `tref` as this crate's
        // parser would, so the exported source leaves its reference out too.
        Ok(match without_tref_links(&source)? {
            Cow::Borrowed(_) => source,
            Cow::Owned(stripped) => stripped,
        })
    }

    fn prepare_source(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        source_style: SourceRootStyle<'_>,
        exact_viewport: bool,
    ) -> Result<String, SvgError> {
        let viewport_matches = viewport_matches_size(
            self.tree_size,
            viewport.width,
            viewport.height,
            self.has_view_box && !exact_viewport,
        );
        let modifies_source = exact_viewport
            || !viewport_matches
            || source_style.color.is_some()
            || source_style.font.is_some()
            || source_style.visible.is_some()
            || root_style.neutralize_root_opacity
            || root_style.host_controls_root_background
            || root_style.host_controls_root_filter
            || !self.root_has_color
            // A basic shape in `clip-path` is written over as a reference,
            // which the SVG's own selectors must not see.
            || self.source.contains("clip-path")
            // A transform is written as an attribute, which the SVG's own
            // style sheet would override.
            || source_style
                .elements
                .iter()
                .any(|element| element.declarations.contains("transform"));
        // Freeze matches before rewriting attributes inspected by selectors.
        let mut rewrite_budget = SelectorFreezeBudget::new();
        let (source, rewrite_stylesheets) = if modifies_source {
            freeze_svg_stylesheet_selectors(&self.source, &mut rewrite_budget)?
        } else {
            (self.source.clone(), false)
        };
        let source = if exact_viewport {
            normalize_svg_css_types(&source, &mut rewrite_budget)?.unwrap_or(source)
        } else {
            source
        };
        let source = if source_style.font.is_some() {
            normalize_svg_font_shorthands(&source, rewrite_stylesheets, &mut rewrite_budget)?
        } else {
            source
        };
        let mut transforms = transform_box::DeclaredTransforms::new();
        let source = if source_style.elements.is_empty() {
            source
        } else {
            with_element_style_overrides(
                &source,
                source_style.elements,
                rewrite_stylesheets,
                &mut rewrite_budget,
                &mut transforms,
            )?
        };
        let source = if viewport_matches {
            source
        } else {
            with_root_viewport_size(&source, viewport.width, viewport.height)?
        };
        // The boxes of the transformed elements are measured in the viewport
        // the source is drawn in.
        let source = transform_box::resolve(source, &transforms, viewport, &mut rewrite_budget)?;
        // A basic shape in `clip-path` is resolved against the element's box
        // where it is drawn, after its transform is written out.
        let source = clip_shape::resolve(source, viewport, &mut rewrite_budget)?;
        let source = if root_style.neutralize_root_opacity {
            normalize_svg_opacity_cascade(&source, rewrite_stylesheets, &mut rewrite_budget)?
        } else {
            source
        };
        let source = if root_style.neutralize_root_opacity
            || root_style.host_controls_root_background
            || root_style.host_controls_root_filter
            || source_style.color.is_some()
            || source_style.font.is_some()
            || source_style.visible.is_some()
        {
            with_root_style_overrides(
                &source,
                root_style.opacity,
                root_style.neutralize_root_opacity,
                root_style.host_controls_root_background || root_style.neutralize_root_opacity,
                root_style.host_controls_root_filter,
                source_style,
                rewrite_stylesheets,
                &mut rewrite_budget,
            )?
        } else {
            source
        };
        let source = with_inherited_color(&source, root_style.inherited_color)?;
        // The declarations a host resolved for the elements can refer to
        // resources the document does not, so the source is checked again
        // before it is drawn or handed out.
        if !source_style.elements.is_empty() {
            reference_graph::check_source(&source)?;
        }
        Ok(source)
    }

    /// Rasterizes the SVG to straight-alpha RGBA8 at `viewport`.
    ///
    /// The effective output limit is the smaller of 32 MiB and
    /// `max_output_bytes`. Pixel dimensions are rounded up before checking
    /// multiplication overflow and allocating a pixmap.
    /// When `root_style.neutralize_root_opacity` is set, the output excludes
    /// the host opacity so the caller can composite it with the SVG's box.
    /// When `root_style.visible` is false, the root is hidden and the raster
    /// holds only the descendants that set `visibility: visible` themselves.
    pub fn rasterize(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        max_output_bytes: Option<u64>,
    ) -> Result<DecodedImage, SvgError> {
        self.rasterize_inner(RasterRequest {
            viewport,
            root_style,
            source_style: None,
            fonts: None,
            device_scale: 1.0,
            max_output_bytes,
            css_pixel_scale: false,
            shared_work: None,
        })
    }

    /// Rasterizes inline SVG on the CSS pixel grid without stretching the
    /// rounded backing buffer. The caller must paint at one image pixel per
    /// CSS pixel and clip to the original fractional viewport.
    ///
    /// Uses the same opacity controls and allocation limit as [`Self::rasterize`].
    pub fn rasterize_at_css_pixel_scale(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        max_output_bytes: Option<u64>,
    ) -> Result<DecodedImage, SvgError> {
        self.rasterize_inner(RasterRequest {
            viewport,
            root_style,
            source_style: None,
            fonts: None,
            device_scale: 1.0,
            max_output_bytes,
            css_pixel_scale: true,
            shared_work: None,
        })
    }

    /// Rasterizes inline SVG like [`Self::rasterize_at_css_pixel_scale`] from
    /// the source [`Self::styled_source_with_resolved_styles`] prepares.
    ///
    /// The host's resolved root color and font, its `visibility` and the
    /// descendant declarations are applied exactly as that method does, so the
    /// raster and the exported source agree. An invalid font or malformed
    /// descendant declarations are returned before the output is allocated,
    /// whatever the root's opacity or visibility.
    pub fn rasterize_at_css_pixel_scale_with_resolved_styles(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        resolved: SvgResolvedStyles<'_>,
        max_output_bytes: Option<u64>,
    ) -> Result<DecodedImage, SvgError> {
        let source_style = resolved_source_style(root_style, resolved)?;
        self.rasterize_inner(RasterRequest {
            viewport,
            root_style,
            source_style: Some(source_style),
            fonts: None,
            device_scale: 1.0,
            max_output_bytes,
            css_pixel_scale: true,
            shared_work: None,
        })
    }

    /// Rasterizes the SVG at `device_scale` device pixels per CSS pixel,
    /// setting its text in the faces of `fonts`.
    ///
    /// The picture is the one [`Self::rasterize_at_css_pixel_scale`] makes for
    /// `viewport`, with every CSS pixel `device_scale` pixels wide, so the
    /// image is `viewport` times `device_scale` rounded up to whole pixels. The
    /// caller paints it at one image pixel per `1 / device_scale` CSS pixels
    /// and clips to the original fractional viewport. The output limit
    /// applies to the scaled size, so a scale that is no size
    /// ([`SvgError::InvalidViewport`]) or too large
    /// ([`SvgError::OutputLimitExceeded`]) is refused before anything is
    /// allocated.
    ///
    /// Without `fonts` the text is left out, as [`Self::rasterize`] leaves it
    /// out. Pictures cannot be rasterized, with or without fonts
    /// ([`SvgError::UnsupportedImages`]): draw such a document as a scene.
    /// Opacity and visibility are applied as [`Self::rasterize`] applies them.
    pub fn rasterize_with_fonts(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        fonts: Option<&dyn SvgFontSource>,
        device_scale: f32,
        max_output_bytes: Option<u64>,
    ) -> Result<DecodedImage, SvgError> {
        self.rasterize_inner(RasterRequest {
            viewport,
            root_style,
            source_style: None,
            fonts,
            device_scale,
            max_output_bytes,
            css_pixel_scale: true,
            shared_work: None,
        })
    }

    /// Rasterizes the SVG like [`Self::rasterize_with_fonts`], taking the
    /// work its checks count for it from `work` before it is drawn.
    ///
    /// The picture is refused with [`SvgDrawBudget::SharedWork`] when it asks
    /// for more than `work` has left, and at once, before its tree is
    /// prepared, when `work` has nothing left.
    pub fn rasterize_sharing_work(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        fonts: Option<&dyn SvgFontSource>,
        device_scale: f32,
        max_output_bytes: Option<u64>,
        work: &SvgWorkBudget,
    ) -> Result<DecodedImage, SvgError> {
        self.rasterize_inner(RasterRequest {
            viewport,
            root_style,
            source_style: None,
            fonts,
            device_scale,
            max_output_bytes,
            css_pixel_scale: true,
            shared_work: Some(work),
        })
    }

    fn rasterize_inner(&self, request: RasterRequest<'_>) -> Result<DecodedImage, SvgError> {
        let RasterRequest {
            viewport,
            root_style,
            source_style,
            fonts,
            device_scale,
            max_output_bytes,
            css_pixel_scale,
            shared_work,
        } = request;
        if !root_style.opacity.is_finite() || !(0.0..=1.0).contains(&root_style.opacity) {
            return Err(SvgError::InvalidOpacity);
        }
        if self.has_images {
            return Err(SvgError::UnsupportedImages);
        }
        if !device_scale.is_finite() || device_scale <= 0.0 {
            return Err(SvgError::InvalidViewport);
        }
        let (width, height, byte_len) = checked_output_size(
            SvgViewport {
                width: viewport.width * device_scale,
                height: viewport.height * device_scale,
            },
            max_output_bytes,
        )?;
        let viewport = if css_pixel_scale {
            viewport
        } else {
            SvgViewport {
                width: width as f32,
                height: height as f32,
            }
        };
        // Malformed descendant styles are rejected whatever the root's
        // opacity or visibility, and before the output is allocated, so the
        // fallback below never hides them.
        let prepared = source_style
            .map(|style| self.prepare_source(viewport, root_style, style, false))
            .transpose()?;
        // A spent budget refuses a picture that would draw something before
        // its output is allocated and its tree prepared.
        if let Some(work) = shared_work.filter(|work| root_style.opacity > 0.0 && work.left() == 0)
        {
            work.spend(1)?;
        }
        let mut pixels = allocate_transparent_pixels(byte_len)?;

        if root_style.opacity > 0.0 {
            let drawn = self.draw(
                viewport,
                root_style,
                prepared,
                (fonts, shared_work),
                (width, height, device_scale),
                &mut pixels,
            );
            // A root that is not visible keeps the blank raster it always
            // had when its descendants cannot be drawn, but not when the
            // budget it shares is spent: that refusal is the caller's to see.
            match drawn {
                Err(error) if !root_style.visible && !spends_shared_work(&error) => {
                    pixels = allocate_transparent_pixels(byte_len)?;
                }
                other => other?,
            }
        }

        Ok(DecodedImage::new(width, height, pixels))
    }

    /// Draws the SVG into `pixels`, a transparent buffer of `width` × `height`
    /// pixels, from `prepared` or, without one, from the source prepared for
    /// `root_style`.
    ///
    /// A root that is not visible is hidden in the source, so only the
    /// descendants that set `visibility: visible` themselves are drawn.
    fn draw(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        prepared: Option<String>,
        (fonts, shared_work): (Option<&dyn SvgFontSource>, Option<&SvgWorkBudget>),
        (width, height, device_scale): (u32, u32, f32),
        pixels: &mut Vec<u8>,
    ) -> Result<(), SvgError> {
        let resources = fonts.map_or_else(SvgResources::new, |fonts| {
            SvgResources::new().with_fonts(fonts)
        });
        let parsed_tree = self.prepared_tree_with(viewport, root_style, prepared, resources, 0)?;
        let tree = parsed_tree
            .as_ref()
            .map(|parsed| &parsed.tree)
            .or(self.tree.as_ref())
            .expect("source-only documents always prepare a tree");
        let raster_opacity = if root_style.neutralize_root_opacity {
            1.0
        } else {
            root_style.opacity
        };
        render_tree(
            tree,
            width,
            height,
            SvgViewport {
                width: viewport.width * device_scale,
                height: viewport.height * device_scale,
            },
            (
                raster_opacity,
                root_style
                    .neutralize_root_opacity
                    .then_some(root_style.opacity),
            ),
            shared_work,
            pixels,
        )
    }

    /// Parses the tree that `prepared`, or without one the source prepared
    /// for `root_style`, describes, setting text in the faces and drawing
    /// pictures from `resources`. The pictures may hold `image_bytes` of
    /// pixels together. `None` stands for this document's own tree, when
    /// preparing changed nothing.
    ///
    /// A root that is not visible is hidden in the source, so only the
    /// descendants that set `visibility: visible` themselves are drawn.
    fn prepared_tree_with(
        &self,
        viewport: SvgViewport,
        root_style: SvgRootStyle,
        prepared: Option<String>,
        resources: SvgResources<'_>,
        image_bytes: usize,
    ) -> Result<Option<ParsedTree>, SvgError> {
        let source = match prepared {
            Some(source) => source,
            None => self.prepare_source(
                viewport,
                root_style,
                SourceRootStyle {
                    visible: (!root_style.visible).then_some(false),
                    ..SourceRootStyle::default()
                },
                false,
            )?,
        };
        // The tree of the document itself was parsed without fonts or
        // pictures, so text and pictures need a parse of their own even when
        // preparing changed nothing.
        let sets_text = resources.fonts.is_some() && may_have_text(&source);
        let draws_images = resources.images.is_some() && self.has_images;
        if sets_text || draws_images {
            return parse_tree_with_resources(&source, resources, image_bytes, self.image_access)
                .map(Some);
        }
        (self.tree.is_none() || source != self.source)
            .then(|| {
                parse_tree(&source).map(|tree| ParsedTree {
                    tree,
                    faces: fonts::FaceMap::default(),
                    images: images::ImageMap::default(),
                })
            })
            .transpose()
    }
}

/// Checks the resolved font and returns the source preparation that applies
/// `resolved` to the root and its descendants.
fn resolved_source_style<'a>(
    root_style: SvgRootStyle,
    resolved: SvgResolvedStyles<'a>,
) -> Result<SourceRootStyle<'a>, SvgError> {
    let font = resolved.font;
    if !valid_root_font(font.size, font.family)
        || !font.weight.is_finite()
        || !(1.0..=1000.0).contains(&font.weight)
        || !["normal", "italic", "oblique"]
            .iter()
            .any(|keyword| font.style.eq_ignore_ascii_case(keyword))
    {
        return Err(SvgError::InvalidDocument(
            "invalid SVG root font style".into(),
        ));
    }
    Ok(SourceRootStyle {
        color: Some(resolved.root_color),
        font: Some((font.size, font.family)),
        font_face: Some((font.weight, font.style)),
        visible: Some(root_style.visible),
        elements: resolved.elements,
    })
}

/// `source` with its selectors matched against it, when a stylesheet reads
/// an `href` and a `tref` has one that [`without_tref_links`] leaves out of
/// the parser's source. The parser matches selectors against the source it
/// reads, so a selector such as `tref[href] + tspan` would no longer match
/// there; matched here first, it matches as on the document as written.
///
/// A source whose selectors cannot be matched within the limits of the
/// match stays as it is, and is drawn as if the reference were not there.
fn with_tref_reference_selectors_frozen(source: &str) -> Cow<'_, str> {
    if !source.contains("tref") {
        return Cow::Borrowed(source);
    }
    let reads_href = roxmltree::Document::parse(source).is_ok_and(|xml| {
        xml.descendants().any(|node| {
            node.has_tag_name("style")
                && node
                    .children()
                    .any(|child| child.text().is_some_and(|text| text.contains("href")))
        })
    });
    if !reads_href || matches!(without_tref_links(source), Ok(Cow::Borrowed(_))) {
        return Cow::Borrowed(source);
    }
    freeze_svg_stylesheet_selectors(source, &mut SelectorFreezeBudget::new())
        .map_or(Cow::Borrowed(source), |(frozen, _)| Cow::Owned(frozen))
}

/// Leaves the reference of every `tref` element out of `source`.
///
/// SVG 2 dropped `tref`, and browsers draw nothing for it. `usvg` still
/// expands it: each one gets a copy of all the character data under the
/// element it names, found by a walk of the whole document. A small document
/// with many of them would make the parser copy gigabytes or walk the
/// document once per `tref`. Without its `xlink:href` and `href`, the two
/// attributes `usvg` reads, a `tref` names nothing and holds no text, so it
/// draws nothing, as in browsers. The element itself stays, so selectors
/// such as `tref + tspan` still match as a browser matches them.
///
/// The element is found as `usvg` finds it: by the local name `tref`, in the
/// SVG namespace or in none. A source that names `tref` somewhere but does
/// not read as XML is refused, since another XML parser might still find an
/// element in it.
fn without_tref_links(source: &str) -> Result<Cow<'_, str>, SvgError> {
    // An element named `tref` has that name in its tag. No entity can supply
    // it, since a document type other than the inert SVG 1.1 one is refused.
    if !source.contains("tref") {
        return Ok(Cow::Borrowed(source));
    }
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    // Attributes come in document order, element after element, so the
    // ranges are sorted and apart.
    let removed: Vec<Range<usize>> = xml
        .descendants()
        .filter(|node| {
            node.is_element()
                && node.tag_name().name() == "tref"
                && node
                    .tag_name()
                    .namespace()
                    .is_none_or(|namespace| namespace == SVG_NAMESPACE)
        })
        .flat_map(|node| node.attributes())
        .filter(|attribute| {
            attribute.name() == "href"
                && attribute
                    .namespace()
                    .is_none_or(|namespace| namespace == XLINK_NAMESPACE)
        })
        .map(|attribute| attribute.range())
        .collect();
    if removed.is_empty() {
        return Ok(Cow::Borrowed(source));
    }
    let mut output = String::with_capacity(source.len());
    let mut copied = 0;
    for range in removed {
        output.push_str(&source[copied..range.start]);
        copied = range.end;
    }
    output.push_str(&source[copied..]);
    Ok(Cow::Owned(output))
}

fn parse_tree(source: &str) -> Result<usvg::Tree, SvgError> {
    parse_tree_with(source, usvg::FontResolver::default(), no_images())
}

/// Parses `source` with a stand-in for every picture: a single pixel, which a
/// picture with `preserveAspectRatio="none"` stretches over the box that its
/// attributes set, without opening a file or making a request.
fn parse_tree_with_stand_in_images(source: &str) -> Result<usvg::Tree, SvgError> {
    let pixel = || {
        Some(usvg::ImageKind::PNG(std::sync::Arc::new(
            STAND_IN_PNG.to_vec(),
        )))
    };
    let resolver = usvg::ImageHrefResolver {
        resolve_data: Box::new(move |_, _, _| pixel()),
        resolve_string: Box::new(move |_, _| pixel()),
    };
    parse_tree_with(source, usvg::FontResolver::default(), resolver)
}

/// A PNG file of one pixel.
const STAND_IN_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// An image resolver that finds no picture, so the parser opens no file and
/// makes no request.
fn no_images<'a>() -> usvg::ImageHrefResolver<'a> {
    usvg::ImageHrefResolver {
        resolve_data: Box::new(|_, _, _| None),
        resolve_string: Box::new(|_, _| None),
    }
}

/// A parsed tree with the sources of its text and pictures.
struct ParsedTree {
    tree: usvg::Tree,
    /// Which face each glyph of the tree is taken from.
    faces: fonts::FaceMap,
    /// The pixels behind each picture node.
    images: images::ImageMap,
}

/// Parses `source` with text drawn in the faces of `resources.fonts` and
/// pictures taken from `resources.images`, which may hold `image_bytes` of
/// pixels together.
fn parse_tree_with_resources(
    source: &str,
    resources: SvgResources<'_>,
    image_bytes: usize,
    image_access: SvgImageAccess,
) -> Result<ParsedTree, SvgError> {
    let faces = resources.fonts.map(fonts::Faces::new);
    let images = resources
        .images
        .map(|source| images::Images::new(source, image_bytes, image_access));
    let font_resolver = faces
        .as_ref()
        .map_or_else(usvg::FontResolver::default, fonts::Faces::resolver);
    let image_resolver = images
        .as_ref()
        .map_or_else(no_images, images::Images::resolver);
    let tree = parse_tree_with(source, font_resolver, image_resolver)?;
    Ok(ParsedTree {
        tree,
        faces: faces.map(fonts::Faces::into_map).unwrap_or_default(),
        images: images.map(images::Images::into_map).unwrap_or_default(),
    })
}

// The backend unwraps object bounding box mappings after applying transforms
// and CSS. Until it supports checked mappings, fail closed on abort builds.
// Inspect decoded XML in the final backend source, including CSS filter functions.
fn check_backend_regions(source: &str, aborts: bool) -> Result<(), SvgError> {
    if !aborts {
        return Ok(());
    }
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    for node in xml.descendants().filter(roxmltree::Node::is_element) {
        if matches!(node.tag_name().name(), "filter" | "mask" | "pattern")
            || node.attributes().any(|attr| {
                attr.name() == "filter"
                    || (attr.name() == "style"
                        && simplecss::DeclarationTokenizer::from(attr.value())
                            .any(|d| d.name == "filter"))
            })
            || (node.tag_name().name() == "style"
                && simplecss::StyleSheet::parse(node.text().unwrap_or_default())
                    .rules
                    .iter()
                    .flat_map(|rule| &rule.declarations)
                    .any(|d| d.name == "filter"))
        {
            return Err(SvgError::InvalidDocument(
                "SVG filters, masks and patterns require panic unwinding".into(),
            ));
        }
    }
    Ok(())
}

fn parse_tree_with(
    source: &str,
    font_resolver: usvg::FontResolver<'_>,
    image_href_resolver: usvg::ImageHrefResolver<'_>,
) -> Result<usvg::Tree, SvgError> {
    let geometry_source = filter_source::like_browsers(source);
    let geometry_source = with_tref_reference_selectors_frozen(&geometry_source);
    let backend_source = css::backend_source(&geometry_source)?;
    let linked_source = without_tref_links(&backend_source)?;
    let (backend_source, image_hrefs) = image_hrefs::take_out(&linked_source)?;
    let image_href_resolver = image_hrefs::resolver(image_hrefs, image_href_resolver);
    check_backend_regions(&backend_source, cfg!(panic = "abort"))?;
    // With unwinding, discard the entire tree on a backend panic.
    // The resolvers call the caller's font and image sources. A panic there
    // is the caller's own, so it is marked on the way out and carried on.
    let caller_panicked = AtomicBool::new(false);
    let options = usvg::Options {
        image_href_resolver: mark_image_panics(image_href_resolver, &caller_panicked),
        font_resolver: mark_font_panics(font_resolver, &caller_panicked),
        ..usvg::Options::default()
    };
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        usvg::Tree::from_str(&backend_source, &options)
    }));
    match parsed {
        Ok(tree) => tree.map_err(|error| SvgError::InvalidDocument(error.to_string())),
        Err(payload) if caller_panicked.load(Ordering::Relaxed) => {
            std::panic::resume_unwind(payload)
        }
        Err(payload) => Err(SvgError::InvalidDocument(format!(
            "{PARSER_PANIC}: {}",
            panic_message(payload.as_ref())
        ))),
    }
}

/// How the error of a parse that panicked begins.
const PARSER_PANIC: &str = "the SVG parser could not represent the document";

/// How the error of a drawing that panicked begins.
const RENDERER_PANIC: &str = "the SVG renderer could not draw the document";

/// The message a panic was raised with, when it has one.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// Sets `flag` when a resolver call unwinds, so the parse tells a panic of
/// the caller's source from one of the parser.
struct CallerCall<'f>(&'f AtomicBool);

impl Drop for CallerCall<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

fn mark_font_panics<'a>(
    resolver: usvg::FontResolver<'a>,
    flag: &'a AtomicBool,
) -> usvg::FontResolver<'a> {
    let usvg::FontResolver {
        select_font,
        select_fallback,
    } = resolver;
    usvg::FontResolver {
        select_font: Box::new(move |font, database| {
            let _call = CallerCall(flag);
            select_font(font, database)
        }),
        select_fallback: Box::new(move |ch, used, database| {
            let _call = CallerCall(flag);
            select_fallback(ch, used, database)
        }),
    }
}

fn mark_image_panics<'a>(
    resolver: usvg::ImageHrefResolver<'a>,
    flag: &'a AtomicBool,
) -> usvg::ImageHrefResolver<'a> {
    let usvg::ImageHrefResolver {
        resolve_data,
        resolve_string,
    } = resolver;
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, options| {
            let _call = CallerCall(flag);
            resolve_data(mime, data, options)
        }),
        resolve_string: Box::new(move |href, options| {
            let _call = CallerCall(flag);
            resolve_string(href, options)
        }),
    }
}

/// Whether `source` may hold text, which only a parse with fonts draws.
///
/// A cheap test on the source: a miss skips the second parse that fonts
/// need, and a false hit only costs that parse.
fn may_have_text(source: &str) -> bool {
    source.contains("<text") || source.contains(":text")
}

#[derive(Default)]
struct InitialStylesheetResourceEstimate {
    selector_count: usize,
    selector_ast_bytes: usize,
    declaration_storage_bytes: usize,
}

// SimpleCSS may recover after malformed tokens, so fallback estimates must retain the scanned prefix.
enum SimpleCssRecoveryPrefix {
    SelectorHeader {
        selector_start: usize,
        selector_count: usize,
        source_bytes: usize,
    },
    DeclarationBody {
        selector_count: usize,
        declaration_count: usize,
        declarations_start: usize,
    },
}

fn estimate_initial_stylesheet_resources(
    stylesheet: &str,
) -> Result<InitialStylesheetResourceEstimate, SvgError> {
    let bytes = stylesheet.as_bytes();
    let mut cursor = 0;
    let mut estimate = InitialStylesheetResourceEstimate::default();

    while skip_simplecss_spaces_and_comments(bytes, &mut cursor) {
        if cursor == bytes.len() {
            break;
        }

        if bytes[cursor] == b'@' && is_simplecss_name_start(bytes.get(cursor + 1).copied()) {
            cursor = skip_simplecss_at_rule(bytes, cursor);
            continue;
        }

        let selector_start = cursor;
        let mut selector_count = 1usize;
        let mut selector_source_bytes = 0usize;
        loop {
            if cursor >= bytes.len() {
                break;
            }

            if bytes[cursor..].starts_with(b"/*") {
                if let Some(comment_end) = simplecss_comment_end(bytes, cursor) {
                    if simplecss_has_block_delimiter(&bytes[cursor..comment_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::SelectorHeader {
                                selector_start,
                                selector_count,
                                source_bytes: selector_source_bytes,
                            },
                        );
                    }
                    cursor = comment_end;
                    continue;
                }
                if simplecss_has_block_delimiter(&bytes[cursor..]) {
                    return include_simplecss_recovery_suffix(
                        estimate,
                        bytes,
                        cursor,
                        SimpleCssRecoveryPrefix::SelectorHeader {
                            selector_start,
                            selector_count,
                            source_bytes: selector_source_bytes,
                        },
                    );
                }
                cursor = bytes.len();
                break;
            }

            match bytes[cursor] {
                b'\'' | b'"' => {
                    let string_end = simplecss_string_end(bytes, cursor);
                    if simplecss_has_block_delimiter(&bytes[cursor..string_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::SelectorHeader {
                                selector_start,
                                selector_count,
                                source_bytes: selector_source_bytes,
                            },
                        );
                    }
                    selector_source_bytes = selector_source_bytes
                        .checked_add(string_end - cursor)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    cursor = string_end;
                }
                b'(' => {
                    let function_end = simplecss_function_end(bytes, cursor);
                    if simplecss_has_block_delimiter(&bytes[cursor..function_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::SelectorHeader {
                                selector_start,
                                selector_count,
                                source_bytes: selector_source_bytes,
                            },
                        );
                    }
                    selector_source_bytes = selector_source_bytes
                        .checked_add(function_end - cursor)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    cursor = function_end;
                }
                b',' => {
                    selector_count = selector_count
                        .checked_add(1)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    selector_source_bytes = selector_source_bytes
                        .checked_add(1)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    cursor += 1;
                }
                b'{' => break,
                _ => {
                    selector_source_bytes = selector_source_bytes
                        .checked_add(1)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    cursor += 1;
                }
            }
        }

        estimate.selector_count = estimate
            .selector_count
            .checked_add(selector_count)
            .ok_or_else(initial_parse_selector_limit_error)?;
        let selector_headers = selector_count
            .checked_mul(std::mem::size_of::<simplecss::Rule<'static>>())
            .and_then(|bytes| bytes.checked_mul(2))
            .ok_or_else(initial_parse_selector_limit_error)?;
        let selector_nodes = selector_source_bytes
            .checked_mul(MAX_INITIAL_PARSE_SELECTOR_AST_BYTES_PER_SOURCE_BYTE)
            .ok_or_else(initial_parse_selector_limit_error)?;
        estimate.selector_ast_bytes = estimate
            .selector_ast_bytes
            .checked_add(selector_headers)
            .and_then(|bytes| bytes.checked_add(selector_nodes))
            .ok_or_else(initial_parse_selector_limit_error)?;

        if bytes.get(cursor) != Some(&b'{') {
            break;
        }
        cursor += 1;

        let declarations_start = cursor;
        let mut declaration_count = 1usize;
        let mut current_declaration_has_content = false;
        let mut nested_blocks = 0usize;
        while cursor < bytes.len() {
            if bytes[cursor..].starts_with(b"/*") {
                if let Some(comment_end) = simplecss_comment_end(bytes, cursor) {
                    if simplecss_has_block_delimiter(&bytes[cursor..comment_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::DeclarationBody {
                                selector_count,
                                declaration_count,
                                declarations_start,
                            },
                        );
                    }
                    cursor = comment_end;
                    continue;
                }
                if simplecss_has_block_delimiter(&bytes[cursor..]) {
                    return include_simplecss_recovery_suffix(
                        estimate,
                        bytes,
                        cursor,
                        SimpleCssRecoveryPrefix::DeclarationBody {
                            selector_count,
                            declaration_count,
                            declarations_start,
                        },
                    );
                }
                cursor = bytes.len();
                break;
            }

            match bytes[cursor] {
                b'\'' | b'"' => {
                    let string_end = simplecss_string_end(bytes, cursor);
                    if simplecss_has_block_delimiter(&bytes[cursor..string_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::DeclarationBody {
                                selector_count,
                                declaration_count,
                                declarations_start,
                            },
                        );
                    }
                    current_declaration_has_content = true;
                    cursor = string_end;
                }
                b'(' => {
                    let function_end = simplecss_function_end(bytes, cursor);
                    if simplecss_has_block_delimiter(&bytes[cursor..function_end]) {
                        return include_simplecss_recovery_suffix(
                            estimate,
                            bytes,
                            cursor,
                            SimpleCssRecoveryPrefix::DeclarationBody {
                                selector_count,
                                declaration_count,
                                declarations_start,
                            },
                        );
                    }
                    current_declaration_has_content = true;
                    cursor = function_end;
                }
                b'{' => {
                    current_declaration_has_content = true;
                    nested_blocks = nested_blocks
                        .checked_add(1)
                        .ok_or_else(initial_parse_selector_limit_error)?;
                    cursor += 1;
                }
                b'}' if nested_blocks == 0 => {
                    cursor += 1;
                    break;
                }
                b'}' => {
                    current_declaration_has_content = true;
                    nested_blocks -= 1;
                    cursor += 1;
                }
                b';' => {
                    if current_declaration_has_content {
                        declaration_count = declaration_count
                            .checked_add(1)
                            .ok_or_else(initial_parse_selector_limit_error)?;
                    } // cov:ignore: LLVM maps this block terminator without a counter.
                    current_declaration_has_content = false;
                    cursor += 1;
                }
                byte => {
                    if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C') {
                        current_declaration_has_content = true;
                    }
                    cursor += 1;
                }
            }
        }

        let declaration_vectors = selector_count
            .checked_add(1)
            .ok_or_else(initial_parse_selector_limit_error)?;
        let declaration_storage = declaration_vectors
            .checked_mul(declaration_count)
            .and_then(|count| {
                count.checked_mul(std::mem::size_of::<simplecss::Declaration<'static>>())
            })
            .and_then(|bytes| bytes.checked_mul(INITIAL_PARSE_DECLARATION_CAPACITY_FACTOR))
            .ok_or_else(initial_parse_selector_limit_error)?;
        estimate.declaration_storage_bytes = estimate
            .declaration_storage_bytes
            .checked_add(declaration_storage)
            .ok_or_else(initial_parse_selector_limit_error)?;
    }

    Ok(estimate)
}

fn include_simplecss_recovery_suffix(
    mut estimate: InitialStylesheetResourceEstimate,
    stylesheet: &[u8],
    start: usize,
    prefix: SimpleCssRecoveryPrefix,
) -> Result<InitialStylesheetResourceEstimate, SvgError> {
    let suffix = &stylesheet[start..];
    let starts_in_selector_header =
        matches!(&prefix, SimpleCssRecoveryPrefix::SelectorHeader { .. });
    let requires_raw_recovery = match &prefix {
        SimpleCssRecoveryPrefix::SelectorHeader { selector_start, .. } => {
            simplecss_recovery_selector_header_requires_raw_recovery(stylesheet, *selector_start)
                .unwrap_or(true)
        }
        SimpleCssRecoveryPrefix::DeclarationBody {
            declarations_start, ..
        } => simplecss_recovery_rule_body_requires_raw_recovery(stylesheet, *declarations_start)
            .unwrap_or(true),
    };
    let (suffix_selector_count, suffix_declaration_count) = if requires_raw_recovery {
        simplecss_raw_recovery_delimiter_counts(suffix)
    } else {
        simplecss_recovery_delimiter_counts(suffix, starts_in_selector_header)
    }
    .or_else(|| simplecss_raw_recovery_delimiter_counts(suffix))
    .ok_or_else(initial_parse_selector_limit_error)?;

    let (
        prefix_selector_count,
        prefix_source_bytes,
        current_rule_selector_count,
        current_rule_declaration_count,
    ) = match prefix {
        SimpleCssRecoveryPrefix::SelectorHeader {
            selector_start: _,
            selector_count,
            source_bytes,
        } => (selector_count, source_bytes, 0, 0),
        SimpleCssRecoveryPrefix::DeclarationBody {
            selector_count,
            declaration_count,
            declarations_start: _,
        } => (0, 0, selector_count, declaration_count),
    };
    let selector_count = prefix_selector_count
        .checked_add(suffix_selector_count)
        .ok_or_else(initial_parse_selector_limit_error)?;
    let selector_source_bytes = prefix_source_bytes
        .checked_add(suffix.len())
        .ok_or_else(initial_parse_selector_limit_error)?;
    let storage_selector_count = selector_count
        .checked_add(current_rule_selector_count)
        .ok_or_else(initial_parse_selector_limit_error)?;

    let selector_headers = selector_count
        .checked_mul(std::mem::size_of::<simplecss::Rule<'static>>())
        .and_then(|bytes| bytes.checked_mul(2))
        .ok_or_else(initial_parse_selector_limit_error)?;
    let selector_nodes = selector_source_bytes
        .checked_mul(MAX_INITIAL_PARSE_SELECTOR_AST_BYTES_PER_SOURCE_BYTE)
        .ok_or_else(initial_parse_selector_limit_error)?;
    estimate.selector_count = estimate
        .selector_count
        .checked_add(selector_count)
        .ok_or_else(initial_parse_selector_limit_error)?;
    estimate.selector_ast_bytes = estimate
        .selector_ast_bytes
        .checked_add(selector_headers)
        .and_then(|bytes| bytes.checked_add(selector_nodes))
        .ok_or_else(initial_parse_selector_limit_error)?;

    let declaration_vectors = storage_selector_count
        .checked_add(1)
        .ok_or_else(initial_parse_selector_limit_error)?;
    let suffix_declaration_storage = declaration_vectors
        .checked_mul(suffix_declaration_count)
        .and_then(|count| count.checked_mul(std::mem::size_of::<simplecss::Declaration<'static>>()))
        .and_then(|bytes| bytes.checked_mul(INITIAL_PARSE_DECLARATION_CAPACITY_FACTOR))
        .ok_or_else(initial_parse_selector_limit_error)?;
    let current_rule_prefix_storage = current_rule_selector_count
        .checked_add(1)
        .and_then(|vectors| vectors.checked_mul(current_rule_declaration_count))
        .and_then(|count| count.checked_mul(std::mem::size_of::<simplecss::Declaration<'static>>()))
        .and_then(|bytes| bytes.checked_mul(INITIAL_PARSE_DECLARATION_CAPACITY_FACTOR))
        .ok_or_else(initial_parse_selector_limit_error)?;
    let declaration_storage = suffix_declaration_storage
        .checked_add(current_rule_prefix_storage)
        .ok_or_else(initial_parse_selector_limit_error)?;
    estimate.declaration_storage_bytes = estimate
        .declaration_storage_bytes
        .checked_add(declaration_storage)
        .ok_or_else(initial_parse_selector_limit_error)?;
    Ok(estimate)
}

fn simplecss_recovery_delimiter_counts(
    bytes: &[u8],
    starts_in_selector_header: bool,
) -> Option<(usize, usize)> {
    let mut selector_delimiters = 0usize;
    let mut declaration_delimiters = 0usize;
    let mut cursor = 0usize;
    let mut function_depth = 0usize;
    let mut block_depth = usize::from(!starts_in_selector_header);
    let mut selector_header_pending = starts_in_selector_header;
    let mut current_body_start = None;

    while cursor < bytes.len() {
        if block_depth == 0
            && !selector_header_pending
            && bytes[cursor] == b'@'
            && is_simplecss_name_start(bytes.get(cursor + 1).copied())
        {
            cursor = skip_simplecss_at_rule(bytes, cursor);
            continue;
        }

        if bytes[cursor..].starts_with(b"/*") {
            cursor = simplecss_comment_end(bytes, cursor)?;
            continue;
        }

        match bytes[cursor] {
            b'\'' | b'"' => {
                cursor = simplecss_recovery_string_end(bytes, cursor)?;
            }
            b'(' => {
                function_depth = function_depth.checked_add(1)?;
                cursor += 1;
            }
            b')' => {
                function_depth = function_depth.saturating_sub(1);
                cursor += 1;
            }
            b',' if function_depth == 0 && block_depth == 0 => {
                selector_delimiters = selector_delimiters.checked_add(1)?;
                cursor += 1;
            }
            b'{' if function_depth == 0 => {
                if block_depth == 0 {
                    selector_delimiters = selector_delimiters.checked_add(1)?;
                    selector_header_pending = false;
                    current_body_start = Some(cursor + 1);
                } // cov:ignore: LLVM maps this block terminator without a counter.
                block_depth = block_depth.checked_add(1)?;
                cursor += 1;
            }
            b';' if function_depth == 0 && block_depth > 0 => {
                declaration_delimiters = declaration_delimiters.checked_add(1)?;
                cursor += 1;
            }
            b'}' if function_depth == 0 => {
                declaration_delimiters = declaration_delimiters.checked_add(1)?;
                block_depth = block_depth.saturating_sub(1);
                if block_depth == 0 {
                    if let Some(body_start) = current_body_start.take()
                        && simplecss_recovery_rule_body_requires_raw_recovery(bytes, body_start)?
                    {
                        return None;
                    }
                    selector_header_pending = false;
                } // cov:ignore: LLVM maps this block terminator without a counter.
                cursor += 1;
            }
            _ => cursor += 1,
        }
    }

    if function_depth != 0 {
        return None;
    }

    Some((
        selector_delimiters.checked_add(1)?,
        declaration_delimiters.checked_add(1)?,
    ))
}

fn simplecss_raw_recovery_delimiter_counts(bytes: &[u8]) -> Option<(usize, usize)> {
    let selector_count = bytes
        .iter()
        .filter(|byte| matches!(byte, b',' | b'{'))
        .count()
        .checked_add(1)?;
    let declaration_count = bytes
        .iter()
        .filter(|byte| matches!(byte, b';' | b'}'))
        .count()
        .checked_add(1)?;
    Some((selector_count, declaration_count))
}

fn simplecss_recovery_rule_body_requires_raw_recovery(
    stylesheet: &[u8],
    body_start: usize,
) -> Option<bool> {
    let body_end = simplecss_recovery_rule_body_end(stylesheet, body_start)?;
    let body = std::str::from_utf8(stylesheet.get(body_start..body_end)?).ok()?;
    let lexical_declarations = simplecss_recovery_lexical_declaration_count(body.as_bytes())?;
    let (parsed_declarations, consumed_body) = simplecss_recovery_declaration_tokens(body)?;
    Some(!consumed_body || lexical_declarations != parsed_declarations)
}

fn simplecss_recovery_selector_header_requires_raw_recovery(
    stylesheet: &[u8],
    selector_start: usize,
) -> Option<bool> {
    let mut cursor = selector_start;
    let mut selector_segment_start = selector_start;
    let mut function_depth = 0usize;
    let mut requires_raw_recovery = false;

    while cursor < stylesheet.len() {
        if stylesheet[cursor..].starts_with(b"/*") {
            cursor = simplecss_comment_end(stylesheet, cursor)?;
            continue;
        }

        match stylesheet[cursor] {
            b'\'' | b'"' => cursor = simplecss_recovery_string_end(stylesheet, cursor)?,
            b'(' => {
                function_depth = function_depth.checked_add(1)?;
                cursor += 1;
            }
            b')' => {
                function_depth = function_depth.checked_sub(1)?;
                cursor += 1;
            }
            b',' if function_depth == 0 => {
                let segment = std::str::from_utf8(stylesheet.get(selector_segment_start..cursor)?)
                    .ok()?
                    .trim();
                requires_raw_recovery |= !simplecss_recovery_selector_segment_is_valid(segment);
                selector_segment_start = cursor + 1;
                cursor += 1;
            }
            b'{' if function_depth == 0 => {
                let segment = std::str::from_utf8(stylesheet.get(selector_segment_start..cursor)?)
                    .ok()?
                    .trim();
                requires_raw_recovery |= !simplecss_recovery_selector_segment_is_valid(segment);
                return Some(requires_raw_recovery);
            }
            b'}' if function_depth == 0 => return None,
            _ => cursor += 1,
        }
    }

    None
}

fn simplecss_recovery_selector_segment_is_valid(selector: &str) -> bool {
    use simplecss::SelectorToken;

    let mut has_component = false;
    for token in simplecss::SelectorTokenizer::from(selector) {
        let Ok(token) = token else {
            return false;
        };

        if let SelectorToken::PseudoClass(name) = token
            && !matches!(
                name,
                "first-child" | "link" | "visited" | "hover" | "active" | "focus"
            )
        {
            return false;
        }

        if !matches!(
            token,
            SelectorToken::DescendantCombinator
                | SelectorToken::ChildCombinator
                | SelectorToken::AdjacentCombinator
        ) {
            has_component = true;
        }
    }

    has_component
}

fn simplecss_recovery_rule_body_end(stylesheet: &[u8], body_start: usize) -> Option<usize> {
    let mut cursor = body_start;
    let mut function_depth = 0usize;
    let mut nested_blocks = 0usize;

    while cursor < stylesheet.len() {
        if stylesheet[cursor..].starts_with(b"/*") {
            cursor = simplecss_comment_end(stylesheet, cursor)?;
            continue;
        }

        match stylesheet[cursor] {
            b'\'' | b'"' => cursor = simplecss_recovery_string_end(stylesheet, cursor)?,
            b'(' => {
                function_depth = function_depth.checked_add(1)?;
                cursor += 1;
            }
            b')' => {
                function_depth = function_depth.checked_sub(1)?;
                cursor += 1;
            }
            b'{' if function_depth == 0 => {
                nested_blocks = nested_blocks.checked_add(1)?;
                cursor += 1;
            }
            b'}' if function_depth == 0 && nested_blocks == 0 => return Some(cursor),
            b'}' if function_depth == 0 => {
                nested_blocks -= 1;
                cursor += 1;
            }
            _ => cursor += 1,
        }
    }

    None
}

fn simplecss_recovery_lexical_declaration_count(bytes: &[u8]) -> Option<usize> {
    let mut cursor = 0usize;
    let mut function_depth = 0usize;
    let mut declaration_count = 0usize;
    let mut current_declaration_has_content = false;

    while cursor < bytes.len() {
        if bytes[cursor..].starts_with(b"/*") {
            cursor = simplecss_comment_end(bytes, cursor)?;
            continue;
        }

        match bytes[cursor] {
            b'\'' | b'"' => {
                cursor = simplecss_recovery_string_end(bytes, cursor)?;
                current_declaration_has_content = true;
            }
            b'(' => {
                function_depth = function_depth.checked_add(1)?;
                current_declaration_has_content = true;
                cursor += 1;
            }
            b')' => {
                function_depth = function_depth.checked_sub(1)?;
                cursor += 1;
            }
            b';' if function_depth == 0 => {
                if current_declaration_has_content {
                    declaration_count = declaration_count.checked_add(1)?;
                } // cov:ignore: LLVM maps this block terminator without a counter.
                current_declaration_has_content = false;
                cursor += 1;
            }
            byte => {
                if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C') {
                    current_declaration_has_content = true;
                }
                cursor += 1;
            }
        }
    }

    if current_declaration_has_content {
        declaration_count = declaration_count.checked_add(1)?;
    }
    Some(declaration_count)
}

fn simplecss_recovery_declaration_tokens(body: &str) -> Option<(usize, bool)> {
    let bytes = body.as_bytes();
    let mut cursor = 0usize;
    let mut declaration_count = 0usize;

    for declaration in simplecss::DeclarationTokenizer::from(body) {
        let name_start = simplecss_recovery_source_offset(body, declaration.name)?;
        if !skip_simplecss_spaces_and_comments(bytes, &mut cursor) || cursor != name_start {
            return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces this before yielding.
        }
        cursor = simplecss_recovery_source_offset(body, declaration.value)?
            .checked_add(declaration.value.len())?;
        if !skip_simplecss_spaces_and_comments(bytes, &mut cursor) {
            return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces this before yielding.
        }

        if declaration.important {
            if bytes.get(cursor) != Some(&b'!') {
                return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces its important marker.
            }
            cursor += 1;
            if !skip_simplecss_spaces_and_comments(bytes, &mut cursor)
                || !bytes[cursor..].starts_with(b"important")
            {
                return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces its important marker.
            }
            cursor += b"important".len();
        } else if bytes.get(cursor) == Some(&b'!') {
            return Some((declaration_count, false));
        }

        if !skip_simplecss_spaces_and_comments(bytes, &mut cursor) {
            return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces this before yielding.
        }
        while bytes.get(cursor) == Some(&b';') {
            cursor += 1;
            if !skip_simplecss_spaces_and_comments(bytes, &mut cursor) {
                return Some((declaration_count, false)); // cov:ignore: Tokenizer enforces this before yielding.
            }
        }

        declaration_count = declaration_count.checked_add(1)?;
    }

    if !skip_simplecss_spaces_and_comments(bytes, &mut cursor) {
        return Some((declaration_count, false));
    }
    Some((declaration_count, cursor == bytes.len()))
}

fn simplecss_recovery_source_offset(source: &str, slice: &str) -> Option<usize> {
    let start = (slice.as_ptr() as usize).checked_sub(source.as_ptr() as usize)?;
    let end = start.checked_add(slice.len())?;
    (source.get(start..end)? == slice).then_some(start)
}

fn simplecss_recovery_string_end(bytes: &[u8], cursor: usize) -> Option<usize> {
    let quote = *bytes.get(cursor)?;
    let mut previous = quote;
    let mut end = cursor.checked_add(1)?;
    while let Some(byte) = bytes.get(end).copied() {
        if byte == quote && previous != b'\\' {
            return end.checked_add(1);
        }
        previous = byte;
        end += 1;
    }
    None
}

fn simplecss_has_block_delimiter(bytes: &[u8]) -> bool {
    bytes.iter().any(|byte| matches!(byte, b'{' | b'}'))
}

fn skip_simplecss_spaces_and_comments(bytes: &[u8], cursor: &mut usize) -> bool {
    loop {
        while bytes
            .get(*cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C'))
        {
            *cursor += 1;
        }
        if !bytes[*cursor..].starts_with(b"/*") {
            return true;
        }
        let Some(comment_end) = simplecss_comment_end(bytes, *cursor) else {
            *cursor = bytes.len();
            return false;
        };
        *cursor = comment_end;
    }
}

fn simplecss_comment_end(bytes: &[u8], cursor: usize) -> Option<usize> {
    let end = bytes
        .get(cursor + 2..)?
        .windows(2)
        .position(|pair| pair == b"*/")?;
    Some(cursor + 2 + end + 2)
}

fn simplecss_string_end(bytes: &[u8], cursor: usize) -> usize {
    let quote = bytes[cursor];
    let mut previous = quote;
    let mut end = cursor + 1;
    while let Some(byte) = bytes.get(end).copied() {
        if byte == quote && previous != b'\\' {
            return end + 1;
        }
        previous = byte;
        end += 1;
    }
    bytes.len()
}

fn simplecss_function_end(bytes: &[u8], cursor: usize) -> usize {
    bytes[cursor + 1..]
        .iter()
        .position(|byte| *byte == b')')
        .map_or(bytes.len(), |offset| cursor + offset + 2)
}

fn is_simplecss_name_start(byte: Option<u8>) -> bool {
    byte.is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_' || byte > 237)
}

fn skip_simplecss_at_rule(bytes: &[u8], cursor: usize) -> usize {
    let mut end = cursor + 1;
    while end < bytes.len() && !matches!(bytes[end], b';' | b'{') {
        end += 1;
    }
    match bytes.get(end) {
        Some(b';') => end + 1,
        Some(b'{') => {
            end += 1;
            let mut nested_blocks = 0usize;
            while end < bytes.len() {
                match bytes[end] {
                    b'{' => nested_blocks += 1,
                    b'}' if nested_blocks == 0 => return end + 1,
                    b'}' => nested_blocks -= 1,
                    _ => {}
                }
                end += 1;
            }
            end
        }
        _ => end,
    }
}

fn svg_style_has_css_type(node: roxmltree::Node<'_, '_>) -> bool {
    node.attribute("type").is_none_or(|mime| {
        mime.trim().is_empty()
            || mime
                .split(';')
                .next()
                .is_some_and(|essence| essence.trim().eq_ignore_ascii_case("text/css"))
    })
}

fn normalize_svg_css_types(
    source: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<String>, SvgError> {
    // Freeze selectors first so matching the original type attribute still works.
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let mut edits = Vec::new();
    for node in xml.descendants().filter(|node| node.has_tag_name("style")) {
        if svg_style_has_css_type(node)
            && let Some(attribute) = node.attribute_node("type")
            && attribute.value() != "text/css"
        {
            budget.bytes(8 + std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((attribute.range_value(), "text/css".to_owned()));
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    apply_selector_edits(source, edits, budget).map(Some)
}

fn preflight_initial_svg_selectors(xml: &roxmltree::Document<'_>) -> Result<(), SvgError> {
    let mut budget = InitialParseSelectorBudget::new();
    let mut selectors = Vec::new();
    let mut total_rules = 0usize;
    for node in xml.descendants().filter(|node| node.has_tag_name("style")) {
        if !svg_style_has_css_type(node) {
            continue;
        }
        let Some(stylesheet_text) = node.text() else {
            continue;
        };
        budget.charge_stylesheet_text(stylesheet_text)?;
        let stylesheet = css::parse(stylesheet_text);
        budget.charge_selectors(stylesheet.rules.len())?;
        total_rules = total_rules
            .checked_add(stylesheet.rules.len())
            .ok_or_else(initial_parse_selector_limit_error)?;
        budget.charge_stylesheet_sort_work(total_rules)?;
        selectors.extend(stylesheet.rules.into_iter().map(|rule| rule.selector));
    }
    // usvg expands same-document references even when no CSS selectors exist.
    if selectors.is_empty() && !xml.descendants().any(is_initial_svg_use) {
        return Ok(());
    }

    let mut id_map = HashMap::new();
    for node in xml.descendants() {
        budget.charge_work(1)?;
        if let Some(id) = node.attribute("id") {
            budget.charge_work(id.len())?;
            if !id_map.contains_key(id) {
                let id_storage_bytes = id
                    .len()
                    .checked_add(std::mem::size_of::<String>() * 2)
                    .ok_or_else(initial_parse_selector_limit_error)?;
                budget.charge_bytes(id_storage_bytes)?;
                id_map.insert(id.to_owned(), node);
            }
        }
    }

    let mut expanded_node_count = 0usize;
    preflight_svg_selector_children(
        xml.root(),
        xml.root(),
        1,
        &selectors,
        &id_map,
        &mut budget,
        &mut expanded_node_count,
    )
}

fn preflight_initial_svg_xml(source: &str) -> Result<(), SvgError> {
    preflight_initial_svg_xml_with_limits(
        source,
        MAX_INITIAL_PARSE_XML_BYTES,
        u64::from(MAX_INITIAL_PARSE_XML_NODES),
        MAX_INITIAL_PARSE_XML_DEPTH,
    )
}

fn preflight_initial_svg_xml_with_limits(
    source: &str,
    max_bytes: u64,
    max_nodes: u64,
    max_depth: usize,
) -> Result<(), SvgError> {
    let byte_len = source.len() as u64;
    if byte_len > max_bytes {
        return Err(SvgError::InputLimitExceeded {
            bytes: byte_len,
            limit: max_bytes,
        });
    }

    let bytes = source.as_bytes();
    for marker in *b"<=" {
        let mut occurrences = 0u64;
        for _ in bytes.iter().filter(|byte| **byte == marker) {
            occurrences = occurrences.saturating_add(1);
            if occurrences > max_nodes {
                return Err(SvgError::XmlPreallocationLimitExceeded {
                    marker: char::from(marker),
                    occurrences,
                    limit: max_nodes,
                });
            }
        }
    }

    let document_start = usize::from(bytes.starts_with(&[0xEF, 0xBB, 0xBF])) * 3;
    let mut cursor = document_start;
    let mut text_start = document_start;
    let mut depth = 0usize;
    let mut text_node_pending = false;
    let mut node_count = 1u64;
    if node_count > max_nodes {
        return Err(SvgError::XmlNodeLimitExceeded {
            nodes: node_count,
            limit: max_nodes,
        });
    }

    while cursor < bytes.len() {
        let Some(relative_start) = bytes[cursor..].iter().position(|byte| *byte == b'<') else {
            break;
        };
        let markup_start = cursor + relative_start;
        if markup_start > text_start && depth > 0 && !text_node_pending {
            charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
            text_node_pending = true;
        }
        cursor = markup_start;

        if bytes[cursor..].starts_with(b"<!--") {
            charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
            cursor = skip_xml_markup_until(bytes, cursor + 4, b"-->");
            text_start = cursor;
            text_node_pending = false;
            continue;
        }
        if bytes[cursor..].starts_with(b"<![CDATA[") {
            if depth > 0 && !text_node_pending {
                charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
                text_node_pending = true;
            }
            cursor = skip_xml_markup_until(bytes, cursor + 9, b"]]>");
            text_start = cursor;
            continue;
        }
        if bytes[cursor..].starts_with(b"<?") {
            let is_xml_declaration =
                cursor == document_start && bytes[cursor..].starts_with(b"<?xml ");
            if !is_xml_declaration {
                charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
            }
            cursor = skip_xml_markup_until(bytes, cursor + 2, b"?>");
            text_start = cursor;
            text_node_pending = false;
            continue;
        }
        if bytes[cursor..].starts_with(b"<!") {
            let end = scan_xml_markup_end(bytes, cursor + 2);
            if end == bytes.len() {
                break;
            }
            cursor = end + 1;
            text_start = cursor;
            text_node_pending = false;
            continue;
        }

        let closing = bytes.get(cursor + 1) == Some(&b'/');
        let name_start = cursor + usize::from(closing) + 1;
        if !bytes.get(name_start).is_some_and(|byte| {
            byte.is_ascii_alphabetic() || matches!(byte, b'_' | b':') || *byte >= 0x80
        }) {
            cursor += 1;
            continue;
        }

        let end = scan_xml_markup_end(bytes, name_start);
        if end == bytes.len() {
            break;
        }

        text_node_pending = false;
        if closing {
            depth = depth.saturating_sub(1);
        } else {
            charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
            let last_non_space = bytes[name_start..end]
                .iter()
                .rev()
                .find(|byte| !byte.is_ascii_whitespace());
            if last_non_space != Some(&b'/') {
                depth = depth
                    .checked_add(1)
                    .ok_or(SvgError::XmlDepthLimitExceeded {
                        depth: usize::MAX,
                        limit: max_depth,
                    })?;
                if depth > max_depth {
                    return Err(SvgError::XmlDepthLimitExceeded {
                        depth,
                        limit: max_depth,
                    });
                }
            }
        }

        cursor = end + 1;
        text_start = cursor;
    }

    if text_start < bytes.len() && depth > 0 && !text_node_pending {
        charge_initial_svg_xml_node(&mut node_count, max_nodes)?;
    }

    Ok(())
}

fn scan_xml_markup_end(bytes: &[u8], start: usize) -> usize {
    let mut quote = None;
    let mut cursor = start;
    while let Some(byte) = bytes.get(cursor).copied() {
        if let Some(quote_byte) = quote {
            if byte == quote_byte {
                quote = None;
            }
        } else {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => break,
                _ => {}
            }
        }
        cursor += 1;
    }
    cursor
}

fn charge_initial_svg_xml_node(count: &mut u64, limit: u64) -> Result<(), SvgError> {
    *count = count.checked_add(1).ok_or(SvgError::XmlNodeLimitExceeded {
        nodes: u64::MAX,
        limit,
    })?;
    if *count > limit {
        return Err(SvgError::XmlNodeLimitExceeded {
            nodes: *count,
            limit,
        });
    }
    Ok(())
}

fn skip_xml_markup_until(bytes: &[u8], start: usize, terminator: &[u8]) -> usize {
    bytes[start..]
        .windows(terminator.len())
        .position(|window| window == terminator)
        .map_or(bytes.len(), |offset| start + offset + terminator.len())
}

fn charge_initial_parse_node_count(count: &mut usize, limit: usize) -> Result<(), SvgError> {
    *count = count
        .checked_add(1)
        .ok_or_else(initial_parse_selector_limit_error)?;
    if *count > limit {
        return Err(initial_parse_selector_limit_error());
    }
    Ok(())
}

enum InitialSvgSelectorFrame<'a, 'input: 'a> {
    Visit {
        node: roxmltree::Node<'a, 'input>,
        origin: roxmltree::Node<'a, 'input>,
        depth: usize,
    },
    Children {
        origin: roxmltree::Node<'a, 'input>,
        depth: usize,
        children: roxmltree::Children<'a, 'input>,
    },
}

fn preflight_svg_selector_children<'a, 'input: 'a, 'css>(
    parent: roxmltree::Node<'a, 'input>,
    origin: roxmltree::Node<'a, 'input>,
    depth: usize,
    selectors: &[simplecss::Selector<'css>],
    id_map: &HashMap<String, roxmltree::Node<'a, 'input>>,
    budget: &mut InitialParseSelectorBudget,
    expanded_node_count: &mut usize,
) -> Result<(), SvgError> {
    let mut pending = vec![InitialSvgSelectorFrame::Children {
        origin,
        depth,
        children: parent.children(),
    }];

    while let Some(frame) = pending.pop() {
        let (node, origin, depth) = match frame {
            InitialSvgSelectorFrame::Children {
                origin,
                depth,
                mut children,
            } => {
                let Some(node) = children.next() else {
                    continue;
                };
                pending.push(InitialSvgSelectorFrame::Children {
                    origin,
                    depth,
                    children,
                });
                pending.push(InitialSvgSelectorFrame::Visit {
                    node,
                    origin,
                    depth,
                });
                continue;
            }
            InitialSvgSelectorFrame::Visit {
                node,
                origin,
                depth,
            } => (node, origin, depth),
        };

        if !node.is_element()
            || node
                .tag_name()
                .namespace()
                .is_some_and(|namespace| namespace != SVG_NAMESPACE)
        {
            continue;
        }

        let tag_name = node.tag_name().name();
        if tag_name == "style" {
            continue;
        }
        if depth > MAX_INITIAL_PARSE_XML_DEPTH {
            return Err(initial_parse_selector_limit_error());
        }

        charge_initial_parse_node_count(expanded_node_count, MAX_INITIAL_PARSE_EXPANDED_NODES)?;

        for selector in selectors {
            budget.charge_work(1)?;
            budgeted_selector_matches_with_budget(
                selector,
                node,
                &mut budget.remaining_work,
                initial_parse_selector_limit_error,
            )?;
        }

        if tag_name == "use" {
            let Some(link) = resolve_svg_use_reference(node, id_map) else {
                continue;
            };
            if link == node || link == origin {
                continue;
            }
            if svg_use_expansion_is_recursive(node, link, id_map, budget)? {
                continue;
            }
            pending.push(InitialSvgSelectorFrame::Visit {
                node: link,
                origin: node,
                depth: depth + 1,
            });
            continue;
        }

        pending.push(InitialSvgSelectorFrame::Children {
            origin,
            depth: depth + 1,
            children: node.children(),
        });
    }

    Ok(())
}

fn resolve_svg_use_reference<'a, 'input: 'a>(
    node: roxmltree::Node<'a, 'input>,
    id_map: &HashMap<String, roxmltree::Node<'a, 'input>>,
) -> Option<roxmltree::Node<'a, 'input>> {
    let link_value = node
        .attributes()
        .find(|attribute| attribute.name() == "href" && attribute.namespace().is_none())
        .or_else(|| {
            node.attributes().find(|attribute| {
                attribute.name() == "href" && attribute.namespace() == Some(XLINK_NAMESPACE)
            })
        })
        .map(|attribute| attribute.value())?;
    let link_id = svgtypes::IRI::from_str(link_value).ok()?.0;
    id_map.get(link_id).copied()
}

fn is_initial_svg_use(node: roxmltree::Node<'_, '_>) -> bool {
    let tag_name = node.tag_name();
    tag_name.name() == "use"
        && match tag_name.namespace() {
            None => true,
            Some(namespace) => namespace == SVG_NAMESPACE,
        }
}

fn svg_use_expansion_is_recursive<'a, 'input: 'a>(
    use_node: roxmltree::Node<'a, 'input>,
    link: roxmltree::Node<'a, 'input>,
    id_map: &HashMap<String, roxmltree::Node<'a, 'input>>,
    budget: &mut InitialParseSelectorBudget,
) -> Result<bool, SvgError> {
    for link_child in link.descendants().skip(1) {
        budget.charge_work(1)?;
        // usvg's own recursion test looks only at `use` elements in the SVG
        // namespace, though it expands a `use` in no namespace as well. A
        // nested `use` in no namespace therefore never stops usvg from
        // expanding `link`, and must not stop this walk from charging it.
        if link_child.has_tag_name((SVG_NAMESPACE, "use"))
            && resolve_svg_use_reference(link_child, id_map)
                .is_some_and(|nested_link| nested_link == use_node || nested_link == link)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn without_svg11_public_doctype(source: &str) -> Result<std::borrow::Cow<'_, str>, SvgError> {
    const DECLARATION: &str = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">"#;
    let Some(start) = doctype_declaration_start(source) else {
        return Ok(std::borrow::Cow::Borrowed(source));
    };
    if !source[start..].starts_with(DECLARATION) {
        return Err(SvgError::UnsupportedDoctype);
    }
    let end = start + DECLARATION.len();
    if doctype_declaration_start(&source[end..]).is_some() {
        return Err(SvgError::UnsupportedDoctype);
    }
    let mut normalized = source[..start].to_owned();
    normalized.push_str(&source[end..]);
    Ok(std::borrow::Cow::Owned(normalized))
}

fn doctype_declaration_start(source: &str) -> Option<usize> {
    let mut cursor = 0;
    while let Some(relative) = source[cursor..].find("<") {
        let start = cursor + relative;
        let remaining = &source[start..];
        if let Some(comment) = remaining.strip_prefix("<!--") {
            cursor = start + 4 + comment.find("-->").map_or(comment.len(), |end| end + 3);
            continue;
        }
        if let Some(cdata) = remaining.strip_prefix("<![CDATA[") {
            cursor = start + 9 + cdata.find("]]>").map_or(cdata.len(), |end| end + 3);
            continue;
        }
        if let Some(processing_instruction) = remaining.strip_prefix("<?") {
            cursor = start
                + 2
                + processing_instruction
                    .find("?>")
                    .map_or(processing_instruction.len(), |end| end + 2);
            continue;
        }
        if remaining.starts_with("<!DOCTYPE")
            && remaining
                .as_bytes()
                .get("<!DOCTYPE".len())
                .is_some_and(u8::is_ascii_whitespace)
        {
            return Some(start);
        }
        cursor = start + 1;
    }
    None
}

/// Rejects the `<image>` references that `access` does not allow, and says
/// whether any other than a fragment remains.
fn check_image_references(
    root: roxmltree::Node<'_, '_>,
    access: SvgImageAccess,
) -> Result<bool, SvgError> {
    let mut has_images = false;
    for node in root.descendants().filter(|node| node.is_element()) {
        // The source resolves every URL against the page, so a base of the
        // document's own would send a request to a place the page never named.
        if access == SvgImageAccess::Any
            && node
                .attribute((XML_NAMESPACE, "base"))
                .is_some_and(|base| !base.trim().is_empty())
        {
            return Err(SvgError::ExternalReference);
        }
        if node.tag_name().name() != "image"
            || node
                .tag_name()
                .namespace()
                .is_some_and(|namespace| namespace != SVG_NAMESPACE)
        {
            continue;
        }

        // `usvg` keeps whichever `href` comes last among those in the
        // namespaces it reads, so every one of them must be allowed.
        for href in reference_graph::usvg_attributes(node, "href")
            .map(str::trim)
            .filter(|href| !href.starts_with('#'))
        {
            if !access.allows(href) {
                return Err(SvgError::ExternalReference);
            }
            has_images = true;
        }
    }
    Ok(has_images)
}

/// Most elements, primitives and what they hold, a `<filter>` may have.
/// `usvg` checks every name a primitive uses against all the primitives
/// before it, so reading a filter takes time that grows with the square of its
/// size, once for each element that uses it.
const MAX_FILTER_ELEMENTS: usize = 128;

/// Whether `node` is an element that `usvg` reads as SVG: one in the SVG
/// namespace, or in none.
fn is_svg_element(node: roxmltree::Node<'_, '_>) -> bool {
    node.is_element()
        && node
            .tag_name()
            .namespace()
            .is_none_or(|namespace| namespace == SVG_NAMESPACE)
}

/// Rejects the filters that `usvg` cannot be trusted to read: a `<filter>` with
/// more elements than [`MAX_FILTER_ELEMENTS`], and an `feImage` that refers to
/// an element of the document.
fn check_filters(root: roxmltree::Node<'_, '_>) -> Result<(), SvgError> {
    for node in root.descendants().filter(|node| is_svg_element(*node)) {
        match node.tag_name().name() {
            "filter" => {
                check_filter_size(node)?;
                check_primitive_subregions(node)?;
            }
            "feImage" => check_fe_image_target(node)?,
            _ => {}
        }
    }
    Ok(())
}

/// The largest number a filter primitive may write in its `x`, `y`, `width` or
/// `height`. `usvg` multiplies the number by the size of the filter region or
/// of the bounding box when the primitive's units are `objectBoundingBox`,
/// and unwraps a result that overflows `f32`. This keeps the product finite
/// for any region and box of ordinary size, which is all a picture needs. A
/// box so large that it overflows by itself is refused by the unwind guard
/// around the parse in `parse_tree_with`.
const MAX_SUBREGION_NUMBER: f64 = 1e18;

/// Rejects `filter` when a primitive of it writes a subregion number beyond
/// [`MAX_SUBREGION_NUMBER`], before `usvg` reads it. A value that `usvg` does
/// not read as a length is left alone, as it is left out there.
fn check_primitive_subregions(filter: roxmltree::Node<'_, '_>) -> Result<(), SvgError> {
    use std::str::FromStr;

    for primitive in filter
        .children()
        .filter(|child| is_svg_element(*child) && child.tag_name().name().starts_with("fe"))
    {
        for name in ["x", "y", "width", "height"] {
            let Some(length) = primitive
                .attribute(name)
                .and_then(|value| svgtypes::Length::from_str(value).ok())
            else {
                continue;
            };
            if length.number.abs() > MAX_SUBREGION_NUMBER {
                return Err(SvgError::FilterLimitExceeded {
                    budget: SvgFilterBudget::SubregionNumber,
                    requested: length.number.abs() as u64,
                    limit: MAX_SUBREGION_NUMBER as u64,
                });
            }
        }
    }
    Ok(())
}

/// Rejects `filter` when it has more elements than [`MAX_FILTER_ELEMENTS`],
/// before `usvg` reads it.
fn check_filter_size(filter: roxmltree::Node<'_, '_>) -> Result<(), SvgError> {
    let elements = || {
        filter
            .descendants()
            .skip(1)
            .filter(roxmltree::Node::is_element)
    };
    // Counting stops past the limit, so a chain of nested filters costs no
    // more than the filters do.
    if elements().take(MAX_FILTER_ELEMENTS + 1).count() > MAX_FILTER_ELEMENTS {
        return Err(SvgError::FilterLimitExceeded {
            budget: SvgFilterBudget::Elements,
            requested: elements().count() as u64,
            limit: MAX_FILTER_ELEMENTS as u64,
        });
    }
    Ok(())
}

/// Rejects an `feImage` that refers to an element of the document. `usvg`
/// breaks a filter whose picture uses that same filter, but a cycle through two
/// filters overflows its stack while it reads them, and finding such a cycle
/// takes the cascade, which only `usvg` applies.
fn check_fe_image_target(fe_image: roxmltree::Node<'_, '_>) -> Result<(), SvgError> {
    // `usvg` keeps whichever `href` of the namespaces it reads comes last, so
    // any of them may be the one that counts.
    let refers_to_element =
        reference_graph::usvg_attributes(fe_image, "href").any(|href| href.trim().starts_with('#'));
    if refers_to_element {
        return Err(SvgError::InvalidDocument(
            "an feImage that refers to an element of the document is not supported".to_owned(),
        ));
    }
    Ok(())
}

/// Whether `href` is a `data:` URL, whose scheme is case-insensitive.
pub(crate) fn is_data_url(href: &str) -> bool {
    href.get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

fn reject_exported_external_references(source: &str) -> Result<(), SvgError> {
    let mut budget = SelectorFreezeBudget::new();
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    // The end of the last outermost style element, in source bytes.
    let mut outer_style_end = 0;
    for node in xml.descendants() {
        if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            return Err(SvgError::ExternalReference);
        }
        if !node.is_element() {
            continue;
        }
        let navigation_link = node.tag_name().name() == "a"
            && node
                .tag_name()
                .namespace()
                .is_none_or(|ns| ns == SVG_NAMESPACE);
        for attribute in node.attributes() {
            if matches!(attribute.name(), "href" | "src")
                && !(navigation_link && attribute.name() == "href")
                && !attribute.value().trim().starts_with('#')
            {
                return Err(SvgError::ExternalReference);
            }
            if attribute.namespace() == Some(XML_NAMESPACE)
                && attribute.name() == "base"
                && !attribute.value().trim().is_empty()
            {
                return Err(SvgError::ExternalReference);
            }
            if matches!(
                attribute.name(),
                "style"
                    | "fill"
                    | "stroke"
                    | "filter"
                    | "clip-path"
                    | "mask"
                    | "cursor"
                    | "marker"
                    | "marker-start"
                    | "marker-mid"
                    | "marker-end"
            ) {
                reject_external_css_references(attribute.value())?;
            }
        }
        if node.tag_name().name() == "style" {
            // usvg reads a stylesheet as `node.text()`, only the first child
            // and only when it is text. Other consumers read the child text
            // or the whole text content, which a child element or comment
            // can split differently, so each reading is checked.
            reject_external_css_references(node.text().unwrap_or_default())?;
            let child_text = node
                .children()
                .filter(|child| child.is_text())
                .filter_map(|child| child.text())
                .collect::<String>();
            reject_external_css_references(&child_text)?;
            // The text content of a style element nested in another one is
            // part of the outer one's, so each text node is joined once.
            if node.range().start >= outer_style_end {
                outer_style_end = node.range().end;
                let text_content = node
                    .descendants()
                    .filter_map(|child| child.is_text().then(|| child.text()).flatten())
                    .collect::<String>();
                reject_external_css_references(&text_content)?;
            }
        }
    }
    Ok(())
}

/// Deepest nesting of CSS blocks and functions that the resource-reference
/// scan reads and that a rewritten inline style keeps. Each level costs a
/// stack frame, and a source can nest without limit.
const MAX_CSS_NESTING: usize = 64;

fn reject_external_css_references(source: &str) -> Result<(), SvgError> {
    let mut input = cssparser::ParserInput::new(source);
    let mut parser = cssparser::Parser::new(&mut input);
    reject_external_css_tokens(&mut parser, 0, false).map_err(|error| match error.kind {
        cssparser::ParseErrorKind::Custom(error) => error,
        cssparser::ParseErrorKind::Basic(error) => {
            SvgError::InvalidDocument(format!("invalid SVG CSS resource reference: {error:?}"))
        }
    })
}

/// Rejects every non-fragment URL in `input`.
///
/// `in_image_set` is true directly inside `image-set()` or
/// `-webkit-image-set()`, whose bare `<string>` arguments are URLs
/// (CSS Images 4 §2.2).
/// Whether a CSS URL names no resource or only a fragment of this document.
/// URL parsing strips leading and trailing C0 controls and spaces, but not
/// other whitespace.
fn is_local_css_url(url: &str) -> bool {
    let url = url.trim_matches(|c: char| c <= ' ');
    url.is_empty() || url.starts_with('#')
}

fn reject_external_css_tokens<'i>(
    input: &mut cssparser::Parser<'i, '_>,
    depth: usize,
    in_image_set: bool,
) -> Result<(), cssparser::ParseError<'i, SvgError>> {
    if depth >= MAX_CSS_NESTING {
        return Err(input.new_custom_error(SvgError::InvalidDocument(
            "SVG CSS resource reference nesting limit exceeded".into(),
        )));
    }
    while let Ok(token) = input.next().cloned() {
        match token {
            cssparser::Token::AtKeyword(name) if name.eq_ignore_ascii_case("import") => {
                return Err(input.new_custom_error(SvgError::ExternalReference));
            }
            cssparser::Token::UnquotedUrl(url) | cssparser::Token::BadUrl(url)
                if !is_local_css_url(&url) =>
            {
                return Err(input.new_custom_error(SvgError::ExternalReference));
            }
            cssparser::Token::QuotedString(url) if in_image_set && !is_local_css_url(&url) => {
                return Err(input.new_custom_error(SvgError::ExternalReference));
            }
            // `src()` takes the same `<string>` argument as quoted `url()`
            // (CSS Values 4 §4.5).
            cssparser::Token::Function(name)
                if name.eq_ignore_ascii_case("url") || name.eq_ignore_ascii_case("src") =>
            {
                input.parse_nested_block(|nested| {
                    let url = nested.expect_string_cloned()?;
                    if !is_local_css_url(&url) {
                        return Err(nested.new_custom_error(SvgError::ExternalReference));
                    }
                    // `<url-modifier>*`: identifiers and functions.
                    while let Ok(token) = nested.next() {
                        match token {
                            cssparser::Token::Ident(_) => {}
                            cssparser::Token::Function(_) => {
                                nested.parse_nested_block(|modifier| {
                                    reject_external_css_tokens(modifier, depth + 1, false)
                                })?
                            }
                            token => {
                                let token = token.clone();
                                return Err(nested.new_unexpected_token_error(token));
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            cssparser::Token::Function(name) => {
                let image_set = name.eq_ignore_ascii_case("image-set")
                    || name.eq_ignore_ascii_case("-webkit-image-set");
                input.parse_nested_block(|nested| {
                    reject_external_css_tokens(nested, depth + 1, image_set)
                })?;
            }
            cssparser::Token::ParenthesisBlock
            | cssparser::Token::SquareBracketBlock
            | cssparser::Token::CurlyBracketBlock => {
                input.parse_nested_block(|nested| {
                    reject_external_css_tokens(nested, depth + 1, false)
                })?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn intrinsic_size(root: roxmltree::Node<'_, '_>) -> SvgIntrinsicSize {
    let width = root.attribute("width").and_then(parse_absolute_length);
    let height = root.attribute("height").and_then(parse_absolute_length);
    let view_box_ratio = root.attribute("viewBox").and_then(parse_view_box_ratio);
    let aspect_ratio = match (width, height) {
        (Some(width), Some(height)) => positive_ratio(width, height),
        _ => view_box_ratio,
    };

    SvgIntrinsicSize {
        width,
        height,
        aspect_ratio,
    }
}

/// Parses an SVG root `width`/`height` as a `<number>` or an absolute
/// `<length>` in CSS px, rejecting anything the CSS tokenizer does not read
/// as exactly one such token (so `10 px` and `10.px` are not lengths).
fn parse_absolute_length(value: &str) -> Option<f32> {
    let mut input = cssparser::ParserInput::new(value);
    let mut parser = cssparser::Parser::new(&mut input);
    let (number, factor) = match parser.next().ok()? {
        cssparser::Token::Number { value, .. } => (*value, 1.0_f64),
        cssparser::Token::Dimension { value, unit, .. } => (*value, absolute_length_unit_px(unit)?),
        _ => return None,
    };
    parser.expect_exhausted().ok()?;
    let length = f64::from(number) * factor;
    if !length.is_finite() || length <= 0.0 || length > f32::MAX as f64 {
        return None;
    }
    Some(length as f32)
}

/// The size of one absolute length `unit` in CSS px.
fn absolute_length_unit_px(unit: &str) -> Option<f64> {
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

fn parse_view_box_ratio(value: &str) -> Option<f32> {
    let mut values = value
        .split(|character: char| character.is_ascii_whitespace() || character == ',')
        .filter(|part| !part.is_empty())
        .map(str::parse::<f32>);
    let x = values.next()?.ok()?;
    let y = values.next()?.ok()?;
    let width = values.next()?.ok()?;
    let height = values.next()?.ok()?;
    if values.next().is_some() || !x.is_finite() || !y.is_finite() {
        return None;
    }
    positive_ratio(width, height)
}

fn positive_ratio(width: f32, height: f32) -> Option<f32> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ratio = width / height;
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

fn viewport_matches_size(size: (f32, f32), width: f32, height: f32, has_view_box: bool) -> bool {
    let requested_width = f64::from(width);
    let requested_height = f64::from(height);
    let source_width = f64::from(size.0);
    let source_height = f64::from(size.1);
    if !has_view_box {
        return (requested_width - source_width).abs() <= source_width.max(1.0) * 1.0e-6
            && (requested_height - source_height).abs() <= source_height.max(1.0) * 1.0e-6;
    }
    let first = requested_width * source_height;
    let second = requested_height * source_width;
    (first - second).abs() <= first.max(second).max(1.0) * 1.0e-6
}

fn with_root_viewport_size(source: &str, width: f32, height: f32) -> Result<String, SvgError> {
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let root = xml.root_element();
    let width_value = format!("{width}px");
    let height_value = format!("{height}px");
    let declarations = format!("width:{width_value}!important;height:{height_value}!important");
    let style_value = root.attribute("style").map_or_else(
        || declarations.clone(),
        |style| {
            let retained = strip_inline_style_properties(style, &["width", "height"]);
            append_inline_declarations(&retained, &declarations)
        },
    );
    let mut edits = Vec::<(Range<usize>, String)>::new();
    let mut inserted_attributes = String::new();

    for (name, value) in [("width", width_value), ("height", height_value)] {
        if let Some(attribute) = root.attributes().find(|attribute| attribute.name() == name) {
            edits.push((attribute.range(), format!("{name}=\"{value}\"")));
        } else {
            inserted_attributes.push_str(&format!(" {name}=\"{value}\""));
        }
    }

    if let Some(attribute) = root
        .attributes()
        .find(|attribute| attribute.name() == "style")
    {
        edits.push((
            attribute.range(),
            format!("style=\"{}\"", escape_xml_attribute(&style_value)),
        ));
    } else {
        inserted_attributes.push_str(&format!(
            " style=\"{}\"",
            escape_xml_attribute(&style_value)
        ));
    }

    if !inserted_attributes.is_empty() {
        let start = root.range().start;
        let end = root_start_tag_end(source, start)
            .ok_or_else(|| SvgError::InvalidDocument("unterminated SVG root tag".to_owned()))?;
        let insertion = if end > start && source.as_bytes()[end - 1] == b'/' {
            end - 1
        } else {
            end
        };
        edits.push((insertion..insertion, inserted_attributes));
    }

    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut result = source.to_owned();
    for (range, replacement) in edits {
        result.replace_range(range, &replacement);
    }
    Ok(result)
}

fn normalize_svg_font_shorthands(
    source: &str,
    rewrite_stylesheets: bool,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let mut edits = Vec::new();
    for node in xml
        .root_element()
        .descendants()
        .filter(|node| node.is_element())
    {
        if let Some(attribute) = node.attribute_node("style")
            && let Some(style) = expand_font_shorthands(attribute.value(), false, budget)?
        {
            let escaped = escape_xml_attribute(&style);
            edits.push((attribute.range(), format!("style=\"{escaped}\"")));
        }
        if rewrite_stylesheets && node.tag_name().name() == "style" {
            for child in node.children().filter(|child| child.is_text()) {
                if let Some(style) =
                    expand_font_shorthands(child.text().unwrap_or(""), true, budget)?
                {
                    edits.push((child.range(), escape_xml_text(&style)));
                }
            }
        }
    }
    apply_selector_edits(source, edits, budget)
}

fn expand_font_shorthands(
    source: &str,
    stylesheet: bool,
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<String>, SvgError> {
    budget.bytes(
        source
            .len()
            .checked_mul(8)
            .ok_or_else(selector_freeze_limit_error)?, // cov:ignore: The shared rewrite budget bounds source to 32 MiB, far below usize multiplication overflow.
    )?;
    let sheet;
    let declarations = if stylesheet {
        sheet = css::parse(source);
        sheet
            .rules
            .iter()
            .flat_map(|rule| rule.declarations.iter().copied())
            .collect::<Vec<_>>()
    } else {
        simplecss::DeclarationTokenizer::from(source).collect::<Vec<_>>()
    };
    let mut edits = Vec::new();
    for declaration in declarations
        .into_iter()
        .filter(|declaration| declaration.name.eq_ignore_ascii_case("font"))
    {
        let Ok(font) = svgtypes::FontShorthand::from_str(declaration.value) else {
            continue;
        };
        let offset = source_slice_offset(source, declaration.name);
        let exceeded = Cell::new(false);
        let mut input = cssparser::ParserInput::new(&source[offset..]);
        let mut parser = cssparser::Parser::new(&mut input);
        let mut declaration_parser = CssDeclarationSourceParser {
            source,
            budget,
            budget_exceeded: &exceeded,
        };
        let parsed = cssparser::RuleBodyParser::new(&mut parser, &mut declaration_parser)
            .next()
            .and_then(Result::ok)
            .ok_or_else(selector_freeze_limit_error)?;
        let important = if declaration.important {
            " !important"
        } else {
            ""
        };
        let properties = [
            ("font-style", font.font_style.unwrap_or("normal")),
            ("font-variant", font.font_variant.unwrap_or("normal")),
            ("font-weight", font.font_weight.unwrap_or("normal")),
            ("font-stretch", font.font_stretch.unwrap_or("normal")),
            ("line-height", "normal"),
            ("font-size-adjust", "none"),
            ("font-kerning", "auto"),
            ("font-variant-caps", "normal"),
            ("font-variant-ligatures", "normal"),
            ("font-variant-numeric", "normal"),
            ("font-variant-east-asian", "normal"),
            ("font-variant-position", "normal"),
            ("font-size", font.font_size),
            ("font-family", font.font_family),
        ];
        budget.bytes(
            declaration
                .value
                .len()
                .checked_add(1024)
                .ok_or_else(selector_freeze_limit_error)?, // cov:ignore: A declaration is a slice of budget-bounded source, so adding 1024 cannot overflow usize.
        )?;
        let replacement = properties
            .iter()
            .map(|(name, value)| format!("{name}:{value}{important}"))
            .collect::<Vec<_>>()
            .join(";");
        edits.push((parsed.range, replacement));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    apply_selector_edits(source, edits, budget).map(Some)
}

fn valid_root_font(size: f32, family: &str) -> bool {
    if !size.is_finite() || size < 0.0 {
        return false;
    }
    let mut input = cssparser::ParserInput::new(family);
    let mut parser = cssparser::Parser::new(&mut input);
    let mut has_name = false;
    let mut quoted = false;
    while let Ok(token) = parser.next() {
        match token {
            cssparser::Token::Ident(_) if !quoted => has_name = true,
            cssparser::Token::QuotedString(_) if !has_name => {
                has_name = true;
                quoted = true;
            }
            cssparser::Token::Comma if has_name => {
                has_name = false;
                quoted = false;
            }
            _ => return false,
        }
    }
    has_name
}

#[allow(clippy::too_many_arguments)]
fn with_root_style_overrides(
    source: &str,
    inherited_root_opacity: f32,
    neutralize_root_opacity: bool,
    host_controls_root_background: bool,
    host_controls_root_filter: bool,
    source_style: SourceRootStyle<'_>,
    rewrite_stylesheets: bool,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    let SourceRootStyle {
        color: root_color,
        font: root_font,
        font_face,
        visible,
        ..
    } = source_style;
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let root = xml.root_element();
    let mut edits = Vec::<(Range<usize>, String)>::new();
    let mut inserted_root_attributes = String::new();

    let mut root_style_properties = Vec::new();
    let mut stylesheet_properties = Vec::new();
    if neutralize_root_opacity {
        root_style_properties.push("opacity");
    }
    if root_color.is_some() {
        root_style_properties.push("color");
        stylesheet_properties.push("color");
        if let Some(attribute) = root.attribute_node("color") {
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((attribute.range(), String::new()));
        }
    }
    if root_font.is_some() {
        root_style_properties.extend(["font-size", "font-family"]);
        stylesheet_properties.extend(["font-size", "font-family"]);
        for attribute in root
            .attributes()
            .filter(|attribute| matches!(attribute.name(), "font-size" | "font-family"))
        {
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((attribute.range(), String::new()));
        }
    }
    if font_face.is_some() {
        root_style_properties.extend(["font-weight", "font-style"]);
        stylesheet_properties.extend(["font-weight", "font-style"]);
    }
    if visible.is_some() {
        root_style_properties.push("visibility");
        stylesheet_properties.push("visibility");
    }
    for attribute in root.attributes().filter(|attribute| {
        (font_face.is_some() && matches!(attribute.name(), "font-weight" | "font-style"))
            || (visible.is_some() && attribute.name() == "visibility")
    }) {
        budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
        edits.push((attribute.range(), String::new()));
    }
    if host_controls_root_filter {
        root_style_properties.push("filter");
        stylesheet_properties.push("filter");
        if let Some(attribute) = root.attribute_node("filter") {
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((attribute.range(), String::new()));
        }
    }
    if host_controls_root_background {
        root_style_properties.extend(["background-color", "background"]);
        stylesheet_properties.extend(["background-color", "background"]);
        for attribute in root.attributes().filter(|attribute| {
            attribute.name() == "background-color" || attribute.name() == "background"
        }) {
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((attribute.range(), String::new()));
        }
    }

    if !root_style_properties.is_empty() {
        let existing_style = root.attribute("style");
        if let Some(style) = existing_style {
            budget.bytes(
                style
                    .len()
                    .checked_mul(8)
                    .ok_or_else(selector_freeze_limit_error)?,
            )?;
        }
        let retained = existing_style.map_or_else(String::new, |style| {
            strip_inline_style_properties(style, &root_style_properties)
        });
        let mut style_value = if neutralize_root_opacity {
            append_inline_declarations(&retained, &format!("opacity:{inherited_root_opacity}"))
        } else {
            retained
        };
        if let Some([red, green, blue, alpha]) = root_color {
            style_value = append_inline_declarations(
                &style_value,
                &format!(
                    "color:rgba({red},{green},{blue},{:.6})",
                    f32::from(alpha) / 255.0
                ),
            );
        }
        if let Some((size, family)) = root_font {
            budget.bytes(
                family
                    .len()
                    .checked_add(128)
                    .ok_or_else(selector_freeze_limit_error)?,
            )?;
            style_value = append_inline_declarations(
                &style_value,
                &format!("font-size:{size}px;font-family:{family}"),
            );
        }
        if let Some((weight, style)) = font_face {
            style_value = append_inline_declarations(
                &style_value,
                &format!(
                    "font-weight:{weight};font-style:{}",
                    style.to_ascii_lowercase()
                ),
            );
        }
        if let Some(visible) = visible {
            style_value = append_inline_declarations(
                &style_value,
                if visible {
                    "visibility:visible"
                } else {
                    "visibility:hidden"
                },
            );
        }
        let escaped_bytes = xml_attribute_escape_allocation_bytes(&style_value)?;
        budget.bytes(escaped_bytes)?;
        let escaped_style_value = escape_xml_attribute(&style_value);
        if let Some(attribute) = root
            .attributes()
            .find(|attribute| attribute.name() == "style")
        {
            let replacement_len = escaped_style_value
                .len()
                .checked_add(7)
                .ok_or_else(selector_freeze_limit_error)?;
            budget.bytes(
                replacement_len
                    .checked_add(2 * std::mem::size_of::<(Range<usize>, String)>())
                    .ok_or_else(selector_freeze_limit_error)?,
            )?;
            edits.push((
                attribute.range(),
                format!("style=\"{escaped_style_value}\""),
            ));
        } else if neutralize_root_opacity
            || root_color.is_some()
            || root_font.is_some()
            || visible.is_some()
        {
            let attribute_len = escaped_style_value
                .len()
                .checked_add(8)
                .ok_or_else(selector_freeze_limit_error)?;
            budget.bytes(attribute_len)?;
            inserted_root_attributes.push_str(" style=\"");
            inserted_root_attributes.push_str(&escaped_style_value);
            inserted_root_attributes.push('"');
        }
    }

    let scope_attribute = unique_scope_attribute(source, budget)?;
    let mut has_scoped_stylesheet_properties = false;
    for node in root.descendants().filter(|node| {
        rewrite_stylesheets && node.is_element() && node.tag_name().name() == "style"
    }) {
        if node
            .attribute("type")
            .is_some_and(|value| value != "text/css")
        {
            continue;
        }
        let stylesheet_text_len = node
            .children()
            .filter(|child| child.is_text())
            .filter_map(|child| child.text())
            .try_fold(0usize, |length, text| {
                length
                    .checked_add(text.len())
                    .ok_or_else(selector_freeze_limit_error)
            })?;
        budget.bytes(
            stylesheet_text_len
                .checked_add(2 * std::mem::size_of::<String>())
                .ok_or_else(selector_freeze_limit_error)?,
        )?;
        let mut stylesheet_text = String::with_capacity(stylesheet_text_len);
        for text in node
            .children()
            .filter(|child| child.is_text())
            .filter_map(|child| child.text())
        {
            stylesheet_text.push_str(text);
        }
        if stylesheet_text.is_empty() {
            continue;
        }
        let Some(rewritten) = scope_stylesheet_properties(
            &stylesheet_text,
            &scope_attribute,
            &stylesheet_properties,
            budget,
        )?
        else {
            continue;
        };
        has_scoped_stylesheet_properties = true;
        let content_range = xml_element_content_range(source, node).ok_or_else(|| {
            SvgError::InvalidDocument("unterminated SVG style element".to_owned())
        })?;
        budget.bytes(xml_text_escape_allocation_bytes(&rewritten)?)?;
        let escaped = escape_xml_text(&rewritten);
        budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
        edits.push((content_range, escaped));
    }

    if has_scoped_stylesheet_properties {
        for descendant in root.descendants().filter(|node| node.is_element()) {
            if descendant == root {
                continue;
            }
            let start = descendant.range().start;
            let end = root_start_tag_end(source, start).ok_or_else(|| {
                SvgError::InvalidDocument("unterminated SVG element tag".to_owned())
            })?;
            let insertion = if end > start && source.as_bytes()[end - 1] == b'/' {
                end - 1
            } else {
                end
            };
            SelectorFreezeBudget::consume(&mut budget.matches, 1)?;
            let insertion_text_len = scope_attribute
                .len()
                .checked_add(4)
                .ok_or_else(selector_freeze_limit_error)?;
            budget.bytes(
                insertion_text_len
                    .checked_add(2 * std::mem::size_of::<(Range<usize>, String)>())
                    .ok_or_else(selector_freeze_limit_error)?,
            )?;
            edits.push((insertion..insertion, format!(" {scope_attribute}=\"\"")));
        }
    }

    if !inserted_root_attributes.is_empty() {
        let start = root.range().start;
        let end = root_start_tag_end(source, start)
            .ok_or_else(|| SvgError::InvalidDocument("unterminated SVG root tag".to_owned()))?;
        let insertion = if end > start && source.as_bytes()[end - 1] == b'/' {
            end - 1
        } else {
            end
        };
        budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
        edits.push((insertion..insertion, inserted_root_attributes));
    }

    apply_selector_edits(source, edits, budget)
}

fn with_element_style_overrides(
    source: &str,
    elements: &[SvgElementStyle<'_>],
    rewrite_stylesheets: bool,
    budget: &mut SelectorFreezeBudget,
    transforms: &mut transform_box::DeclaredTransforms,
) -> Result<String, SvgError> {
    // The painting properties are the only ones the root may take here; its
    // color, font, visibility and opacity go through the root style.
    const PAINTING_PROPERTIES: &[&str] = &[
        "fill",
        "stroke",
        "fill-opacity",
        "stroke-opacity",
        "stroke-width",
        "fill-rule",
        "clip-rule",
        "stroke-linecap",
        "stroke-linejoin",
        "stroke-miterlimit",
        "stroke-dasharray",
        "stroke-dashoffset",
    ];
    const OTHER_PROPERTIES: &[&str] = &[
        "color",
        "display",
        "opacity",
        "visibility",
        "font-size",
        "font-family",
        "font-weight",
        "font-style",
        "clip-path",
    ];
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let tags: Vec<_> = xml
        .descendants()
        .filter(|node| node.is_element())
        .map(|node| {
            let name = node.tag_name();
            (name.namespace() == Some(SVG_NAMESPACE)).then(|| name.name())
        })
        .collect();
    let element_count = tags.len();
    SelectorFreezeBudget::consume(&mut budget.checks, element_count)?;
    let mut overrides = BTreeMap::new();
    let mut scopes = BTreeMap::<String, (String, BTreeSet<usize>, bool)>::new();
    for element in elements {
        budget.bytes(
            element
                .declarations
                .len()
                .saturating_mul(8)
                .saturating_add(256),
        )?;
        if element.element_index >= element_count {
            return Err(SvgError::InvalidDocument(
                "invalid SVG descendant style index".into(),
            ));
        }
        let exceeded = Cell::new(false);
        let mut input = cssparser::ParserInput::new(element.declarations);
        let mut parser = cssparser::Parser::new(&mut input);
        let mut declaration_parser = CssDeclarationSourceParser {
            source: element.declarations,
            budget,
            budget_exceeded: &exceeded,
        };
        let mut keys = BTreeSet::new();
        // The geometry properties that the element takes as CSS: the others are
        // left out, as a browser applies them to nothing.
        let shape_properties = tags[element.element_index]
            .map(filter_source::geometry_properties)
            .unwrap_or_default();
        let mut kept = String::new();
        let mut left_out = false;
        let mut scoped = BTreeSet::new();
        for declaration in cssparser::RuleBodyParser::new(&mut parser, &mut declaration_parser) {
            let declaration = declaration.map_err(|_| {
                if exceeded.get() {
                    selector_freeze_limit_error()
                } else {
                    SvgError::InvalidDocument("invalid SVG descendant declaration".into())
                }
            })?;
            // The transform of a descendant is written out as an attribute
            // once its reference box is known.
            if element.element_index != 0
                && transform_box::record(
                    transforms,
                    element.element_index,
                    &declaration.name,
                    &declaration.raw,
                )
            {
                // The SVG's own style sheet must not apply the property again
                // over the attribute written for it.
                scoped.extend(transform_box::PROPERTIES.map(str::to_owned));
                left_out = true;
                continue;
            }
            let geometry = filter_source::is_geometry_property(&declaration.name);
            let Some(property) = PAINTING_PROPERTIES
                .iter()
                .chain(OTHER_PROPERTIES)
                .find(|property| declaration.name.eq_ignore_ascii_case(property))
                .or_else(|| {
                    shape_properties
                        .iter()
                        .find(|property| declaration.name.eq_ignore_ascii_case(property))
                })
            else {
                if geometry && element.element_index != 0 {
                    // A property of another shape, or a value the SVG reader
                    // would drop: the attribute keeps what it says.
                    left_out = true;
                    continue;
                }
                return Err(SvgError::InvalidDocument(
                    "unsupported SVG descendant property".into(),
                ));
            };
            if element.element_index == 0 && !PAINTING_PROPERTIES.contains(property) {
                return Err(SvgError::InvalidDocument(
                    "unsupported SVG root property".into(),
                ));
            }
            if geometry && !filter_source::is_valid_geometry_declaration(&declaration.raw) {
                left_out = true;
                continue;
            }
            kept.push_str(&declaration.raw);
            kept.push(';');
            keys.insert((*property).to_owned());
        }
        let declarations = if left_out {
            kept
        } else {
            element.declarations.to_owned()
        };
        if overrides
            .insert(element.element_index, (declarations, keys.clone()))
            .is_some()
        {
            return Err(SvgError::InvalidDocument(
                "duplicate SVG descendant style index".into(),
            ));
        }
        scoped.extend(keys);
        for key in scoped {
            budget.bytes(key.len().saturating_add(256))?;
            let (_, overridden, _) = match scopes.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let name = unique_attribute_name(
                        source,
                        &format!("data-raikiri-svg-{}-scope", entry.key()),
                        budget,
                    )?;
                    entry.insert((name, BTreeSet::new(), false))
                }
            };
            overridden.insert(element.element_index);
        }
    }
    let mut edits = Vec::new();
    for node in xml.descendants().filter(|node| {
        rewrite_stylesheets && node.has_tag_name("style") && svg_style_has_css_type(*node)
    }) {
        let Some(text) = node.text() else { continue };
        budget.bytes(text.len())?;
        let mut rewritten = text.to_owned();
        let mut changed = false;
        for (property, (scope, _, active)) in &mut scopes {
            if let Some(value) =
                scope_stylesheet_properties(&rewritten, scope, &[property.as_str()], budget)?
            {
                rewritten = value;
                *active = true;
                changed = true;
            }
        }
        if changed {
            // cov:ignore: roxmltree has validated this paired style element and its nonempty text, so its content range cannot be missing.
            let range = xml_element_content_range(source, node).ok_or_else(|| {
                SvgError::InvalidDocument("unterminated SVG style element".into())
            })?;
            budget.bytes(xml_text_escape_allocation_bytes(&rewritten)?)?;
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((range, escape_xml_text(&rewritten)));
        } // cov:ignore: LLVM assigns the unreachable content-range error above to this closing brace; successful rewrites and budget failures are exercised.
    }
    for (index, node) in xml
        .descendants()
        .filter(|node| node.is_element())
        .enumerate()
    {
        SelectorFreezeBudget::consume(&mut budget.checks, scopes.len().saturating_add(1))?;
        let mut inserted = String::new();
        if let Some((declarations, keys)) = overrides.get(&index) {
            let properties: Vec<_> = keys.iter().map(String::as_str).collect();
            budget.bytes(properties.len() * std::mem::size_of::<&str>())?;
            let existing = node.attribute("style").unwrap_or_default();
            budget.bytes(
                existing
                    .len()
                    .saturating_mul(8)
                    .saturating_add(declarations.len()),
            )?;
            let retained = strip_inline_style_properties(existing, &properties);
            let style = append_inline_declarations(&retained, declarations);
            budget.bytes(xml_attribute_escape_allocation_bytes(&style)?)?;
            let escaped = escape_xml_attribute(&style);
            for attribute in node.attributes().filter(|attribute| {
                attribute.namespace().is_none()
                    && keys
                        .iter()
                        .any(|key| attribute.name().eq_ignore_ascii_case(key))
            }) {
                budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
                edits.push((attribute.range(), String::new()));
            }
            if let Some(attribute) = node
                .attributes()
                .find(|attribute| attribute.namespace().is_none() && attribute.name() == "style")
            {
                budget.bytes(escaped.len().saturating_add(128))?;
                edits.push((attribute.range(), format!("style=\"{escaped}\"")));
            } else {
                budget.bytes(escaped.len().saturating_add(8))?;
                inserted.push_str(&format!(" style=\"{escaped}\""));
            }
        }
        for (scope, overridden, active) in scopes.values() {
            if *active && !overridden.contains(&index) {
                SelectorFreezeBudget::consume(&mut budget.matches, 1)?;
                budget.bytes(scope.len().saturating_add(8))?;
                inserted.push_str(&format!(" {scope}=\"\""));
            }
        }
        if !inserted.is_empty() {
            let end = root_start_tag_end(source, node.range().start)
                .ok_or_else(|| SvgError::InvalidDocument("unterminated SVG element tag".into()))?;
            let at = if end > node.range().start && source.as_bytes()[end - 1] == b'/' {
                end - 1
            } else {
                end
            };
            budget.bytes(2 * std::mem::size_of::<(Range<usize>, String)>())?;
            edits.push((at..at, inserted));
        }
    }
    apply_selector_edits(source, edits, budget)
}

struct OpacityDeclaration {
    value: String,
    important: bool,
    inline_style: bool,
    specificity: [u8; 3],
    source_order: usize,
}

// Intentionally stricter resource policy: raikiri-spike-plxjz. These bounds
// cover generated selector and root-style rewrite state, not the original
// backend CSS parser's allocations, and do not classify otherwise valid CSS
// as invalid grammar.
const MAX_SELECTOR_FREEZE_BYTES: usize = 32 * 1024 * 1024;
const MAX_SELECTOR_FREEZE_MATCHES: usize = 65_536;
const MAX_SELECTOR_FREEZE_CHECKS: usize = 1_048_576;
const MAX_SELECTOR_MATCH_STEPS: usize = 256;
const MAX_INITIAL_PARSE_SELECTOR_WORK: usize = 16 * 1024 * 1024;
const MAX_INITIAL_PARSE_SELECTOR_BYTES: usize = MAX_SELECTOR_FREEZE_BYTES;
const MAX_INITIAL_PARSE_SELECTORS: usize = 4_096;
// Bound SimpleCSS AST growth and its per-selector declaration-vector clones.
const MAX_INITIAL_PARSE_SELECTOR_AST_BYTES: usize = 32 * 1024 * 1024;
const MAX_INITIAL_PARSE_DECLARATION_STORAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_INITIAL_PARSE_SELECTOR_AST_BYTES_PER_SOURCE_BYTE: usize = 512;
const INITIAL_PARSE_DECLARATION_CAPACITY_FACTOR: usize = 2;
const MAX_INITIAL_PARSE_STYLE_SORT_WORK: usize = 4_194_304;

struct SelectorFreezeBudget {
    bytes: usize,
    matches: usize,
    checks: usize,
}

impl SelectorFreezeBudget {
    fn new() -> Self {
        Self {
            bytes: MAX_SELECTOR_FREEZE_BYTES,
            matches: MAX_SELECTOR_FREEZE_MATCHES,
            checks: MAX_SELECTOR_FREEZE_CHECKS,
        }
    }

    fn consume(remaining: &mut usize, amount: usize) -> Result<(), SvgError> {
        *remaining = remaining
            .checked_sub(amount)
            .ok_or_else(selector_freeze_limit_error)?;
        Ok(())
    }

    fn bytes(&mut self, amount: usize) -> Result<(), SvgError> {
        Self::consume(&mut self.bytes, amount)
    }
}

fn selector_freeze_limit_error() -> SvgError {
    SvgError::InvalidDocument("selector freezing resource limit exceeded".to_owned())
}

fn initial_parse_selector_limit_error() -> SvgError {
    SvgError::InvalidDocument("selector matching resource limit exceeded".to_owned())
}

struct InitialParseSelectorBudget {
    remaining_work: usize,
    remaining_bytes: usize,
    remaining_selectors: usize,
    remaining_selector_ast_bytes: usize,
    remaining_declaration_storage_bytes: usize,
    remaining_sort_work: usize,
}

impl InitialParseSelectorBudget {
    fn new() -> Self {
        Self {
            remaining_work: MAX_INITIAL_PARSE_SELECTOR_WORK,
            remaining_bytes: MAX_INITIAL_PARSE_SELECTOR_BYTES,
            remaining_selectors: MAX_INITIAL_PARSE_SELECTORS,
            remaining_selector_ast_bytes: MAX_INITIAL_PARSE_SELECTOR_AST_BYTES,
            remaining_declaration_storage_bytes: MAX_INITIAL_PARSE_DECLARATION_STORAGE_BYTES,
            remaining_sort_work: MAX_INITIAL_PARSE_STYLE_SORT_WORK,
        }
    }

    fn charge_work(&mut self, amount: usize) -> Result<(), SvgError> {
        self.remaining_work = self
            .remaining_work
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    fn charge_bytes(&mut self, amount: usize) -> Result<(), SvgError> {
        self.remaining_bytes = self
            .remaining_bytes
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    /// Charge the bytes of `text`, one stylesheet, and what parsing it can
    /// make: selectors, their storage and the storage of the declarations.
    fn charge_stylesheet_text(&mut self, text: &str) -> Result<(), SvgError> {
        self.charge_bytes(text.len())?;
        let mut estimate = estimate_initial_stylesheet_resources(text)?;
        let recovered = css::estimate(text);
        estimate.selector_count = estimate.selector_count.max(recovered.selector_count);
        estimate.selector_ast_bytes = estimate
            .selector_ast_bytes
            .max(recovered.selector_ast_bytes);
        estimate.declaration_storage_bytes = estimate
            .declaration_storage_bytes
            .max(recovered.declaration_storage_bytes);
        self.check_selector_capacity(estimate.selector_count)?;
        self.charge_selector_ast_bytes(estimate.selector_ast_bytes)?;
        self.charge_declaration_storage(estimate.declaration_storage_bytes)
    }

    fn check_selector_capacity(&self, upper_bound: usize) -> Result<(), SvgError> {
        if upper_bound > self.remaining_selectors {
            return Err(initial_parse_selector_limit_error());
        }
        Ok(())
    }

    fn charge_selectors(&mut self, amount: usize) -> Result<(), SvgError> {
        self.remaining_selectors = self
            .remaining_selectors
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    fn charge_selector_ast_bytes(&mut self, amount: usize) -> Result<(), SvgError> {
        self.remaining_selector_ast_bytes = self
            .remaining_selector_ast_bytes
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    fn charge_declaration_storage(&mut self, amount: usize) -> Result<(), SvgError> {
        self.remaining_declaration_storage_bytes = self
            .remaining_declaration_storage_bytes
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    fn charge_stylesheet_sort_work(&mut self, rule_count: usize) -> Result<(), SvgError> {
        let sort_passes = if rule_count <= 1 {
            usize::from(rule_count == 1)
        } else {
            (usize::BITS as usize) - (rule_count - 1).leading_zeros() as usize
        };
        let work = rule_count
            .checked_mul(sort_passes)
            .ok_or_else(initial_parse_selector_limit_error)?;
        self.remaining_sort_work = self
            .remaining_sort_work
            .checked_sub(work)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }
}

fn selector_freeze_candidates<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    stylesheet_ranges: &[(roxmltree::Node<'a, 'input>, Range<usize>)],
    budget: &mut SelectorFreezeBudget,
) -> Result<Vec<roxmltree::Node<'a, 'input>>, SvgError> {
    let descendants = root.descendants();
    let capacity = descendants.len();
    // Charge the traversal and full reserved capacity before allocating.
    SelectorFreezeBudget::consume(&mut budget.checks, capacity)?;
    budget.bytes(
        capacity
            .checked_mul(std::mem::size_of::<roxmltree::Node<'a, 'input>>())
            .ok_or_else(selector_freeze_limit_error)?,
    )?;
    let mut candidates = Vec::with_capacity(capacity);
    let mut ranges = stylesheet_ranges.iter().peekable();
    // The default XML parser rejects DTDs, so element starts follow source
    // order without entity-expanded markup pointing back into a definition.
    for node in descendants.filter(|node| node.is_element()) {
        let start = node.range().start;
        while let Some((_, range)) = ranges.peek() {
            SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
            #[cfg(test)]
            tests::SELECTOR_FREEZE_STATS.with(|stats| {
                let (candidates, ranges) = stats.get();
                stats.set((candidates, ranges + 1));
            });
            if range.end <= start {
                ranges.next();
            } else {
                break;
            }
        }
        if let Some((_, range)) = ranges.peek() {
            SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
            #[cfg(test)]
            tests::SELECTOR_FREEZE_STATS.with(|stats| {
                let (candidates, ranges) = stats.get();
                stats.set((candidates, ranges + 1));
            });
            // Stylesheet text is replaced wholesale, including nested markup.
            // The style element itself starts before its content range.
            if range.start <= start && start < range.end {
                continue;
            }
        }
        candidates.push(node);
    }
    Ok(candidates)
}

fn freeze_svg_stylesheet_selectors(
    source: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<(String, bool), SvgError> {
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let root = xml.root_element();
    let style_nodes = xml
        .descendants()
        .filter(|node| node.has_tag_name("style") && svg_style_has_css_type(*node))
        .collect::<Vec<_>>();

    let mut stylesheet_ranges = style_nodes
        .iter()
        .filter_map(|node| xml_element_content_range(source, *node).map(|range| (*node, range)))
        .collect::<Vec<_>>();
    stylesheet_ranges.sort_by_key(|(_, range)| range.start);
    if stylesheet_ranges
        .windows(2)
        .any(|pair| pair[0].1.end > pair[1].1.start)
    {
        return Err(SvgError::InvalidDocument(
            "nested SVG style elements are unsupported".to_owned(),
        ));
    }

    let mut stylesheet = simplecss::StyleSheet::new();
    for node in &style_nodes {
        if let Some(text) = node.text() {
            css::parse_more(&mut stylesheet, text);
        }
    }
    // Without a rule SimpleCSS applies there is nothing to freeze. Report it
    // so later passes keep these stylesheets as written: a cssparser rewrite
    // could make SimpleCSS apply a rule it ignored.
    if stylesheet.rules.is_empty() {
        return Ok((source.to_owned(), false));
    }

    let candidates = selector_freeze_candidates(root, &stylesheet_ranges, budget)?;
    let marker_prefix = unique_attribute_name(source, "data-raikiri-svg-selector", budget)?;
    let mut frozen_stylesheet = String::new();
    let mut element_markers = BTreeMap::<usize, Vec<String>>::new();
    for (index, rule) in stylesheet.rules.iter().enumerate() {
        // Charge a conservative suffix width before formatting the marker.
        budget.bytes(marker_prefix.len() + 1 + usize::BITS as usize)?;
        let marker = format!("{marker_prefix}-{index}");
        let mut has_match = false;
        for &node in &candidates {
            #[cfg(test)]
            tests::SELECTOR_FREEZE_STATS.with(|stats| {
                let (candidates, ranges) = stats.get();
                stats.set((candidates + 1, ranges));
            });
            SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
            if budgeted_selector_matches(&rule.selector, node, budget)? {
                SelectorFreezeBudget::consume(&mut budget.matches, 1)?;
                // Charge string storage plus a conservative per-match share
                // of vector/map/edit metadata before retaining the clone.
                budget.bytes(marker.len() + 128)?;
                has_match = true;
                element_markers
                    .entry(node.range().start)
                    .or_default()
                    .push(marker.clone());
            }
        }

        if !has_match {
            continue;
        }

        budget.bytes(marker.len() + 8)?;
        frozen_stylesheet.push('[');
        frozen_stylesheet.push_str(&marker);
        frozen_stylesheet.push_str("] {");
        for declaration in &rule.declarations {
            let declaration_bytes = declaration
                .name
                .len()
                .checked_add(declaration.value.len())
                .and_then(|len| len.checked_add(if declaration.important { 14 } else { 3 }))
                .ok_or_else(selector_freeze_limit_error)?;
            budget.bytes(declaration_bytes)?;
            frozen_stylesheet.push(' ');
            frozen_stylesheet.push_str(declaration.name);
            frozen_stylesheet.push(':');
            frozen_stylesheet.push_str(declaration.value);
            if declaration.important {
                frozen_stylesheet.push_str(" !important");
            }
            frozen_stylesheet.push(';');
        }
        frozen_stylesheet.push_str(" }\n");
    }

    let mut edits = Vec::<(Range<usize>, String)>::new();
    for (element_start, markers) in element_markers {
        let end = root_start_tag_end(source, element_start)
            .ok_or_else(|| SvgError::InvalidDocument("unterminated SVG element tag".to_owned()))?;
        let insertion = if end > element_start && source.as_bytes()[end - 1] == b'/' {
            end - 1
        } else {
            end
        };
        for marker in &markers {
            // Attribute formatting creates both a temporary and its copy.
            budget.bytes((marker.len() + 4) * 2)?;
        }
        let attributes = markers
            .iter()
            .map(|marker| format!(" {marker}=\"\""))
            .collect::<String>();
        edits.push((insertion..insertion, attributes));
    }

    let mut stylesheet_inserted = false;
    for (node, range) in stylesheet_ranges {
        let retained = retain_unfrozen_svg_css(node.text().unwrap_or_default(), budget)?;
        let replacement = if !stylesheet_inserted {
            stylesheet_inserted = true;
            budget.bytes(retained.len())?;
            frozen_stylesheet.push_str(&retained);
            let escaped_len = frozen_stylesheet.bytes().try_fold(0usize, |len, byte| {
                len.checked_add(match byte {
                    b'&' => 5,
                    b'<' | b'>' => 4,
                    _ => 1,
                })
                .ok_or_else(selector_freeze_limit_error)
            })?;
            // escape_xml_text performs three replacement passes; charge their
            // maximum combined payload before any of them allocates.
            budget.bytes(
                escaped_len
                    .checked_mul(3)
                    .ok_or_else(selector_freeze_limit_error)?,
            )?;
            escape_xml_text(&frozen_stylesheet)
        } else {
            budget.bytes(xml_attribute_escape_allocation_bytes(&retained)?)?;
            escape_xml_text(&retained)
        };
        edits.push((range, replacement));
    }
    if !frozen_stylesheet.is_empty() && !stylesheet_inserted {
        return Err(SvgError::InvalidDocument(
            "could not rewrite SVG style element".to_owned(),
        ));
    }

    apply_selector_edits(source, edits, budget).map(|source| (source, true))
}

// SimpleCSS ignores at-rules and the selector-list entries it cannot parse, and
// stops reading a list at some of those entries. Keep that CSS for other vector
// consumers while freezing only the qualified rules SimpleCSS matched: at-rules
// verbatim, and each style rule with such an entry whole, wrapped in
// `@media all`, so neither SimpleCSS nor the later stylesheet rewrites match its
// selectors against the rewritten source. Each retained item must end at the
// same byte for SimpleCSS and for those rewrites; anything else could expose
// or swallow nearby rules.
fn retain_unfrozen_svg_css(
    source: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    let mut input = cssparser::ParserInput::new(source);
    let mut parser = cssparser::Parser::new(&mut input);
    let mut retained = String::new();
    loop {
        let start = parser.position();
        let Ok(token) = parser.next_including_whitespace_and_comments() else {
            break;
        };
        SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
        if matches!(
            token,
            cssparser::Token::WhiteSpace(_)
                | cssparser::Token::Comment(_)
                | cssparser::Token::CDO
                | cssparser::Token::CDC
        ) {
            continue;
        }
        if matches!(token, cssparser::Token::AtKeyword(_)) {
            loop {
                SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
                match parser.next_including_whitespace_and_comments() {
                    Ok(cssparser::Token::Semicolon) | Err(_) => break,
                    Ok(cssparser::Token::CurlyBracketBlock) => {
                        skip_css_block(&mut parser);
                        break;
                    }
                    _ => {}
                }
            }
            let raw = parser.slice_from(start);
            if retained_css_is_delimited(raw, budget)? {
                budget.bytes(raw.len().saturating_add(1))?;
                retained.push_str(raw);
                retained.push('\n');
            }
            continue;
        }

        // A block parses differently inside `@media`: `}` closes it and `;`
        // separates rules. Rules whose prelude is empty or contains either
        // token at top level are invalid everywhere and are not retained.
        let mut wrappable = !matches!(
            token,
            cssparser::Token::CurlyBracketBlock
                | cssparser::Token::CloseCurlyBracket
                | cssparser::Token::Semicolon
        );
        let mut prelude_end =
            matches!(token, cssparser::Token::CurlyBracketBlock).then_some(start.byte_index());
        while prelude_end.is_none() {
            SelectorFreezeBudget::consume(&mut budget.checks, 1)?;
            match parser.next_including_whitespace_and_comments() {
                // A pending block before this token has now been skipped, so
                // the prelude ends at the `{` just before the current position.
                Ok(cssparser::Token::CurlyBracketBlock) => {
                    prelude_end = Some(parser.position().byte_index() - 1);
                }
                Ok(cssparser::Token::CloseCurlyBracket | cssparser::Token::Semicolon) => {
                    wrappable = false;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let Some(prelude_end) = prelude_end else {
            break;
        };
        skip_css_block(&mut parser);
        if !wrappable {
            continue;
        }
        let prelude = &source[start.byte_index()..prelude_end];
        let selector_count = prelude
            .bytes()
            .filter(|byte| *byte == b',')
            .count()
            .saturating_add(1);
        budget.bytes(selector_count.saturating_mul(2 * std::mem::size_of::<&str>()))?;
        SelectorFreezeBudget::consume(&mut budget.checks, selector_count)?;
        if split_css_selector_list(prelude)
            .into_iter()
            .all(|selector| simplecss::Selector::parse(selector).is_some())
        {
            continue;
        }
        let raw = parser.slice_from(start);
        budget.bytes(raw.len().saturating_add(16))?;
        let wrapped = format!("@media all {{ {raw} }}");
        // The wrapper adds a nesting level that the exported-source reference
        // check must still accept.
        if retained_css_is_delimited(&wrapped, budget)?
            && reject_external_css_references(&wrapped).is_ok()
        {
            retained.push_str(&wrapped);
            retained.push('\n');
        }
    }
    Ok(retained)
}

// cssparser, which the stylesheet rewrites use, keeps an unterminated string,
// comment or block open until the end of the text, so an at-rule that follows
// the item must stay outside it.
fn retained_css_is_delimited(
    item: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<bool, SvgError> {
    if !simplecss_skips_at_rule_exactly(item) {
        return Ok(false);
    }
    budget.bytes(item.len().saturating_add(4))?;
    let text = format!("{item}\n@a;");
    let mut input = cssparser::ParserInput::new(&text);
    let mut parser = cssparser::Parser::new(&mut input);
    loop {
        match parser.next_including_whitespace_and_comments() {
            Ok(cssparser::Token::Semicolon) => break,
            Ok(cssparser::Token::CurlyBracketBlock) => {
                skip_css_block(&mut parser);
                break;
            }
            Ok(_) => {}
            Err(_) => return Ok(false),
        }
    }
    Ok(parser.position().byte_index() == item.len()
        && matches!(
            parser.next_including_whitespace_and_comments(),
            Ok(cssparser::Token::WhiteSpace(_))
        )
        && matches!(
            parser.next_including_whitespace_and_comments(),
            Ok(cssparser::Token::AtKeyword(name)) if &**name == "a"
        )
        && matches!(
            parser.next_including_whitespace_and_comments(),
            Ok(cssparser::Token::Semicolon)
        )
        && parser.next_including_whitespace_and_comments().is_err())
}

// SimpleCSS reads `@`, an optional `-` and a name start, skips to the first `;`
// or `{` byte, and ends a block at the brace that balances a count of every
// brace byte, including those in strings and comments.
fn simplecss_skips_at_rule_exactly(at_rule: &str) -> bool {
    let Some(name) = at_rule.strip_prefix('@') else {
        return false;
    };
    let name = name.strip_prefix('-').unwrap_or(name);
    if !name.chars().next().is_some_and(|character| {
        character == '_' || character.is_ascii_alphabetic() || u32::from(character) > 237
    }) {
        return false;
    }
    let bytes = at_rule.as_bytes();
    let Some(start) = bytes.iter().position(|byte| matches!(byte, b';' | b'{')) else {
        return false;
    };
    if bytes[start] == b';' {
        return start + 1 == bytes.len();
    }
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate().skip(start + 1) {
        match byte {
            b'{' => depth += 1,
            b'}' if depth == 0 => return index + 1 == bytes.len(),
            b'}' => depth -= 1,
            _ => {}
        }
    }
    false
}

fn skip_css_block(parser: &mut cssparser::Parser<'_, '_>) {
    let _ = parser.parse_nested_block(|body| {
        while body.next().is_ok() {}
        Ok::<(), cssparser::ParseError<'_, ()>>(())
    });
}

fn apply_selector_edits(
    source: &str,
    mut edits: Vec<(Range<usize>, String)>,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    let final_len = edits.iter().try_fold(source.len(), |len, (range, text)| {
        len.checked_sub(range.len())
            .and_then(|len| len.checked_add(text.len()))
            .ok_or_else(selector_freeze_limit_error)
    })?;
    budget.bytes(final_len)?;
    edits.sort_by_key(|(range, _)| range.start);
    let mut result = String::with_capacity(final_len);
    let mut cursor = 0;
    for (range, replacement) in edits {
        if range.start < cursor {
            return Err(SvgError::InvalidDocument(
                "overlapping SVG selector edits".to_owned(),
            ));
        }
        result.push_str(&source[cursor..range.start]);
        result.push_str(&replacement);
        cursor = range.end;
    }
    result.push_str(&source[cursor..]);
    Ok(result)
}

fn normalize_svg_opacity_cascade(
    source: &str,
    rewrite_stylesheets: bool,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    // Freeze winning opacity declarations before removing them from
    // stylesheets. Keep the literal `inherit` so referenced subtrees retain
    // their instance-specific inheritance through `<use>`.
    // Keep the freezing budget alive through this second generated form.
    // A long winning declaration must not be copied into every element for
    // free merely because the marker representation was small.
    budget.bytes(source.len())?;
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let root = xml.root_element();
    let mut stylesheets = Vec::new();
    for node in xml.descendants().filter(|node| node.has_tag_name("style")) {
        if !svg_style_has_css_type(node) {
            continue;
        }
        // Match usvg's stylesheet loader, which reads only `node.text()`.
        let Some(text) = node.text() else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let storage = text
            .len()
            .checked_add(2 * std::mem::size_of::<(roxmltree::Node<'_, '_>, String)>())
            .ok_or_else(selector_freeze_limit_error)?;
        budget.bytes(storage)?;
        stylesheets.push((node, text.to_owned()));
    }

    let mut stylesheet = simplecss::StyleSheet::new();
    for (_, text) in &stylesheets {
        stylesheet.parse_more(text);
    }
    let specificity_storage = stylesheet
        .rules
        .len()
        .checked_mul(std::mem::size_of::<[u8; 3]>())
        .ok_or_else(selector_freeze_limit_error)?;
    budget.bytes(specificity_storage)?;
    let mut specificities = Vec::with_capacity(stylesheet.rules.len());
    specificities.extend(
        stylesheet
            .rules
            .iter()
            .map(|rule| rule.selector.specificity()),
    );

    let mut edits = Vec::<(Range<usize>, String)>::new();
    for node in root.descendants().filter(|node| {
        node.is_element()
            && node.tag_name().name() != "style"
            && node
                .tag_name()
                .namespace()
                .is_none_or(|namespace| namespace == SVG_NAMESPACE)
    }) {
        let winner = opacity_winner(node, &stylesheet, &specificities, budget)?;
        for attribute in node.attributes().filter(|attribute| {
            attribute.name() == "opacity"
                && matches!(
                    attribute.namespace(),
                    None | Some(SVG_NAMESPACE) | Some(XLINK_NAMESPACE) | Some(XML_NAMESPACE)
                )
        }) {
            edits.push((attribute.range(), String::new()));
        }

        if node == root {
            continue;
        }
        let Some(winner) = winner else {
            continue;
        };
        // `opacity` is not inherited by default, but an explicit `inherit`
        // must stay dynamic: usvg applies it in the `<use>` instance context.
        // Replacing it with the source element's computed number changes the
        // cloned element's opacity.
        let value = winner.value;
        let existing_style = node.attribute("style");
        // Bound retained declarations, intermediate formatting, all three
        // attribute-escape passes (up to 6x), and the completed edit payload.
        let generated_bound = existing_style
            .map_or(0, str::len)
            .checked_add(value.len())
            .and_then(|len| len.checked_add(10))
            .and_then(|len| len.checked_mul(32))
            .and_then(|len| len.checked_add(128))
            .ok_or_else(selector_freeze_limit_error)?;
        budget.bytes(generated_bound)?;
        let retained = existing_style.map_or_else(String::new, |style| {
            strip_inline_style_properties(style, &["opacity"])
        });
        let style_value = append_inline_declarations(&retained, &format!("opacity:{value}"));
        if let Some(attribute) = node
            .attributes()
            .find(|attribute| attribute.name() == "style")
        {
            edits.push((
                attribute.range(),
                format!("style=\"{}\"", escape_xml_attribute(&style_value)),
            ));
        } else {
            let start = node.range().start;
            let end = root_start_tag_end(source, start).ok_or_else(|| {
                SvgError::InvalidDocument("unterminated SVG element tag".to_owned())
            })?;
            let insertion = if end > start && source.as_bytes()[end - 1] == b'/' {
                end - 1
            } else {
                end
            };
            edits.push((
                insertion..insertion,
                format!(" style=\"{}\"", escape_xml_attribute(&style_value)),
            ));
        }
    }

    for (node, text) in stylesheets.iter().filter(|_| rewrite_stylesheets) {
        let Some(rewritten) = strip_stylesheet_properties(text, &["opacity"], budget)? else {
            continue;
        };
        let range = xml_element_content_range(source, *node).ok_or_else(|| {
            SvgError::InvalidDocument("unterminated SVG style element".to_owned())
        })?;
        budget.bytes(xml_text_escape_allocation_bytes(&rewritten)?)?;
        edits.push((range, escape_xml_text(&rewritten)));
    }

    apply_selector_edits(source, edits, budget)
}

fn opacity_winner(
    node: roxmltree::Node<'_, '_>,
    stylesheet: &simplecss::StyleSheet<'_>,
    specificities: &[[u8; 3]],
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<OpacityDeclaration>, SvgError> {
    let stylesheet_work = stylesheet.rules.iter().try_fold(0usize, |work, rule| {
        work.checked_add(rule.declarations.len())
            .and_then(|work| work.checked_add(1))
            .ok_or_else(selector_freeze_limit_error)
    })?;
    SelectorFreezeBudget::consume(&mut budget.checks, stylesheet_work)?;
    let mut winner: Option<OpacityDeclaration> = None;

    let mut source_order = 0;
    for attribute in node.attributes().filter(|attribute| {
        attribute.name() == "opacity"
            && matches!(
                attribute.namespace(),
                None | Some(SVG_NAMESPACE) | Some(XLINK_NAMESPACE) | Some(XML_NAMESPACE)
            )
    }) {
        consider_opacity_declaration(
            &mut winner,
            attribute.value(),
            false,
            false,
            [0, 0, 0],
            source_order,
            budget,
        )?;
        source_order += 1;
    }

    // simplecss sorts by specificity and preserves source order for ties.
    for (rule, specificity) in stylesheet.rules.iter().zip(specificities) {
        let matches = budgeted_selector_matches(&rule.selector, node, budget)?;
        for declaration in &rule.declarations {
            if matches && declaration.name == "opacity" {
                consider_opacity_declaration(
                    &mut winner,
                    declaration.value,
                    declaration.important,
                    false,
                    *specificity,
                    source_order,
                    budget,
                )?;
            }
            source_order += 1;
        }
    }

    if let Some(style) = node.attribute("style") {
        for declaration in simplecss::DeclarationTokenizer::from(style) {
            if declaration.name == "opacity" {
                consider_opacity_declaration(
                    &mut winner,
                    declaration.value,
                    declaration.important,
                    true,
                    [0, 0, 0],
                    source_order,
                    budget,
                )?;
            }
            source_order += 1;
        }
    }

    Ok(winner)
}

fn consider_opacity_declaration(
    winner: &mut Option<OpacityDeclaration>,
    value: &str,
    important: bool,
    inline_style: bool,
    specificity: [u8; 3],
    source_order: usize,
    budget: &mut SelectorFreezeBudget,
) -> Result<(), SvgError> {
    budget.bytes(value.len() + std::mem::size_of::<OpacityDeclaration>())?;
    let candidate = OpacityDeclaration {
        value: value.to_owned(),
        important,
        inline_style,
        specificity,
        source_order,
    };
    let cascade_key = |declaration: &OpacityDeclaration| {
        (
            declaration.important,
            declaration.inline_style,
            declaration.specificity,
            declaration.source_order,
        )
    };
    if winner
        .as_ref()
        .is_none_or(|current| cascade_key(&candidate) > cascade_key(current))
    {
        *winner = Some(candidate);
    }
    Ok(())
}

// Count Element callbacks and visited siblings inside simplecss's recursive matcher.
struct BudgetedSvgCssElement<'a, 'input: 'a, 'budget> {
    node: roxmltree::Node<'a, 'input>,
    remaining_checks: &'budget Cell<usize>,
    remaining_steps: &'budget Cell<usize>,
    exceeded: &'budget Cell<bool>,
}

impl<'a, 'input: 'a, 'budget> BudgetedSvgCssElement<'a, 'input, 'budget> {
    fn consume_step(&self) -> bool {
        let Some(remaining) = self.remaining_steps.get().checked_sub(1) else {
            self.exceeded.set(true);
            return false;
        };
        self.remaining_steps.set(remaining);
        self.consume_work(1)
    }

    fn consume_work(&self, amount: usize) -> bool {
        let Some(remaining) = self.remaining_checks.get().checked_sub(amount) else {
            self.exceeded.set(true);
            return false;
        };
        self.remaining_checks.set(remaining);
        true
    }

    fn wrap(&self, node: roxmltree::Node<'a, 'input>) -> Self {
        Self {
            node,
            remaining_checks: self.remaining_checks,
            remaining_steps: self.remaining_steps,
            exceeded: self.exceeded,
        }
    }
}

impl simplecss::Element for BudgetedSvgCssElement<'_, '_, '_> {
    fn parent_element(&self) -> Option<Self> {
        if !self.consume_step() {
            return None;
        }
        self.node.parent_element().map(|node| self.wrap(node))
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        if !self.consume_step() {
            return None;
        }
        let mut previous = self.node.prev_sibling();
        while let Some(node) = previous {
            if !self.consume_work(1) {
                return None;
            }
            if node.is_element() {
                return Some(self.wrap(node));
            }
            previous = node.prev_sibling();
        }
        None
    }

    fn has_local_name(&self, local_name: &str) -> bool {
        if !self.consume_step()
            || !self.consume_work(
                self.node
                    .tag_name()
                    .name()
                    .len()
                    .max(local_name.len())
                    .saturating_add(1),
            )
        {
            return false;
        }
        self.node.tag_name().name() == local_name
    }

    fn attribute_matches(
        &self,
        local_name: &str,
        operator: simplecss::AttributeOperator<'_>,
    ) -> bool {
        if !self.consume_step() {
            return false;
        }
        let mut value = None;
        for attribute in self.node.attributes() {
            if !self.consume_work(
                attribute
                    .name()
                    .len()
                    .max(local_name.len())
                    .saturating_add(1),
            ) {
                return false;
            }
            if attribute.name() == local_name {
                value = Some(attribute.value());
                break;
            }
        }
        let Some(value) = value else {
            return false;
        };
        if !self.consume_work(value.len().saturating_add(1)) {
            return false;
        }
        operator.matches(value)
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        if !self.consume_step() {
            return false;
        }
        match class {
            simplecss::PseudoClass::FirstChild => self.prev_sibling_element().is_none(),
            _ => false,
        }
    }
}

fn budgeted_selector_matches(
    selector: &simplecss::Selector<'_>,
    node: roxmltree::Node<'_, '_>,
    budget: &mut SelectorFreezeBudget,
) -> Result<bool, SvgError> {
    budgeted_selector_matches_with_budget(
        selector,
        node,
        &mut budget.checks,
        selector_freeze_limit_error,
    )
}

fn budgeted_selector_matches_with_budget(
    selector: &simplecss::Selector<'_>,
    node: roxmltree::Node<'_, '_>,
    available_work: &mut usize,
    limit_error: fn() -> SvgError,
) -> Result<bool, SvgError> {
    let remaining_checks = Cell::new(*available_work);
    let remaining_steps = Cell::new(MAX_SELECTOR_MATCH_STEPS);
    let exceeded = Cell::new(false);
    let element = BudgetedSvgCssElement {
        node,
        remaining_checks: &remaining_checks,
        remaining_steps: &remaining_steps,
        exceeded: &exceeded,
    };
    let matches = selector.matches(&element);
    *available_work = remaining_checks.get();
    if exceeded.get() {
        Err(limit_error())
    } else {
        Ok(matches)
    }
}

struct ParsedCssDeclaration {
    name: String,
    raw: String,
    range: Range<usize>,
}

struct ScopedStylesheetParser<'a> {
    source: &'a str,
    scope_attribute: Option<&'a str>,
    properties: &'a [&'a str],
    budget: &'a mut SelectorFreezeBudget,
    budget_exceeded: &'a Cell<bool>,
    removals: Vec<Range<usize>>,
    scoped_rules: Vec<String>,
}

struct CssDeclarationSourceParser<'a> {
    source: &'a str,
    budget: &'a mut SelectorFreezeBudget,
    budget_exceeded: &'a Cell<bool>,
}

fn consume_css_budget<'i, 't>(
    input: &mut cssparser::Parser<'i, 't>,
    budget: &mut SelectorFreezeBudget,
    amount: Option<usize>,
    budget_exceeded: &Cell<bool>,
) -> Result<(), cssparser::ParseError<'i, ()>> {
    if amount.is_some_and(|amount| budget.bytes(amount).is_ok()) {
        Ok(())
    } else {
        budget_exceeded.set(true);
        Err(input.new_custom_error(()))
    }
}

impl<'i> cssparser::DeclarationParser<'i> for CssDeclarationSourceParser<'_> {
    type Declaration = ParsedCssDeclaration;
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut cssparser::Parser<'i, 't>,
        declaration_start: &cssparser::ParserState,
    ) -> Result<Self::Declaration, cssparser::ParseError<'i, Self::Error>> {
        while input.next_including_whitespace_and_comments().is_ok() {}
        let raw = input.slice(declaration_start.position()..input.position());
        let start = source_slice_offset(self.source, raw);
        let storage = name
            .len()
            .checked_add(raw.len())
            .and_then(|bytes| bytes.checked_add(2 * std::mem::size_of::<ParsedCssDeclaration>()));
        consume_css_budget(input, self.budget, storage, self.budget_exceeded)?;
        Ok(ParsedCssDeclaration {
            name: name.to_string(),
            raw: raw.to_owned(),
            range: start..start + raw.len(),
        })
    }
}

impl<'i> cssparser::AtRuleParser<'i> for CssDeclarationSourceParser<'_> {
    type Prelude = ();
    type AtRule = ParsedCssDeclaration;
    type Error = ();
}

impl<'i> cssparser::QualifiedRuleParser<'i> for CssDeclarationSourceParser<'_> {
    type Prelude = ();
    type QualifiedRule = ParsedCssDeclaration;
    type Error = ();
}

impl<'i> cssparser::RuleBodyItemParser<'i, ParsedCssDeclaration, ()>
    for CssDeclarationSourceParser<'_>
{
    fn parse_qualified(&self) -> bool {
        false
    }

    fn parse_declarations(&self) -> bool {
        true
    }
}

impl<'i> cssparser::AtRuleParser<'i> for ScopedStylesheetParser<'_> {
    type Prelude = ();
    type AtRule = ();
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        _name: cssparser::CowRcStr<'i>,
        input: &mut cssparser::Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        while input.next().is_ok() {}
        Ok(())
    }

    fn parse_block<'t>(
        &mut self,
        _prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut cssparser::Parser<'i, 't>,
    ) -> Result<Self::AtRule, cssparser::ParseError<'i, Self::Error>> {
        while input.next().is_ok() {}
        Ok(())
    }
}

impl<'i> cssparser::QualifiedRuleParser<'i> for ScopedStylesheetParser<'_> {
    type Prelude = String;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut cssparser::Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        let start = input.position();
        while input.next().is_ok() {}
        let selector_len = input
            .position()
            .byte_index()
            .saturating_sub(start.byte_index());
        let storage = selector_len.checked_add(2 * std::mem::size_of::<String>());
        consume_css_budget(input, self.budget, storage, self.budget_exceeded)?;
        Ok(input.slice(start..input.position()).trim().to_owned())
    }

    fn parse_block<'t>(
        &mut self,
        selector_list: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut cssparser::Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, cssparser::ParseError<'i, Self::Error>> {
        let declarations = {
            let mut declaration_parser = CssDeclarationSourceParser {
                source: self.source,
                budget: self.budget,
                budget_exceeded: self.budget_exceeded,
            };
            cssparser::RuleBodyParser::new(input, &mut declaration_parser)
                .filter_map(Result::ok)
                .collect::<Vec<_>>()
        };
        if self.budget_exceeded.get() {
            return Err(input.new_custom_error(()));
        }

        let scoped_declaration_count = declarations
            .iter()
            .filter(|declaration| {
                self.properties
                    .iter()
                    .any(|property| declaration.name.eq_ignore_ascii_case(property))
            })
            .count();
        if scoped_declaration_count == 0 {
            return Ok(());
        }

        let scoped_declaration_refs_bytes =
            scoped_declaration_count.checked_mul(2 * std::mem::size_of::<&ParsedCssDeclaration>());
        consume_css_budget(
            input,
            self.budget,
            scoped_declaration_refs_bytes,
            self.budget_exceeded,
        )?;
        let scoped_declarations = declarations
            .iter()
            .filter(|declaration| {
                self.properties
                    .iter()
                    .any(|property| declaration.name.eq_ignore_ascii_case(property))
            })
            .collect::<Vec<_>>();

        let removal_storage =
            scoped_declaration_count.checked_mul(2 * std::mem::size_of::<Range<usize>>());
        consume_css_budget(input, self.budget, removal_storage, self.budget_exceeded)?;

        self.removals
            .extend(scoped_declarations.iter().map(|declaration| {
                let range = &declaration.range;
                range.start..declaration_removal_end(self.source, range.end)
            }));
        let raw_storage = scoped_declaration_count
            .checked_mul(2 * std::mem::size_of::<String>())
            .and_then(|metadata| {
                scoped_declarations
                    .iter()
                    .try_fold(metadata, |bytes, declaration| {
                        bytes.checked_add(declaration.raw.len())
                    })
            });
        consume_css_budget(input, self.budget, raw_storage, self.budget_exceeded)?;
        let raw_declarations = scoped_declarations
            .iter()
            .map(|declaration| declaration.raw.clone())
            .collect::<Vec<_>>();
        if let Some(scope_attribute) = self.scope_attribute {
            let selector_count = selector_list
                .bytes()
                .filter(|byte| *byte == b',')
                .count()
                .checked_add(1);
            let selector_storage =
                selector_count.and_then(|count| count.checked_mul(2 * std::mem::size_of::<&str>()));
            consume_css_budget(input, self.budget, selector_storage, self.budget_exceeded)?;
            for selector in split_css_selector_list(&selector_list) {
                let selector = selector.trim();
                if selector.is_empty() {
                    continue;
                }
                if let Some(rule_len) =
                    scoped_property_rule_len(selector, scope_attribute, &raw_declarations)
                {
                    let storage = rule_len.checked_add(2 * std::mem::size_of::<String>());
                    consume_css_budget(input, self.budget, storage, self.budget_exceeded)?;
                    let rule = scoped_property_rule(
                        selector,
                        scope_attribute,
                        &raw_declarations,
                        rule_len,
                    );
                    self.scoped_rules.push(rule);
                }
            }
        }
        Ok(())
    }
}

fn scoped_property_rule(
    selector: &str,
    scope_attribute: &str,
    declarations: &[String],
    capacity: usize,
) -> String {
    let insertion = selector_scope_insertion(selector);
    let mut scoped_rule = String::with_capacity(capacity);
    scoped_rule.push_str(&selector[..insertion]);
    scoped_rule.push('[');
    scoped_rule.push_str(scope_attribute);
    scoped_rule.push(']');
    scoped_rule.push_str(&selector[insertion..]);
    scoped_rule.push_str(" {");
    for declaration in declarations {
        scoped_rule.push(' ');
        scoped_rule.push_str(declaration);
        scoped_rule.push(';');
    }
    scoped_rule.push_str(" }");
    scoped_rule
}

fn scoped_property_rule_len(
    selector: &str,
    scope_attribute: &str,
    declarations: &[String],
) -> Option<usize> {
    if selector_scope_insertion(selector) == 0 {
        return None;
    }
    declarations.iter().try_fold(
        selector
            .len()
            .checked_add(scope_attribute.len())?
            .checked_add(6)?,
        |length, declaration| length.checked_add(declaration.len())?.checked_add(2),
    )
}

fn scope_stylesheet_properties(
    source: &str,
    scope_attribute: &str,
    properties: &[&str],
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<String>, SvgError> {
    rewrite_stylesheet_properties(source, Some(scope_attribute), properties, budget)
}

fn strip_stylesheet_properties(
    source: &str,
    properties: &[&str],
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<String>, SvgError> {
    rewrite_stylesheet_properties(source, None, properties, budget)
}

fn rewrite_stylesheet_properties(
    source: &str,
    scope_attribute: Option<&str>,
    properties: &[&str],
    budget: &mut SelectorFreezeBudget,
) -> Result<Option<String>, SvgError> {
    let budget_exceeded = Cell::new(false);
    let mut parser_state = ScopedStylesheetParser {
        source,
        scope_attribute,
        properties,
        budget,
        budget_exceeded: &budget_exceeded,
        removals: Vec::new(),
        scoped_rules: Vec::new(),
    };
    {
        let mut input = cssparser::ParserInput::new(source);
        let mut parser = cssparser::Parser::new(&mut input);
        for _ in cssparser::StyleSheetParser::new(&mut parser, &mut parser_state) {
            if budget_exceeded.get() {
                break;
            }
        }
    }
    if budget_exceeded.get() {
        return Err(selector_freeze_limit_error());
    }
    if parser_state.removals.is_empty()
        || (scope_attribute.is_some() && parser_state.scoped_rules.is_empty())
    {
        return Ok(None);
    }

    let ScopedStylesheetParser {
        budget,
        removals,
        scoped_rules,
        ..
    } = parser_state;
    apply_css_rewrite(source, removals, scoped_rules, budget).map(Some)
}

fn apply_css_rewrite(
    source: &str,
    removals: Vec<Range<usize>>,
    scoped_rules: Vec<String>,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    SelectorFreezeBudget::consume(&mut budget.checks, removals.len())?;
    let removed_len = removals.iter().try_fold(0usize, |total, range| {
        total
            .checked_add(range.len())
            .ok_or_else(selector_freeze_limit_error)
    })?;
    let appended_len = scoped_rules.iter().try_fold(0usize, |total, rule| {
        total
            .checked_add(rule.len())
            .and_then(|total| total.checked_add(1))
            .ok_or_else(selector_freeze_limit_error)
    })?;
    let final_len = source
        .len()
        .checked_sub(removed_len)
        .and_then(|length| length.checked_add(appended_len))
        .ok_or_else(selector_freeze_limit_error)?;
    budget.bytes(final_len)?;
    let mut rewritten = String::with_capacity(final_len);
    let mut cursor = 0;
    for range in removals {
        if range.start < cursor || range.end > source.len() {
            return Err(SvgError::InvalidDocument(
                "overlapping SVG CSS rewrite ranges".to_owned(),
            ));
        }
        rewritten.push_str(&source[cursor..range.start]);
        cursor = range.end;
    }
    rewritten.push_str(&source[cursor..]);
    for scoped_rule in scoped_rules {
        rewritten.push('\n');
        rewritten.push_str(&scoped_rule);
    }
    Ok(rewritten)
}

fn source_slice_offset(source: &str, slice: &str) -> usize {
    let source_start = source.as_ptr() as usize;
    let slice_start = slice.as_ptr() as usize;
    let offset = slice_start
        .checked_sub(source_start)
        .expect("CSS parser slices come from their source buffer");
    debug_assert!(source.is_char_boundary(offset));
    offset
}

/// Extends a declaration's removal range through its terminating `;`.
///
/// The recorded declaration already runs through any whitespace and comments
/// before the `;`, because the declaration parser consumes every token up to
/// that delimiter, so the `;` is the next token when present.
fn declaration_removal_end(source: &str, declaration_end: usize) -> usize {
    let mut input = cssparser::ParserInput::new(&source[declaration_end..]);
    let mut parser = cssparser::Parser::new(&mut input);
    match parser.next_including_whitespace_and_comments() {
        Ok(cssparser::Token::Semicolon) => declaration_end + parser.position().byte_index(),
        _ => declaration_end,
    }
}

/// Splits a selector list at its top-level commas. Commas inside strings,
/// comments, functions and `[]`/`()` blocks belong to their selector.
fn split_css_selector_list(selectors: &str) -> Vec<&str> {
    let mut input = cssparser::ParserInput::new(selectors);
    let mut parser = cssparser::Parser::new(&mut input);
    let mut result = Vec::new();
    let mut start = 0;
    loop {
        // Block-opening tokens are returned without their contents; the
        // following `next` call skips the whole block, nested commas included.
        match parser.next_including_whitespace_and_comments() {
            Ok(cssparser::Token::Comma) => {
                let comma_end = parser.position().byte_index();
                result.push(&selectors[start..comma_end - ','.len_utf8()]);
                start = comma_end;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    result.push(&selectors[start..]);
    result
}

/// Returns the byte offset just past the selector's last significant token,
/// excluding trailing whitespace and comments, or zero for a selector made of
/// whitespace and comments only.
fn selector_scope_insertion(selector: &str) -> usize {
    let mut input = cssparser::ParserInput::new(selector);
    let mut parser = cssparser::Parser::new(&mut input);
    let mut last_significant_end = 0;
    loop {
        let token = match parser.next_including_whitespace_and_comments() {
            Ok(token) => token.clone(),
            Err(_) => break,
        };
        match token {
            cssparser::Token::WhiteSpace(_) | cssparser::Token::Comment(_) => continue,
            cssparser::Token::Function(_)
            | cssparser::Token::ParenthesisBlock
            | cssparser::Token::SquareBracketBlock
            | cssparser::Token::CurlyBracketBlock => {
                // Consume the block so the position lands after its closing
                // token, or at the end of input when the block is unterminated.
                let _ = parser.parse_nested_block(|block| {
                    while block.next_including_whitespace_and_comments().is_ok() {}
                    Ok::<_, cssparser::ParseError<'_, ()>>(())
                });
            }
            _ => {}
        }
        last_significant_end = parser.position().byte_index();
    }

    debug_assert!(selector.is_char_boundary(last_significant_end));
    last_significant_end
}

fn xml_element_content_range(source: &str, node: roxmltree::Node<'_, '_>) -> Option<Range<usize>> {
    let element_range = node.range();
    let start_tag_end = root_start_tag_end(source, element_range.start)?;
    let content_start = start_tag_end.checked_add(1)?;
    let closing_tag_start = source[..element_range.end].rfind("</")?;
    (content_start <= closing_tag_start).then_some(content_start..closing_tag_start)
}

fn unique_scope_attribute(
    source: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    unique_attribute_name(source, "data-raikiri-root-opacity-scope", budget)
}

fn unique_attribute_name(
    source: &str,
    base: &str,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    let mut found_base = false;
    let mut max_suffix = 0usize;
    for (start, _) in source.match_indices(base) {
        found_base = true;
        let tail = &source[start + base.len()..];
        let Some(digits) = tail.strip_prefix('-') else {
            continue;
        };
        let digits_len = digits.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            continue;
        }
        let suffix = digits[..digits_len]
            .parse::<usize>()
            .map_err(|_| selector_freeze_limit_error())?;
        max_suffix = max_suffix.max(suffix);
    }

    let name = if !found_base {
        budget.bytes(base.len())?;
        base.to_owned()
    } else {
        let next_suffix = max_suffix
            .checked_add(1)
            .ok_or_else(selector_freeze_limit_error)?;
        let name_len = base
            .len()
            .checked_add(1 + decimal_digits(next_suffix))
            .ok_or_else(selector_freeze_limit_error)?;
        budget.bytes(name_len)?;
        format!("{base}-{next_suffix}")
    };
    Ok(name)
}

fn decimal_digits(value: usize) -> usize {
    value.ilog10() as usize + 1
}

fn xml_attribute_escape_allocation_bytes(value: &str) -> Result<usize, SvgError> {
    let first_pass = value
        .len()
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'&')
                .count()
                .checked_mul(4)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    let second_pass = first_pass
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'<')
                .count()
                .checked_mul(3)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    let third_pass = second_pass
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'"')
                .count()
                .checked_mul(5)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    first_pass
        .checked_add(second_pass)
        .and_then(|bytes| bytes.checked_add(third_pass))
        .ok_or_else(selector_freeze_limit_error)
}

fn xml_text_escape_allocation_bytes(value: &str) -> Result<usize, SvgError> {
    let first_pass = value
        .len()
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'&')
                .count()
                .checked_mul(4)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    let second_pass = first_pass
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'<')
                .count()
                .checked_mul(3)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    let third_pass = second_pass
        .checked_add(
            value
                .bytes()
                .filter(|byte| *byte == b'>')
                .count()
                .checked_mul(3)
                .ok_or_else(selector_freeze_limit_error)?,
        )
        .ok_or_else(selector_freeze_limit_error)?;
    first_pass
        .checked_add(second_pass)
        .and_then(|bytes| bytes.checked_add(third_pass))
        .ok_or_else(selector_freeze_limit_error)
}

fn append_inline_declarations(style: &str, declarations: &str) -> String {
    if style.trim().is_empty() {
        declarations.to_owned()
    } else {
        format!("{style};{declarations}")
    }
}

fn strip_inline_style_properties(style: &str, properties: &[&str]) -> String {
    struct StripProperties<'a> {
        properties: &'a [&'a str],
    }

    impl<'i> cssparser::DeclarationParser<'i> for StripProperties<'_> {
        type Declaration = Option<String>;
        type Error = DeclarationValueError;

        fn parse_value<'t>(
            &mut self,
            name: cssparser::CowRcStr<'i>,
            input: &mut cssparser::Parser<'i, 't>,
            _declaration_start: &cssparser::ParserState,
        ) -> Result<Self::Declaration, cssparser::ParseError<'i, Self::Error>> {
            let remove = self
                .properties
                .iter()
                .any(|property| name.eq_ignore_ascii_case(property));
            if remove {
                while input.next_including_whitespace_and_comments().is_ok() {}
                return Ok(None);
            }

            // Rebuild the declaration from its tokens rather than slicing the
            // source: a raw slice can end inside a comment, string or block,
            // which would swallow whatever the caller appends after it.
            let mut value = String::new();
            serialize_declaration_value(
                input,
                &mut value,
                cssparser::TokenSerializationType::default(),
                0,
            )
            .map_err(|error| input.new_custom_error(error))?;
            let value = value.trim();
            if value.is_empty() {
                return Ok(None);
            }
            let mut declaration = String::new();
            // Writing to a `String` cannot fail.
            let _ = cssparser::serialize_identifier(&name, &mut declaration);
            declaration.push(':');
            declaration.push_str(value);
            Ok(Some(declaration))
        }
    }

    impl<'i> cssparser::AtRuleParser<'i> for StripProperties<'_> {
        type Prelude = ();
        type AtRule = Option<String>;
        type Error = DeclarationValueError;
    }

    impl<'i> cssparser::QualifiedRuleParser<'i> for StripProperties<'_> {
        type Prelude = ();
        type QualifiedRule = Option<String>;
        type Error = DeclarationValueError;
    }

    impl<'i> cssparser::RuleBodyItemParser<'i, Option<String>, DeclarationValueError>
        for StripProperties<'_>
    {
        fn parse_qualified(&self) -> bool {
            false
        }

        fn parse_declarations(&self) -> bool {
            true
        }
    }

    let mut input = cssparser::ParserInput::new(style);
    let mut parser = cssparser::Parser::new(&mut input);
    let mut declaration_parser = StripProperties { properties };
    let mut kept = Vec::new();
    for item in cssparser::RuleBodyParser::new(&mut parser, &mut declaration_parser) {
        match item {
            Ok(Some(declaration)) => kept.push(declaration),
            Ok(None) => {}
            Err((error, _)) => {
                // The SVG parser stops reading a style at a value nested this
                // deep, so the declarations after it are left out too and the
                // rewritten style reads as the original did.
                if declaration_value_error(&error) == DeclarationValueError::TooDeep {
                    break;
                }
            }
        }
    }
    kept.join(";")
}

/// Why a declaration value could not be reserialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeclarationValueError {
    /// A bad string or bad URL, which makes the declaration invalid.
    Invalid,
    /// Blocks nested deeper than [`MAX_CSS_NESTING`].
    TooDeep,
}

fn declaration_value_error(
    error: &cssparser::ParseError<'_, DeclarationValueError>,
) -> DeclarationValueError {
    match error.kind {
        cssparser::ParseErrorKind::Custom(error) => error,
        cssparser::ParseErrorKind::Basic(_) => DeclarationValueError::Invalid,
    }
}

/// Serialize the remaining tokens of `input` into `out`, dropping comments,
/// closing every block that the source leaves open, and separating tokens
/// that would otherwise run together. Fails on a bad string or bad URL, which
/// makes the declaration invalid anyway, and on blocks nested deeper than
/// [`MAX_CSS_NESTING`] rather than follow them one stack frame each. Returns
/// the serialization type of the last token written.
fn serialize_declaration_value(
    input: &mut cssparser::Parser<'_, '_>,
    out: &mut String,
    mut previous: cssparser::TokenSerializationType,
    depth: usize,
) -> Result<cssparser::TokenSerializationType, DeclarationValueError> {
    use cssparser::{ToCss, Token};

    if depth >= MAX_CSS_NESTING {
        return Err(DeclarationValueError::TooDeep);
    }
    loop {
        let token = match input.next_including_whitespace() {
            Ok(token) => token.clone(),
            Err(_) => return Ok(previous),
        };
        let closing = match token {
            Token::BadString(_) | Token::BadUrl(_) => return Err(DeclarationValueError::Invalid),
            Token::Function(_) | Token::ParenthesisBlock => Some(Token::CloseParenthesis),
            Token::SquareBracketBlock => Some(Token::CloseSquareBracket),
            Token::CurlyBracketBlock => Some(Token::CloseCurlyBracket),
            _ => None,
        };
        let kind = token.serialization_type();
        if previous.needs_separator_when_before(kind) {
            out.push_str("/**/");
        }
        // Writing to a `String` cannot fail.
        let _ = token.to_css(out);
        previous = kind;
        if let Some(closing) = closing {
            let inner = input
                .parse_nested_block(|input| {
                    serialize_declaration_value(input, out, previous, depth + 1)
                        .map_err(|error| input.new_custom_error(error))
                })
                .map_err(|error| declaration_value_error(&error))?;
            let kind = closing.serialization_type();
            if inner.needs_separator_when_before(kind) {
                out.push_str("/**/");
            }
            let _ = closing.to_css(out);
            previous = kind;
        }
    }
}

fn escape_xml_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn escape_xml_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn root_start_tag_end(source: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    source
        .as_bytes()
        .iter()
        .enumerate()
        .skip(start)
        .find_map(|(index, byte)| match (*byte, quote) {
            (b'\'', None) => {
                quote = Some(b'\'');
                None
            }
            (b'"', None) => {
                quote = Some(b'"');
                None
            }
            (b'\'', Some(b'\'')) | (b'"', Some(b'"')) => {
                quote = None;
                None
            }
            (b'>', None) => Some(index),
            _ => None,
        })
}

fn with_inherited_color(source: &str, color: [u8; 4]) -> Result<String, SvgError> {
    let xml = roxmltree::Document::parse(source)
        .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let root = xml.root_element();
    if root.attribute("color").is_some() {
        return Ok(source.to_owned());
    }

    let start = root.range().start;
    let bytes = source.as_bytes();
    let mut quote = None;
    let end = bytes
        .iter()
        .enumerate()
        .skip(start)
        .find_map(|(index, byte)| match (*byte, quote) {
            (b'\'', None) => {
                quote = Some(b'\'');
                None
            }
            (b'"', None) => {
                quote = Some(b'"');
                None
            }
            (b'\'', Some(b'\'')) | (b'"', Some(b'"')) => {
                quote = None;
                None
            }
            (b'>', None) => Some(index),
            _ => None,
        })
        .ok_or_else(|| SvgError::InvalidDocument("unterminated SVG root tag".to_owned()))?;
    let insertion = if end > start && bytes[end - 1] == b'/' {
        end - 1
    } else {
        end
    };

    let [red, green, blue, alpha] = color;
    let color_attribute = format!(
        " color=\"rgba({red}, {green}, {blue}, {:.6})\"",
        f32::from(alpha) / 255.0
    );
    let mut result = String::with_capacity(source.len() + color_attribute.len());
    result.push_str(&source[..insertion]);
    result.push_str(&color_attribute);
    result.push_str(&source[insertion..]);
    Ok(result)
}

fn checked_output_size(
    viewport: SvgViewport,
    caller_limit: Option<u64>,
) -> Result<(u32, u32, usize), SvgError> {
    if !viewport.width.is_finite()
        || !viewport.height.is_finite()
        || viewport.width <= 0.0
        || viewport.height <= 0.0
    {
        return Err(SvgError::InvalidViewport);
    }

    let rounded_width = viewport.width.ceil();
    let rounded_height = viewport.height.ceil();
    if rounded_width > i32::MAX as f32 / 4.0 || rounded_height > i32::MAX as f32 / 4.0 {
        return Err(SvgError::InvalidViewport);
    }
    let width = rounded_width as u32;
    let height = rounded_height as u32;
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(SvgError::InvalidViewport)?;
    let limit = caller_limit.map_or(DEFAULT_MAX_OUTPUT_BYTES, |value| {
        value.min(DEFAULT_MAX_OUTPUT_BYTES)
    });
    if bytes > limit {
        return Err(SvgError::OutputLimitExceeded { bytes, limit });
    }
    let byte_len = usize::try_from(bytes).map_err(|_| SvgError::InvalidViewport)?;
    Ok((width, height, byte_len))
}

fn allocate_transparent_pixels(byte_len: usize) -> Result<Vec<u8>, SvgError> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(byte_len)
        .map_err(|_| SvgError::AllocationFailed)?;
    pixels.resize(byte_len, 0);
    Ok(pixels)
}

/// Draws `tree` stretched to `viewport`, in device pixels, on a `width` by
/// `height` pixmap.
/// Whether `error` refuses a picture because the budget it shares is spent.
fn spends_shared_work(error: &SvgError) -> bool {
    matches!(
        error,
        SvgError::DrawLimitExceeded {
            budget: SvgDrawBudget::SharedWork,
            ..
        }
    )
}

fn render_tree(
    tree: &usvg::Tree,
    width: u32,
    height: u32,
    viewport: SvgViewport,
    (opacity, neutralized_root_opacity): (f32, Option<f32>),
    shared_work: Option<&SvgWorkBudget>,
    pixels: &mut Vec<u8>,
) -> Result<(), SvgError> {
    let size =
        resvg::tiny_skia::IntSize::from_wh(width, height).ok_or(SvgError::InvalidViewport)?;
    let backing = std::mem::take(pixels);
    let mut pixmap =
        resvg::tiny_skia::Pixmap::from_vec(backing, size).ok_or(SvgError::AllocationFailed)?;
    let svg_size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        viewport.width / svg_size.width(),
        viewport.height / svg_size.height(),
    );
    // The drawing check goes first: it stops after a bounded number of steps,
    // and it visits every node that the filter check visits.
    let drawing = drawing::check(tree, transform, (width, height))?;
    let filtering = filters::check(tree, transform, (width, height))?;
    if let Some(work) = shared_work {
        work.spend(drawing.saturating_add(filtering))?;
    }
    // resvg panics on some inputs that the checks do not foresee; such a
    // picture fails like a document that cannot be drawn.
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        resvg::render(tree, transform, &mut pixmap.as_mut());
    }));
    if let Err(payload) = rendered {
        return Err(SvgError::InvalidDocument(format!(
            "{RENDERER_PANIC}: {}",
            panic_message(payload.as_ref())
        )));
    }

    if let Some(root_opacity) = neutralized_root_opacity
        .filter(|opacity| *opacity < 1.0 && !within_four_ulps_of_one(*opacity))
    {
        // usvg exposes the parsed tree but not a setter for the source root
        // group's opacity. Remove that final premultiplied group multiplier so
        // the host paint layer can apply it once around SVG content and box
        // decorations together. The source root background is omitted before
        // rendering because usvg stores it outside the source root group.
        let inverse_opacity = 1.0 / root_opacity;
        for channel in pixmap.data_mut() {
            *channel = (f32::from(*channel) * inverse_opacity)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }

    if opacity < 1.0 {
        for pixel in pixmap.data_mut().chunks_exact_mut(4) {
            for channel in pixel {
                *channel = (f32::from(*channel) * opacity).round() as u8;
            }
        }
    }
    *pixels = pixmap.take_demultiplied();
    Ok(())
}

fn within_four_ulps_of_one(value: f32) -> bool {
    value <= 1.0 && 1.0_f32.to_bits().saturating_sub(value.to_bits()) <= 4
}

#[cfg(test)]
mod tests;
