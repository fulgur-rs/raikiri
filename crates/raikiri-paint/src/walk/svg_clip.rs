//! The outlines of the SVG `clipPath` elements that `clip-path: url()`
//! names (CSS Masking 1 §5.1), found once per reference.
//!
//! Finding an outline means serializing the `<svg>` that holds the clip path
//! and parsing it again, which costs as much as the size of that SVG. Boxes
//! of many sizes may name the same clip path, so once a second size is asked
//! for, the outline is parsed at a few probe sizes, and the outline of any
//! other size is worked out from them: the points of an outline in
//! `objectBoundingBox` units scale with the box, those in `userSpaceOnUse`
//! units stay put, and percentages of the box move them linearly. The fit is
//! checked at the corners of [`FITTED_SIZES`], the smallest and largest
//! widths and heights in every combination, and only trusted between them:
//! a clamp (a corner radius capped at half the rectangle) may stop or start
//! beyond them. An outline that follows the box size in any
//! other way (a circle radius in percent of the box diagonal), and a box size
//! outside that range, is parsed for each size, up to [`PER_SIZE_PARSES`]
//! times per reference. All the parsing of one document is bounded by
//! [`PARSE_BUDGET`] bytes of SVG.

use super::compositing::ClipShape;
use kurbo::{BezPath, PathEl, Point, Vec2};
use peniko::Fill;
use raikiri_traits::{RenderWarning, ResourceKind, WarningKind};
use std::collections::HashMap;
use std::sync::Arc;

const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// The box size the outline is fitted at, and the sizes one step wider and
/// one step taller (powers of two keep the steps exact).
const PROBE: f64 = 256.0;
/// Box sizes the linear fit of the probes is checked against: the corners
/// of [`FITTED_SIZES`]. A clamp (a corner radius capped at half the
/// rectangle) takes effect at some of them, in small boxes or in boxes much
/// wider than tall. An outline point built from such clamps that matches the
/// fit at the probes inside and at every corner matches it everywhere
/// between.
const CHECKS: [(f64, f64); 4] = [
    (12.0, 12.0),
    (12.0, 1280.0),
    (1280.0, 12.0),
    (1280.0, 1280.0),
];
/// The widths and heights of the boxes whose outline the fit gives, in any
/// combination; the outline of a larger or smaller box is parsed for its
/// size.
const FITTED_SIZES: std::ops::RangeInclusive<f64> = 12.0..=1280.0;
/// How many outlines of one reference that does not follow the box size
/// linearly are parsed for one box size each. Past that, the fit of the
/// probes stands in, so that a document cannot make painting parse its SVG
/// once per box.
const PER_SIZE_PARSES: usize = 32;
/// The bytes of SVG source that finding the outlines of one document may
/// parse. Past that, the references left clip nothing.
const PARSE_BUDGET: usize = 64 << 20;

/// The outlines of the clip paths of one document, by reference.
pub(super) struct SvgClipOutlines {
    /// The first element of the document with each `id`, in tree order.
    ids: Option<HashMap<String, usize>>,
    /// The serialization of each `<svg>` that holds a referenced clip path.
    sources: HashMap<usize, Option<Arc<str>>>,
    /// Each reference; `None` for a reference to no clip path.
    references: HashMap<String, Option<Reference>>,
    /// The bytes of SVG source parsed, and the most it may be.
    budget: Budget,
}

/// How much SVG source finding the outlines has parsed.
struct Budget {
    parsed: usize,
    limit: usize,
    /// The bytes that parsing would have reached when the limit first
    /// stopped it, until it is reported.
    exceeded: Option<usize>,
}

/// One clip path that `clip-path: url()` names.
struct Reference {
    /// The units of the clip path are `objectBoundingBox`.
    object_bounding_box: bool,
    /// The `<svg>` that holds the clip path, serialized.
    source: Arc<str>,
    /// The `id` of the clip path.
    id: String,
    /// The outlines parsed for one box size each.
    sizes: HashMap<(u64, u64), Option<ClipShape>>,
    /// The fit of the outline to the box size, once a second size is asked
    /// for; `Some(None)` when the probes could not be parsed.
    fitted: Option<Option<Fitted>>,
    /// How many outlines were parsed for one box size each after the fit.
    per_size_parses: usize,
}

