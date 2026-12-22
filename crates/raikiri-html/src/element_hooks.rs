//! Elements drawn as images: an element that a consumer
//! [`ElementHook`] matches is replaced by an `<img>` of the SVG the hook
//! draws for it.

use std::collections::{HashMap, HashSet};

use raikiri_traits::element_hook::{AttributeSource, HTML_NAMESPACE};
use raikiri_traits::{
    ElementHook, ElementHookError, ElementName, HookedContent, HookedElement, NodeId, RenderLimits,
    RenderWarning, ResourceKind, WarningKind,
};
use url::Url;

use crate::UncascadedDocument;
use crate::resources::RenderResources;

const SVG_MIME_TYPE: &str = "image/svg+xml";

/// Attributes the image takes over from the element, so that selectors,
/// inline style and the stated size apply to the picture.
const KEPT_ATTRIBUTES: [&str; 8] = [
    "id", "class", "style", "title", "lang", "dir", "width", "height",
];

/// The attributes of one DOM element, read in place.
struct DomAttributes<'d> {
    dom: &'d raikiri_dom::Document,
    node: usize,
}

impl AttributeSource for DomAttributes<'_> {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.dom.element_attribute(self.node, name)
    }

    fn attributes(&self) -> Vec<(&str, &str)> {
        self.dom.element_attributes(self.node)
    }
}

