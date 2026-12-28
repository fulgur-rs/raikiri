//! The CSS `transform`, `transform-origin` and `transform-box` of SVG
//! elements, as a host cascade declares them.
//!
//! SVG renderers such as usvg read the `transform` attribute in SVG syntax and
//! resolve `transform-origin` against the nearest viewport only. CSS
//! Transforms 1 §6 resolves both the origin and the percentages of a
//! `translate()` against the element's reference box, which for `fill-box`
//! and `stroke-box` is the element's bounding box. This module measures that
//! box with the SVG reader itself and writes the whole transform, origin
//! included, as one `matrix()` attribute that any SVG reader applies alike.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use super::{SVG_NAMESPACE, SelectorFreezeBudget, SvgError, SvgViewport};

/// The transform properties a host declares for one element. Each holds the
/// declared value text.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DeclaredTransform {
    transform: Option<String>,
    origin: Option<String>,
    reference: Option<String>,
}

/// The declared transform properties of the elements of one SVG, by element
/// preorder index.
pub(crate) type DeclaredTransforms = BTreeMap<usize, DeclaredTransform>;

/// Records the declaration `raw` named `name` for the element at `index` when
/// it is one of the transform properties, and says whether it was.
pub(crate) fn record(
    declared: &mut DeclaredTransforms,
    index: usize,
    name: &str,
    raw: &str,
) -> bool {
    let field: fn(&mut DeclaredTransform) -> &mut Option<String> =
        if name.eq_ignore_ascii_case("transform") {
            |entry| &mut entry.transform
        } else if name.eq_ignore_ascii_case("transform-origin") {
            |entry| &mut entry.origin
        } else if name.eq_ignore_ascii_case("transform-box") {
            |entry| &mut entry.reference
        } else {
            return false;
        };
    *field(declared.entry(index).or_default()) = Some(declaration_value(raw).to_owned());
    true
}

/// The value of the declaration `raw`, without its name and `!important`.
fn declaration_value(raw: &str) -> &str {
    let value = raw.split_once(':').map_or(raw, |(_, value)| value).trim();
    match value.rfind('!') {
        Some(bang) if value[bang + 1..].trim().eq_ignore_ascii_case("important") => {
            value[..bang].trim_end()
        }
        _ => value,
    }
}

/// A `<length-percentage>` as a percentage of a box side plus a length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Offset {
    pub(crate) percent: f32,
    pub(crate) px: f32,
}

impl Offset {
    fn resolve(self, start: f32, size: f32) -> f32 {
        start + size * self.percent / 100.0 + self.px
    }
}

/// One function of a transform list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Function {
    Matrix(usvg::Transform),
    Translate(Offset, Offset),
}

/// The reference box of an element (CSS Transforms 1 §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reference {
    Fill,
    Stroke,
    View,
}

impl Reference {
    /// `content-box` and `border-box` stand for `fill-box` and `stroke-box`
    /// on an SVG element, which has no CSS layout box.
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "fill-box" | "content-box" => Self::Fill,
            "stroke-box" | "border-box" => Self::Stroke,
            _ => Self::View,
        }
    }
}

/// What one element needs to have its transform written out.
struct Plan {
    element: usize,
    functions: Vec<Function>,
    origin: (Offset, Offset),
    reference: Reference,
}

/// A box as `x`, `y`, `width` and `height`.
pub(crate) type Rect = (f32, f32, f32, f32);

/// The properties the resolved attribute stands for, which an SVG reader
/// would otherwise apply again from the element's `style` attribute.
pub(crate) const PROPERTIES: [&str; 3] = ["transform", "transform-origin", "transform-box"];

