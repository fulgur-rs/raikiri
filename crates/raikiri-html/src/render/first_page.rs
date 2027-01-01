//! The first page of a layout run: its element cascade and its page
//! context, which size the page area that everything else is laid out in.

use super::{
    ImagePreloads, ResumePoint, Run, cascade_page_for_query, enable_inline_engine,
    map_initial_page_context_error, page_area_size, page_box_for_page,
};
use crate::cascade::first_page_query;
use crate::resources::push_resource_warning;
use raikiri_dom::{InitialPageProbeResources, first_page_name, resolve_initial_page_context};
use raikiri_style::{
    Atom, CascadeOptions, CascadeResult, PageContextQuery, PageInheritance,
    cascade_page_with_media_context_and_border_width_device_scale, cascade_with_options,
};
use raikiri_traits::{PageBox, RenderError, RenderWarning, ResourceKind, WarningKind};

/// How many times the element cascade may run again in the page area its
/// page context gives.
///
/// A document whose page area moves by a fraction of the change in its root
/// font size gets geometrically closer on each pass; this bounds the passes
/// of one that gets closer slowly.
const MAX_PAGE_AREA_PASSES: u32 = 8;

/// How far the page area may be from the viewport the element cascade ran in
/// for the two to count as settled: 1/64 px, the layout unit of the common
/// engines.
const PAGE_AREA_TOLERANCE: f32 = 1.0 / 64.0;

/// The larger of the differences in width and height of two page areas.
fn page_area_gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// What the first page leaves for the layout that follows it.
pub(super) struct FirstPage {
    /// The document, with its fonts, before any layout.
    pub(super) dom: raikiri_dom::Document,
    /// The element cascade, with the page context of the first page.
    pub(super) first_cascade: CascadeResult,
    pub(super) page_box: PageBox,
    /// The resources fetched for the first page, which later fetches count
    /// with.
    pub(super) preloads: ImagePreloads,
}

