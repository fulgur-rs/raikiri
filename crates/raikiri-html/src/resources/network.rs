//! Policy-checked network access for stylesheets, images and fonts.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use raikiri_dom::{
    FontFaceLoader,
    fonts::{DecodedFontCache, WebFontSource},
};
use raikiri_traits::{
    AbortSignal, FetchOutcome, FetchedResource, NetworkError, NetworkProvider, PolicyViolation,
    RenderWarning, Request, ResourceKind, ResourcePolicy, ViolationType, WarningKind,
};
use url::Url;

use crate::fetch::{
    get_request, mime_essence, min_limit, policy_violation_warning_kind, redacted_url, resolve_url,
    url_policy_violation,
};

use super::{ResourceLimits, SharedRenderWarnings, push_resource_warning};

/// The details of the violation that refuses a response for passing the
/// aggregate byte budget.
pub(super) const AGGREGATE_REFUSAL: &str = "aggregate resource responses exceeded their byte limit";

/// Network provider adapter shared by stylesheet imports and font loads.
pub(crate) struct ResourceNetworkProvider<'a> {
    pub(super) inner: &'a dyn NetworkProvider,
    pub(super) policy: Option<&'a dyn ResourcePolicy>,
    pub(super) limits: ResourceLimits,
    pub(super) budget: Arc<Mutex<u64>>,
}

