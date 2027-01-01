//! Laying out only the pages after those already delivered.
//!
//! Once pages are delivered, a later layout of the growing document does not
//! need their content: it resumes where the first undelivered page begins,
//! as a continuation does for pages of another width, and lays the elements
//! wholly before that point out as `display: none`. Counters still count
//! those elements, and the margin boxes of every page, delivered or not,
//! keep their page context. The relayout checks that it places the page
//! start where the earlier layout did; when it does not, the caller lays
//! the whole document out instead.
//!
//! Resuming leaves the content before the page start out of the layout, so
//! it is used only where nothing after that point depends on how that
//! content was laid out:
//!
//! - every ancestor of the page start is a block container in the normal
//!   flow whose height follows its content and whose width does not, so
//!   that the content before the start sits in preceding sibling blocks and
//!   leaving it out moves only where those ancestors begin, and none of them
//!   is transformed about an origin that depends on where it begins;
//! - the body does not reach the page of the start, as it spans the page
//!   area from the top of the first page;
//! - the page start is the top of a line or a box, not a line straddling
//!   the page's top edge, so that the relayout can begin its page there;
//! - no content of a page from the start on belongs to those siblings, as
//!   the tail of a float or of an absolutely positioned box would;
//! - the images of the canvas background are not tiled from the start of the
//!   root element's box, which the relayout would start where it resumes;
//! - the previous running and named string placements are checked against
//!   the same stream's source IDs before accepting the projection;
//! - the document has no `target-counter()`,
//!   `target-counters()` or `target-text()`, which look up the pages of
//!   earlier content;
//! - no page before the start was laid out again beside a float that ended
//!   on an earlier page, which a run does a bounded number of times;
//! - no absolutely positioned element arrived after the first delivery,
//!   whose pages are checked against the delivered ones, unless it is
//!   already left out for landing on a delivered page.

use raikiri_dom::generated_content::generated_origin;
use raikiri_style::property::{DisplayValue, PositionValue};
use raikiri_traits::NodeKind;

use crate::HtmlDocument;
use crate::document_layout::DocumentLayout;
use crate::render::continuation::is_text_or_simple_inline;
use crate::render::left_out::may_extract_content;
pub(super) use crate::render::left_out::{inside_subtrees, skipped_before};
use crate::render::{ResumeLine, ResumePoint};

/// How far, in px, the page start's own offset may lie from the offset a
/// relayout gives it, and a page's width from the width it was laid out at.
const OFFSET_TOLERANCE: f32 = 0.01;