/// Writes the declared transforms of the elements of `source` as `matrix()`
/// attributes, each resolved against the element's reference box.
///
/// An element whose transform, origin or box cannot be read here keeps what
/// its source says.
pub(crate) fn resolve(
    mut source: String,
    declared: &DeclaredTransforms,
    viewport: SvgViewport,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    if declared.is_empty() {
        return Ok(source);
    }
    // What an element's box depends on: the elements inside it, and for a
    // `use`, the element it draws and the elements inside that. Rewriting
    // attributes keeps every element where it is in preorder.
    budget.bytes(source.len())?;
    let (ends, targets) = {
        let xml = roxmltree::Document::parse(&source)
            .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
        let elements: Vec<_> = xml.descendants().filter(|node| node.is_element()).collect();
        SelectorFreezeBudget::consume(&mut budget.checks, elements.len())?;
        let first_with_id = first_with_id(&elements);
        let ends: Vec<usize> = elements
            .iter()
            .enumerate()
            .map(|(index, node)| index + node.descendants().filter(|n| n.is_element()).count() - 1)
            .collect();
        let targets: Vec<Option<usize>> = elements
            .iter()
            .map(|node| {
                let target = node
                    .attributes()
                    .find(|attribute| attribute.name() == "href")
                    .and_then(|attribute| href_id(attribute.value()))?;
                let target = first_with_id.get(target)?;
                elements.iter().position(|node| node == target)
            })
            .collect();
        (ends, targets)
    };
    let measured = |index: usize| {
        declared[&index]
            .reference
            .as_deref()
            .is_some_and(|text| Reference::parse(text) != Reference::View)
    };
    // The elements whose subtrees a measured element's box draws: its own,
    // and those of what a `use` in any of them references, in turn.
    let mut reach = BTreeMap::<usize, Vec<usize>>::new();
    for &index in declared.keys().filter(|&&index| measured(index)) {
        let mut starts = vec![index];
        let mut seen = BTreeSet::from([index]);
        let mut next = 0;
        while let Some(&start) = starts.get(next) {
            next += 1;
            let end = ends.get(start).copied().unwrap_or(start);
            SelectorFreezeBudget::consume(&mut budget.checks, end + 1 - start)?;
            for element in start..=end {
                if let Some(target) = targets.get(element).copied().flatten()
                    && seen.insert(target)
                {
                    starts.push(target);
                }
            }
        }
        reach.insert(index, starts);
    }
    // An element is resolved once what its box depends on is, each round on
    // the source the rounds before it wrote. A `use` that draws itself, which
    // the reader refuses to draw, cannot wait on itself for ever.
    let mut pending: BTreeSet<usize> = declared.keys().copied().collect();
    while !pending.is_empty() {
        SelectorFreezeBudget::consume(&mut budget.checks, pending.len())?;
        let waits = |index: usize| {
            let inside = |start: usize| {
                let end = ends.get(start).copied().unwrap_or(start);
                pending.range(start..=end).any(|&other| other != index)
            };
            reach
                .get(&index)
                .is_some_and(|starts| starts.iter().any(|&start| inside(start)))
        };
        let mut ready: Vec<usize> = pending
            .iter()
            .copied()
            .filter(|&index| !waits(index))
            .collect();
        if ready.is_empty() {
            ready = pending.iter().copied().collect();
        }
        budget.bytes(source.len())?;
        let xml = roxmltree::Document::parse(&source)
            .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
        let elements: Vec<_> = xml.descendants().filter(|node| node.is_element()).collect();
        let resolved = resolve_round(&source, &elements, &ready, declared, viewport, budget)?;
        for index in &ready {
            pending.remove(index);
        }
        source = resolved;
    }
    Ok(source)
}

/// The requests at `indices` of `elements`, every element in preorder, by
/// their positions in `indices`, in rounds in which no element's box is
/// drawn from another's: neither lies inside the other, or inside what a
/// `use` inside the other draws.
pub(crate) fn measurement_rounds(
    elements: &[roxmltree::Node<'_, '_>],
    indices: &[usize],
    budget: &mut SelectorFreezeBudget,
) -> Result<Vec<Vec<usize>>, SvgError> {
    let first_with_id = first_with_id(elements);
    let ends: Vec<usize> = elements
        .iter()
        .enumerate()
        .map(|(index, node)| index + node.descendants().filter(|n| n.is_element()).count() - 1)
        .collect();
    let target = |element: usize| {
        let id = elements[element]
            .attributes()
            .find(|attribute| attribute.name() == "href")
            .and_then(|attribute| href_id(attribute.value()))?;
        let target = first_with_id.get(id)?;
        elements.iter().position(|node| node == target)
    };
    // The elements whose subtrees each requested element's box draws.
    let mut reach = Vec::with_capacity(indices.len());
    for &index in indices {
        let mut starts = vec![index];
        let mut seen = BTreeSet::from([index]);
        let mut next = 0;
        while let Some(&start) = starts.get(next) {
            next += 1;
            let end = ends[start];
            SelectorFreezeBudget::consume(&mut budget.checks, end + 1 - start)?;
            for element in start..=end {
                if let Some(target) = target(element)
                    && seen.insert(target)
                {
                    starts.push(target);
                }
            }
        }
        reach.push(starts);
    }
    let draws_from = |from: usize, other: usize| {
        indices[from] != indices[other]
            && reach[from]
                .iter()
                .any(|&start| (start..=ends[start]).contains(&indices[other]))
    };
    let mut rounds: Vec<Vec<usize>> = Vec::new();
    for position in 0..indices.len() {
        SelectorFreezeBudget::consume(&mut budget.checks, indices.len())?;
        let round = rounds.iter_mut().find(|round| {
            round
                .iter()
                .all(|&other| !draws_from(position, other) && !draws_from(other, position))
        });
        match round {
            Some(round) => round.push(position),
            None => rounds.push(vec![position]),
        }
    }
    Ok(rounds)
}

