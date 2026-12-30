//! The counters that `target-counter()` and `target-counters()` read at the
//! elements their URLs name (CSS Content 3 §2.6), found in a layout of the
//! document for the next layout to show.

use super::DocumentLayout;
use raikiri_dom::generated_content::CounterSnapshotLookup;
use raikiri_dom::{TargetValues, target_counter_references};
use raikiri_style::CascadeResult;
use raikiri_style::property::ContentComponent;
use std::collections::BTreeSet;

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

/// Whether generated content styled by `cascade` reads counters at other
/// elements with `target-counter()` or `target-counters()`.
pub(super) fn looks_up_target_counters(cascade: &CascadeResult) -> bool {
    cascade.pseudo.values().any(|computed| {
        computed.content.iter().any(|component| {
            matches!(
                component,
                ContentComponent::TargetCounter { .. } | ContentComponent::TargetCounters { .. }
            )
        })
    })
}

/// The counters named in `references` at their targets in `layout`.
///
/// The `page` counter of a target is that of the page where its first box
/// is laid out; a target without a box has none. The other counters are
/// those in effect at the element once its own `counter-*` properties apply
/// (CSS Lists 3 §4.4), as `counter()` reads them in its `::before`.
pub(super) fn values(
    layout: &DocumentLayout,
    references: &BTreeSet<(String, String)>,
) -> TargetValues {
    let document = &layout.out.document;
    let mut values = TargetValues::new();
    let mut snapshots = None;
    for (fragment, name) in references {
        if name == "page" {
            if let Some(page) = layout
                .anchors
                .get(fragment)
                .and_then(|anchor| layout.page(anchor.page_index))
            {
                values.insert(fragment, name, vec![page.page_number()]);
            }
            continue;
        }
        let Some(element) = element_with_id(document, fragment) else {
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

/// The first element in document order whose `id` is `id`.
fn element_with_id(document: &raikiri_dom::Document, id: &str) -> Option<usize> {
    let mut stack = vec![document.root_index()];
    while let Some(index) = stack.pop() {
        let node = document.get_node(index)?;
        if node.attribute("id") == Some(id) {
            return Some(index);
        }
        stack.extend(node.children.iter().rev());
    }
    None
}
