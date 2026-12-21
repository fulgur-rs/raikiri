//! Elements drawn as images: an element that a consumer
//! [`ElementHook`] matches is replaced by an `<img>` of the SVG the hook
//! draws for it.

use std::collections::{BTreeMap, HashSet};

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

/// Replaces every element in `document` that `hook` matches by an
/// image of the SVG it draws. A matched element inside another matched
/// element goes with its ancestor and is not drawn. The SVG is admitted like
/// an inline data image under the byte limits, MIME policy and aggregate
/// budget of `resources`, and each image must fit `limits.max_dom_nodes`. An
/// element that fails or is refused is left in place and reported in
/// `document.warnings`, within `limits.max_parse_warnings`.
///
/// Offering an element copies nothing, and the images replace their
/// elements in one pass over each parent's children.
pub(crate) fn replace_hooked_elements(
    document: &mut UncascadedDocument,
    hook: &dyn ElementHook,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) {
    let names = hook.element_names();
    if names.as_ref().is_some_and(Vec::is_empty) {
        return;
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
    elements.retain(|&node| !has_matched_ancestor(&document.dom, node, &matched));
    let mut replacements: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for node in elements {
        let drawn = with_element(&document.dom, node, |element| {
            let text = document.dom.element_text_content(node).unwrap_or_default();
            let markup = document.dom.serialize_inner_html(node).unwrap_or_default();
            let content = HookedContent::new(&text, &markup);
            draw_element(document, hook, resources, limits, element, &content)
                .map_err(|refusal| (element.name().to_owned(), refusal))
        })
        .expect("a matched node is an element in the document");
        let (name, refusal) = match drawn {
            Ok(url) => {
                let parent = document
                    .dom
                    .parent_of(node)
                    .expect("an element in the document has a parent");
                let image = image_for(&mut document.dom, node, &url);
                replacements.entry(parent).or_default().push((node, image));
                continue;
            }
            Err(failure) => failure,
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
    for (parent, pairs) in &replacements {
        document.dom.replace_children(*parent, pairs);
    }
    if !replacements.is_empty() {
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

/// Whether an ancestor of `node` is in `matched`.
fn has_matched_ancestor(
    dom: &raikiri_dom::Document,
    node: usize,
    matched: &HashSet<usize>,
) -> bool {
    std::iter::successors(dom.parent_of(node), |&parent| dom.parent_of(parent))
        .any(|ancestor| matched.contains(&ancestor))
}

/// A detached `<img>` of `url` that takes over the kept attributes of
/// `node`, to stand where `node` stands.
fn image_for(dom: &mut raikiri_dom::Document, node: usize, url: &str) -> usize {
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
    image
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