/// The first element of `elements` with each `id`, which a reference to the
/// `id` names.
fn first_with_id<'a, 'input>(
    elements: &[roxmltree::Node<'a, 'input>],
) -> BTreeMap<&'a str, roxmltree::Node<'a, 'input>> {
    let mut first = BTreeMap::new();
    for node in elements {
        if let Some(id) = node.attribute("id") {
            first.entry(id).or_insert(*node);
        }
    }
    first
}

/// The `id` a local `href` names, read as the SVG reader reads it.
fn href_id(value: &str) -> Option<&str> {
    svgtypes::IRI::from_str(value).ok().map(|iri| iri.0)
}

/// Writes the transforms of the elements at `ready`, none of which has
/// another element waiting to be resolved inside it.
fn resolve_round(
    source: &str,
    elements: &[roxmltree::Node<'_, '_>],
    ready: &[usize],
    declared: &DeclaredTransforms,
    viewport: SvgViewport,
    budget: &mut SelectorFreezeBudget,
) -> Result<String, SvgError> {
    let mut plans = Vec::new();
    for (&index, declaration) in ready
        .iter()
        .filter_map(|index| declared.get_key_value(index))
    {
        let Some(node) = elements
            .get(index)
            .filter(|node| node.tag_name().namespace() == Some(SVG_NAMESPACE))
        else {
            continue;
        };
        let functions = match &declaration.transform {
            Some(text) => parse_transform_list(text),
            None => node
                .attribute("transform")
                .and_then(|text| text.parse::<svgtypes::Transform>().ok())
                .map(|t| vec![Function::Matrix(svg_matrix(t))]),
        };
        let origin = match (&declaration.origin, node.attribute("transform-origin")) {
            (Some(text), _) => Some(parse_origin(text)),
            (None, Some(text)) => parse_origin_attribute(text),
            (None, None) => Some(None),
        };
        // An origin given in font-relative units is left to the reader.
        let (Some(functions), Some(origin)) = (functions, origin) else {
            continue;
        };
        let zero = Offset {
            percent: 0.0,
            px: 0.0,
        };
        let reference = declaration
            .reference
            .as_deref()
            .map_or(Reference::View, Reference::parse);
        plans.push(Plan {
            element: index,
            functions,
            origin: origin.unwrap_or((zero, zero)),
            reference,
        });
    }
    let requests: Vec<(usize, Reference)> = plans
        .iter()
        .map(|plan| (plan.element, plan.reference))
        .collect();
    let boxes = measure(source, elements, &requests, viewport, false, budget)?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut written = BTreeSet::new();
    for (plan, measured) in plans.iter().zip(boxes) {
        let node = elements[plan.element];
        let reference = match plan.reference {
            Reference::View => Some(view_box(node, viewport)),
            _ => measured,
        };
        let Some((x, y, width, height)) = reference else {
            continue;
        };
        written.insert(plan.element);
        let origin_x = plan.origin.0.resolve(x, width);
        let origin_y = plan.origin.1.resolve(y, height);
        let mut matrix = usvg::Transform::from_translate(origin_x, origin_y);
        for function in &plan.functions {
            matrix = matrix.pre_concat(match *function {
                Function::Matrix(m) => m,
                Function::Translate(tx, ty) => {
                    usvg::Transform::from_translate(tx.resolve(0.0, width), ty.resolve(0.0, height))
                }
            });
        }
        let matrix = matrix.pre_translate(-origin_x, -origin_y);
        let value = format!(
            "matrix({} {} {} {} {} {})",
            matrix.sx, matrix.ky, matrix.kx, matrix.sy, matrix.tx, matrix.ty
        );
        budget.bytes(value.len().saturating_add(64))?;
        let mut has_attribute = false;
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
        {
            match attribute.name() {
                "transform" => {
                    edits.push((attribute.range(), format!("transform=\"{value}\"")));
                    has_attribute = true;
                }
                "transform-origin" => edits.push((attribute.range(), String::new())),
                "style" => {
                    budget.bytes(attribute.value().len().saturating_mul(8))?;
                    let style =
                        super::strip_inline_style_properties(attribute.value(), &PROPERTIES);
                    let style = super::escape_xml_attribute(&style);
                    edits.push((attribute.range(), format!("style=\"{style}\"")));
                }
                _ => {}
            }
        }
        if !has_attribute {
            let at = tag_insertion_point(source, node);
            edits.push((at..at, format!(" transform=\"{value}\"")));
        }
    }
    // An element left to the reader takes the declared properties in its
    // `style` attribute, as the SVG's own style sheet no longer gives them.
    for (&index, declaration) in ready
        .iter()
        .filter(|index| !written.contains(*index))
        .filter_map(|index| declared.get_key_value(index))
    {
        let Some(node) = elements.get(index) else {
            continue;
        };
        let restored: String = PROPERTIES
            .iter()
            .zip([
                &declaration.transform,
                &declaration.origin,
                &declaration.reference,
            ])
            .filter_map(|(name, value)| Some(format!("{name}:{};", value.as_deref()?)))
            .collect();
        let existing = node.attribute("style");
        let cost = restored.len().saturating_add(existing.map_or(0, str::len));
        budget.bytes(cost.saturating_mul(8))?;
        let style = super::escape_xml_attribute(&super::append_inline_declarations(
            existing.unwrap_or_default(),
            &restored,
        ));
        match node
            .attributes()
            .find(|attribute| attribute.namespace().is_none() && attribute.name() == "style")
        {
            Some(attribute) => edits.push((attribute.range(), format!("style=\"{style}\""))),
            None => {
                let at = tag_insertion_point(source, *node);
                edits.push((at..at, format!(" style=\"{style}\"")));
            }
        }
    }
    super::apply_selector_edits(source, edits, budget)
}

