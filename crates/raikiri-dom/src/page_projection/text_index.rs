use std::collections::HashMap;
use std::sync::Arc;

use super::flow_pages::FlowPages;
use super::records::{FlowAxis, PageFragment, ProjectedTextRoot};
use super::text_runs::{MarkerText, text_source};
use crate::Document;
use crate::TextLineId;
use crate::layout::ProjectionWork;
use crate::layout::ifc::positioned_runs::geometry::{
    PositionedLineGeometry, PreparedPositionedLines,
};
use raikiri_style::CascadeResult;
use raikiri_traits::{LayoutError, NodeId, PaintClip, PaintRect};
use std::collections::BTreeMap;

pub(super) type GeometryCache = HashMap<usize, Arc<PositionedLineGeometry>>;

#[derive(Clone, Debug)]
pub(super) enum PageLines {
    All,
    Selected(Vec<usize>),
}

impl PageLines {
    pub(super) fn indices<'a>(
        &'a self,
        view: &'a PreparedPositionedLines<'_>,
    ) -> impl Iterator<Item = usize> + 'a {
        let all = matches!(self, Self::All)
            .then_some(view)
            .into_iter()
            .flat_map(|view| view.indices());
        let selected = match self {
            Self::Selected(lines) => lines.as_slice(),
            Self::All => &[],
        };
        all.chain(selected.iter().copied())
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct PageTextIndex {
    geometry: GeometryCache,
    lines: Vec<HashMap<usize, PageLines>>,
    positions: HashMap<u32, Vec<usize>>,
    clip_placements: HashMap<usize, super::clip_index::PlacementRanges>,
    /// By page position, the clip to the page area of each line that
    /// reaches past an edge of the page's slice of the flow.
    page_area_cuts: Vec<HashMap<TextLineId, PaintClip>>,
}