/// What the probes found out about the outline of one clip path.
struct Fitted {
    /// The outline at any box size, worked out from the probes.
    fit: Fit,
    /// Whether the fit gives the outline of every box size; when not, the
    /// outline is parsed for each size.
    linear: bool,
}

/// The outline of a clip path as a function of the box size.
enum Fit {
    /// The parser left the box out: everything is clipped away.
    Empty,
    /// Each point is `origin + width * per_width + height * per_height`.
    Linear {
        elements: Vec<PathEl>,
        per_width: Vec<Vec2>,
        per_height: Vec<Vec2>,
        fill: Fill,
    },
}

impl Default for SvgClipOutlines {
    fn default() -> Self {
        Self {
            ids: None,
            sources: HashMap::new(),
            references: HashMap::new(),
            budget: Budget {
                parsed: 0,
                limit: PARSE_BUDGET,
                exceeded: None,
            },
        }
    }
}

impl SvgClipOutlines {
    /// The outline of the SVG `clipPath` element of `document` that the
    /// `clip-path` reference `url` names, for a box of `width` by `height`
    /// at the origin. Only a reference to an element of the same document is
    /// followed; a reference to nothing, or to an element that is no
    /// `clipPath`, clips nothing (CSS Masking 1 §5.1).
    pub(super) fn outline(
        &mut self,
        document: &raikiri_dom::Document,
        url: &str,
        width: f64,
        height: f64,
    ) -> Option<ClipShape> {
        if !self.references.contains_key(url) {
            let reference = self.reference(document, url);
            self.references.insert(url.to_owned(), reference);
        }
        let Self {
            references, budget, ..
        } = self;
        let reference = references.get_mut(url)?.as_mut()?;
        // An empty box has no bounding box for `objectBoundingBox` units to
        // map onto, and they clip everything away. Units of `userSpaceOnUse`
        // do not depend on the size of the box: any size outlines them.
        let sized = |length: f64| length.is_finite() && length > 0.0;
        let (width, height) = if sized(width) && sized(height) {
            (width, height)
        } else if reference.object_bounding_box {
            return Some((BezPath::new(), Fill::NonZero));
        } else {
            (1.0, 1.0)
        };
        let key = (width.to_bits(), height.to_bits());
        if let Some(outline) = reference.sizes.get(&key) {
            return outline.clone();
        }
        // Most references are named by boxes of one size: the first size is
        // parsed as it is, and the probes wait for a second one.
        if !reference.sizes.is_empty() {
            let fitted = reference
                .fitted
                .get_or_insert_with(|| fit(budget, &reference.source, &reference.id));
            let parses_left = reference.per_size_parses < PER_SIZE_PARSES;
            let in_range = FITTED_SIZES.contains(&width) && FITTED_SIZES.contains(&height);
            match fitted {
                Some(fitted) if (fitted.linear && in_range) || !parses_left => {
                    return Some(fitted.fit.at(width, height));
                }
                None if !parses_left => return None,
                _ => reference.per_size_parses += 1,
            }
        }
        let outline = budget
            .parse(&reference.source, &reference.id, width, height)
            .map(|outline| outline.unwrap_or_else(|| (BezPath::new(), Fill::NonZero)));
        reference.sizes.insert(key, outline.clone());
        outline
    }

    /// The warning that the parse budget ran out, once.
    pub(super) fn take_warning(&mut self) -> Option<RenderWarning> {
        let actual = self.budget.exceeded.take()?;
        Some(RenderWarning::new(
            WarningKind::ResourceLimitExceeded {
                kind: ResourceKind::Svg,
                limit: self.budget.limit as u64,
                actual: actual as u64,
            },
            "clip-path: SVG clip paths past the parse budget clip nothing".to_owned(),
        ))
    }