/// The offset in the start tag of `node` where an attribute can be added.
/// The parser has read the whole tag, so it always ends.
pub(crate) fn tag_insertion_point(source: &str, node: roxmltree::Node<'_, '_>) -> usize {
    let start = node.range().start;
    let end = super::root_start_tag_end(source, start).unwrap_or(start);
    if end > start && source.as_bytes()[end - 1] == b'/' {
        end - 1
    } else {
        end
    }
}

/// The bounding box of each requested element that takes one as its
/// reference box (its stroke box for [`Reference::Stroke`]), in its own user
/// space, read from the SVG reader's tree of a copy of
/// `source` where each such element has a name of its own and no transform.
/// `None` for an element the reader draws nothing for here, such as text,
/// which this reader has no fonts for, or a shape inside a clip path. With
/// `local`, the box of a `use` or a nested viewport is in the space it draws
/// its content in instead, without the placement the reader adds for it.
pub(crate) fn measure(
    source: &str,
    elements: &[roxmltree::Node<'_, '_>],
    requests: &[(usize, Reference)],
    viewport: SvgViewport,
    local: bool,
    budget: &mut SelectorFreezeBudget,
) -> Result<Vec<Option<Rect>>, SvgError> {
    if requests
        .iter()
        .all(|&(_, reference)| reference == Reference::View)
    {
        return Ok(vec![None; requests.len()]);
    }
    let base = super::unique_attribute_name(source, "raikiri-transform-box", budget)?;
    let first_with_id = first_with_id(elements);
    let mut references = BTreeMap::<&str, Vec<Range<usize>>>::new();
    for attribute in elements
        .iter()
        .flat_map(|node| node.attributes())
        .filter(|attribute| attribute.name() == "href")
    {
        if let Some(id) = href_id(attribute.value()) {
            references
                .entry(id)
                .or_default()
                .push(attribute.range_value());
        }
    }
    let mut edits = Vec::new();
    // Hide marker definitions only in the probe. This also suppresses
    // markers inherited by a path or attached through a stylesheet.
    for marker in elements.iter().filter(|node| node.has_tag_name("marker")) {
        if let Some(id) = marker.attribute_node("id") {
            edits.push((id.range(), String::new()));
        }
    }
    for &(element, _) in requests.iter().filter(|&&(element, reference)| {
        reference != Reference::View && !elements[element].has_tag_name("marker")
    }) {
        let node = elements[element];
        // Another element may share an `id`, so each measured one is named
        // anew.
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
        {
            match attribute.name() {
                "transform" | "transform-origin" | "id" => {
                    edits.push((attribute.range(), String::new()));
                }
                // The element's own transform in its `style` attribute is
                // left out of its box too.
                "style" => {
                    budget.bytes(attribute.value().len().saturating_mul(8))?;
                    let style =
                        super::strip_inline_style_properties(attribute.value(), &PROPERTIES);
                    let style = super::escape_xml_attribute(&style);
                    edits.push((attribute.range(), format!("style=\"{style}\"")));
                }
                _ => {}
            }
        }
        let at = tag_insertion_point(source, node);
        let name = format!("{base}-{element}");
        budget.bytes(name.len().saturating_add(64))?;
        // A reference to the element follows it to its new name, so that a
        // `use` of it still draws in the copy. A reference to a shared `id`
        // names the first element that has it.
        let named = node
            .attribute("id")
            .filter(|id| first_with_id.get(id) == Some(&node));
        for range in named
            .and_then(|id| references.get(id))
            .into_iter()
            .flatten()
        {
            budget.bytes(name.len().saturating_add(64))?;
            edits.push((range.clone(), format!("#{name}")));
        }
        edits.push((at..at, format!(" id=\"{name}\"")));
    }
    // The probe draws a stand-in for each picture, stretched over the box its
    // attributes set, so that the box of a group holds its pictures too.
    for node in elements
        .iter()
        .filter(|node| node.tag_name().name() == "image")
    {
        for attribute in node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
            .filter(|attribute| attribute.name() == "preserveAspectRatio")
        {
            edits.push((attribute.range(), String::new()));
        }
        let at = tag_insertion_point(source, *node);
        edits.push((at..at, " preserveAspectRatio=\"none\"".to_owned()));
    }
    let probe = super::apply_selector_edits(source, edits, budget)?;
    let tree = super::parse_tree_with_stand_in_images(&probe)?;
    Ok(requests
        .iter()
        .map(|&(element, reference)| {
            let node = elements[element];
            // The probe has no fonts, so the box of an element that draws
            // text is left to the reader rather than measured without it.
            if draws_text(node, &first_with_id) {
                return None;
            }
            // The box is read where the reader draws the element, in the
            // user space of its parent: with the `x` and `y` of a `use` and
            // the box of a picture, from their attributes or style alike. A
            // picture without a source draws nothing, so its box is the one
            // its attributes set.
            // Only a `use` and a nested viewport draw their content inside
            // a placement; a picture's placement is part of its box.
            let local = local && matches!(node.tag_name().name(), "use" | "svg");
            drawn_box(
                tree.root(),
                &format!("{base}-{element}"),
                reference == Reference::Stroke,
                local,
            )
            .or_else(|| image_box(node, viewport))
        })
        .collect())
}

