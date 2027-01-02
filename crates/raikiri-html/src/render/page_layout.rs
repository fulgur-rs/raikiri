//! The layout of the pages of a run, once its first page is known: the
//! pagination passes that settle the page geometry, the projection of the
//! pages, and the layouts of the pages whose content width differs.

use super::stop::Stop;
use super::{
    Continuation, PageCascader, ResumePoint, Run, continuation, page_box_for_page,
    page_geometry_schedule, page_query_for_slice, resolve_page_geometries,
};
use raikiri_dom::{
    Document, PageContentInsets, PageLayoutControl, PageMargins, PageSlice, ResolvedPageGeometry,
    layout_pages_with_options, resolve_page_geometry,
};
use raikiri_style::property::{FloatValue, PageValue};
use raikiri_style::{CascadeResult, PageCascadeResult};
use raikiri_traits::{LayoutError, PageBox, RenderError};
use std::collections::HashSet;

/// The pages of a run, laid out.
pub(super) struct LaidOut {
    pub(super) document: Document,
    pub(super) slices: Vec<PageSlice>,
    pub(super) geometries: Vec<ResolvedPageGeometry>,
    pub(super) page_styles: Vec<std::sync::Arc<PageCascadeResult>>,
    pub(super) continuations: Vec<Continuation>,
}

