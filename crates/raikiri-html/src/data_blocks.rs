//! Data blocks drawn as images: a `<script>` whose `type` a consumer
//! [`DataBlockRenderer`] accepts is replaced by an `<img>` of the SVG the
//! renderer draws for its text.

use raikiri_traits::{
    DataBlock, DataBlockError, DataBlockRenderer, NodeId, RenderLimits, RenderWarning,
    ResourceKind, WarningKind,
};
use url::Url;

use crate::UncascadedDocument;
use crate::resources::RenderResources;

const SVG_MIME_TYPE: &str = "image/svg+xml";

const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

/// Attributes the image takes over from the block, so that selectors, inline
/// style and the stated size apply to the picture.
const KEPT_ATTRIBUTES: [&str; 8] = [
    "id", "class", "style", "title", "lang", "dir", "width", "height",
];

/// Replaces every data block in `document` that `renderer` accepts by an
/// image of the SVG it draws. The SVG is admitted like an inline data image
/// under the byte limits, MIME policy and aggregate budget of `resources`,
/// and each image must fit `limits.max_dom_nodes`. A block that fails or is
/// refused is left in place (a script renders nothing) and reported in
/// `document.warnings`, within `limits.max_parse_warnings`.
pub(crate) fn draw_data_blocks(
    document: &mut UncascadedDocument,
    renderer: &dyn DataBlockRenderer,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
) {
    let blocks: Vec<(usize, String)> = (0..document.dom.node_count())
        .filter_map(|node| {
            data_block_type(&document.dom, node)
                .filter(|mime_type| renderer.accepts(mime_type))
                .map(|mime_type| (node, mime_type))
        })
        .collect();
    let mut replaced = false;
    for (node, mime_type) in blocks {
        let text = document.dom.element_text_content(node).unwrap_or_default();
        let refusal = match draw_block(document, renderer, resources, limits, &mime_type, &text) {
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
                format!("data block of type {mime_type} was not drawn: {error}"),
            ),
            Refusal::Warning(warning) => RenderWarning::new(
                warning.kind,
                format!("data block of type {mime_type}: {}", warning.details),
            ),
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

/// Why a block was not drawn.
enum Refusal {
    Failed(DataBlockError),
    Warning(Box<RenderWarning>),
}

/// The `data:` URL of the SVG `renderer` draws for one block, once the
/// resource limits and the DOM node budget admit it.
fn draw_block(
    document: &UncascadedDocument,
    renderer: &dyn DataBlockRenderer,
    resources: &RenderResources<'_>,
    limits: &RenderLimits,
    mime_type: &str,
    text: &str,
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
    let svg = renderer
        .render_svg(DataBlock::new(mime_type, text))
        .map_err(Refusal::Failed)?;
    let url = svg_data_url(&svg);
    let parsed = Url::parse(&url).expect("a percent-encoded data URL parses");
    resources
        .admit_generated_image(&parsed, SVG_MIME_TYPE, svg.len() as u64)
        .map_err(Refusal::Warning)?;
    Ok(url)
}

/// The MIME type essence of `node` when it is an HTML `<script>` in the
/// document whose `type` makes it a data block: a type with a `/` that is not
/// a JavaScript MIME type, `module` or `importmap` (HTML LS §4.12.1.1).
fn data_block_type(dom: &raikiri_dom::Document, node: usize) -> Option<String> {
    let element = dom.get_node(node)?;
    if element.tag_name() != Some("script")
        || !element.is_in_document()
        || dom
            .element_namespace_uri(node)
            .is_some_and(|namespace| namespace != XHTML_NAMESPACE)
    {
        return None;
    }
    let essence = dom
        .element_attribute(node, "type")?
        .split(';')
        .next()?
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .to_ascii_lowercase();
    (essence.contains('/') && !is_javascript_mime_type(&essence)).then_some(essence)
}

/// HTML LS §2.1.6 "JavaScript MIME type" essences.
fn is_javascript_mime_type(essence: &str) -> bool {
    matches!(
        essence,
        "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
    )
}

/// Puts an `<img>` of `url` where the block `node` stands and detaches the
/// block.
fn replace_with_image(dom: &mut raikiri_dom::Document, node: usize, url: &str) {
    let parent = dom
        .parent_of(node)
        .expect("a block in the document has a parent");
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