#[cfg(test)]
thread_local! {
    /// How many element cascades the runs on this thread ran.
    pub(super) static ELEMENT_CASCADES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

impl Run<'_, '_> {
    /// Cascade the first page and resolve its page context.
    ///
    /// A resumed layout takes the first page's name from `resume`.
    pub(super) fn first_page(
        &self,
        resume: Option<&ResumePoint>,
    ) -> Result<FirstPage, RenderError> {
        let base_url = self.base_url;
        // Resolve the first page context before layout so `:first` and the first
        // resolved `@page size` participate in the initial fragmentainer.
        let mut first_query = first_page_query();
        // The fonts are given to the document before the element cascade, which
        // measures `line-height: normal` in the document's fonts for the `lh`
        // unit, and before
        // the first-page probe, which lays out a clone of this document, so the
        // probe and the layout below use the same fonts.
        let mut dom = self.doc.uncascaded.dom.clone();
        dom.set_fragmentation_media(self.config.fragmentation_media);
        dom.set_target_values(self.targets.clone());
        // Paint resolves relative `url()` values against the base the images
        // were fetched with, which the resources' fallback base can change.
        if let Some(base_url) = base_url {
            dom.set_base_url(Some(base_url.clone()));
        }
        let font_report =
            enable_inline_engine(&mut dom, self.resources, self.font_faces, self.font_loader);
        let mut cascade_options = self.element_cascade_options(&dom, &first_query);
        let mut preloads = ImagePreloads::sharing(std::sync::Arc::clone(&self.image_requests));
        let mut element_cascade = if self.doc.reuse_stream_cascade {
            self.doc.cascade.clone()
        } else {
            self.element_cascade(&cascade_options, &first_query)?
        };
        // The first class-A box can select a named page. Resolve that name
        // before the initial layout so a named `:first` page is not flattened
        // to the anonymous page geometry. Only the page context depends on the
        // name. A resumed layout takes the first page's name from the earlier
        // layout.
        let first_name = match resume {
            Some(resume) => resume.page_names.first().cloned().flatten(),
            None => first_page_name(&self.doc.uncascaded.dom, &element_cascade),
        };
        if let Some(name) = first_name {
            first_query.page_name = Some(Atom::from(name.as_str()));
            let page = cascade_page_for_query(
                self.tree,
                &element_cascade,
                &self.config.media_context,
                &first_query,
            );
            element_cascade.replace_page(page);
        }
        let probed = self.probe_first_page_context(
            &mut dom,
            resume,
            &mut first_query,
            element_cascade,
            &mut preloads,
        );
        let (mut first_cascade, mut page_box) = probed?;
        // The page area of the first page is the viewport of the element
        // cascade (CSS Paged Media 3 §3), and the page context inherits from
        // the root element, so a root font size in viewport units and page
        // margins in `em` depend on each other. Run the element cascade in the
        // page area its page context gives, with that context inheriting from
        // the new root, while the page area keeps moving less on each pass.
        // The probe runs again on every pass, because viewport lengths can
        // change which box starts the document. When the page area settles or
        // runs out of passes, the element cascade runs once more in the exact
        // page area of the context it keeps. When the passes stop getting
        // closer, the context before the last pass is kept: the element
        // cascade ran in its page area.
        let mut previous_gap = f32::INFINITY;
        let mut previous_context = (first_cascade.page.clone(), page_box);
        for pass in (1..=MAX_PAGE_AREA_PASSES).take_while(|_| !(self.is_aborted)()) {
            let page_area = page_area_size(&first_cascade.page, self.defaults);
            let gap = page_area_gap(cascade_options.viewport.unwrap_or_default(), page_area);
            if gap == 0.0 {
                break;
            }
            if gap >= previous_gap {
                // The passes stopped getting closer. The element cascade ran
                // in the page area of the previous page context, so keep it.
                (first_cascade.page, page_box) = previous_context;
                break;
            }
            cascade_options.viewport = Some(page_area);
            let mut element_cascade = self.element_cascade(&cascade_options, &first_query)?;
            if gap <= PAGE_AREA_TOLERANCE || pass == MAX_PAGE_AREA_PASSES {
                element_cascade.replace_page(first_cascade.page.clone());
                first_cascade = element_cascade;
                // Marker images without full intrinsic dimensions are sized
                // from the marker's font, which can be viewport-relative.
                self.prepare_marker_images(&mut dom, &first_cascade, &mut preloads);
                break;
            }
            previous_gap = gap;
            previous_context = (first_cascade.page.clone(), page_box);
            let probed = self.probe_first_page_context(
                &mut dom,
                resume,
                &mut first_query,
                element_cascade,
                &mut preloads,
            );
            (first_cascade, page_box) = probed?;
        }
        self.warn_about_skipped_fonts(font_report.skipped);
        Ok(FirstPage {
            dom,
            first_cascade,
            page_box,
            preloads,
        })
    }

    /// Return `element_cascade`, with the page context of the first page, and
    /// the first page's page box.
    ///
    /// Flex and grid placement can change which box starts the document, so
    /// the page context is probed with a layout of the first page. A resumed
    /// layout does not probe: it already knows the first page's name and the
    /// probe would look for it in content the layout skips.
    fn probe_first_page_context(
        &self,
        dom: &mut raikiri_dom::Document,
        resume: Option<&ResumePoint>,
        first_query: &mut PageContextQuery,
        element_cascade: CascadeResult,
        preloads: &mut ImagePreloads,
    ) -> Result<(CascadeResult, PageBox), RenderError> {
        let page_box = page_box_for_page(&element_cascade.page, self.defaults);
        self.prepare_marker_images(dom, &element_cascade, preloads);
        if resume.is_some() {
            Ok((element_cascade, page_box))
        } else {
            self.probe_initial_page_context(dom, first_query, element_cascade, page_box)
        }
    }

    /// Probe the document for the first page's name and page context, and
    /// give `dom` the paragraphs the probe laid out.
    fn probe_initial_page_context(
        &self,
        dom: &mut raikiri_dom::Document,
        first_query: &mut PageContextQuery,
        first_cascade: CascadeResult,
        page_box: PageBox,
    ) -> Result<(CascadeResult, PageBox), RenderError> {
        let media_context = &self.config.media_context;
        let mut resolved_initial_context = resolve_initial_page_context(
            dom,
            first_query.page_name.as_ref().map(ToString::to_string),
            first_cascade,
            page_box,
            InitialPageProbeResources::new(Some(self.resolver), self.base_url),
            |page_name, cascade| {
                first_query.page_name = page_name.map(Atom::from);
                let page = cascade_page_for_query(self.tree, cascade, media_context, first_query);
                let page_box = page_box_for_page(&page, self.defaults);
                (page, page_box)
            },
        )
        .map_err(map_initial_page_context_error)?;
        resolved_initial_context.give_paragraphs_to(dom);
        Ok((
            resolved_initial_context.cascade,
            resolved_initial_context.page_box,
        ))
    }

    /// Warn about each `@font-face` family in `skipped`, which had no usable
    /// source.
    fn warn_about_skipped_fonts(&self, skipped: Vec<String>) {
        for family in skipped {
            push_resource_warning(
                self.warnings,
                RenderWarning::new(
                    WarningKind::ResourceFallback {
                        kind: ResourceKind::Font,
                        url: None,
                    },
                    format!(
                        "@font-face family {family:?} had no usable source; fallback fonts will be used"
                    ),
                ),
            );
        }
    }

    /// The options the element cascade of the run starts with.
    ///
    /// The viewport-percentage lengths need the first page's page area before
    /// the element cascade, whose root the page context inherits from. Take it
    /// from the page context inheriting initial values; the root's styles only
    /// matter to font-relative page lengths, which [`Self::first_page`] checks
    /// again once the page context is resolved.
    fn element_cascade_options(
        &self,
        dom: &raikiri_dom::Document,
        first_query: &PageContextQuery,
    ) -> CascadeOptions {
        let mut cascade_options = CascadeOptions::default();
        cascade_options.limits = self.config.limits.cascade_limits();
        cascade_options.border_width_device_scale =
            self.resources.configured_border_width_device_scale();
        // The element cascade below runs on the source document, which may have
        // no fonts, so the measurer comes from `dom`, which has them.
        cascade_options.normal_line_height = Some(dom.normal_line_height());
        let provisional_page = cascade_page_with_media_context_and_border_width_device_scale(
            self.tree,
            first_query,
            PageInheritance::LegacyInitialValues,
            &self.config.media_context,
            cascade_options.border_width_device_scale,
        );
        cascade_options.viewport = Some(page_area_size(&provisional_page, self.defaults));
        cascade_options
    }

    /// The element cascade of the source document with the page context of
    /// `query`.
    fn element_cascade(
        &self,
        cascade_options: &CascadeOptions,
        query: &PageContextQuery,
    ) -> Result<CascadeResult, RenderError> {
        #[cfg(test)]
        ELEMENT_CASCADES.with(|count| count.set(count.get() + 1));
        Ok(cascade_with_options(
            &self.doc.uncascaded.dom,
            self.tree,
            &self.config.media_context,
            query,
            cascade_options,
        )?)
    }

    /// Fetch the images of the list markers of `cascade` and hand them to
    /// `dom`.
    fn prepare_marker_images(
        &self,
        dom: &mut raikiri_dom::Document,
        cascade: &CascadeResult,
        preloads: &mut ImagePreloads,
    ) {
        self.resources.preload_list_marker_images(
            cascade,
            self.base_url,
            self.warnings,
            preloads,
            self.signal,
        );
        if let Some(source) = self.resources.image_pixel_source_ref() {
            dom.prepare_list_marker_images(cascade, source, self.base_url);
        }
    }
}