#[cfg(test)]
thread_local! {
    /// Whether the last fresh layout on this thread kept its paragraphs for
    /// a later pass.
    pub(super) static KEPT_PARAGRAPHS: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many times the relayouts on this thread resolved the geometry of
    /// the first page of their document.
    pub(super) static RESOLVED_FIRST_PAGES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// What the layout of the pages reads about the first page.
pub(super) struct PageLayout<'r, 'a> {
    pub(super) run: &'r Run<'r, 'a>,
    pub(super) first_cascade: &'r CascadeResult,
    pub(super) page_box: PageBox,
    /// The `@page` cascade of every page after the first.
    pub(super) page_cascader: &'r PageCascader<'r>,
}

impl PageLayout<'_, '_> {
    /// Lay out the pages of `dom`, from the first page or, with `resume`,
    /// from where an earlier layout of the same document stopped.
    pub(super) fn lay_out(
        &self,
        dom: Document,
        resume: Option<&ResumePoint>,
    ) -> Result<LaidOut, Stop> {
        // Pages whose content width differs from the first page's are laid out
        // again from a copy of the document as it is before any layout.
        match resume {
            Some(resume) => self.lay_out_resumed(dom, resume),
            None => {
                let pristine =
                    (self.page_areas_can_differ() || self.has_floats()).then(|| dom.clone());
                self.lay_out_fresh(dom, pristine)
            }
        }
    }

    /// Whether two pages of the run can have page areas of different sizes.
    fn page_areas_can_differ(&self) -> bool {
        self.page_geometries_of_the_run().is_none_or(|geometries| {
            differ(
                geometries
                    .map(|geometry| (geometry.content_box.width, geometry.content_box.height)),
            )
        }) || (self.run.is_aborted)()
    }

    /// Whether an element of the document floats. Content placed beside a
    /// float that ended on an earlier page is laid out again from a copy of
    /// the document.
    fn has_floats(&self) -> bool {
        self.first_cascade
            .computed
            .iter()
            .any(|computed| matches!(computed.float, FloatValue::Left | FloatValue::Right))
    }

    /// Whether two pages of the run can differ in their page box, margins or
    /// page area, which is what makes the pages be laid out again.
    fn page_geometries_can_differ(&self) -> bool {
        self.page_geometries_of_the_run().is_none_or(differ) || (self.run.is_aborted)()
    }

    /// The first, left and right page geometries, when the first pass can
    /// paginate with them alone. That pass resolves the images of the
    /// document, so a document with images takes the normal passes, which
    /// [`Self::unnamed_sides`] still extends.
    fn page_sides(&self, document: &Document) -> Option<[ResolvedPageGeometry; 3]> {
        let sides = self.unnamed_sides()?;
        // A resolver may change intrinsic sizes or cancel a scheduled pass.
        // Keep the normal sequence of calls for replaced images.
        if (0..document.node_count()).any(|id| {
            document
                .get_node(id)
                .is_some_and(|node| node.tag_name() == Some("img"))
        }) {
            return None;
        }
        Some(sides)
    }

    // Use a periodic schedule only when the three unnamed contexts cover
    // the entire run. A selected name can change the size of any later page.
    fn unnamed_sides(&self) -> Option<[ResolvedPageGeometry; 3]> {
        let mut contexts = self.page_geometries_of_the_run()?;
        let sides = [contexts.next()?, contexts.next()?, contexts.next()?];
        if contexts.next().is_some()
            || sides.iter().any(|geometry| {
                let area = geometry.content_box;
                !area.width.is_finite()
                    || area.width <= 0.0
                    || !area.height.is_finite()
                    || area.height <= 0.0
            })
        {
            return None;
        }
        Some(sides)
    }

    /// The geometry of every page context the run can ask for, or `None`
    /// when there are too many to compare, which callers take as pages that
    /// can differ. The geometries stop when the run is aborted; callers then
    /// also take the pages as ones that can differ.
    ///
    /// The page context of a page follows from its name, whether it is the
    /// first page, and its side (see [`page_query_for_slice`]), and a page
    /// takes its name from the `page` value of an element. Every page
    /// context the run can ask for is therefore known before layout.
    ///
    /// A name that no `@page` rule selects gives the page context of an
    /// unnamed page, so only the names some rule selects are compared. Each
    /// comparison cascades the page context, and the cascader keeps the
    /// result, so the number of names compared is bounded too: a document
    /// can name a page on every element.
    fn page_geometries_of_the_run(
        &self,
    ) -> Option<impl Iterator<Item = ResolvedPageGeometry> + '_> {
        let selected: HashSet<&str> = self
            .run
            .tree
            .page_rules
            .iter()
            .flat_map(|rule| &rule.selector.entries)
            .filter_map(|entry| entry.ident.as_ref().map(|ident| ident.0.as_str()))
            .collect();
        let mut names: Vec<Option<&str>> = vec![None];
        let mut seen = HashSet::new();
        for value in &self.first_cascade.page_values {
            if let PageValue::Named(name) = value
                && selected.contains(name.0.as_str())
                && seen.insert(name.0.as_str())
            {
                if names.len() > MAX_COMPARED_PAGE_NAMES {
                    return None;
                }
                names.push(Some(name.0.as_str()));
            }
        }
        let geometries = names.into_iter().flat_map(move |name| {
            // The first page is a right page; later pages take either side.
            (0..3).map(move |page_index| {
                let slice = PageSlice {
                    page_index,
                    content_origin_y: 0.0,
                    page_name: name.map(str::to_owned),
                };
                let page = self.page_cascader.page(&page_query_for_slice(&slice));
                resolve_page_geometry(&page, page_box_for_page(&page, self.run.defaults))
            })
        });
        Some(geometries.take_while(|_| !(self.run.is_aborted)()))
    }

    /// The element cascade of the run with the page context of `slice`, for a
    /// relayout of later pages.
    ///
    /// The element cascade does not depend on the page context, so the run's
    /// own result is copied rather than run again: the copy shares the
    /// computed values of every node until the relayout changes them, and
    /// takes new identities because it does.
    fn cascade_for_page(&self, slice: &PageSlice) -> CascadeResult {
        let mut cascade = self.first_cascade.clone();
        let page = self.page_cascader.page(&page_query_for_slice(slice));
        cascade.replace_page(PageCascadeResult::clone(&page));
        cascade.renew_generations();
        cascade
    }

    fn window_cascade(&self, slice: &PageSlice, ids: &[usize]) -> CascadeResult {
        let mut local = self.first_cascade.extract(ids);
        let page = self.page_cascader.page(&page_query_for_slice(slice));
        local.replace_page(PageCascadeResult::clone(&page));
        local
    }

    /// The geometry of each page of `slices`.
    fn page_geometries(&self, slices: &[PageSlice]) -> Vec<ResolvedPageGeometry> {
        resolve_page_geometries(self.page_cascader, self.run.defaults, slices).0
    }

    /// The geometry of each page of `slices`, which a relayout lays out.
    fn relayout_page_geometries(&self, slices: &[PageSlice]) -> Vec<ResolvedPageGeometry> {
        #[cfg(test)]
        RESOLVED_FIRST_PAGES.with(|count| {
            let first = slices.iter().filter(|slice| slice.page_index == 0).count();
            count.set(count.get() + first);
        });
        self.page_geometries(slices)
    }

    /// Give the pages of `slices` their content, in the page areas
    /// `geometries` describe.
    fn project(
        &self,
        document: &mut Document,
        slices: &[PageSlice],
        geometries: &[(PageBox, PageMargins, PageContentInsets)],
    ) -> Result<(), LayoutError> {
        document.project_pages_with_control(
            self.first_cascade,
            self.page_box,
            slices,
            geometries,
            self.run.page_control,
        )
    }

    /// Lay out the pages after the page `resume` names.
    fn lay_out_resumed(&self, document: Document, resume: &ResumePoint) -> Result<LaidOut, Stop> {
        let run = self.run;
        let cascade_for_page = |slice: &PageSlice| self.cascade_for_page(slice);
        let page_geometries_for = |slices: &[PageSlice]| self.relayout_page_geometries(slices);
        let mut slices: Vec<PageSlice> = resume
            .page_names
            .iter()
            .enumerate()
            .map(|(index, name)| PageSlice {
                page_index: index as u32,
                content_origin_y: 0.0,
                page_name: name.clone(),
            })
            .collect();
        let mut page_geometries = self.page_geometries(&slices);
        let resumed = continuation::resume_at(
            &continuation::ContinuationInputs {
                pristine: &document,
                cascade_for_page: &cascade_for_page,
                page_geometries: &page_geometries_for,
                resolver: run.resolver,
                base_url: run.base_url,
                media_context: Some(&run.config.media_context),
                max_pages: run.config.limits.max_document_pages,
                abort_check: run.is_aborted,
                skipped: &resume.skipped,
                warnings: Some(&**self.run.warnings),
            },
            &document,
            self.first_cascade,
            &mut slices,
            &mut page_geometries,
            resume,
            &|slice, ids| self.window_cascade(slice, ids),
        );
        let Some(continuations) = resumed? else {
            return Err(Stop::NotResumed);
        };
        let page_styles = resolve_page_geometries(self.page_cascader, run.defaults, &slices).1;
        Ok(LaidOut {
            document,
            slices,
            geometries: page_geometries,
            page_styles,
            continuations,
        })
    }

    /// Lay out the pages from the first page.
    ///
    /// `pristine` is the document before any layout, which the pages of
    /// another content width are laid out from; `None` when no page has one.
    fn lay_out_fresh(
        &self,
        mut document: Document,
        pristine: Option<Document>,
    ) -> Result<LaidOut, Stop> {
        let run = self.run;
        let cascade_for_page = |slice: &PageSlice| self.cascade_for_page(slice);
        let page_geometries_for = |slices: &[PageSlice]| self.relayout_page_geometries(slices);
        // The passes below lay the same content out with the same element
        // cascade at other page sizes: they break the lines of the first
        // pass's paragraphs again instead of shaping them anew. Pages that
        // all have one geometry are laid out again only when there are more
        // of them than the run allows, which ends the run: keeping a copy of
        // every paragraph for that pass is not worth its memory.
        let keep_paragraphs = self.page_geometries_can_differ();
        #[cfg(test)]
        KEPT_PARAGRAPHS.with(|kept| kept.set(Some(keep_paragraphs)));
        // Turning the keeping off would drop the paragraphs a placement probe
        // gave the document, which serve the first pass either way.
        if keep_paragraphs {
            document.set_ifc_retain_paragraphs(true);
        }
        let sides = if keep_paragraphs {
            self.page_sides(&document)
        } else {
            None
        };
        let side_control =
            PageLayoutControl::for_geometry_discovery(run.config.limits.max_document_pages)
                .with_abort_check(run.is_aborted)
                .with_page_sides();
        let discovery = if sides.is_some() {
            &side_control
        } else {
            run.discovery_control
        };
        let heights = sides.map(|pages| pages.map(|p| p.content_box.height));
        let widths = sides.map(|pages| pages.map(|p| p.content_box.width));
        let mut slices = layout_pages_with_options(
            &mut document,
            self.first_cascade,
            self.page_box,
            raikiri_dom::PageLayoutOptions {
                images: Some(raikiri_dom::PageImageOptions {
                    resolver: run.resolver,
                    base_url: run.base_url,
                    media_context: Some(&run.config.media_context),
                }),
                control: Some(discovery),
                page_steps: heights.as_ref().map_or(&[], |s| s.as_slice()),
                page_widths: widths.as_ref().map_or(&[], |s| s.as_slice()),
            },
        )?;
        let pagination_truncated = discovery.page_limit_reached();
        run.check_aborted()?;
        // The first, left and right contexts determine every boundary until
        // the cumulative cache ends. Confirm a partial or longer run with
        // the actual page sequence before it can be projected.
        let exact = sides.is_some()
            && !pagination_truncated
            && slices.len() <= PageLayoutControl::MAX_CUMULATIVE_STEPS
            && slices.iter().all(|slice| slice.page_name.is_none());
        let geometry_converged = exact
            || self.settle_page_geometries(&mut document, &mut slices, pagination_truncated)?;
        document.set_ifc_retain_paragraphs(false);
        require_settled(geometry_converged)?;
        let total_pages = u64::try_from(slices.len()).unwrap_or(u64::MAX);
        require_within_page_limit(run.config.limits.max_document_pages, total_pages)?;

        // Resolve once more after the final bounded schedule pass so metadata and
        // page names always describe the slices that will actually be emitted.
        let (final_geometries, page_styles) =
            resolve_page_geometries(self.page_cascader, run.defaults, &slices);
        let mut page_geometries = final_geometries;

        let geometries: Vec<_> = page_geometries
            .iter()
            .map(|geometry| (geometry.page_box, geometry.margins, geometry.content_insets))
            .collect();
        self.project(&mut document, &slices, &geometries)?;

        let continuations = match pristine {
            Some(pristine) => {
                let inputs = continuation::ContinuationInputs {
                    pristine: &pristine,
                    cascade_for_page: &cascade_for_page,
                    page_geometries: &page_geometries_for,
                    resolver: run.resolver,
                    base_url: run.base_url,
                    media_context: Some(&run.config.media_context),
                    max_pages: run.config.limits.max_document_pages,
                    abort_check: run.is_aborted,
                    skipped: &[],
                    warnings: Some(&**self.run.warnings),
                };
                continuation::compact::attempt(
                    &inputs,
                    &document,
                    0,
                    self.first_cascade,
                    &mut slices,
                    &mut page_geometries,
                    &|slice, ids| self.window_cascade(slice, ids),
                )
                .or_else(|error| {
                    error.recover(|| {
                        continuation::continue_at_page_widths(
                            &inputs,
                            &document,
                            self.first_cascade,
                            &mut slices,
                            &mut page_geometries,
                        )
                    })
                })?
            }
            None => {
                debug_assert!(
                    page_geometries.windows(2).all(|pair| {
                        let (one, other) = (pair[0].content_box, pair[1].content_box);
                        (one.width, one.height) == (other.width, other.height)
                    }),
                    "a page area differs though no page context of the run has another"
                );
                Vec::new()
            }
        };
        let page_styles = if let Some(first) = continuations.first() {
            // The first layout keeps only the pages before the first continuation.
            let own = first.first_page as usize;
            // Root and body go on in the continuations, which number their
            // later fragments.
            document.continue_fragments_after(continuation::root_fragments_after(
                &document,
                &continuations,
                slices.len(),
            ));
            // These pages were projected once already with the same limits.
            self.project(&mut document, &slices[..own], &geometries[..own])?;
            resolve_page_geometries(self.page_cascader, run.defaults, &slices).1
        } else {
            page_styles
        };
        Ok(LaidOut {
            document,
            slices,
            geometries: page_geometries,
            page_styles,
            continuations,
        })
    }

    /// Paginate `document` again at the page sizes its pages resolve to,
    /// until the sizes stop changing, and give back whether they did.
    /// `slices` are the pages of the pass that came before and become those
    /// of the last one; `pagination_truncated` tells whether that pass
    /// stopped at the page limit.
    fn settle_page_geometries(
        &self,
        document: &mut Document,
        slices: &mut Vec<PageSlice>,
        mut pagination_truncated: bool,
    ) -> Result<bool, Stop> {
        let run = self.run;
        // Pages past the end of a schedule take its last size by default, so
        // a pass that adds pages at alternating sizes finds one more page
        // than the pass before it. When the first, left and right contexts
        // are the only ones of the run, the pages past the end alternate
        // left and right as the run itself does.
        let sides = self.unnamed_sides();
        let max_pages = run.config.limits.max_document_pages;
        let side_discovery = PageLayoutControl::for_geometry_discovery(max_pages)
            .with_abort_check(run.is_aborted)
            .with_page_sides();
        let side_strict = PageLayoutControl::new(max_pages)
            .with_abort_check(run.is_aborted)
            .with_page_sides();
        let (discovery_control, page_control) = if sides.is_some() {
            (&side_discovery, &side_strict)
        } else {
            (run.discovery_control, run.page_control)
        };
        let mut page_geometries = self.page_geometries(slices);
        let mut geometry_converged = true;
        let mut schedule_changed = false;
        for pass in 0..MAX_PAGE_GEOMETRY_PASSES {
            let geometry_varies = page_geometries
                .first()
                .is_some_and(|first| page_geometries.iter().any(|geometry| geometry != first));
            let schedule_must_be_applied = std::mem::take(&mut schedule_changed);
            if !geometry_varies && !pagination_truncated && !schedule_must_be_applied {
                break;
            }

            #[cfg(feature = "rendering-diagnostics")]
            crate::rendering_diagnostics::record(|work| {
                if geometry_varies || schedule_must_be_applied {
                    work.retries.geometry_changed += 1;
                } else {
                    work.retries.strict_page_limit += 1;
                }
            });
            let schedule = page_geometry_schedule(&page_geometries, slices);
            let (page_steps, page_widths) = side_padded(&schedule, sides.as_ref());
            // The first pagination pass establishes page count, names, and source
            // coordinates. If page selectors resolve different used geometry, rerun
            // the existing scheduled paginator with producer-owned page steps/widths.
            // Provisional passes stop at the configured page count and return only
            // the prefix needed to discover page geometry. Once the schedule is
            // stable, a strict pass confirms the final count.
            let scheduled_control = if geometry_varies {
                discovery_control
            } else {
                page_control
            };
            *slices = layout_pages_with_options(
                document,
                self.first_cascade,
                self.page_box,
                raikiri_dom::PageLayoutOptions {
                    page_steps: &page_steps,
                    page_widths: &page_widths,
                    images: Some(raikiri_dom::PageImageOptions {
                        resolver: run.resolver,
                        base_url: run.base_url,
                        media_context: Some(&run.config.media_context),
                    }),
                    control: Some(scheduled_control),
                },
            )?;
            run.check_aborted()?;
            pagination_truncated = geometry_varies && discovery_control.page_limit_reached();
            // A scheduled pass can change both page count and page selectors. Re-
            // resolve before the next iteration so the following schedule is
            // derived from the slices it will actually replace.
            page_geometries = self.page_geometries(slices);
            let mut refreshed_schedule = page_geometry_schedule(&page_geometries, slices);
            if refreshed_schedule == schedule && pagination_truncated {
                // The soft pass confirmed the geometry schedule only for the
                // configured prefix. Re-run it strictly before treating that
                // prefix as a complete document.
                #[cfg(feature = "rendering-diagnostics")]
                crate::rendering_diagnostics::record(|work| work.retries.strict_page_limit += 1);
                *slices = layout_pages_with_options(
                    document,
                    self.first_cascade,
                    self.page_box,
                    raikiri_dom::PageLayoutOptions {
                        page_steps: &page_steps,
                        page_widths: &page_widths,
                        images: Some(raikiri_dom::PageImageOptions {
                            resolver: run.resolver,
                            base_url: run.base_url,
                            media_context: Some(&run.config.media_context),
                        }),
                        control: Some(page_control),
                    },
                )?;
                run.check_aborted()?;
                pagination_truncated = false;
                page_geometries = self.page_geometries(slices);
                refreshed_schedule = page_geometry_schedule(&page_geometries, slices);
            }
            if refreshed_schedule == schedule && !pagination_truncated {
                break;
            }
            // A refreshed schedule may differ due to page names or page count even
            // when every page currently has the same geometry. Apply it before converging.
            schedule_changed = refreshed_schedule != schedule;
            // A schedule still changing in the last bounded pass has not settled.
            geometry_converged &= pass + 1 != MAX_PAGE_GEOMETRY_PASSES;
        }
        Ok(geometry_converged)
    }
}