/// The box of the node with `id` under `group`, its stroke box when `stroke`,
/// in the user space of its parent group: the placement that the reader adds
/// for a `use`, a nested viewport or a picture, which the node's own box
/// leaves out, is applied to it, unless `local`.
fn drawn_box(group: &usvg::Group, id: &str, stroke: bool, local: bool) -> Option<Rect> {
    group.children().iter().find_map(|child| {
        if child.id() == id {
            let rect = if stroke {
                child.stroke_bounding_box()
            } else {
                child.bounding_box()
            };
            let rect = if local {
                rect
            } else {
                let placement = group
                    .abs_transform()
                    .invert()?
                    .pre_concat(child.abs_transform());
                rect.transform(placement)?
            };
            return Some((rect.x(), rect.y(), rect.width(), rect.height()));
        }
        match child {
            usvg::Node::Group(inner) => drawn_box(inner, id, stroke, local),
            _ => None,
        }
    })
}

/// Whether `node`, an element inside it or an element that a `use` among
/// them draws is a `text` element.
fn draws_text(
    node: roxmltree::Node<'_, '_>,
    first_with_id: &BTreeMap<&str, roxmltree::Node<'_, '_>>,
) -> bool {
    let is_text = |node: &roxmltree::Node<'_, '_>| node.tag_name().name() == "text";
    node.descendants().any(|inner| {
        is_text(&inner)
            || (inner.tag_name().name() == "use"
                && inner
                    .attributes()
                    .filter(|attribute| attribute.name() == "href")
                    .filter_map(|attribute| href_id(attribute.value()))
                    .filter_map(|id| first_with_id.get(id))
                    .any(|target| target.descendants().any(|drawn| is_text(&drawn))))
    })
}