impl ResourceNetworkProvider<'_> {
    /// Builds a `PolicyViolation` naming `url` — the URL the check that
    /// failed actually inspected, which after a redirect hop is not
    /// necessarily `request.url` — rather than always reporting the
    /// original request URL regardless of which URL was actually denied.
    fn violation(
        request: &Request,
        url: &Url,
        violation_type: ViolationType,
        details: impl Into<String>,
    ) -> NetworkError {
        NetworkError::PolicyViolation(Box::new(PolicyViolation::new(
            request.kind,
            url.clone(),
            violation_type,
            details.into(),
        )))
    }

    fn check_url_policy(&self, request: &Request, url: &Url) -> Result<(), NetworkError> {
        let Some(policy) = self.policy else {
            return Ok(());
        };
        match url_policy_violation(policy, url, request.kind) {
            None => Ok(()),
            Some(violation_type) => {
                let details = match violation_type {
                    ViolationType::SchemeNotAllowed => "resource URL scheme is denied by policy",
                    _ => "resource URL host is denied by policy",
                };
                Err(Self::violation(request, url, violation_type, details))
            }
        }
    }

    /// Follows the redirects of `request` one hop at a time and returns the
    /// body that ends the chain.
    ///
    /// Drives `inner.fetch_one_hop` itself rather than delegating to
    /// `inner.fetch()`, so every hop's target is checked against policy
    /// *before* any request reaches it — not only the initial URL and
    /// the final response's URL after the fact, by which point a
    /// provider that follows redirects internally (e.g. `ureq`'s
    /// default behavior) would have already sent every intermediate
    /// request. `hop` here is the real count of redirects actually
    /// taken, unlike a fixed `1` passed to every `allow_redirect` call.
    fn fetch_checked_hops(&self, request: &Request) -> Result<FetchedResource, NetworkError> {
        let mut current = request.clone();
        let mut hop = 0u32;
        loop {
            match self.inner.fetch_one_hop(current.clone())? {
                FetchOutcome::Body(fetched) => return Ok(fetched),
                FetchOutcome::Redirect { location, status } => {
                    // Ask for the next request first, so that policy is only
                    // consulted about a target that would really be requested.
                    let next = current
                        .redirected(location.clone(), status)
                        .map_err(|error| {
                            Self::violation(
                                request,
                                &location,
                                ViolationType::RedirectDenied,
                                error.to_string(),
                            )
                        })?;
                    self.check_redirect(request, &current.url, &location, hop)?;
                    hop += 1;
                    self.check_url_policy(request, &location)?;
                    current = next;
                }
                // cov:ignore: `FetchOutcome` is `#[non_exhaustive]`; this
                // crate cannot construct a third variant to exercise this
                // arm from a test, only `Body`/`Redirect` exist today.
                _ => {
                    return Err(NetworkError::Other(
                        "unknown FetchOutcome variant".to_owned(),
                    ));
                }
            }
        }
    }

    /// Checks the redirect from `from` to `location`, which would be hop
    /// number `hop + 1` of the chain, against the redirect cap and policy.
    fn check_redirect(
        &self,
        request: &Request,
        from: &Url,
        location: &Url,
        hop: u32,
    ) -> Result<(), NetworkError> {
        if let Some(policy) = self.policy
            && (hop >= policy.max_redirect_hops(request.kind)
                || !policy.allow_redirect(from, location, hop + 1))
        {
            return Err(Self::violation(
                request,
                location,
                ViolationType::RedirectDenied,
                "resource redirect is denied by policy",
            ));
        }
        // This adapter consumes redirects internally, so the
        // outer NetworkProvider::fetch loop cannot enforce its cap.
        if self.policy.is_none() && hop >= raikiri_traits::MAX_AUTO_REDIRECT_HOPS {
            return Err(NetworkError::Other("too many redirects".to_owned()));
        }
        Ok(())
    }

    fn check_response_mime(
        &self,
        request: &Request,
        fetched: &FetchedResource,
    ) -> Result<(), NetworkError> {
        let Some(policy) = self.policy else {
            return Ok(());
        };
        let allowed = policy.allowed_mime_types(request.kind);
        if allowed.is_empty() {
            return Ok(());
        }
        let content_type = fetched.content_type.as_deref().ok_or_else(|| {
            Self::violation(
                request,
                &request.url,
                ViolationType::MimeNotAllowed {
                    mime: "<missing>".to_owned(),
                },
                "resource response did not include a required MIME type",
            )
        })?;
        let mime = mime_essence(content_type);
        if !allowed
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(mime))
        {
            return Err(Self::violation(
                request,
                &request.url,
                ViolationType::MimeNotAllowed {
                    mime: mime.to_owned(),
                },
                "resource MIME type is denied by policy",
            ));
        }
        Ok(())
    }

    // Reserve before calling out. Never hold the ledger across a provider
    // or policy callback. In-flight reservations share the inline image ledger.
    fn fetch_bounded(&self, request: &mut Request) -> Result<FetchedResource, NetworkError> {
        let per_request = min_limit(request.max_response_bytes, self.byte_limit(request.kind));
        let aggregate = self.limits.max_aggregate_resource_bytes;
        let reservation = if let Some(limit) = aggregate {
            let mut used = self
                .budget
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let remaining = limit.saturating_sub(*used);
            if remaining == 0 {
                return Err(Self::violation(
                    request,
                    &request.url,
                    ViolationType::FetchTooLarge {
                        limit,
                        actual: limit.saturating_add(1),
                    },
                    AGGREGATE_REFUSAL,
                ));
            }
            let reserved = remaining.min(per_request.unwrap_or(u64::MAX));
            *used += reserved;
            Some(reserved)
        } else {
            None
        };
        request.max_response_bytes = reservation.or(per_request);
        let result = self.fetch_checked_hops(request);
        // A provider that stopped at its cap has already consumed that many
        // bytes. A provider ignoring the hint still pays for the whole body,
        // including bodies later rejected for their type or size.
        let actual = match &result {
            Ok(body) => body.bytes.len() as u64,
            Err(NetworkError::PolicyViolation(v)) => match v.violation_type {
                ViolationType::FetchTooLarge { actual, limit } => {
                    actual.max(limit.saturating_add(1))
                }
                _ => 0,
            },
            Err(_) => 0,
        };
        if let (Some(limit), Some(reserved)) = (aggregate, reservation) {
            let mut used = self
                .budget
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let total = (*used - reserved).saturating_add(actual);
            *used = total;
            if total > limit {
                return Err(Self::violation(
                    request,
                    &request.url,
                    ViolationType::FetchTooLarge {
                        limit,
                        actual: total,
                    },
                    AGGREGATE_REFUSAL,
                ));
            }
        }
        if let Some(limit) = per_request
            && actual > limit
        {
            return Err(Self::violation(
                request,
                &request.url,
                ViolationType::FetchTooLarge { limit, actual },
                "resource response exceeded its byte limit",
            ));
        }
        result
    }

    fn byte_limit(&self, kind: ResourceKind) -> Option<u64> {
        min_limit(
            self.limits.max_resource_bytes,
            self.policy.and_then(|policy| policy.max_fetch_bytes(kind)),
        )
    }
}

impl NetworkProvider for ResourceNetworkProvider<'_> {
    fn fetch_one_hop(&self, mut request: Request) -> Result<FetchOutcome, NetworkError> {
        self.check_url_policy(&request, &request.url)?;
        let fetched = self.fetch_bounded(&mut request)?;
        self.check_response_mime(&request, &fetched)?;
        Ok(FetchOutcome::Body(fetched))
    }

    fn max_import_depth(&self) -> Option<u32> {
        min_limit(
            self.policy.map(ResourcePolicy::max_import_depth),
            self.inner.max_import_depth(),
        )
    }
}