impl PageTextIndex {
    pub(super) fn prepare(
        document: &Document,
        cascade: &CascadeResult,
        roots: &[ProjectedTextRoot],
        markers: &BTreeMap<usize, MarkerText>,
        pages: &[PageFragment],
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(Self, Vec<Vec<usize>>), LayoutError> {
        let mut positions = HashMap::<u32, Vec<usize>>::new();
        for (position, page) in pages.iter().enumerate() {
            positions.entry(page.page_index).or_default().push(position);
        }
        let is_marker = |root: &ProjectedTextRoot| {
            matches!(
                crate::generated_content::generated_origin(root.node),
                Some((_, raikiri_style::PseudoElem::Marker))
            )
        };
        let mut geometry = GeometryCache::new();
        for root in roots {
            if is_marker(root) || geometry.contains_key(&root.node) {
                continue;
            }
            if let Some(node) = document.ifc_layout_node(root.node)
                && node.ifc_lines().is_some()
            {
                // Reading the existing paragraph records does not create
                // new fragments. Additional page associations are charged
                // below; every traversal still checks cancellation.
                work.check()?;
                if let Some(prepared) = PositionedLineGeometry::new(document, root.node) {
                    geometry.insert(root.node, Arc::new(prepared));
                }
            }
        }
        let mut selected = vec![HashMap::new(); pages.len()];
        let mut page_area_cuts = vec![HashMap::new(); pages.len()];
        let flow = FlowPages::new(pages);
        let axis = pages
            .first()
            .map_or(FlowAxis::default(), |page| page.flow_axis);
        let same_axis = pages.iter().all(|page| page.flow_axis == axis);
        let mut clip_placements: HashMap<usize, super::clip_index::PlacementRanges> =
            HashMap::new();
        for (placement, root) in roots.iter().enumerate() {
            let has_clip = root.fragment_clip.is_some() || root.overflow_chain.is_some();
            if let Some((owner, raikiri_style::PseudoElem::Marker)) =
                crate::generated_content::generated_origin(root.node)
            {
                if has_clip && let Some(marker) = markers.get(&owner) {
                    clip_placements
                        .entry(root.node)
                        .or_default()
                        .push(0..marker.line_count(), placement);
                }
                continue;
            }
            let Some(view) = geometry
                .get(&root.node)
                .and_then(|data| data.view(document, cascade, root.fragmentainer))
            else {
                continue;
            };
            if has_clip {
                for range in view.line_ranges() {
                    work.check()?;
                    clip_placements
                        .entry(root.node)
                        .or_default()
                        .push(range, placement);
                }
            }
            let repeated = root.is_repeat
                || document
                    .table_objects
                    .headers
                    .owner(text_source(document, root.node))
                    .is_some();
            if repeated {
                for page in &mut selected {
                    work.check()?;
                    page.insert(placement, PageLines::All);
                }
                continue;
            }
            for index in view.indices() {
                work.check()?;
                #[cfg(test)]
                super::work_tests::line_candidate();
                let line = &view.all_lines()[index];
                let offset = view
                    .line_offset(index)
                    .expect("selected line has an offset");
                let top = root.y + offset.1 + line.block_offset()
                    - crate::layout::ifc::outside_marker::fit_leading(document, root.node, index);
                let bottom = top + crate::layout::ifc::outside_marker::fit_height(line);
                if !same_axis {
                    for (position, page) in pages.iter().enumerate() {
                        work.charge(1)?;
                        if page.owns_line(root, top, bottom) {
                            push_line(&mut selected[position], placement, index);
                            let (low, high) = page.flow_axis.line_extent(root, top, bottom);
                            record_cut(
                                &mut page_area_cuts[position],
                                page,
                                root,
                                index,
                                (low, high),
                            );
                        }
                    }
                    continue;
                }
                let (low, high) = axis.line_extent(root, top, bottom);
                if !low.is_finite() || !high.is_finite() {
                    continue;
                }
                let center = (low + high) * 0.5;
                let (from, to) = if matches!(axis, FlowAxis::Y) {
                    (low, high)
                } else {
                    (center, center)
                };
                let mut associations = 0usize;
                for (position, page) in flow.around_slots(from, to) {
                    if flow.ends_are_ordered() {
                        work.check()?;
                    } else {
                        work.charge(1)?;
                    }
                    if page.owns_line(root, top, bottom) {
                        if associations > 0 {
                            work.charge(1)?;
                        }
                        associations += 1;
                        push_line(&mut selected[position], placement, index);
                        record_cut(
                            &mut page_area_cuts[position],
                            page,
                            root,
                            index,
                            (low, high),
                        );
                    }
                }
            }
        }
        let mut by_page: Vec<Vec<usize>> = selected
            .iter()
            .map(|page| page.keys().copied().collect())
            .collect();
        for (placement, root) in roots.iter().enumerate().filter(|(_, root)| is_marker(root)) {
            let repeated = root.is_repeat
                || document
                    .table_objects
                    .headers
                    .owner(text_source(document, root.node))
                    .is_some();
            if repeated {
                for page in &mut by_page {
                    work.check()?;
                    page.push(placement);
                }
            } else if let Some((owner, _)) = crate::generated_content::generated_origin(root.node)
                && let Some(first) = markers.get(&owner).and_then(MarkerText::page)
            {
                for &position in positions.get(&first).into_iter().flatten() {
                    work.check()?;
                    by_page[position].push(placement);
                }
            }
        }
        for page in &mut by_page {
            page.sort_unstable();
        }
        for ranges in clip_placements.values_mut() {
            work.check()?;
            ranges.finish();
        }
        Ok((
            Self {
                geometry,
                lines: selected,
                positions,
                clip_placements,
                page_area_cuts,
            },
            by_page,
        ))
    }

    pub(super) fn view<'a>(
        &'a self,
        document: &'a Document,
        cascade: &'a CascadeResult,
        root: &ProjectedTextRoot,
    ) -> Option<PreparedPositionedLines<'a>> {
        self.geometry
            .get(&root.node)?
            .view(document, cascade, root.fragmentainer)
    }

    pub(super) fn lines(&self, page: usize, placement: usize) -> Option<&PageLines> {
        self.lines.get(page)?.get(&placement)
    }

    pub(super) fn clip_placements(&self, root: usize, line: usize) -> Vec<usize> {
        self.clip_placements
            .get(&root)
            .map_or_else(Vec::new, |ranges| ranges.at(line))
    }

    #[cfg(test)]
    pub(super) fn clip_range_count(&self) -> usize {
        self.clip_placements
            .values()
            .map(|ranges| ranges.len())
            .sum()
    }

    /// The clip to the page area of `line` on the page at `position`, if
    /// the line reaches past an edge of that page's slice of the flow.
    pub(super) fn page_area_cut(&self, position: usize, line: TextLineId) -> Option<PaintClip> {
        self.page_area_cuts.get(position)?.get(&line).copied()
    }

    pub(super) fn positions(&self, page: u32) -> &[usize] {
        self.positions.get(&page).map_or(&[], Vec::as_slice)
    }
}