/// The box an `image` element sets by its attributes, which this reader
/// draws without the picture.
fn image_box(node: roxmltree::Node<'_, '_>, viewport: SvgViewport) -> Option<Rect> {
    (node.tag_name().name() == "image").then(|| {
        (
            length_px(node, "x", viewport),
            length_px(node, "y", viewport),
            length_px(node, "width", viewport),
            length_px(node, "height", viewport),
        )
    })
}

/// The length the attribute `name` of `node` gives in user units, a
/// percentage of the width of its viewport for `x` and `width` and of the
/// height for `y` and `height`; zero without one.
fn length_px(node: roxmltree::Node<'_, '_>, name: &str, viewport: SvgViewport) -> f32 {
    let Some(length) = node
        .attribute(name)
        .and_then(|text| text.parse::<svgtypes::Length>().ok())
    else {
        return 0.0;
    };
    let (width, height) = viewport_size(node, viewport);
    let basis = if matches!(name, "y" | "height") {
        height
    } else {
        width
    };
    svg_offset(length).resolve(0.0, basis)
}

/// The nearest SVG viewport of `node`: a box at the origin of the user space
/// the element is drawn in, as large as the `viewBox` of the nearest `svg` or
/// `symbol` element above it, or as that element's own size without one
/// (CSS Transforms 1 §6).
pub(crate) fn view_box(node: roxmltree::Node<'_, '_>, viewport: SvgViewport) -> Rect {
    let (width, height) = viewport_size(node, viewport);
    (0.0, 0.0, width, height)
}

fn viewport_size(node: roxmltree::Node<'_, '_>, viewport: SvgViewport) -> (f32, f32) {
    let establishes = |node: &roxmltree::Node<'_, '_>| {
        node.tag_name().namespace() == Some(SVG_NAMESPACE)
            && matches!(node.tag_name().name(), "svg" | "symbol")
    };
    // The outermost `svg` element takes the host's viewport, whatever its
    // attributes say.
    let Some(element) = node.ancestors().skip(1).find(establishes) else {
        return (viewport.width, viewport.height);
    };
    if let Some(view_box) = element
        .attribute("viewBox")
        .and_then(|text| text.parse::<svgtypes::ViewBox>().ok())
    {
        return (view_box.w as f32, view_box.h as f32);
    }
    let (width, height) = viewport_size(element, viewport);
    if element.tag_name().name() == "symbol"
        || !element.ancestors().skip(1).any(|n| establishes(&n))
    {
        return (width, height);
    }
    let em = std::cell::LazyCell::new(|| font_size(element));
    let side = |name: &str, basis: f32| {
        element
            .attribute(name)
            .and_then(|text| text.parse::<svgtypes::Length>().ok())
            .map_or(basis, |length| user_length(length, basis, || *em))
    };
    (side("width", width), side("height", height))
}

// Match the SVG reader's half-em approximation for the x-height.
fn user_length(length: svgtypes::Length, basis: f32, em: impl FnOnce() -> f32) -> f32 {
    match length.unit {
        svgtypes::LengthUnit::Em => length.number as f32 * em(),
        svgtypes::LengthUnit::Ex => length.number as f32 * em() / 2.0,
        _ => svg_offset(length).resolve(0.0, basis),
    }
}

