//! Shared HTTP document resource preparation for screen and print rendering.

use raikiri::{FetchOutcome, NetworkError, NetworkProvider, Request, ResourceKind, Url};
use raikiri_net::{ImageResolver, SystemHttpProvider};
use raikiri_style::property::BackgroundImage;
use raikiri_traits::ResolverRequest;

use crate::reftest::CascadeImagePreparer;

mod css_urls;

pub(crate) struct StylesheetUrlProvider<'a> {
    pub(crate) provider: &'a SystemHttpProvider,
}

impl NetworkProvider for StylesheetUrlProvider<'_> {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        let rewrite_urls = matches!(
            request.kind,
            ResourceKind::ExternalStylesheet | ResourceKind::StylesheetImport
        );
        let outcome = self.provider.fetch_one_hop(request)?;
        match outcome {
            FetchOutcome::Body(mut resource) if rewrite_urls => {
                let source = String::from_utf8_lossy(&resource.bytes);
                let rewritten = css_urls::absolutize_stylesheet_urls(&source, &resource.final_url);
                resource.bytes = rewritten.into();
                Ok(FetchOutcome::Body(resource))
            }
            other => Ok(other),
        }
    }

    fn max_import_depth(&self) -> Option<u32> {
        self.provider.max_import_depth()
    }
}

pub(crate) struct NetworkFontLoader<'a> {
    pub(crate) provider: &'a SystemHttpProvider,
    pub(crate) base_url: &'a Url,
}

impl raikiri_dom::FontFaceLoader for NetworkFontLoader<'_> {
    fn load(&self, source: &str) -> Option<Vec<u8>> {
        let url = Url::parse(source)
            .ok()
            .or_else(|| self.base_url.join(source).ok())?;
        self.provider
            .fetch(Request::new(url, ResourceKind::Font))
            .ok()
            .map(|resource| resource.bytes.to_vec())
    }
}

pub(crate) fn absolutize_img_sources(document: &mut raikiri_dom::Document, base_url: &Url) {
    let updates: Vec<_> = (0..document.node_count())
        .filter_map(|node_id| {
            let node = document.get_node(node_id)?;
            if node.tag_name() != Some("img") {
                return None;
            }
            let source = document.element_attribute(node_id, "src")?;
            if Url::parse(source).is_ok() {
                return None;
            }
            base_url
                .join(source)
                .ok()
                .map(|absolute| (node_id, absolute.to_string()))
        })
        .collect();
    for (node_id, source) in updates {
        document
            .set_element_attribute(node_id, "src", source)
            .expect("src is a valid HTML attribute name");
    }
}

pub(crate) fn prepare_background_image(
    image: &mut BackgroundImage,
    base_url: &Url,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    let (BackgroundImage::Url(source) | BackgroundImage::DensityUrl { url: source, .. }) = image
    else {
        return;
    };
    let Some(absolute) = Url::parse(source)
        .ok()
        .or_else(|| base_url.join(source).ok())
    else {
        return;
    };
    *source = absolute.as_str().into();
    let _ = resolver.resolve(ResolverRequest::new(&absolute));
}

/// Prepares the image of every background layer of `computed`. A node
/// without background images keeps its shared layer list.
pub(crate) fn prepare_background_layers(
    computed: &mut raikiri_style::ComputedValues,
    base_url: &Url,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    if !computed.has_background_image() {
        return;
    }
    for layer in std::sync::Arc::make_mut(&mut computed.background_layers) {
        prepare_background_image(&mut layer.image, base_url, resolver);
    }
}

/// Prepares the image of every mask layer of `computed`. A node without a
/// mask image keeps its shared layer list.
pub(crate) fn prepare_mask_layers(
    computed: &mut raikiri_style::ComputedValues,
    base_url: &Url,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    if !computed.has_mask_image() {
        return;
    }
    for layer in std::sync::Arc::make_mut(&mut computed.mask_layers) {
        // The painter recognizes document-local SVG masks by their leading '#'.
        if layer.image.url().is_some_and(|url| url.starts_with('#')) {
            continue;
        }
        prepare_background_image(&mut layer.image, base_url, resolver);
    }
}

