//! The counters that `target-counter()` and `target-counters()` read at the
//! elements their URLs name (CSS Content 3 §2.6.1–§2.6.2,
//! <https://www.w3.org/TR/css-content-3/#cross-references>).
//!
//! The `page` counter of a target is the number of the page its first box
//! lands on, which only a layout of the whole document knows. A layout driver
//! therefore lays the document out, records the counters of each target with
//! [`TargetValues::insert`], and lays the document out again with
//! [`crate::Document::set_target_values`]. Until a document has values, each
//! of these functions generates nothing.

use crate::Document;
use raikiri_style::CounterStyleRegistry;
use raikiri_style::property::{ContentComponent, CounterStyle, TargetUrl};
use std::collections::HashMap;

/// The counters at the elements that cross references name, by the fragment
/// identifier that names each element.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TargetValues {
    by_fragment: HashMap<String, HashMap<String, Vec<i32>>>,
}

impl TargetValues {
    /// Values of no target.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the stack of the counter `name` (outermost scope first) at the
    /// element that `fragment` names. A later call for the same counter
    /// replaces the earlier one.
    pub fn insert(&mut self, fragment: &str, name: &str, stack: Vec<i32>) {
        self.by_fragment
            .entry(fragment.to_owned())
            .or_default()
            .insert(name.to_owned(), stack);
    }

    /// The stack of the counter `name` at the element `url` names, when `url`
    /// is a fragment URL (`#id`) and that counter of its target is recorded.
    /// An empty stack means the target has no such counter.
    pub fn counter(&self, url: &str, name: &str) -> Option<&[i32]> {
        self.by_fragment
            .get(fragment_of(url)?)?
            .get(name)
            .map(Vec::as_slice)
    }

    /// Whether no target is recorded.
    pub fn is_empty(&self) -> bool {
        self.by_fragment.is_empty()
    }
}

/// The fragment identifier of a same-document URL, `#id`, without the `#`.
/// Other URLs name no element of this document.
#[doc(hidden)]
pub fn fragment_of(url: &str) -> Option<&str> {
    url.strip_prefix('#')
        .filter(|fragment| !fragment.is_empty())
}

/// The fragment identifiers and counter names that the `target-counter()`
/// and `target-counters()` functions of `components` read, in order, with
/// `attr()` read from `element` of `document`. URLs that name no element of
/// this document are left out.
#[doc(hidden)]
pub fn target_counter_references<'a>(
    document: &'a Document,
    element: usize,
    components: &'a [ContentComponent],
) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
    components
        .iter()
        .filter_map(move |component| match component {
            ContentComponent::TargetCounter { url, name, .. }
            | ContentComponent::TargetCounters { url, name, .. } => Some((
                fragment_of(target_url(document, element, url)?)?,
                name.as_str(),
            )),
            _ => None,
        })
}

/// The URL `url` names, with `attr()` read from `element` of `document`.
pub(crate) fn target_url<'a>(
    document: &'a Document,
    element: usize,
    url: &'a TargetUrl,
) -> Option<&'a str> {
    url.resolve(|name| document.get_node(element)?.attribute(name))
}

/// The text of `target-counter(url, name, style)`, or of
/// `target-counters(url, name, separator, style)` when `separator` is given,
/// in `document`. A target the document has no values for, or a URL that is
/// not a fragment of this document, gives the empty string; a recorded
/// target without the counter gives its value `0` (CSS Content 3 §2.6.1,
/// CSS Lists 3 §4.4.2).
pub(crate) fn target_counter_text(
    document: &Document,
    url: Option<&str>,
    name: &str,
    separator: Option<&str>,
    style: &CounterStyle,
    registry: &CounterStyleRegistry,
) -> String {
    let Some(stack) = document
        .target_values()
        .zip(url)
        .and_then(|(values, url)| values.counter(url, name))
    else {
        return String::new();
    };
    let format = |value| crate::generated_content::format_counter(value, style, registry);
    match (separator, stack) {
        (_, []) => format(0),
        (None, [.., last]) => format(*last),
        (Some(separator), stack) => stack
            .iter()
            .map(|&value| format(value))
            .collect::<Vec<_>>()
            .join(separator),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(document: &Document, url: &str, name: &str, separator: Option<&str>) -> String {
        let style = CounterStyle::Named("lower-roman".into());
        let style = if separator.is_some() {
            &style
        } else {
            &CounterStyle::Decimal
        };
        target_counter_text(
            document,
            Some(url),
            name,
            separator,
            style,
            &CounterStyleRegistry::default(),
        )
    }

    #[test]
    fn fragment_urls_name_targets() {
        assert_eq!(fragment_of("#intro"), Some("intro"));
        assert_eq!(fragment_of("#"), None);
        assert_eq!(fragment_of("other.html#intro"), None);
    }

    #[test]
    fn references_list_target_counters_only() {
        let components = [
            ContentComponent::Literal("p. ".into()),
            ContentComponent::TargetCounter {
                url: "#a".into(),
                name: "page".into(),
                style: CounterStyle::Decimal,
            },
            ContentComponent::TargetCounter {
                url: "other.html#a".into(),
                name: "page".into(),
                style: CounterStyle::Decimal,
            },
            ContentComponent::TargetCounter {
                url: TargetUrl::Attr("href".into()),
                name: "page".into(),
                style: CounterStyle::Decimal,
            },
            ContentComponent::TargetCounters {
                url: "#b".into(),
                name: "section".into(),
                separator: ".".to_owned(),
                style: CounterStyle::Decimal,
            },
        ];
        // The document root has no `href` to read.
        let document = Document::new();
        assert_eq!(
            target_counter_references(&document, 0, &components).collect::<Vec<_>>(),
            [("a", "page"), ("b", "section")]
        );
    }

    #[test]
    fn values_resolve_target_counters() {
        let mut document = Document::new();
        assert_eq!(text(&document, "#a", "page", None), "");
        let mut values = TargetValues::new();
        assert!(values.is_empty());
        values.insert("a", "page", vec![3]);
        values.insert("a", "section", vec![2, 4]);
        values.insert("a", "chapter", Vec::new());
        assert!(!values.is_empty());
        document.set_target_values(Some(std::sync::Arc::new(values)));
        assert_eq!(text(&document, "#a", "page", None), "3");
        assert_eq!(text(&document, "#a", "section", None), "4");
        assert_eq!(text(&document, "#a", "chapter", None), "0");
        assert_eq!(text(&document, "#b", "page", None), "");
        assert_eq!(text(&document, "#a", "section", Some(".")), "ii.iv");
        assert_eq!(text(&document, "#a", "chapter", Some(".")), "0");
        assert_eq!(text(&document, "#a", "part", None), "");
        let none = target_counter_text(
            &document,
            None,
            "page",
            None,
            &CounterStyle::Decimal,
            &CounterStyleRegistry::default(),
        );
        assert_eq!(none, "");
    }
}