// The host writes computed font sizes into inline style. Presentation
// attributes and relative sizes can still occur on the way to the viewport.
fn font_size(node: roxmltree::Node<'_, '_>) -> f32 {
    let ancestors: Vec<_> = node.ancestors().filter(|n| n.is_element()).collect();
    let mut size = usvg::Options::default().font_size;
    for element in ancestors.into_iter().rev() {
        let inline = super::css::declarations(element.attribute("style").unwrap_or_default())
            .into_iter()
            .filter(|decl| decl.name == "font-size")
            .max_by_key(|decl| decl.important);
        let value = inline
            .map(|decl| decl.value)
            .or_else(|| element.attribute("font-size"));
        if let Some(text) = value {
            if let Ok(length) = text.parse::<svgtypes::Length>() {
                size = user_length(length, size, || size);
            } else {
                // Use the same steps for named sizes as usvg.
                let steps = match text {
                    "xx-small" => -3,
                    "x-small" => -2,
                    "small" | "smaller" => -1,
                    "large" | "larger" => 1,
                    "x-large" => 2,
                    "xx-large" => 3,
                    _ => 0,
                };
                size *= 1.2_f32.powi(steps);
            }
        }
    }
    size
}

/// An SVG `<length>` of a presentation attribute as an offset.
fn svg_offset(length: svgtypes::Length) -> Offset {
    let number = length.number as f32;
    let px = match length.unit {
        svgtypes::LengthUnit::Percent => {
            return Offset {
                percent: number,
                px: 0.0,
            };
        }
        svgtypes::LengthUnit::In => number * 96.0,
        svgtypes::LengthUnit::Cm => number * 96.0 / 2.54,
        svgtypes::LengthUnit::Mm => number * 96.0 / 25.4,
        svgtypes::LengthUnit::Pt => number * 4.0 / 3.0,
        svgtypes::LengthUnit::Pc => number * 16.0,
        _ => number,
    };
    Offset { percent: 0.0, px }
}

fn svg_matrix(t: svgtypes::Transform) -> usvg::Transform {
    usvg::Transform::from_row(
        t.a as f32, t.b as f32, t.c as f32, t.d as f32, t.e as f32, t.f as f32,
    )
}

/// Reads a `transform-origin` presentation attribute by the CSS grammar
/// (CSS Transforms 1 §7): one or two positions, a keyword pair in either
/// order, and an optional `z` length that a flat element has no use for.
/// `Some(None)` for an invalid value, which the attribute then does not set,
/// and `None` for one in font-relative units, which this module leaves to the
/// SVG reader.
fn parse_origin_attribute(text: &str) -> Option<Option<(Offset, Offset)>> {
    let font_relative = text.split_ascii_whitespace().any(|word| {
        word.parse::<svgtypes::Length>().is_ok_and(|length| {
            matches!(
                length.unit,
                svgtypes::LengthUnit::Em | svgtypes::LengthUnit::Ex
            )
        })
    });
    (!font_relative).then(|| origin_by_css_grammar(text))
}

fn origin_by_css_grammar(text: &str) -> Option<(Offset, Offset)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Item {
        Left,
        Right,
        Top,
        Bottom,
        Center,
        Length(Offset),
    }
    let percent = |percent| Offset { percent, px: 0.0 };
    let item = |word: &str| -> Option<Item> {
        Some(match word.to_ascii_lowercase().as_str() {
            "left" => Item::Left,
            "right" => Item::Right,
            "top" => Item::Top,
            "bottom" => Item::Bottom,
            "center" => Item::Center,
            _ => Item::Length(svg_offset(word.parse::<svgtypes::Length>().ok()?)),
        })
    };
    let horizontal = |item: Item| match item {
        Item::Left => Some(percent(0.0)),
        Item::Center => Some(percent(50.0)),
        Item::Right => Some(percent(100.0)),
        Item::Length(offset) => Some(offset),
        _ => None,
    };
    let vertical = |item: Item| match item {
        Item::Top => Some(percent(0.0)),
        Item::Center => Some(percent(50.0)),
        Item::Bottom => Some(percent(100.0)),
        Item::Length(offset) => Some(offset),
        _ => None,
    };
    let items = text
        .split_ascii_whitespace()
        .map(item)
        .collect::<Option<Vec<_>>>()?;
    let (first, second) = match items[..] {
        [one] => {
            return match one {
                Item::Top | Item::Bottom => Some((percent(50.0), vertical(one)?)),
                _ => Some((horizontal(one)?, percent(50.0))),
            };
        }
        [first, second] => (first, second),
        [first, second, Item::Length(z)] if z.percent == 0.0 => (first, second),
        _ => return None,
    };
    let keyword = |item: Item| !matches!(item, Item::Length(_));
    if let (Some(x), Some(y)) = (horizontal(first), vertical(second)) {
        return Some((x, y));
    }
    // A vertical keyword comes first only before a horizontal keyword.
    if keyword(first) && keyword(second) {
        return Some((horizontal(second)?, vertical(first)?));
    }
    None
}