    /// The clip path that `url` names, or `None` when it names no
    /// `clipPath` of `document`.
    fn reference(&mut self, document: &raikiri_dom::Document, url: &str) -> Option<Reference> {
        let id = url.strip_prefix('#')?;
        let is_svg = |node_id: usize, tag: &str| {
            document.get_node(node_id).is_some_and(|node| {
                node.tag_name() == Some(tag) && node.namespace_uri() == Some(SVG_NS)
            })
        };
        let clip = *self
            .ids
            .get_or_insert_with(|| element_ids(document))
            .get(id)?;
        if !is_svg(clip, "clipPath") {
            return None;
        }
        let svg = document
            .ancestors(clip)
            .find(|&ancestor| is_svg(ancestor, "svg"))?;
        // Clip paths of one `<svg>` share its serialization.
        let source = self
            .sources
            .entry(svg)
            .or_insert_with(|| {
                document
                    .serialize_svg_subtree(svg)
                    .ok()
                    .flatten()
                    .map(Arc::from)
            })
            .clone()?;
        Some(Reference {
            object_bounding_box: document.get_node(clip)?.attribute("clipPathUnits")
                == Some("objectBoundingBox"),
            source,
            id: id.to_owned(),
            sizes: HashMap::new(),
            fitted: None,
            per_size_parses: 0,
        })
    }
}

impl Budget {
    /// The outline of the clip path `id` of `source` for a box of `width` by
    /// `height`: `None` when the clip path cannot be parsed or the budget
    /// has run out, `Some(None)` when the parser left the box out.
    fn parse(
        &mut self,
        source: &str,
        id: &str,
        width: f64,
        height: f64,
    ) -> Option<Option<ClipShape>> {
        let parsed = self.parsed.saturating_add(source.len());
        if parsed > self.limit {
            self.exceeded.get_or_insert(parsed);
            return None;
        }
        self.parsed = parsed;
        let outline =
            raikiri_svg::clip_path_outline(source, id, width as f32, height as f32).ok()?;
        Some(outline.map(|outline| {
            let fill = if outline.even_odd {
                Fill::EvenOdd
            } else {
                Fill::NonZero
            };
            (outline.path, fill)
        }))
    }
}

impl Fit {
    /// The outline for a box of `width` by `height`.
    fn at(&self, width: f64, height: f64) -> ClipShape {
        let Fit::Linear {
            elements,
            per_width,
            per_height,
            fill,
        } = self
        else {
            return (BezPath::new(), Fill::NonZero);
        };
        let mut index = 0;
        let mut point = |origin: Point| {
            let moved = origin + per_width[index] * width + per_height[index] * height;
            index += 1;
            moved
        };
        let path = elements
            .iter()
            .map(|element| map_points(*element, &mut point))
            .collect();
        (BezPath::from_vec(path), *fill)
    }
}

/// The first element of `document` with each `id`, in tree order.
fn element_ids(document: &raikiri_dom::Document) -> HashMap<String, usize> {
    let mut ids = HashMap::new();
    let mut stack = vec![document.root_index()];
    while let Some(node_id) = stack.pop() {
        let node = document.get_node(node_id);
        if let Some(id) = node.and_then(|node| node.attribute("id")) {
            ids.entry(id.to_owned()).or_insert(node_id);
        }
        stack.extend(node.into_iter().flat_map(|node| node.children.iter().rev()));
    }
    ids
}

/// Parse the clip path `id` of `source` at the probe sizes and fit its
/// outline to the box size; `None` when the probes cannot be parsed.
fn fit(budget: &mut Budget, source: &str, id: &str) -> Option<Fitted> {
    let origin = budget.parse(source, id, PROBE, PROBE)?;
    let wider = budget.parse(source, id, 2.0 * PROBE, PROBE)?;
    let taller = budget.parse(source, id, PROBE, 2.0 * PROBE)?;
    let fit = fit_probes(origin.as_ref(), wider.as_ref(), taller.as_ref());
    let linear = fit.as_ref().is_some_and(|fit| {
        CHECKS.iter().all(|&(width, height)| {
            let parsed = budget.parse(source, id, width, height);
            parsed.is_some_and(|parsed| matches_outline(&fit.at(width, height), parsed.as_ref()))
        })
    });
    // Probes that disagree on the shape of the outline leave the outline of
    // the first one to stand in once the per-size parses run out.
    let fit = fit
        .or_else(|| fit_probes(origin.as_ref(), origin.as_ref(), origin.as_ref()))
        .unwrap_or(Fit::Empty);
    Some(Fitted { fit, linear })
}