pub(crate) fn prepare_cascade_images(
    document: &raikiri_dom::Document,
    cascade: &mut raikiri_style::CascadeResult,
    base_url: &Url,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    for computed in &mut cascade.computed {
        prepare_background_layers(computed, base_url, resolver);
        prepare_background_image(&mut computed.border_image.source, base_url, resolver);
        prepare_mask_layers(computed, base_url, resolver);
        prepare_background_image(&mut computed.list_style_image, base_url, resolver);
    }
    prefetch_generated_content_images(document, cascade, Some(base_url), resolver);
    prepare_page_images(&mut cascade.page, base_url, resolver);
}

/// Prefetch the images of `::before` and `::after` content of `document`
/// that layout places, which it sizes as atomic inlines. Their URLs stay as
/// authored: layout resolves them against the same base URL. Without one,
/// only absolute URLs are fetched.
pub(crate) fn prefetch_generated_content_images(
    document: &raikiri_dom::Document,
    cascade: &raikiri_style::CascadeResult,
    base_url: Option<&Url>,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    let urls = cascade
        .pseudo
        .iter()
        .filter(|((owner, pseudo), computed)| {
            matches!(
                pseudo,
                raikiri_style::PseudoElem::Before | raikiri_style::PseudoElem::After
            ) && computed.content.iter().any(|component| {
                matches!(
                    component,
                    raikiri_style::property::ContentComponent::Image { .. }
                )
            }) && usize::try_from(owner.0).is_ok_and(|element| {
                raikiri_dom::generated_content::content_images_are_placed(
                    document, cascade, element, *pseudo,
                )
            })
        })
        .flat_map(|(_, computed)| {
            // Layout places no more images per pseudo-element than this.
            computed
                .content
                .iter()
                .filter_map(|component| match component {
                    raikiri_style::property::ContentComponent::Image { url, .. } => Some(url),
                    _ => None,
                })
                .take(raikiri_dom::generated_content::MAX_GENERATED_IMAGES)
        });
    for source in urls {
        if let Some(absolute) = Url::parse(source)
            .ok()
            .or_else(|| base_url.and_then(|base| base.join(source).ok()))
        {
            let _ = resolver.resolve(ResolverRequest::new(&absolute));
        }
    }
}

/// The page-context half of [`prepare_cascade_images`], for a page cascade
/// that replaces the one of an already prepared result.
pub(crate) fn prepare_page_images(
    page: &mut raikiri_style::PageCascadeResult,
    base_url: &Url,
    resolver: &dyn raikiri_traits::ReplacedResolver,
) {
    page.for_each_background_image_mut(|image| prepare_background_image(image, base_url, resolver));
    // The images that margin boxes show with `content` stay as authored: the
    // document resolves them against the same base URL when it sizes them.
    for source in raikiri_dom::page_margin_box_content_image_urls(page) {
        if let Some(absolute) = Url::parse(&source)
            .ok()
            .or_else(|| base_url.join(&source).ok())
        {
            let _ = resolver.resolve(ResolverRequest::new(&absolute));
        }
    }
}

/// [`CascadeImagePreparer`] that absolutizes image URLs against `base_url` and
/// prefetches them through `resolver`.
pub(crate) struct HttpCascadeImages<'a> {
    pub(crate) base_url: &'a Url,
    pub(crate) resolver: &'a ImageResolver<SystemHttpProvider>,
}

impl CascadeImagePreparer for HttpCascadeImages<'_> {
    fn prepare_cascade(
        &self,
        document: &raikiri_dom::Document,
        cascade: &mut raikiri_style::CascadeResult,
    ) {
        prepare_cascade_images(document, cascade, self.base_url, self.resolver);
    }

    fn prepare_page(&self, page: &mut raikiri_style::PageCascadeResult) {
        prepare_page_images(page, self.base_url, self.resolver);
    }
}

#[cfg(test)]
mod tests;
