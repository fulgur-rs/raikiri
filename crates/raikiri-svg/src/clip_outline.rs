//! The outline of an SVG `clipPath` that a CSS `clip-path: url(#id)` names on
//! an element of an HTML document (CSS Masking 1 §5.1).

use usvg::{Node, tiny_skia_path};

use crate::{SvgDocument, SvgError};

/// The id of the box that references the clip path in the parsed document.
const HOST_ID: &str = "raikiri-clip-path-host";

/// The inline style of that box. It outweighs the style sheets of the
/// document, which could otherwise leave the box unpainted, so the parser
/// drops it, or give it a clip, mask or filter of their own.
const HOST_STYLE: &str = "display:inline;visibility:visible;opacity:1;fill:#000;fill-opacity:1;\
                          stroke:none;mask:none;filter:none;";

/// The outline of the `clipPath` element `id` in the SVG document `source`,
/// applied to a box of `width` by `height` at the origin: the union of the
/// shapes it holds, in the coordinates of that box. Units of
/// `objectBoundingBox` map onto the box, and units of `userSpaceOnUse` are
/// those of the box.
///
/// Returns `Ok(None)` when `source` holds no `clipPath` of that id, or one
/// with no shape: the parser leaves out what such a clip path clips. The
/// `clip-rule` of a clip path with one shape is kept. The outline of several
/// shapes is filled with the nonzero rule, so their own rules are not kept,
/// nor are the clip paths of the shapes themselves. Text in the clip path,
/// which needs the fonts of the document, adds nothing.
///
/// # Errors
///
/// The errors of [`SvgDocument::parse`] for the document that references the
/// clip path.
#[doc(hidden)]
pub fn clip_path_outline(
    source: &str,
    id: &str,
    width: f32,
    height: f32,
) -> Result<Option<ClipPathOutline>, SvgError> {
    if id.is_empty()
        || id.chars().any(|c| {
            matches!(c, '"' | '\'' | '<' | '>' | '&' | '(' | ')' | '\\') || c.is_whitespace()
        })
        || !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
    {
        return Ok(None);
    }
    // A box that references the clip path, after the document that holds
    // it, so that the parser keeps the clip path.
    let host = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{source}<rect id="{HOST_ID}" width="{width}" height="{height}" style="{HOST_STYLE}clip-path:url(#{id})"/></svg>"#
    );
    let document = SvgDocument::parse(host.as_bytes())?;
    Ok(document.tree.as_ref().and_then(host_outline))
}

/// The outline of a `clipPath` (see [`clip_path_outline`]).
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPathOutline {
    /// The shapes of the clip path.
    pub path: kurbo::BezPath,
    /// Whether `path` is filled with the even-odd rule rather than the
    /// nonzero rule.
    pub even_odd: bool,
}

/// The outline of the clip path of the host box of `tree`, or `None` when
/// the parser left the box out.
fn host_outline(tree: &usvg::Tree) -> Option<ClipPathOutline> {
    // The parser leaves the box out when the clip path is missing or
    // invalid; another group of the document may then come last.
    let Some(Node::Group(group)) = tree.root().children().last() else {
        return None;
    };
    let hosts = |node: &Node| matches!(node, Node::Path(path) if path.id() == HOST_ID);
    let clip = group
        .children()
        .iter()
        .any(hosts)
        .then(|| group.clip_path())??;
    let mut found = Vec::new();
    shapes(clip.root(), clip.transform(), &mut found);
    // One shape keeps its own rule.
    if let [(path, even_odd)] = found.as_slice() {
        return Some(ClipPathOutline {
            path: path.clone(),
            even_odd: *even_odd,
        });
    }
    let mut path = kurbo::BezPath::new();
    for (mut shape, _) in found {
        // The clip region is the union of the shapes, but the outline is
        // filled with the nonzero rule: a shape wound the other way would
        // cancel where it overlaps another. Winding every shape the same
        // way keeps the overlap.
        if kurbo::Shape::area(&shape) < 0.0 {
            shape = shape.reverse_subpaths();
        }
        path.extend(shape);
    }
    Some(ClipPathOutline {
        path,
        even_odd: false,
    })
}

/// Adds the shapes of `group`, drawn through `transform`, to `found`, each
/// with whether its `clip-rule` is `evenodd`.
fn shapes(
    group: &usvg::Group,
    transform: tiny_skia_path::Transform,
    found: &mut Vec<(kurbo::BezPath, bool)>,
) {
    for node in group.children() {
        match node {
            Node::Path(path) if path.is_visible() => {
                let mut shape = bez_path(path.data());
                shape.apply_affine(affine(transform));
                let even_odd = path
                    .fill()
                    .is_some_and(|fill| fill.rule() == usvg::FillRule::EvenOdd);
                found.push((shape, even_odd));
            }
            Node::Group(inner) => shapes(inner, transform.pre_concat(inner.transform()), found),
            _ => {}
        }
    }
}

fn affine(transform: tiny_skia_path::Transform) -> kurbo::Affine {
    kurbo::Affine::new(
        [
            transform.sx,
            transform.ky,
            transform.kx,
            transform.sy,
            transform.tx,
            transform.ty,
        ]
        .map(f64::from),
    )
}

fn bez_path(path: &tiny_skia_path::Path) -> kurbo::BezPath {
    let point = |point: tiny_skia_path::Point| kurbo::Point::new(point.x.into(), point.y.into());
    let mut out = kurbo::BezPath::new();
    for segment in path.segments() {
        match segment {
            tiny_skia_path::PathSegment::MoveTo(to) => out.move_to(point(to)),
            tiny_skia_path::PathSegment::LineTo(to) => out.line_to(point(to)),
            tiny_skia_path::PathSegment::QuadTo(control, to) => {
                out.quad_to(point(control), point(to));
            }
            tiny_skia_path::PathSegment::CubicTo(control1, control2, to) => {
                out.curve_to(point(control1), point(control2), point(to));
            }
            tiny_skia_path::PathSegment::Close => out.close_path(),
        }
    }
    out
}

#[cfg(test)]
mod tests;
