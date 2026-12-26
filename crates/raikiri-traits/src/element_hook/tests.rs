use super::*;

#[test]
fn an_element_exposes_its_name_and_attributes() {
    let attributes = vec![
        ("type".to_owned(), "application/x-test".to_owned()),
        ("data-x".to_owned(), "1".to_owned()),
    ];
    let script = HookedElement::new(HTML_NAMESPACE, "script", &attributes);
    assert_eq!(script.namespace(), HTML_NAMESPACE);
    assert_eq!(script.name(), "script");
    assert_eq!(script.attribute("TYPE"), Some("application/x-test"));
    assert_eq!(script.attribute("id"), None);
    assert_eq!(
        script.attributes().collect::<Vec<_>>(),
        [("type", "application/x-test"), ("data-x", "1")]
    );
}

#[test]
fn an_error_displays_its_message() {
    let error = ElementHookError::new("bad spec");
    assert_eq!(error.to_string(), "bad spec");
    assert_eq!(error, ElementHookError::new(String::from("bad spec")));
    let boxed: Box<dyn std::error::Error> = Box::new(error);
    assert_eq!(boxed.to_string(), "bad spec");
}

#[test]
fn content_exposes_its_text_and_markup() {
    let content = HookedContent::new("x", "<mi>x</mi>");
    assert_eq!(content.text(), "x");
    assert_eq!(content.markup(), "<mi>x</mi>");
}

struct Source;

impl AttributeSource for Source {
    fn attribute(&self, name: &str) -> Option<&str> {
        (name == "type").then_some("text/x-test")
    }

    fn attributes(&self) -> Vec<(&str, &str)> {
        vec![("type", "text/x-test")]
    }
}

#[test]
fn an_element_reads_its_attributes_from_a_source() {
    let element = HookedElement::with_source(SVG_NAMESPACE, "g", &Source);
    assert_eq!(element.attribute("type"), Some("text/x-test"));
    assert_eq!(element.attribute("id"), None);
    assert_eq!(
        element.attributes().collect::<Vec<_>>(),
        [("type", "text/x-test")]
    );
    assert_eq!(
        format!("{element:?}"),
        r#"HookedElement { namespace: "http://www.w3.org/2000/svg", name: "g", attributes: [("type", "text/x-test")] }"#
    );
}

#[test]
fn an_element_name_has_a_namespace_and_a_local_name() {
    let script = ElementName::html("script");
    assert_eq!(script.namespace(), HTML_NAMESPACE);
    assert_eq!(script.local_name(), "script");
    assert_eq!(
        script,
        ElementName::new(HTML_NAMESPACE, String::from("script"))
    );
    assert_ne!(script, ElementName::new(MATHML_NAMESPACE, "script"));
}

struct EveryElement;

impl ElementHook for EveryElement {
    fn matches(&self, _element: &HookedElement<'_>) -> bool {
        false
    }

    fn render_svg(
        &self,
        _element: &HookedElement<'_>,
        _content: &HookedContent<'_>,
    ) -> Result<String, ElementHookError> {
        Err(ElementHookError::new("never drawn"))
    }
}

#[test]
fn a_hook_is_offered_every_element_by_default() {
    let hook = EveryElement;
    assert_eq!(hook.element_names(), None);
    assert!(!hook.matches(&HookedElement::new(HTML_NAMESPACE, "p", &[])));
    let content = HookedContent::new("", "");
    let element = HookedElement::new(HTML_NAMESPACE, "p", &[]);
    assert!(hook.render_svg(&element, &content).is_err());
}