/// Calls `f` with `node` as a hook sees it, when `node` is an element in the
/// document. Nothing is copied.
fn with_element<R>(
    dom: &raikiri_dom::Document,
    node: usize,
    f: impl FnOnce(&HookedElement<'_>) -> R,
) -> Option<R> {
    let element = dom
        .get_node(node)
        .filter(|element| element.is_in_document())?;
    let name = element.tag_name()?;
    let namespace = dom.element_namespace_uri(node).unwrap_or(HTML_NAMESPACE);
    let attributes = DomAttributes { dom, node };
    Some(f(&HookedElement::with_source(namespace, name, &attributes)))
}

/// Whether `node` is an element with one of `names`: its local name is
/// compared first, so another element costs one string comparison per name.
fn has_one_of(dom: &raikiri_dom::Document, node: usize, names: &[ElementName]) -> bool {
    let Some(local_name) = dom.get_node(node).and_then(|node| node.tag_name()) else {
        return false;
    };
    names.iter().any(|name| {
        name.local_name() == local_name && dom.element_namespace_uri(node) == Some(name.namespace())
    })
}

/// What the hook drew for each element of a growing document, by node
/// index: the `data:` URL of its image, or the warning that left it in
/// place. The copies a stream lays out number their nodes alike, so an
/// element whose end tag has arrived is drawn once, not once per copy.
#[derive(Default)]
pub(crate) struct DrawnElements(HashMap<usize, Result<String, Box<RenderWarning>>>);

/// Replaces every element in `document` that `hook` matches by an
/// image of the SVG it draws. A matched element inside another matched
/// element goes with its ancestor and is not drawn. The SVG is admitted like
/// an inline data image under the byte limits, MIME policy and aggregate
/// budget of `resources`. An element that fails or is refused is left in
/// place and reported in `document.warnings`, within
/// `limits.max_parse_warnings`.
///
/// Offering an element copies nothing, and each image takes the node of
/// the element it replaces.
pub(crate) fn replace_hooked_elements(
    document: &mut UncascadedDocument,
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) {
    draw_hooked_elements(
        document,
        hook,
        resources,
        limits,
        &HashSet::new(),
        &mut DrawnElements::default(),
    );
}

/// [`replace_hooked_elements`] for a copy of a document still being parsed:
/// a matched element in `open`, whose end tag has not arrived, is left as it
/// is, and `drawn` keeps what earlier copies drew. Returns whether an
/// element was replaced.
pub(crate) fn draw_hooked_elements(
    document: &mut UncascadedDocument,
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
    open: &HashSet<usize>,
    drawn: &mut DrawnElements,
) -> bool {
    let names = hook.element_names();
    if names.as_ref().is_some_and(Vec::is_empty) {
        return false;
    }
    let mut elements: Vec<usize> = (0..document.dom.node_count())
        .filter(|&node| {
            names
                .as_deref()
                .is_none_or(|names| has_one_of(&document.dom, node, names))
                && with_element(&document.dom, node, |element| hook.matches(element))
                    .unwrap_or(false)
        })
        .collect();
    let matched: HashSet<usize> = elements.iter().copied().collect();
    elements.retain(|&node| {
        !open.contains(&node) && !has_matched_ancestor(&document.dom, node, &matched)
    });
    let mut replaced = false;
    for node in elements {
        let outcome = drawn.0.entry(node).or_insert_with(|| {
            with_element(&document.dom, node, |element| {
                let text = document.dom.element_text_content(node).unwrap_or_default();
                let markup = document.dom.serialize_inner_html(node).unwrap_or_default();
                let content = HookedContent::new(&text, &markup);
                draw_element(hook, resources, element, &content)
                    .map_err(|refusal| Box::new(refusal.into_warning(element.name())))
            })
            .expect("a matched node is an element in the document")
        });
        match outcome {
            Ok(url) => {
                let attributes = image_attributes(&document.dom, node, url);
                let attributes: Vec<(&str, &str)> = attributes
                    .iter()
                    .map(|(name, value)| (*name, value.as_str()))
                    .collect();
                replaced |= document
                    .dom
                    .rebuild_as_html_element(node, "img", &attributes);
            }
            Err(warning) => {
                if limits
                    .max_parse_warnings
                    .is_none_or(|cap| document.warnings.len() < cap)
                {
                    document
                        .warnings
                        .push((**warning).clone().node_id(Some(NodeId(node as u64))));
                }
            }
        }
    }
    if replaced {
        document.dom.mark_in_document_flags();
    }
    replaced
}

/// Why an element was not drawn.
enum Refusal {
    Failed(ElementHookError),
    Warning(Box<RenderWarning>),
}

impl Refusal {
    /// The warning that reports the element `name` was not drawn.
    fn into_warning(self, name: &str) -> RenderWarning {
        match self {
            Self::Failed(error) => RenderWarning::new(
                WarningKind::ResourceFallback {
                    kind: ResourceKind::Image,
                    url: None,
                },
                format!("<{name}> was not drawn: {error}"),
            ),
            Self::Warning(warning) => {
                RenderWarning::new(warning.kind, format!("<{name}>: {}", warning.details))
            }
        }
    }
}

/// The `data:` URL of the SVG `hook` draws for one element, once the
/// resource limits admit it.
fn draw_element(
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    element: &HookedElement<'_>,
    content: &HookedContent<'_>,
) -> Result<String, Refusal> {
    let svg = hook.render_svg(element, content).map_err(Refusal::Failed)?;
    let url = svg_data_url(&svg);
    let parsed = Url::parse(&url).expect("a percent-encoded data URL parses");
    resources
        .admit_generated_image(&parsed, SVG_MIME_TYPE, svg.len() as u64)
        .map_err(Refusal::Warning)?;
    Ok(url)
}

/// Whether an ancestor of `node` is in `matched`.
fn has_matched_ancestor(
    dom: &raikiri_dom::Document,
    node: usize,
    matched: &HashSet<usize>,
) -> bool {
    std::iter::successors(dom.parent_of(node), |&parent| dom.parent_of(parent))
        .any(|ancestor| matched.contains(&ancestor))
}

/// The attributes of the image of `url` that stands in for `node`: the
/// kept attributes of `node`, an `alt` from its accessible name, and `src`.
fn image_attributes(
    dom: &raikiri_dom::Document,
    node: usize,
    url: &str,
) -> Vec<(&'static str, String)> {
    let mut attributes: Vec<(&str, String)> = KEPT_ATTRIBUTES
        .iter()
        .chain(&["aria-label"])
        .filter_map(|&name| Some((name, dom.element_attribute(node, name)?.to_owned())))
        .collect();
    // The accessible name: `aria-label`, else the advisory `title`.
    let alt = ["aria-label", "title"]
        .iter()
        .find_map(|name| attributes.iter().find(|(kept, _)| kept == name))
        .map(|(_, value)| value.clone());
    if let Some(alt) = alt {
        attributes.push(("alt", alt));
    }
    attributes.push(("src", url.to_owned()));
    attributes
}

/// A percent-encoded `data:image/svg+xml` URL of `svg`.
fn svg_data_url(svg: &str) -> String {
    const PREFIX: &str = "data:image/svg+xml,";
    let mut url = String::with_capacity(PREFIX.len() + svg.len());
    url.push_str(PREFIX);
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in svg.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push('%');
            url.push(char::from(HEX[usize::from(byte >> 4)]));
            url.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    url
}

#[cfg(test)]
mod tests;
