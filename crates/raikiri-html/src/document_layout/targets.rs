//! The counters that `target-counter()` and `target-counters()` read at the
//! elements their URLs name (CSS Content 3 §2.6), found in a layout of the
//! document for the next layout to show.

use super::DocumentLayout;
use raikiri_dom::generated_content::CounterSnapshotLookup;
use raikiri_dom::{TargetValues, target_counter_references};
use raikiri_style::CascadeResult;
use std::collections::{BTreeSet, HashMap};

/// The fragment identifiers and counter names that the generated content of
/// `document`, styled by `cascade`, reads with `target-counter()` and
/// `target-counters()`.
pub(super) fn references(
    document: &raikiri_dom::Document,
    cascade: &CascadeResult,
) -> BTreeSet<(String, String)> {
    cascade
        .pseudo
        .iter()
        .flat_map(|(&(element, _), computed)| {
            target_counter_references(document, element.0 as usize, &computed.content)
        })
        .map(|(fragment, name)| (fragment.to_owned(), name.to_owned()))
        .collect()
}

/// The counters named in `references` at their targets in `layout`.
///
/// A fragment names the first element in document order whose `id` it is,
/// or an `a` element whose `name` it is, matched as written or
/// percent-decoded (HTML §7.4.6.4). The `page` counter of a target is that
/// of the page where its first box is laid out; a target without a box has
/// none. The other counters are those in effect at the element once its own
/// `counter-*` properties apply (CSS Lists 3 §4.4), as `counter()` reads
/// them in its `::before`.
pub(super) fn values(
    layout: &DocumentLayout,
    references: &BTreeSet<(String, String)>,
) -> TargetValues {
    let document = &layout.out.document;
    let mut values = TargetValues::new();
    let mut elements = None;
    let mut snapshots = None;
    for (fragment, name) in references {
        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        let spellings = [fragment.as_str(), decoded.as_ref()];
        if name == "page" {
            if let Some(page) = spellings
                .into_iter()
                .find_map(|fragment| layout.anchors.get(fragment))
                .and_then(|anchor| layout.page(anchor.page_index))
            {
                values.insert(fragment, name, vec![page.page_number()]);
            }
            continue;
        }
        let elements = elements.get_or_insert_with(|| named_elements(document));
        let Some(element) = spellings
            .into_iter()
            .find_map(|fragment| elements.get(fragment).copied())
        else {
            continue;
        };
        let snapshots = snapshots.get_or_insert_with(|| {
            document
                .shared_compact_counter_snapshots(&layout.out.cascade)
                .ok()
        });
        let stack = snapshots
            .as_ref()
            .and_then(|snapshots| snapshots.get(element))
            .map(|counters| counters.values_for(name).iter().collect())
            .unwrap_or_default();
        values.insert(fragment, name, stack);
    }
    values
}

/// The elements that fragments name, by name: the first element in document
/// order with each `id`, and each `a` element with a `name`, as
/// [`super::AnchorIndex`] names them.
fn named_elements(document: &raikiri_dom::Document) -> HashMap<&str, usize> {
    let mut elements = HashMap::new();
    let mut stack = vec![document.root_index()];
    while let Some(index) = stack.pop() {
        if let Some(node) = document.get_node(index) {
            let anchor_name = (node.tag_name() == Some("a"))
                .then(|| node.attribute("name"))
                .flatten();
            for name in [node.attribute("id"), anchor_name].into_iter().flatten() {
                elements.entry(name).or_insert(index);
            }
            stack.extend(node.children.iter().rev());
        }
    }
    elements
}