/// Reads a `transform` list as the host writes it (see the module comment):
/// `none`, or `matrix()`, `translate()`, `scale()`, `rotate()` and `skew()`
/// with every argument given. `None` for any other text.
fn parse_transform_list(text: &str) -> Option<Vec<Function>> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    if parser
        .try_parse(|parser| parser.expect_ident_matching("none"))
        .is_ok()
    {
        return parser.expect_exhausted().ok().map(|()| Vec::new());
    }
    let mut functions = Vec::new();
    while !parser.is_exhausted() {
        let name = parser.expect_function().ok()?.to_ascii_lowercase();
        let function = parser
            .parse_nested_block(|parser| {
                let function = match name.as_str() {
                    "matrix" => {
                        let mut values = [0.0; 6];
                        for (index, value) in values.iter_mut().enumerate() {
                            if index > 0 {
                                parser.expect_comma()?;
                            }
                            *value = parser.expect_number()?;
                        }
                        let [a, b, c, d, e, f] = values;
                        Function::Matrix(usvg::Transform::from_row(a, b, c, d, e, f))
                    }
                    "translate" => {
                        let x = parse_offset(parser)?;
                        parser.expect_comma()?;
                        Function::Translate(x, parse_offset(parser)?)
                    }
                    "scale" => {
                        let x = parser.expect_number()?;
                        parser.expect_comma()?;
                        Function::Matrix(usvg::Transform::from_scale(x, parser.expect_number()?))
                    }
                    "rotate" => {
                        Function::Matrix(usvg::Transform::from_rotate(parse_degrees(parser)?))
                    }
                    "skew" => {
                        let x = parse_degrees(parser)?;
                        parser.expect_comma()?;
                        let y = parse_degrees(parser)?;
                        Function::Matrix(usvg::Transform::from_row(
                            1.0,
                            y.to_radians().tan(),
                            x.to_radians().tan(),
                            1.0,
                            0.0,
                            0.0,
                        ))
                    }
                    _ => return Err(parser.new_custom_error::<(), ()>(())),
                };
                parser.expect_exhausted()?;
                Ok(function)
            })
            .ok()?;
        functions.push(function);
    }
    Some(functions)
}

/// Reads `transform-origin` as the host writes it: two offsets.
fn parse_origin(text: &str) -> Option<(Offset, Offset)> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let x = parse_offset(&mut parser).ok()?;
    let y = parse_offset(&mut parser).ok()?;
    parser.expect_exhausted().ok()?;
    Some((x, y))
}

/// Reads `Npx`, `N%` or `calc(N% + Npx)`.
fn parse_offset<'i>(
    parser: &mut cssparser::Parser<'i, '_>,
) -> Result<Offset, cssparser::ParseError<'i, ()>> {
    let location = parser.current_source_location();
    match parser.next()?.clone() {
        cssparser::Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
            Ok(Offset {
                percent: 0.0,
                px: value,
            })
        }
        cssparser::Token::Percentage { unit_value, .. } => Ok(Offset {
            percent: unit_value * 100.0,
            px: 0.0,
        }),
        cssparser::Token::Function(name) if name.eq_ignore_ascii_case("calc") => parser
            .parse_nested_block(|parser| {
                let percent = parser.expect_percentage()? * 100.0;
                parser.expect_delim('+')?;
                let px = match parser.next()?.clone() {
                    cssparser::Token::Dimension { value, unit, .. }
                        if unit.eq_ignore_ascii_case("px") =>
                    {
                        value
                    }
                    token => return Err(parser.new_unexpected_token_error(token)),
                };
                parser.expect_exhausted()?;
                Ok(Offset { percent, px })
            }),
        token => Err(location.new_unexpected_token_error(token)),
    }
}

/// Reads an angle in `deg`.
fn parse_degrees<'i>(
    parser: &mut cssparser::Parser<'i, '_>,
) -> Result<f32, cssparser::ParseError<'i, ()>> {
    let location = parser.current_source_location();
    match parser.next()?.clone() {
        cssparser::Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("deg") => {
            Ok(value)
        }
        token => Err(location.new_unexpected_token_error(token)),
    }
}

#[cfg(test)]
mod tests;
