//! Consumer hooks on document elements.
//!
//! A consumer can register an [`ElementHook`] that looks at every element
//! of a parsed document, HTML, SVG or MathML, decides from its namespace,
//! name and attributes whether it handles the element, and draws a handled
//! element, from those and its content, as an SVG picture. Raikiri places the picture where the element stands (see
//! `raikiri_html::RenderResources::element_hook`). Raikiri gives the element
//! no meaning of its own; the hook does.
//!
//! The picture is an HTML `<img>`, so a hook matches elements whose parent
//! lays out HTML content, such as a `<math>` element in an HTML paragraph,
//! and not an element inside an `<svg>` or `<math>` subtree.
//!
//! For example, a `<script>` element whose `type` is not a JavaScript MIME
//! type is a data block (HTML LS §4.12.1) that a browser never runs and
//! never renders, so a hook can draw one from the data it holds. Its text is
//! raw text, so markup characters need no escaping, except that the text
//! must not contain `</script` and should not contain `<!--` or `<script`
//! (HTML LS §4.12.1.3).

/// The HTML namespace URI.
pub const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
/// The SVG namespace URI.
pub const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
/// The MathML namespace URI.
pub const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

/// What a hook gets to draw one matched element from.
#[derive(Debug, Clone, Copy)]
pub struct HookedContent<'a> {
    text: &'a str,
    markup: &'a str,
}

impl<'a> HookedContent<'a> {
    /// Content with the given text and markup.
    pub fn new(text: &'a str, markup: &'a str) -> Self {
        Self { text, markup }
    }

    /// The text content of the element and its descendants, as written.
    pub fn text(&self) -> &'a str {
        self.text
    }

    /// The children of the element serialized as markup (HTML LS §13.3),
    /// such as the presentation markup inside a `<math>` element.
    pub fn markup(&self) -> &'a str {
        self.markup
    }
}

/// Where a [`HookedElement`] reads its attributes from without copying
/// them. Raikiri implements it over its DOM.
#[doc(hidden)]
pub trait AttributeSource {
    /// The value of the attribute `name`, matched ASCII case-insensitively.
    fn attribute(&self, name: &str) -> Option<&str>;
    /// Every attribute as `(name, value)`.
    fn attributes(&self) -> Vec<(&str, &str)>;
}

#[derive(Clone, Copy)]
enum Attributes<'a> {
    Pairs(&'a [(String, String)]),
    Source(&'a dyn AttributeSource),
}

/// One element as a hook sees it. Its name and attributes are borrowed from
/// the document, so offering an element the hook does not take copies
/// nothing.
#[derive(Clone, Copy)]
pub struct HookedElement<'a> {
    namespace: &'a str,
    name: &'a str,
    attributes: Attributes<'a>,
}

impl std::fmt::Debug for HookedElement<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookedElement")
            .field("namespace", &self.namespace)
            .field("name", &self.name)
            .field("attributes", &self.attributes().collect::<Vec<_>>())
            .finish()
    }
}

impl<'a> HookedElement<'a> {
    /// An element with the given namespace URI, local name and attributes.
    pub fn new(namespace: &'a str, name: &'a str, attributes: &'a [(String, String)]) -> Self {
        Self {
            namespace,
            name,
            attributes: Attributes::Pairs(attributes),
        }
    }

    /// An element whose attributes are read from `source` when asked for.
    #[doc(hidden)]
    pub fn with_source(namespace: &'a str, name: &'a str, source: &'a dyn AttributeSource) -> Self {
        Self {
            namespace,
            name,
            attributes: Attributes::Source(source),
        }
    }

    /// The namespace URI of the element: [`HTML_NAMESPACE`],
    /// [`SVG_NAMESPACE`], [`MATHML_NAMESPACE`] or another.
    pub fn namespace(&self) -> &'a str {
        self.namespace
    }

    /// The local name of the element, lowercase for HTML (`script`).
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// The value of the attribute `name`, matched ASCII case-insensitively.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        match self.attributes {
            Attributes::Pairs(pairs) => pairs
                .iter()
                .find(|(attribute, _)| attribute.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str()),
            Attributes::Source(source) => source.attribute(name),
        }
    }

    /// Every attribute as `(name, value)`.
    pub fn attributes(&self) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        match self.attributes {
            Attributes::Pairs(pairs) => pairs
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect::<Vec<_>>(),
            Attributes::Source(source) => source.attributes(),
        }
        .into_iter()
    }
}

/// Why a hook could not draw an element. Rendering goes on without the
/// picture, and Raikiri reports the message as a warning.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementHookError {
    /// Human-readable reason.
    pub message: String,
}

impl ElementHookError {
    /// An error with the given reason.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ElementHookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ElementHookError {}

/// The qualified name of the elements a hook wants to see: a namespace URI
/// and a local name, compared exactly as the document stores them (HTML
/// element names are lowercase).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ElementName {
    namespace: String,
    local_name: String,
}

impl ElementName {
    /// The element `local_name` in `namespace`.
    pub fn new(namespace: impl Into<String>, local_name: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            local_name: local_name.into(),
        }
    }

    /// The HTML element `local_name`, such as `script`.
    pub fn html(local_name: impl Into<String>) -> Self {
        Self::new(HTML_NAMESPACE, local_name)
    }

    /// The namespace URI.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The local name.
    pub fn local_name(&self) -> &str {
        &self.local_name
    }
}

/// A consumer callback on document elements.
pub trait ElementHook: Send + Sync {
    /// The names of the elements this hook may handle, asked once per
    /// document. Raikiri compares each element's name with these before it
    /// calls [`ElementHook::matches`], so an element with another name costs
    /// one name comparison and no call into the hook. `None`, the default,
    /// offers every element.
    fn element_names(&self) -> Option<Vec<ElementName>> {
        None
    }

    /// Whether this hook handles `element`. Elements it does not handle are
    /// left as they are. With [`ElementHook::element_names`], only elements
    /// of those names are asked about.
    fn matches(&self, element: &HookedElement<'_>) -> bool;

    /// Draws one matched element, from its `content`, as a standalone SVG
    /// document. The document's `width` and `height` are the natural size of
    /// the picture.
    fn render_svg(
        &self,
        element: &HookedElement<'_>,
        content: &HookedContent<'_>,
    ) -> Result<String, ElementHookError>;
}

#[cfg(test)]
mod tests;
