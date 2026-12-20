//! Data blocks drawn as images: a `<script>` whose `type` a consumer
//! [`DataBlockRenderer`] accepts is replaced by an `<img>` of the SVG the
//! renderer draws for its text.

use raikiri_traits::{
    DataBlock, DataBlockRenderer, NodeId, RenderWarning, ResourceKind, WarningKind,
};

use crate::UncascadedDocument;

const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

/// Attributes the image takes over from the block, so that selectors, inline
/// style and the stated size apply to the picture.
const KEPT_ATTRIBUTES: [&str; 8] = [
    "id", "class", "style", "title", "lang", "dir", "width", "height",
];

/// Replaces every data block in `document` that `renderer` accepts by an
/// image of the SVG it draws. A block that fails, or whose SVG exceeds
/// `max_bytes`, is left in place (a script renders nothing) and reported in
/// `document.warnings`.
pub(crate) fn draw_data_blocks(
    document: &mut UncascadedDocument,
    renderer: &dyn DataBlockRenderer,
    max_bytes: Option<u64>,
) {
    let blocks: Vec<(usize, String)> = (0..document.dom.node_count())
        .filter_map(|node| {
            data_block_type(&document.dom, node)
                .filter(|mime_type| renderer.accepts(mime_type))
                .map(|mime_type| (node, mime_type))
        })
        .collect();
    if blocks.is_empty() {
        return;
    }
    for (node, mime_type) in blocks {
        let text = document.dom.element_text_content(node).unwrap_or_default();
        let warning = |kind, details: String| {
            RenderWarning::new(kind, details).node_id(Some(NodeId(node as u64)))
        };
        let svg = match renderer.render_svg(DataBlock::new(&mime_type, &text)) {
            Ok(svg) => svg,
            Err(error) => {
                document.warnings.push(warning(
                    WarningKind::ResourceFallback {
                        kind: ResourceKind::Image,
                        url: None,
                    },
                    format!("data block of type {mime_type} was not drawn: {error}"),
                ));
                continue;
            }
        };
        let actual = svg.len() as u64;
        if let Some(limit) = max_bytes.filter(|&limit| actual > limit) {
            document.warnings.push(warning(
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    limit,
                    actual,
                },
                format!("data block of type {mime_type} drew an SVG of {actual} bytes"),
            ));
            continue;
        }
        replace_with_image(&mut document.dom, node, &svg);
    }
    document.dom.mark_in_document_flags();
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

/// Puts an `<img>` of `svg` where the block `node` stands and detaches the
/// block.
fn replace_with_image(dom: &mut raikiri_dom::Document, node: usize, svg: &str) {
    let Some(parent) = dom.parent_of(node) else {
        return;
    };
    let image = dom.append_element(None, "img", None::<&str>);
    let kept: Vec<(&str, String)> = KEPT_ATTRIBUTES
        .iter()
        .chain(&["aria-label"])
        .filter_map(|&name| Some((name, dom.element_attribute(node, name)?.to_owned())))
        .collect();
    for (name, value) in kept {
        if name == "aria-label" {
            set_attribute(dom, image, "alt", &value);
        }
        set_attribute(dom, image, name, &value);
    }
    set_attribute(dom, image, "src", &svg_data_url(svg));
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