/// The outcomes of the fetches that outlive one layout: every `@font-face`
/// source fetched so far, failures included, with the warning its fetch
/// gave, and the CSS images requested so far.
///
/// One layout reads each source several times (once per cascade, and once
/// more for the inline engine's font layer), and a streamed document lays out
/// again at every checkpoint, measured table chunk and table window. Without
/// these outcomes each read would fetch again and spend the aggregate budget
/// again, so the requests sent would grow with the document rather than with
/// its distinct font URLs. Failures are kept too: a source that cannot be
/// fetched is not asked for again by the same document.
///
/// At most [`MAX_FONT_SOURCE_FETCHES`] font source requests are made of the provider,
/// counting those its policy refuses. Every request can
/// take as long as the provider allows, and author CSS can list many
/// `@font-face` rules of many sources each.
#[derive(Default)]
pub(crate) struct SharedFetches {
    retained_font_bytes: Arc<AtomicUsize>,
    outcomes: Mutex<HashMap<Url, Arc<OnceLock<Fetched>>>>,
    /// Font source requests sent, and refused past the limit, so far.
    requests: AtomicUsize,
    /// The CSS image requests of every layout that shares these fetches,
    /// so the request limit and the failed URLs span all of them.
    pub(crate) images: Arc<super::ImageRequests>,
}

type FontSourceOutcome = (Option<Arc<WebFontSource>>, Option<RenderWarning>);

/// What reading a source gave.
#[derive(Clone)]
enum Fetched {
    /// The outcome, kept for later readers.
    Kept(FontSourceOutcome),
    /// The render was aborted before or during the fetch.
    Aborted,
    /// The request limit was reached; `requests` is the number of requests
    /// sent and refused, this one included.
    Limited { requests: usize },
}

/// Requests made for the `@font-face` sources of one document, like the
/// request limits of background images and `@import`.
pub(super) const MAX_FONT_SOURCE_FETCHES: usize = 256;

impl SharedFetches {
    /// What reading `url` gives, fetched by `fetch` unless another reader
    /// has. Readers of the same URL wait for one fetch; readers of other URLs
    /// do not wait for it. Only a [`Fetched::Kept`] outcome is kept, so a
    /// source that was not fetched is read afresh by a later reader.
    fn outcome(&self, url: &Url, fetch: impl FnOnce() -> Fetched) -> Fetched {
        let cell = Arc::clone(
            self.outcomes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(url.clone())
                .or_default(),
        );
        let fetched = cell.get_or_init(fetch).clone();
        if !matches!(fetched, Fetched::Kept(_)) {
            let mut outcomes = self
                .outcomes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if outcomes
                .get(url)
                .is_some_and(|kept| Arc::ptr_eq(kept, &cell))
            {
                outcomes.remove(url);
            }
        }
        fetched
    }

    /// Takes one request from the limit, or `Err` with the number of
    /// requests sent and refused when the limit is spent.
    fn take_request(&self) -> Result<(), usize> {
        let sent = self.requests.fetch_add(1, Ordering::Relaxed);
        if sent < MAX_FONT_SOURCE_FETCHES {
            Ok(())
        } else {
            Err(sent.saturating_add(1))
        }
    }
}

/// The outcomes a loader reads and keeps: its own, or ones that outlive it.
enum Sources<'a> {
    Own(SharedFetches),
    Shared(&'a SharedFetches),
}

impl Sources<'_> {
    fn get(&self) -> &SharedFetches {
        match self {
            Self::Own(sources) => sources,
            Self::Shared(sources) => sources,
        }
    }
}

/// Adapter that routes font-face URLs through the same policy-checked provider
/// and aggregate byte budget used by stylesheet parsing.
pub(crate) struct NetworkFontFaceLoader<'a> {
    network: Option<&'a dyn NetworkProvider>,
    base_url: Option<&'a Url>,
    warnings: SharedRenderWarnings,
    sources: Sources<'a>,
    /// The render's abort signal: once it is raised no source is fetched, and
    /// a fetch in progress can stop.
    signal: Option<&'a AbortSignal>,
    /// The sources whose warning this loader already reported, so a layout
    /// warns once for each, however many times it reads it.
    reported: Mutex<HashSet<String>>,
    /// Whether this loader already reported the request limit.
    reported_limit: AtomicBool,
    /// Decoded files kept across documents.
    decoded_fonts: Option<Arc<DecodedFontCache>>,
}

impl<'a> NetworkFontFaceLoader<'a> {
    pub(crate) fn new(
        network: Option<&'a dyn NetworkProvider>,
        base_url: Option<&'a Url>,
        warnings: SharedRenderWarnings,
    ) -> Self {
        Self {
            network,
            base_url,
            warnings,
            sources: Sources::Own(SharedFetches::default()),
            signal: None,
            reported: Mutex::new(HashSet::new()),
            reported_limit: AtomicBool::new(false),
            decoded_fonts: None,
        }
    }