/// Where a layout of `document` can resume to lay out page `page` and the
/// pages after it, from `laid_out`, a layout of `document`'s start whose
/// page `page` begins where it will in every later layout. `names` holds
/// the names of the pages before `page`. Returns `None` when the page start
/// cannot be named or resuming there could change the pages. A compact
/// window may resume one page earlier at a saved block boundary.
pub(super) fn resume_point(
    document: &HtmlDocument,
    laid_out: &DocumentLayout,
    page: u32,
    names: &[Option<String>],
) -> Option<ResumePoint> {
    let out = &laid_out.out;
    if page == 0 || names.len() != page as usize || page as usize >= out.slices.len() {
        return None;
    }
    let current = out.layout_for_page(page).0;
    let page =
        if page > 1 && current.is_continuation_window() && current.window_block_start().is_none() {
            // A compact window starting inside a paragraph has no saved block
            // boundary. Recompute at most one delivered page when its window
            // has one. Delivery still starts at the first undelivered page.
            let previous = out.layout_for_page(page - 1).0;
            if !previous.is_continuation_window() || previous.window_block_start().is_none() {
                return None;
            }
            page - 1
        } else {
            page
        };
    let slice = &out.slices[page as usize];
    let names = &names[..page as usize];
    // A relayout lays the content before its first page out on a page it
    // drops, so on that first page the boxes begun before it look as if they
    // began there: its start is the one the relayout resumed at, not one it
    // can name.
    let slot = out.layout_slot_for_page(page);
    let (layout_document, layout_cascade) = out.layout_for_page(page);
    // Crossing boxes restore their top on the y axis. In a vertical flow
    // that offset belongs on the x axis, so keep the full projection.
    if raikiri_dom::pages_follow_x_axis(layout_document, layout_cascade).is_some() {
        return None;
    }
    let window = layout_document.is_continuation_window();
    if slot > 0 && out.continuations[slot - 1].first_page == page && !window {
        return None;
    }
    // A run lays out a bounded number of pages again beside floats that
    // ended before them, counted from its first page. A relayout from here
    // would count from here, and lay out other pages again than the whole
    // document's layout does.
    if out.continuations[..slot]
        .iter()
        .any(|continuation| continuation.beside_floats)
    {
        return None;
    }
    // A relayout lays its first page out at that page's own width. A layout
    // that kept the page at another width, when it could not continue there,
    // cannot be reproduced.
    let laid_out_at = match slot {
        0 => 0,
        slot => out.continuations[slot - 1].first_page as usize,
    };
    let width = |page: usize| {
        out.geometries
            .get(page)
            .map(|geometry| geometry.content_box.width)
    };
    let page_width = width(page as usize)?;
    if (width(laid_out_at)? - page_width).abs() > OFFSET_TOLERANCE {
        return None;
    }
    // The first page of an extracted window retains its original block
    // boundary. A new search could mistake a crossing ancestor for the start.
    let mut start = if window {
        layout_document.window_block_start()?
    } else {
        layout_document.page_start(layout_cascade, page)?
    };
    // A relayout begins its first page at the page start's offset, which
    // cannot reproduce a line straddling the page's top edge.
    let position = layout_document.page_token_position(page, start.token)?;
    if (position.page_offset - start.offset).abs() > OFFSET_TOLERANCE {
        return None;
    }
    let dom = &document.uncascaded.dom;
    // Crossing boxes and the start must use the same source coordinates.
    let mut earlier_fragments = layout_document.crossing_boxes(page);
    if window {
        start.token = start
            .token
            .map_node(|id| layout_document.source_node_index(id))?;
        let target = start.token.node();
        let (&first, rest) = dom.get_node(target)?.children.split_first()?;
        if start.offset != 0.0
            || !document.cascade.pseudo.is_empty()
            || document.cascade.computed[target].display != DisplayValue::Block
            || dom.get_node(first)?.kind() != NodeKind::Text
            || !rest
                .iter()
                .all(|&id| is_text_or_simple_inline(dom, &document.cascade, id))
        {
            return None;
        }
        for item in &mut earlier_fragments {
            item.node = crossing_owner(dom, layout_document, target, item.node)?;
        }
    }
    let skipped = skipped_before(dom, layout_document, &document.cascade, start.token.node())?;
    if skipped.is_empty() {
        return None;
    }
    let inside = inside_subtrees(dom, &skipped);
    let node_count = dom.node_count();
    for index in page..laid_out.page_count() {
        for fragment in laid_out.page_at(index as usize).fragments() {
            let id = fragment.node().0 as usize;
            let owner = if id < node_count {
                Some(id)
            } else {
                generated_origin(id).map(|(element, _)| element)
            };
            match owner {
                Some(owner) if !inside.get(owner).copied().unwrap_or(true) => {}
                _ => return None,
            }
        }
    }
    let mut page_names = names.to_vec();
    page_names.push(slice.page_name.clone());
    // A compact window can use different node IDs from the source document.
    let line = position
        .paragraph
        .filter(|_| !window)
        .map(|(root, top)| ResumeLine {
            root,
            top,
            page_width,
        });
    Some(ResumePoint {
        running: laid_out.running.clone(),
        line,
        first_page: page,
        start,
        page_names,
        skipped,
        earlier_fragments,
    })
}

// A crossing sibling can still paint on the resumed page. Only ancestors
// of the new start can safely carry their fragment counts across the cut.
fn crossing_owner(
    source: &raikiri_dom::Document,
    window: &raikiri_dom::Document,
    target: usize,
    local: raikiri_traits::NodeId,
) -> Option<raikiri_traits::NodeId> {
    let owner = window.source_node_index(local.0 as usize)?;
    if !source.is_ancestor_or_self(owner, target) {
        return None;
    }
    Some(raikiri_traits::NodeId(owner as u64))
}

/// Whether a layout of `document` may resume at a point found by
/// [`resume_point`]: the features listed in the module documentation are
/// absent. Elements with node id `late_nodes_from` or more arrived after the
/// first delivery.
pub(super) fn can_resume(document: &HtmlDocument, late_nodes_from: Option<usize>) -> bool {
    let cascade = &document.cascade;
    let dom = &document.uncascaded.dom;
    if !may_extract_content(dom, cascade) {
        return false;
    }
    let from = late_nodes_from.unwrap_or(dom.node_count());
    !(from..dom.node_count()).any(|id| {
        dom.get_node(id)
            .is_some_and(|node| node.kind() == NodeKind::Element && node.is_in_document())
            && cascade.computed.get(id).is_some_and(|computed| {
                computed.position == PositionValue::Absolute
                    && computed.display != DisplayValue::None
            })
    })
}

#[cfg(test)]
mod tests;
