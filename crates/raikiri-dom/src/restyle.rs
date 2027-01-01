//! Keeping a layout across a restyle that changes only how boxes are
//! painted.
//!
//! An animation that moves or fades elements through `transform` and
//! `opacity` changes no box geometry, yet every new cascade invalidates the
//! document's layout. [`Document::keep_layout_for_restyle`] compares the
//! cascade the document was laid out with against a new one and, when the
//! new one changes nothing layout reads, lets paint use the existing layout
//! with the new cascade.

use raikiri_style::{CascadeResult, ComputedValues, PseudoElem};

use crate::Document;

impl Document {
    /// Keep this document's layout for `after` when `after` differs from
    /// `before`, the cascade the document was last laid out with, only in
    /// properties that layout does not read. Returns whether it did; when it
    /// returns `false`, the document must be laid out again with `after`
    /// before it is painted with it.
    ///
    /// Only these changes keep the layout, on any element but the root:
    ///
    /// - `transform` and `transform-origin`, as long as the element had a
    ///   transform before and after (a transform makes the box a containing
    ///   block), and the document has no multi-column container (paged
    ///   columns follow translated lines);
    /// - `opacity`, as long as it is below 1 before and after (opacity below
    ///   1 makes the box paint as a group).
    ///
    /// Any other difference, including any on pseudo-elements, counter
    /// styles, the page context or the number of nodes, returns `false`, and
    /// so does a document with `::first-line` or `::first-letter` styles.
    ///
    /// This serves single-page layout (`layout_single_page`): a
    /// document last laid out into pages returns `false`.
    ///
    /// `after` must come from this document: its tree and the attributes
    /// layout reads outside the cascade (such as `src` or `colspan`) are
    /// unchanged since layout, and only style attributes, classes or
    /// stylesheets have changed.
    pub fn keep_layout_for_restyle(
        &mut self,
        before: &CascadeResult,
        after: &CascadeResult,
    ) -> bool {
        if self.layout_dirty
            || self.layout_cascade_generation != Some(before.generation())
            || self.layout_paged
        {
            return false;
        }
        if !self.restyle_is_paint_only(before, after) {
            return false;
        }
        self.layout_cascade_generation = Some(after.generation());
        // Counter snapshots are keyed by the cascade that built them; the
        // counters themselves do not change, so the first paint with `after`
        // builds them again once.
        self.counter_snapshot_cache.take();
        self.compact_counter_snapshot_cache.take();
        true
    }

    fn restyle_is_paint_only(&self, before: &CascadeResult, after: &CascadeResult) -> bool {
        if before.computed.len() != after.computed.len()
            || before.computed.len() != self.nodes.len()
            || before.pseudo != after.pseudo
            || has_first_line_or_letter(before)
            || has_first_line_or_letter(after)
            || before.counter_styles != after.counter_styles
            || before.page != after.page
            || before.page_values != after.page_values
            || before.authored_writing_modes != after.authored_writing_modes
            || before.opacity_specified != after.opacity_specified
            || before.background_color_specified != after.background_color_specified
            || before.custom_highlight_styles != after.custom_highlight_styles
        {
            return false;
        }
        let root = self.document_element_index();
        let has_multicol = self.nodes.iter().any(|node| node.is_multicol_container());
        before
            .computed
            .iter()
            .zip(after.computed.iter())
            .enumerate()
            .all(|(id, (old, new))| {
                old == new || Some(id) != root && paints_alike(old, new, has_multicol)
            })
    }
}

/// Whether `cascade` styles any `::first-line` or `::first-letter`. Their
/// layout resolves descendants' declared values against the pseudo-element,
/// which the computed values compared here do not show.
fn has_first_line_or_letter(cascade: &CascadeResult) -> bool {
    cascade
        .pseudo
        .keys()
        .any(|(_, pseudo)| matches!(pseudo, PseudoElem::FirstLine | PseudoElem::FirstLetter))
}

/// Whether `new` differs from `old` only in properties layout does not read,
/// as [`Document::keep_layout_for_restyle`] lists them.
fn paints_alike(old: &ComputedValues, new: &ComputedValues, has_multicol: bool) -> bool {
    // `transform-box` only matters to an element with a transform.
    let transform_kept = old.transform == new.transform
        && old.transform_origin == new.transform_origin
        && (old.transform_box == new.transform_box || new.transform.is_empty());
    if !transform_kept && (has_multicol || old.transform.is_empty() || new.transform.is_empty()) {
        return false;
    }
    if old.opacity != new.opacity && (old.opacity >= 1.0 || new.opacity >= 1.0) {
        return false;
    }
    let mut new = new.clone();
    new.transform = old.transform.clone();
    new.transform_origin = old.transform_origin;
    new.transform_box = old.transform_box;
    // `transform` is the used list, which already folds these in.
    new.translate = old.translate;
    new.rotate = old.rotate;
    new.scale = old.scale;
    new.opacity = old.opacity;
    *old == new
}