    /// Looks decoded files up in `cache`, which outlives the document.
    pub(crate) fn decoded_fonts(mut self, cache: Arc<DecodedFontCache>) -> Self {
        self.decoded_fonts = Some(cache);
        self
    }

    /// Stops fetching sources once `signal` is raised.
    pub(crate) fn abort_signal(mut self, signal: Option<&'a AbortSignal>) -> Self {
        self.signal = signal;
        self
    }

    /// Reads and keeps outcomes in `sources`, which other loaders share.
    /// Each loader still reports the warning of a failed source once.
    pub(crate) fn sharing(mut self, sources: &'a SharedFetches) -> Self {
        self.sources = Sources::Shared(sources);
        self
    }

    /// Reports `warning` unless this loader already reported one for `key`.
    fn report_once(&self, key: &str, warning: RenderWarning) {
        let first = self
            .reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.to_owned());
        if first {
            push_resource_warning(&self.warnings, warning);
        }
    }
}

impl FontFaceLoader for NetworkFontFaceLoader<'_> {
    fn load(&self, source: &str) -> Option<Vec<u8>> {
        self.load_shared(source).map(|b| b.bytes().to_vec())
    }
    fn load_shared(&self, source: &str) -> Option<Arc<WebFontSource>> {
        let Some(url) = resolve_url(source, self.base_url) else {
            self.report_once(
                source,
                RenderWarning::new(
                    WarningKind::ResourceFallback {
                        kind: ResourceKind::Font,
                        url: None,
                    },
                    "font-face source could not be resolved against the document base".into(),
                ),
            );
            return None;
        };
        // An aborted render needs no font, and the outcome of a source it
        // did not fetch must not be kept for later readers.
        if self.signal.is_some_and(AbortSignal::is_aborted) {
            return None;
        }
        let (outcome, warning) = match self
            .sources
            .get()
            .outcome(&url, || self.fetch_uncached(&url))
        {
            Fetched::Kept(kept) => kept,
            Fetched::Aborted => return None,
            Fetched::Limited { requests } => {
                // One warning for the limit, not one for each source past it.
                if !self.reported_limit.swap(true, Ordering::Relaxed) {
                    push_resource_warning(
                        &self.warnings,
                        RenderWarning::new(
                            WarningKind::ResourceLimitExceeded {
                                kind: ResourceKind::Font,
                                limit: MAX_FONT_SOURCE_FETCHES as u64,
                                actual: requests as u64,
                            },
                            "font-face source request limit was reached".into(),
                        ),
                    );
                }
                return None;
            }
        };
        if let Some(warning) = warning {
            self.report_once(url.as_str(), warning);
        }
        outcome
    }
}

impl NetworkFontFaceLoader<'_> {
    fn fetch_uncached(&self, url: &Url) -> Fetched {
        let Some(network) = self.network else {
            let warning = RenderWarning::new(
                WarningKind::ResourceFallback {
                    kind: ResourceKind::Font,
                    url: Some(redacted_url(url)),
                },
                "font-face source skipped because no network provider is configured".into(),
            );
            return Fetched::Kept((None, Some(warning)));
        };
        if let Err(requests) = self.sources.get().take_request() {
            return Fetched::Limited { requests };
        }

        let result = network.fetch(get_request(url.clone(), ResourceKind::Font, self.signal));
        if matches!(result, Err(NetworkError::Aborted))
            || self.signal.is_some_and(AbortSignal::is_aborted)
        {
            return Fetched::Aborted;
        }
        Fetched::Kept(match result {
            Ok(fetched) => {
                let source = WebFontSource::new(
                    fetched.bytes.to_vec(),
                    self.sources.get().retained_font_bytes.clone(),
                );
                let source = match &self.decoded_fonts {
                    Some(cache) => source.with_decoded_fonts(Arc::clone(cache)),
                    None => source,
                };
                (Some(Arc::new(source)), None)
            }
            Err(NetworkError::PolicyViolation(violation)) => {
                let warning = RenderWarning::new(
                    policy_violation_warning_kind(&violation, ResourceKind::Font),
                    "font-face source was denied by the resource policy".into(),
                );
                (None, Some(warning))
            }
            Err(_) => {
                let warning = RenderWarning::new(
                    WarningKind::NetworkFallback {
                        url: redacted_url(url),
                    },
                    "font-face fetch failed; the family will use fallback fonts".into(),
                );
                (None, Some(warning))
            }
        })
    }
}
