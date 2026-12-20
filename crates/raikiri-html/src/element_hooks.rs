//! Elements drawn as images: an element that a consumer
//! [`ElementHook`] matches is replaced by an `<img>` of the SVG the hook
//! draws for it.

use std::collections::HashSet;

use raikiri_traits::element_hook::HTML_NAMESPACE;
use raikiri_traits::{
    ElementHook, ElementHookError, HookedContent, HookedElement, NodeId, RenderLimits,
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

/// A matched element: its node, namespace URI, local name and attributes.
type Matched = (usize, String, String, Vec<(String, String)>);

/// Replaces every element in `document` that `hook` matches by an
/// image of the SVG it draws. A matched element inside another matched
/// element goes with its ancestor and is not drawn. The SVG is admitted like
/// an inline data image under the byte limits, MIME policy and aggregate
/// budget of `resources`, and each image must fit `limits.max_dom_nodes`. An
/// element that fails or is refused is left in place and reported in
/// `document.warnings`, within `limits.max_parse_warnings`.
pub(crate) fn replace_hooked_elements(
    document: &mut UncascadedDocument,
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) {
    let mut matched = HashSet::new();
    let mut elements: Vec<Matched> = Vec::new();
    for node in 0..document.dom.node_count() {
        let Some((namespace, name)) = element_name(&document.dom, node) else {
            continue;
        };
        let attributes = attributes_of(&document.dom, node);
        if !hook.matches(&HookedElement::new(&namespace, &name, &attributes)) {
            continue;
        }
        matched.insert(node);
        elements.push((node, namespace, name, attributes));
    }
    elements.retain(|(node, ..)| !has_matched_ancestor(&document.dom, *node, &matched));
    let mut replaced = false;
    for (node, namespace, name, attributes) in elements {
        let element = HookedElement::new(&namespace, &name, &attributes);
        let text = document.dom.element_text_content(node).unwrap_or_default();
        let markup = document.dom.serialize_inner_html(node).unwrap_or_default();
        let content = HookedContent::new(&text, &markup);
        let refusal = match draw_element(document, hook, resources, limits, &element, &content) {
            Ok(url) => {
                replace_with_image(&mut document.dom, node, &url);
                replaced = true;
                continue;
            }
            Err(refusal) => refusal,
        };
        let warning = match refusal {
            Refusal::Failed(error) => RenderWarning::new(
                WarningKind::ResourceFallback {
                    kind: ResourceKind::Image,
                    url: None,
                },
                format!("<{name}> was not drawn: {error}"),
            ),
            Refusal::Warning(warning) => {
                RenderWarning::new(warning.kind, format!("<{name}>: {}", warning.details))
            }
        };
        if limits
            .max_parse_warnings
            .is_none_or(|cap| document.warnings.len() < cap)
        {
            document
                .warnings
                .push(warning.node_id(Some(NodeId(node as u64))));
        }
    }
    if replaced {
        document.dom.mark_in_document_flags();
    }
}

/// Why an element was not drawn.
enum Refusal {
    Failed(ElementHookError),
    Warning(Box<RenderWarning>),
}

/// The `data:` URL of the SVG `hook` draws for one element, once the
/// resource limits and the DOM node budget admit it.
fn draw_element(
    document: &UncascadedDocument,
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
    element: &HookedElement<'_>,
    content: &HookedContent<'_>,
) -> Result<String, Refusal> {
    if let Some(limit) = limits.max_dom_nodes
        && document.dom.node_count() as u64 >= limit
    {
        return Err(Refusal::Warning(Box::new(RenderWarning::new(
            WarningKind::ResourceLimitExceeded {
                kind: ResourceKind::Image,
                limit,
                actual: limit.saturating_add(1),
            },
            "the image would exceed the DOM node limit".to_owned(),
        ))));
    }
    let svg = hook.render_svg(element, content).map_err(Refusal::Failed)?;
    let url = svg_data_url(&svg);
    let parsed = Url::parse(&url).expect("a percent-encoded data URL parses");
    resources
        .admit_generated_image(&parsed, SVG_MIME_TYPE, svg.len() as u64)
        .map_err(Refusal::Warning)?;
    Ok(url)
}

/// The namespace URI and local name of `node` when it is an element in the
/// document.
fn element_name(dom: &raikiri_dom::Document, node: usize) -> Option<(String, String)> {
    let element = dom.get_node(node)?;
    let name = element.tag_name()?;
    element.is_in_document().then(|| {
        let namespace = dom.element_namespace_uri(node).unwrap_or(HTML_NAMESPACE);
        (namespace.to_owned(), name.to_owned())
    })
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

/// The attributes of `node`, as `(name, value)`.
fn attributes_of(dom: &raikiri_dom::Document, node: usize) -> Vec<(String, String)> {
    dom.element_attribute_names(node)
        .into_iter()
        .filter_map(|name| {
            let value = dom.element_attribute(node, &name)?.to_owned();
            Some((name, value))
        })
        .collect()
}

/// Puts an `<img>` of `url` where the element `node` stands and detaches
/// the element.
fn replace_with_image(dom: &mut raikiri_dom::Document, node: usize, url: &str) {
    let parent = dom
        .parent_of(node)
        .expect("an element in the document has a parent");
    let image = dom.append_element(None, "img", None::<&str>);
    let kept: Vec<(&str, String)> = KEPT_ATTRIBUTES
        .iter()
        .chain(&["aria-label"])
        .filter_map(|&name| Some((name, dom.element_attribute(node, name)?.to_owned())))
        .collect();
    // The accessible name: `aria-label`, else the advisory `title`.
    let alt = ["aria-label", "title"]
        .iter()
        .find_map(|name| kept.iter().find(|(kept, _)| kept == name))
        .map(|(_, value)| value.clone());
    for (name, value) in kept {
        set_attribute(dom, image, name, &value);
    }
    if let Some(alt) = alt {
        set_attribute(dom, image, "alt", &alt);
    }
    set_attribute(dom, image, "src", url);
    dom.insert_child_before(parent, node, image);
    dom.detach_from_parent(node);
}

fn set_attribute(dom: &mut raikiri_dom::Document, element: usize, name: &str, value: &str) {
    dom.set_element_attribute(element, name, value)
        .expect("the kept attribute names are valid");
}

/// A percent-encoded `data:image/svg+xml` URL of `svg`.
fn svg_data_url(svg: &str) -> String {
    const PREFIX: &str = "data:image/svg+xml,";
    let mut url = String::with_capacity(PREFIX.len() + svg.len());
    url.push_str(PREFIX);
    for byte in svg.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

#[cfg(test)]
mod tests;