/// The linear fit of three outlines parsed one step apart in width and in
/// height, or `None` when they do not have the same shape.
fn fit_probes(
    origin: Option<&ClipShape>,
    wider: Option<&ClipShape>,
    taller: Option<&ClipShape>,
) -> Option<Fit> {
    let (Some(origin), Some(wider), Some(taller)) = (origin, wider, taller) else {
        return (origin.is_none() && wider.is_none() && taller.is_none()).then_some(Fit::Empty);
    };
    let same = |other: &ClipShape| other.1 == origin.1 && same_kinds(&origin.0, &other.0);
    if !same(wider) || !same(taller) {
        return None;
    }
    let (origin_points, wider_points, taller_points) =
        (points(&origin.0), points(&wider.0), points(&taller.0));
    let per_width: Vec<Vec2> = wider_points
        .iter()
        .zip(&origin_points)
        .map(|(wider, origin)| (*wider - *origin) / PROBE)
        .collect();
    let per_height: Vec<Vec2> = taller_points
        .iter()
        .zip(&origin_points)
        .map(|(taller, origin)| (*taller - *origin) / PROBE)
        .collect();
    let mut index = 0;
    let mut zero = |point: Point| {
        let moved = point - per_width[index] * PROBE - per_height[index] * PROBE;
        index += 1;
        moved
    };
    let elements = origin
        .0
        .elements()
        .iter()
        .map(|element| map_points(*element, &mut zero))
        .collect();
    Some(Fit::Linear {
        elements,
        per_width,
        per_height,
        fill: origin.1,
    })
}

/// Whether the fitted outline `fitted` is the parsed outline `parsed`, up to
/// the precision of the parser.
fn matches_outline(fitted: &ClipShape, parsed: Option<&ClipShape>) -> bool {
    let Some(parsed) = parsed else {
        return fitted.0.elements().is_empty();
    };
    fitted.1 == parsed.1
        && same_kinds(&fitted.0, &parsed.0)
        && points(&fitted.0)
            .iter()
            .zip(points(&parsed.0))
            .all(|(fitted, parsed)| {
                let tolerance = 0.01 + 1e-5 * parsed.x.abs().max(parsed.y.abs());
                (fitted.x - parsed.x).abs() <= tolerance && (fitted.y - parsed.y).abs() <= tolerance
            })
}

/// Whether `a` and `b` have the same elements, whatever their points.
fn same_kinds(a: &BezPath, b: &BezPath) -> bool {
    a.elements().len() == b.elements().len()
        && a.elements()
            .iter()
            .zip(b.elements())
            .all(|(a, b)| std::mem::discriminant(a) == std::mem::discriminant(b))
}

/// The points of `path`, in order.
fn points(path: &BezPath) -> Vec<Point> {
    let mut found = Vec::new();
    for element in path.elements() {
        map_points(*element, &mut |point| {
            found.push(point);
            point
        });
    }
    found
}

/// `element` with each of its points mapped by `map`, in order.
fn map_points(element: PathEl, map: &mut impl FnMut(Point) -> Point) -> PathEl {
    match element {
        PathEl::MoveTo(p) => PathEl::MoveTo(map(p)),
        PathEl::LineTo(p) => PathEl::LineTo(map(p)),
        PathEl::QuadTo(p1, p2) => {
            let p1 = map(p1);
            PathEl::QuadTo(p1, map(p2))
        }
        PathEl::CurveTo(p1, p2, p3) => {
            let p1 = map(p1);
            let p2 = map(p2);
            PathEl::CurveTo(p1, p2, map(p3))
        }
        PathEl::ClosePath => PathEl::ClosePath,
    }
}

#[cfg(test)]
mod tests;