/// The clip that cuts a line painted from `low` to `high` along the flow
/// to the area of `page`, at the edges of the page's slice of the flow that
/// it crosses, or `None` when it stays inside.
///
/// A line taller than a page area, or one that a negative margin pulls back
/// over a page break, is listed on each page it reaches, and each page shows
/// only its part inside the page area, not in the page margins. The top of
/// the first slice cuts nothing, nor does a page whose flow runs along x or a
/// line that a column already clips. The clip is in layout coordinates, as
/// the line's runs are: it moves with the relative offset the painter adds.
fn page_area_cut(
    page: &PageFragment,
    root: &ProjectedTextRoot,
    low: f32,
    high: f32,
) -> Option<PaintClip> {
    const TOLERANCE: f32 = 0.01;
    if page.flow_axis != FlowAxis::Y || root.lines_along_x || root.fragment_clip.is_some() {
        return None;
    }
    let (start, end) = page.flow_range?;
    // Whether the line crosses an edge is decided where layout placed it,
    // before the relative offset the painter adds: that offset does not
    // move the line to another page, so it must not cut it either.
    let (placed_low, placed_high) = (low - root.painted_shift, high - root.painted_shift);
    let cuts_top = start > 0.0 && placed_low < start - TOLERANCE;
    let cuts_bottom = placed_high > end + TOLERANCE;
    if !cuts_top && !cuts_bottom {
        return None;
    }
    // Where flow coordinate `flow` lies on the page, before the line's
    // relative offset.
    let on_page =
        |flow: f32| page.content_box.y + flow - page.content_origin_y - root.painted_shift;
    // An edge that does not cut lies well past the line and the page, yet
    // near enough that `f32` keeps the cutting edge's fraction of a pixel.
    let open = (high - low) + 4.0 * (page.page_box.height + (end - start));
    let top = if cuts_top {
        on_page(start)
    } else {
        on_page(low) - open
    };
    let bottom = if cuts_bottom {
        on_page(end)
    } else {
        on_page(high) + open
    };
    let mut clip = PaintClip::new(PaintRect::new(0.0, top, 0.0, bottom - top));
    clip.clip_x = false;
    Some(clip)
}

/// Record in `cuts` the clip to the area of `page` of line `index` of
/// `root`, painted from `low` to `high` along the flow, if it needs one.
fn record_cut(
    cuts: &mut HashMap<TextLineId, PaintClip>,
    page: &PageFragment,
    root: &ProjectedTextRoot,
    index: usize,
    (low, high): (f32, f32),
) {
    if let Some(cut) = page_area_cut(page, root, low, high) {
        cuts.insert(
            TextLineId {
                root: NodeId::new(root.node as u64),
                index,
            },
            cut,
        );
    }
}

fn push_line(page: &mut HashMap<usize, PageLines>, placement: usize, index: usize) {
    if let PageLines::Selected(lines) = page
        .entry(placement)
        .or_insert_with(|| PageLines::Selected(Vec::new()))
    {
        lines.push(index);
    }
}

#[cfg(test)]
mod tests;