/// The page heights and widths of `schedule`, completed with the first,
/// left and right `sides` up to the three entries a schedule needs to
/// alternate left and right past its end.
fn side_padded(
    schedule: &super::PageGeometrySchedule,
    sides: Option<&[ResolvedPageGeometry; 3]>,
) -> (Vec<f32>, Vec<f32>) {
    let mut steps = schedule.page_steps.clone();
    let mut widths = schedule.page_widths.clone();
    if let Some(sides) = sides {
        for side in sides.iter().skip(steps.len()) {
            steps.push(side.content_box.height);
        }
        for side in sides.iter().skip(widths.len()) {
            widths.push(side.content_box.width);
        }
    }
    (steps, widths)
}

/// How many times the page geometry is settled before the layout gives up.
const MAX_PAGE_GEOMETRY_PASSES: u32 = 3;

/// Fail unless the page geometry settled within the bounded passes, so that
/// no inconsistent pages are emitted.
pub(super) fn require_settled(geometry_converged: bool) -> Result<(), RenderError> {
    if geometry_converged {
        Ok(())
    } else {
        Err(RenderError::PageGeometryDidNotConverge {
            iterations: MAX_PAGE_GEOMETRY_PASSES,
        })
    }
}

/// Fail when a layout of `total_pages` pages exceeds `max_pages`. The strict
/// paginator rejects excess pages before it returns its slices, so this is a
/// last check on what it returned.
pub(super) fn require_within_page_limit(
    max_pages: Option<u32>,
    total_pages: u64,
) -> Result<(), RenderError> {
    match max_pages {
        Some(limit) if total_pages > u64::from(limit) => Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: u64::from(limit),
            actual: u64::from(limit) + 1,
        }),
        _ => Ok(()),
    }
}

/// The most page names whose page contexts a run compares before layout.
/// Past it the run lays out as when the page contexts differ, which costs
/// time per page rather than per name.
const MAX_COMPARED_PAGE_NAMES: usize = 64;

/// Whether `items` holds two values that are not equal.
fn differ<T: PartialEq>(mut items: impl Iterator<Item = T>) -> bool {
    let first = items.next();
    items.any(|item| Some(item) != first)
}
