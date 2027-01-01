use super::super::*;
use crate::parse_html_with_resources;
use raikiri_traits::LayoutError;

fn parse(html: &str) -> HtmlDocument {
    parse_html_with_resources(html.as_bytes(), &RenderResources::new()).expect("parse")
}

fn run(doc: &HtmlDocument) -> PipelineOutput {
    match run_pipeline(
        doc,
        PageDefaults::default(),
        &LayoutConfig::default(),
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .expect("pipeline")
    {
        PipelineRun::Completed(out) => *out,
        PipelineRun::Aborted | PipelineRun::NotResumed => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_collects_one_page_style_per_page() {
    let doc = parse(
        "<style>@page { size: 200px 100px; margin: 10px }\
             @page :first { margin: 30px } div { height: 150px }</style>\
             <div></div><div></div>",
    );
    let out = run(&doc);
    assert!(out.slices.len() >= 2, "fixture must paginate");
    assert_eq!(out.page_styles.len(), out.slices.len());
}

#[test]
fn pipeline_propagates_a_resolver_error_during_initial_pagination() {
    struct FailingResolver;

    impl raikiri_traits::ReplacedResolver for FailingResolver {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            Err(raikiri_traits::ResolverError::Decode(
                "injected resolver failure".to_owned(),
            ))
        }
    }

    let resolver = FailingResolver;
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let doc = parse("<img src='https://example.invalid/image.png'>");

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &LayoutConfig::default(),
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(
        result,
        Err(RenderError::Resolver(raikiri_traits::ResolverError::Decode(message)))
            if message == "injected resolver failure"
    ));
}

#[test]
fn pipeline_page_styles_follow_the_page_context() {
    let doc = parse(
        "<style>@page { size: 200px 100px; margin: 10px }\
             @page :first { margin: 30px } div { height: 150px }</style>\
             <div></div><div></div>",
    );
    let out = run(&doc);
    let first = out.page_styles[0].declarations();
    let second = out.page_styles[1].declarations();
    assert_ne!(
        format!("{first:?}"),
        format!("{second:?}"),
        ":first must change the first page's page cascade"
    );
}

#[test]
fn pipeline_rejects_excess_pages_at_the_first_excess_page() {
    let mut html = String::from("<div style='height:10px'>first</div>");
    for _ in 0..8 {
        html.push_str("<div style='height:10px;break-before:page'>forced</div>");
    }
    let doc = parse(&html);
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        }) => {}
        Err(error) => panic!("expected rejection at page 3, got {error}"),
        Ok(PipelineRun::Completed(output)) => {
            panic!(
                "expected rejection, but generated {} pages",
                output.slices.len()
            )
        }
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_rejects_excess_pages_from_break_after() {
    let doc = parse(
        "<div style='height:10px;break-after:page'>first</div>\
         <div style='height:10px;break-after:page'>second</div>\
         <div style='height:10px'>third</div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        }) => {}
        Err(error) => panic!("expected the page limit error, got {error}"),
        Ok(PipelineRun::Completed(output)) => {
            panic!(
                "expected rejection, but generated {} pages",
                output.slices.len()
            )
        }
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_reports_a_passed_cascade_limit() {
    let doc = parse("<div>styled by the user agent</div>");
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_cascade_declarations(Some(0))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(
        result,
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::CascadeDeclarations,
            limit: 0,
            actual: 1..,
        })
    ));
}

#[test]
fn pipeline_reports_a_passed_rule_tree_limit() {
    let doc = parse("<style>div { color: red }</style><div>styled</div>");
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_style_declarations(Some(0))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(
        result,
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::StyleDeclarations,
            limit: 0,
            actual: 1..,
        })
    ));
}

#[test]
fn pipeline_rejects_a_zero_page_limit_before_layout() {
    let doc = parse("<div>one page is still an excess</div>");
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(0))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(
        result,
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 0,
            actual: 1,
        })
    ));
}

#[test]
fn pipeline_returns_aborted_when_resolver_cancels_before_initial_pagination() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AbortOnResolve {
        controller: raikiri_traits::AbortController,
        calls: AtomicUsize,
        abort_on_call: usize,
    }

    impl raikiri_traits::ReplacedResolver for AbortOnResolve {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.abort_on_call {
                self.controller.abort();
            }
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(1.0, 1.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let resolver = AbortOnResolve {
        controller: raikiri_traits::AbortController::new(),
        calls: AtomicUsize::new(0),
        abort_on_call: 1,
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let doc = parse("<img src='https://example.invalid/image.png'>");
    let config = LayoutConfig::builder()
        .signal(Some(resolver.controller.signal.clone()))
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(result, Ok(PipelineRun::Aborted)));
    assert!(resolver.calls.load(Ordering::SeqCst) >= 1);
}

#[test]
fn pipeline_returns_aborted_when_resolver_cancels_during_scheduled_pagination() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AbortOnResolve {
        controller: raikiri_traits::AbortController,
        calls: AtomicUsize,
        abort_on_call: usize,
    }

    impl raikiri_traits::ReplacedResolver for AbortOnResolve {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.abort_on_call {
                self.controller.abort();
            }
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(1.0, 1.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let resolver = AbortOnResolve {
        controller: raikiri_traits::AbortController::new(),
        calls: AtomicUsize::new(0),
        abort_on_call: 3,
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 50px;margin:0}</style>\
         <div style='height:45px'></div><div style='height:45px'></div>\
         <img src='https://example.invalid/image.png' style='display:block;height:30px'>\
         <div style='height:30px'></div><div style='height:30px'></div>",
    );
    let config = LayoutConfig::builder()
        .signal(Some(resolver.controller.signal.clone()))
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(result, Ok(PipelineRun::Aborted)));
    assert!(
        resolver.calls.load(Ordering::SeqCst) >= 3,
        "scheduled pagination must invoke the resolver after the probe and initial pass"
    );
}

#[test]
fn pipeline_returns_aborted_when_resolver_cancels_during_strict_page_confirmation() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AbortOnResolve {
        controller: raikiri_traits::AbortController,
        calls: AtomicUsize,
        abort_on_call: usize,
    }

    impl raikiri_traits::ReplacedResolver for AbortOnResolve {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.abort_on_call {
                self.controller.abort();
            }
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(1.0, 1.0),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let resolver = AbortOnResolve {
        controller: raikiri_traits::AbortController::new(),
        calls: AtomicUsize::new(0),
        abort_on_call: 3,
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 50px;margin:0}</style>\
         <div style='height:45px'></div><div style='height:45px'></div>\
         <img src='https://example.invalid/image.png' style='display:block;height:30px'>\
         <div style='height:30px'></div><div style='height:30px'></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .signal(Some(resolver.controller.signal.clone()))
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(
        matches!(result, Ok(PipelineRun::Aborted)),
        "strict page confirmation must abort; calls: {}",
        resolver.calls.load(Ordering::SeqCst)
    );
    assert!(
        resolver.calls.load(Ordering::SeqCst) >= 3,
        "strict page confirmation must reach the aborting resolver"
    );
}

#[test]
fn pipeline_rechecks_the_page_limit_when_strict_confirmation_changes_page_names() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ChangingResolver {
        calls: AtomicUsize,
    }

    impl raikiri_traits::ReplacedResolver for ChangingResolver {
        fn resolve(
            &self,
            _request: raikiri_traits::ResolverRequest<'_>,
        ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let height = if call < 2 { 350.0 } else { 10.0 };
            Ok(raikiri_traits::ResolvedIntrinsic::new(
                raikiri_traits::IntrinsicBox::new(10.0, height),
                raikiri_traits::ResolveDisposition::Ok,
            ))
        }
    }

    let resolver = ChangingResolver {
        calls: AtomicUsize::new(0),
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 200px;margin:0} @page narrow{size:200px 50px;margin:0}</style>\
         <div style='height:40px'></div><img src='https://example.invalid/image.png' style='display:block'>\
         <div style='page:narrow;height:100px'></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        }) => {}
        Err(error) => panic!("expected the recomputed page limit, got {error}"),
        Ok(PipelineRun::Completed(output)) => panic!(
            "expected the recomputed narrow-page schedule to exceed the limit, got {} pages; resolver calls: {}",
            output.slices.len(),
            resolver.calls.load(Ordering::SeqCst)
        ),
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_rejects_page_limit_during_scheduled_pagination() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 50px;margin:0}</style>\
         <div style='height:45px'></div><div style='height:45px'></div>\
         <div style='height:30px'></div><div style='height:30px'></div><div style='height:30px'></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    assert!(matches!(
        result,
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        })
    ));
}

#[test]
fn pipeline_applies_page_limit_after_geometry_stabilizes() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 200px;margin:0}</style>\
         <div style='height:90px'></div><div style='height:90px'></div><div style='height:70px'></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Ok(PipelineRun::Completed(output)) => assert_eq!(output.slices.len(), 2),
        Err(error) => panic!("expected the stabilized two-page layout, got {error}"),
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

/// The error of laying `html` out under a limit of `pages` pages.
fn pipeline_error_under_page_limit(html: &str, pages: u32) -> RenderError {
    pipeline_error_under_limits(html, pages, None)
}

/// The error of laying `html` out under a limit of `pages` pages and, when
/// given, of `fragments` layout fragments.
fn pipeline_error_under_limits(html: &str, pages: u32, fragments: Option<usize>) -> RenderError {
    let mut doc = parse(html);
    if let Some(fragments) = fragments {
        doc.uncascaded.dom.lower_layout_fragment_limit(fragments);
    }
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(pages))
                .build(),
        )
        .build();
    match run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    ) {
        Err(error) => error,
        Ok(PipelineRun::Completed(output)) => {
            panic!(
                "expected rejection, but generated {} pages",
                output.slices.len()
            )
        }
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_rejects_excess_pages_of_columns_that_fill_in_turn() {
    // Two 100px columns on each 100px page hold 200px of the 900px box, which
    // needs five pages; the columns are filled only as far as the limit lets.
    let error = pipeline_error_under_page_limit(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;column-fill:auto'><div style='height:900px'></div></div>",
        2,
    );
    assert!(matches!(
        error,
        RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        }
    ));
}

#[test]
fn pipeline_stops_filling_columns_at_the_page_limit_before_the_fragment_limit() {
    // The box needs about ninety pieces, more than the fragment limit allows,
    // but only the two pages the limit allows are planned, so the pages are
    // what exceeds the limit.
    let error = pipeline_error_under_limits(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;column-fill:auto'><div style='height:9000px'></div></div>",
        2,
        Some(32),
    );
    assert!(matches!(
        error,
        RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            ..
        }
    ));
}

#[test]
fn pipeline_rejects_columns_that_fill_in_turn_from_a_page_past_the_limit() {
    // The container starts on the second page, which the limit does not allow.
    let error = pipeline_error_under_page_limit(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='height:150px'></div>\
         <div style='columns:2;column-fill:auto'><div style='height:300px'></div></div>",
        1,
    );
    assert!(matches!(
        error,
        RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 1,
            ..
        }
    ));
}

#[test]
fn pipeline_rejects_columns_that_fill_in_turn_past_the_fragment_limit() {
    // The source layout holds the box in one column; filling the columns of
    // each page cuts it into far more pieces than the limit allows.
    let mut doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;column-fill:auto'><div style='height:9000px'></div></div>",
    );
    let render = |doc: &HtmlDocument| {
        run_pipeline(
            doc,
            PageDefaults::default(),
            &LayoutConfig::default(),
            PipelineInputs {
                resources: None,
                consumer_properties: &[],
                property_observer: None,
                preload_background_images: true,
                resume: None,
                shared_fetches: None,
            },
        )
    };
    assert!(matches!(render(&doc), Ok(PipelineRun::Completed(_))));
    doc.uncascaded.dom.lower_layout_fragment_limit(32);
    assert!(matches!(
        render(&doc),
        Err(RenderError::Layout(LayoutError::FragmentLimitExceeded {
            limit: 32
        }))
    ));
}

#[test]
fn pipeline_discovers_nested_named_page_before_enforcing_page_limit() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page tall{size:200px 200px;margin:0}</style>\
         <div><div style='height:90px'></div><div style='page:tall;height:150px'></div></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Ok(PipelineRun::Completed(output)) => {
            assert_eq!(output.slices.len(), 2);
            assert_eq!(output.slices[1].page_name.as_deref(), Some("tall"));
        }
        Err(error) => panic!("expected the nested tall page to fit, got {error}"),
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_discovers_named_page_of_oversized_text_before_enforcing_page_limit() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page tall{size:200px 200px;margin:0}</style>\
         <div style='height:50px'></div>\
         <div style='page:tall;height:150px;line-height:150px'>text</div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Ok(PipelineRun::Completed(output)) => {
            assert_eq!(output.slices.len(), 2);
            assert_eq!(output.slices[1].page_name.as_deref(), Some("tall"));
        }
        Err(error) => panic!("expected the text on the named tall page to fit, got {error}"),
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn pipeline_counts_distant_absolute_boxes_as_pages() {
    // An absolutely positioned box still needs a page to paint on, as in
    // browsers, so a distant one extends the page count and meets the page
    // limit like in-flow content does.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page :left{size:200px 200px;margin:0}</style>\
         <div style='height:90px'></div><div style='height:90px'></div><div style='height:70px'></div>\
         <div style='position:absolute;top:10000px;width:50%;height:10px'></div>",
    );
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();

    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );

    match result {
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            ..
        }) => {}
        Err(error) => panic!("expected a page limit rejection, got {error}"),
        Ok(PipelineRun::Completed(output)) => {
            panic!(
                "expected rejection, but generated {} pages",
                output.slices.len()
            )
        }
        Ok(PipelineRun::Aborted) | Ok(PipelineRun::NotResumed) => panic!("unexpected abort"),
    }
}

#[test]
fn alternating_page_heights_do_not_depend_on_the_initial_page_count() {
    let html = "<!doctype html><style> @page { size:240px 160px; margin:0 } \
        @page :left { size:240px 140px } body { margin:0; font:12px/18px serif } \
        article { height:150px } article + article { break-before:page } </style>\
        <article>A</article><article>B</article><article>C</article>\
        <article>D</article><article>E</article>";
    let out = run(&parse(html));
    // The first article fits on a right page. Each remaining article
    // starts on the left, with its last ten pixels on the following right.
    assert_eq!(
        out.slices
            .iter()
            .map(|s| s.content_origin_y)
            .collect::<Vec<_>>(),
        [
            0.0, 160.0, 300.0, 460.0, 600.0, 760.0, 900.0, 1060.0, 1200.0
        ]
    );
    for (index, expected) in ["A", "B", "", "C", "", "D", "", "E", ""].iter().enumerate() {
        let page = index as u32;
        let (document, cascade) = out.layout_for_page(page);
        let text: String = document
            .page_text_runs(cascade, page)
            .into_iter()
            .map(|run| run.text.to_owned())
            .collect();
        assert_eq!(&text, expected);
    }
    assert!(matches!(
        pipeline_error_under_page_limit(html, 8),
        RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 8,
            actual: 9,
        }
    ));
}

#[test]
fn converged_schedule_keeps_page_content_origins() {
    let doc = parse(
        "<style>@page{size:100px 100px;margin:0} @page :left{size:100px 240px;margin:0} @page wide{size:100px 180px;margin:0}</style><div style='height:200px'>first</div><div style='page:wide;break-before:page;height:10px'>wide</div><div style='height:300px'>tail</div>",
    );
    let out = run(&doc);
    // The first box runs onto the 240px left page, so the forced break opens
    // the third page (`wide`, 180px). The unnamed tail changes the page type
    // again and starts the fourth page; its overflow needs a fifth.
    assert_eq!(
        out.slices
            .iter()
            .map(|p| p.content_origin_y)
            .collect::<Vec<_>>(),
        vec![0.0, 100.0, 340.0, 520.0, 760.0]
    );
}

#[test]
fn pipeline_resolves_root_inherited_left_right_and_named_page_geometry_per_page() {
    let doc = parse(
        "<style>html { font-size: 20px } body { margin: 0 }\
             @page { size: 400px 300px; margin: 2em }\
             @page :left { margin-left: 10px }\
             @page :right { margin-right: 1.5em }\
             @page wide { size: 600px 300px; padding: 0.5em }\
             div { height: 10px; break-after: page }</style>\
             <div>one</div><div>two</div><div>three</div>\
             <div style='page: wide'>four</div><div>five</div>",
    );
    let out = run(&doc);
    let names: Vec<_> = out
        .slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(names, [None, None, None, Some("wide"), None]);
    let summary: Vec<_> = out
        .geometries
        .iter()
        .map(|geometry| {
            (
                geometry.page_box.width,
                geometry.page_box.height,
                geometry.margins.top,
                geometry.margins.right,
                geometry.margins.bottom,
                geometry.margins.left,
                geometry.content_insets.top,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            // Right pages inherit `font-size: 20px` from the root element.
            (400.0, 300.0, 40.0, 30.0, 40.0, 40.0, 0.0),
            (400.0, 300.0, 40.0, 40.0, 40.0, 10.0, 0.0),
            (400.0, 300.0, 40.0, 30.0, 40.0, 40.0, 0.0),
            (600.0, 300.0, 40.0, 40.0, 40.0, 10.0, 10.0),
            (400.0, 300.0, 40.0, 30.0, 40.0, 40.0, 0.0),
        ]
    );
    assert_eq!(out.page_styles.len(), out.slices.len());
}

#[test]
fn pipeline_resolves_a_named_first_page_from_the_first_page_cascade() {
    let doc = parse(
        "<style>html { font-size: 20px } body { margin: 0 }\
             @page { size: 400px 300px; margin: 10px }\
             @page :first { margin-top: 2em }\
             @page cover { size: 500px 250px; margin-left: 1em }\
             @page cover:first { margin-bottom: 30px }\
             div { height: 10px; break-after: page }</style>\
             <div style='page: cover'>one</div><div>two</div>",
    );
    let out = run(&doc);
    let names: Vec<_> = out
        .slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(names, [Some("cover"), None]);
    let summary: Vec<_> = out
        .geometries
        .iter()
        .map(|geometry| {
            (
                geometry.page_box.width,
                geometry.page_box.height,
                geometry.margins.top,
                geometry.margins.right,
                geometry.margins.bottom,
                geometry.margins.left,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            // `cover:first` over `cover` over `:first` over `@page`; `2em`
            // and `1em` resolve against the root element's 20px.
            (500.0, 250.0, 40.0, 10.0, 30.0, 20.0),
            (400.0, 300.0, 10.0, 10.0, 10.0, 10.0),
        ]
    );

    // The page context derived for the named first page matches a full
    // cascade of the same query.
    let tree = crate::cascade::build_rule_tree_with_consumer_properties(&doc.uncascaded, &[]);
    let mut query = PageContextQuery::default();
    query.is_first = true;
    query.is_right = true;
    query.page_name = Some(Atom::from("cover"));
    let full = raikiri_style::cascade_with_media_context_for_page(
        &doc.uncascaded.dom,
        &tree,
        &LayoutConfig::default().media_context,
        &query,
    )
    .expect("cascade");
    assert_eq!(*out.page_styles[0], full.page);
    // The reference cascade measures `line-height: normal` in the installed
    // fonts, not the pipeline's; everything else must match.
    let without_normal = |computed: &raikiri_style::ComputedStyles| {
        let mut computed = computed.clone();
        for values in &mut computed {
            values.normal_line_height = None;
        }
        computed
    };
    assert_eq!(
        without_normal(&out.cascade.computed),
        without_normal(&full.computed)
    );
}

#[test]
fn pipeline_preloads_element_backgrounds_once_then_page_images_in_page_order() {
    #[derive(Default)]
    struct RecordingSvgProvider {
        requests: Mutex<Vec<String>>,
    }

    impl raikiri_traits::NetworkProvider for RecordingSvgProvider {
        fn fetch_one_hop(
            &self,
            request: raikiri_traits::Request,
        ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
            self.requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.url.path().to_owned());
            Ok(raikiri_traits::FetchOutcome::Body(
                raikiri_traits::FetchedResource::new(
                    br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#
                        .as_slice()
                        .into(),
                    request.url,
                )
                .content_type(Some("image/svg+xml".into())),
            ))
        }
    }

    let provider = RecordingSvgProvider::default();
    let resources = RenderResources::new().network_provider(&provider);
    let doc = parse(
        "<style>body { margin: 0 }\
             @page { size: 200px 100px; margin: 10px;\
                     background-image: url('https://images.test/page.svg');\
                     border-image-source: url('https://images.test/border.svg');\
                     @top-left { color: red } }\
             @page :right { @top-left { background-image: url('https://images.test/top.svg') } }\
             @page :left { background-image: url('https://images.test/left.svg') }\
             div { height: 10px; break-after: page;\
                   background-image: url('https://images.test/element.svg') }</style>\
             <div>one</div><div>two</div><div>three</div>",
    );
    let out = match run_pipeline(
        &doc,
        PageDefaults::default(),
        &LayoutConfig::default(),
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .expect("pipeline")
    {
        PipelineRun::Completed(out) => *out,
        PipelineRun::Aborted | PipelineRun::NotResumed => panic!("unexpected abort"),
    };
    assert_eq!(out.slices.len(), 3);
    let requests = provider
        .requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(
        requests,
        [
            "/element.svg",
            "/page.svg",
            "/border.svg",
            "/top.svg",
            "/left.svg"
        ]
    );
}

#[test]
fn pipeline_selects_font_faces_using_layout_media_dimensions() {
    #[derive(Default)]
    struct RecordingFontProvider(Mutex<Vec<String>>);
    impl raikiri_traits::NetworkProvider for RecordingFontProvider {
        fn fetch_one_hop(
            &self,
            request: raikiri_traits::Request,
        ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
            self.0.lock().unwrap().push(request.url.path().to_owned());
            Ok(raikiri_traits::FetchOutcome::Body(
                raikiri_traits::FetchedResource::new(super::AHEM.into(), request.url)
                    .content_type(Some("font/ttf".into())),
            ))
        }
    }
    let doc = parse(
        "<style>@media print and (width:640px) and (height:480px){@font-face{font-family:MediaFont;src:url('https://fonts.test/matching.ttf')}}@media print and (width:480px){@font-face{font-family:OtherFont;src:url('https://fonts.test/other.ttf')}}body{font-family:MediaFont}</style><body>XX</body>",
    );
    let provider = RecordingFontProvider::default();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .fonts(super::ahem_fonts());
    let config = LayoutConfig::builder()
        .media_context(MediaContext::with_viewport(
            crate::MediaType::Print,
            640,
            480,
        ))
        .build();
    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap();
    assert!(matches!(result, PipelineRun::Completed(_)));
    assert_eq!(*provider.0.lock().unwrap(), ["/matching.ttf"]);
}

#[test]
fn pipeline_keeps_the_media_page_box_independent_of_authored_page_geometry() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:10px}body{color:red}@media print and (width:640px) and (height:480px){body{color:blue}}</style><body id='body'>text</body>",
    );
    let config = LayoutConfig::builder()
        .media_context(MediaContext::with_viewport(
            crate::MediaType::Print,
            640,
            480,
        ))
        .build();
    let out = match run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap()
    {
        PipelineRun::Completed(out) => out,
        PipelineRun::Aborted | PipelineRun::NotResumed => panic!("unexpected abort"),
    };
    assert_eq!(out.geometries[0].page_box.width, 200.0);
    assert_eq!(out.geometries[0].page_box.height, 100.0);
    let body = (0..out.document.node_count())
        .find(|&id| {
            out.document
                .get_node(id)
                .is_some_and(|node| node.tag_name() == Some("body"))
        })
        .unwrap();
    assert_eq!(
        out.cascade.computed[body].color,
        raikiri_style::CssColor {
            r: 0,
            g: 0,
            b: 255,
            a: 255
        }
    );
}

#[test]
fn pipeline_honors_cancellation_before_final_page_projection() {
    struct AbortOnPageBackground(raikiri_traits::AbortController);
    impl raikiri_traits::NetworkProvider for AbortOnPageBackground {
        fn fetch_one_hop(
            &self,
            request: raikiri_traits::Request,
        ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
            assert_eq!(request.url.path(), "/page.png");
            self.0.abort();
            Err(raikiri_traits::NetworkError::Aborted)
        }
    }
    let provider = AbortOnPageBackground(raikiri_traits::AbortController::new());
    let resources = RenderResources::new().network_provider(&provider);
    let doc = parse(
        "<style>@page{size:100px 100px;background-image:url(https://images.test/page.png)}</style><p>text</p>",
    );
    let config = LayoutConfig::builder()
        .signal(Some(provider.0.signal.clone()))
        .build();
    let result = run_pipeline(
        &doc,
        PageDefaults::default(),
        &config,
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: true,
            resume: None,
            shared_fetches: None,
        },
    );
    assert!(provider.0.signal.is_aborted());
    assert!(matches!(result, Ok(PipelineRun::Aborted)));
}

#[test]
fn pipeline_reports_a_column_projection_work_limit() {
    // With 8 one-line columns, a cap of 32 admits the layout fragments but
    // not the column projection work, so the error comes from projection.
    // Reaching the built-in cap instead needs thousands of columns, whose
    // layout dominates the test's run time.
    let count = 8;
    let limit = 32;
    let html = format!(
        "<style>body{{margin:0}}.mc{{width:160px;column-count:{count};column-gap:0;orphans:1;widows:1}}p{{margin:0;font:10px/10px Ahem}}</style><div class=mc><p>{}</p></div>",
        vec!["A"; count].join("<br>")
    );
    let fonts = crate::FontCollectionBuilder::new()
        .font_bytes("Ahem", super::AHEM.to_vec())
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let render = |doc: &HtmlDocument| {
        run_pipeline(
            doc,
            PageDefaults::default(),
            &LayoutConfig::default(),
            PipelineInputs {
                resources: Some(&resources),
                consumer_properties: &[],
                property_observer: None,
                preload_background_images: false,
                resume: None,
                shared_fetches: None,
            },
        )
    };
    let mut doc = parse(&html);
    assert!(matches!(render(&doc), Ok(PipelineRun::Completed(_))));
    doc.uncascaded.dom.lower_layout_fragment_limit(limit);
    assert!(matches!(
        render(&doc),
        Err(RenderError::Layout(LayoutError::FragmentLimitExceeded { limit: actual }))
            if actual == limit
    ));
}

#[test]
fn many_columns_with_generated_decoration_prepare_one_source_piece() {
    let count = 1000;
    let html = format!(
        "<style>body{{margin:0}}.mc{{width:20000px;column-count:{count};column-gap:0;orphans:1;widows:1}}p{{margin:0;font:10px/10px Ahem}}p::before{{content:'X';background:red}}</style><div class=mc><p>{}</p></div>",
        vec!["A"; count].join("<br>")
    );
    let doc = parse(&html);
    let fonts = crate::FontCollectionBuilder::new()
        .font_bytes("Ahem", super::AHEM.to_vec())
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let out = match run_pipeline(
        &doc,
        PageDefaults::default(),
        &LayoutConfig::default(),
        PipelineInputs {
            resources: Some(&resources),
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: false,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap()
    {
        PipelineRun::Completed(out) => out,
        PipelineRun::Aborted | PipelineRun::NotResumed => panic!("completed layout"),
    };
    assert_eq!(
        out.document
            .page_paint_order(&out.cascade, 0, None)
            .iter()
            .filter(|event| matches!(event, raikiri_dom::PaintEvent::GeneratedBox(_)))
            .count(),
        1
    );
}

#[test]
fn pipeline_counts_absolute_boxes_inside_inline_elements_as_pages() {
    // The box inside the span is located from the paragraph's root, so it
    // still extends the document onto a third page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='position:relative'><span>text\
         <span style='position:absolute;top:250px;width:10px;height:10px'></span></span></div>",
    );
    assert_eq!(run(&doc).slices.len(), 3);
}

#[test]
fn pipeline_counts_absolute_boxes_inside_multicol_as_pages() {
    // The container is the box's containing block, so the box paints at its
    // laid-out position, below the short columns, on the third page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='position:relative;columns:2;height:50px'>text\
         <div style='position:absolute;top:250px;width:10px;height:10px'></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 3);
}

#[test]
fn pipeline_keeps_absolute_boxes_placed_inside_columns_in_their_columns() {
    // The relatively positioned block inside the columns is the box's
    // containing block, so the box is fragmented with the columns and does
    // not add pages.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;height:50px'><div style='position:relative'>text\
         <div style='position:absolute;top:250px;width:10px;height:10px'></div></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_keeps_children_of_positioned_display_contents_in_columns() {
    // `display: contents` generates no positioned box, so the block stays in
    // the 50px-tall columns and is not measured at its unfragmented height.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;column-gap:0;height:50px'>\
         <div style='display:contents;position:absolute'><div style='height:300px'></div></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_does_not_count_unfragmented_column_content_as_pages() {
    // The 300px block is balanced into two 150px columns: two pages, not
    // the three its unfragmented height would reach.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;column-gap:0'><div style='height:300px'></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_counts_whole_boxes_overflowing_their_column_as_pages() {
    // The rounded box avoids breaks and cannot be sliced, so it overflows
    // the 50px column whole, down to the third page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;height:50px'>\
         <div style='break-inside:avoid;border:1px solid;border-radius:1px;height:250px'></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 3);
}

#[test]
fn pipeline_moves_overflowing_column_boxes_by_their_relative_offset_when_counting_pages() {
    // Painting moves the whole overflowing box up by its relative offset,
    // so it ends within the first page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='columns:2;height:50px'>\
         <div style='break-inside:avoid;border:1px solid;border-radius:1px;height:250px;\
         position:relative;top:-200px'></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_counts_the_pages_relative_column_boxes_paint_on() {
    // The columns place these boxes without their relative offset, which the
    // painter adds to every piece, so they reach the pages they paint on.
    for (content, pages) in [
        (
            "<div style='columns:2;height:50px'>\
             <div style='height:20px;position:relative;top:150px'></div></div>",
            2,
        ),
        (
            "<div style='columns:2;height:50px'>\
             <div style='height:20px;position:relative;bottom:-150px'></div></div>",
            2,
        ),
        // A percentage resolves against the 50px container.
        (
            "<div style='columns:2;height:50px'>\
             <div style='height:20px;position:relative;top:50%'></div></div>",
            1,
        ),
        (
            "<div style='columns:2;height:50px'>\
             <div style='height:20px;position:relative;top:150px'></div></div>\
             <div style='height:10px'></div>",
            2,
        ),
        // A box cut at the column end is moved in both of its pieces.
        (
            "<div style='columns:2;column-fill:auto;height:50px'>\
             <div style='height:90px;position:relative;top:100px'></div></div>",
            2,
        ),
        (
            "<div style='columns:2;column-fill:auto;height:50px'>\
             <div style='height:90px;position:relative;top:170px'></div></div>",
            3,
        ),
        (
            "<div style='columns:2;height:50px;font:10px/10px sans-serif'>\
             <p style='margin:0;position:relative;top:150px'>a b c</p>\
             <p style='margin:0'>d e f</p></div>",
            2,
        ),
        // A box moved up from the second page stays on it.
        (
            "<div style='height:90px'></div>\
             <div style='columns:2;height:50px;font:10px/10px sans-serif'>\
             <p style='margin:0;position:relative;top:-100px'>a b c</p>\
             <p style='margin:0'>d e f</p></div>",
            2,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content}");
    }
}

#[test]
fn pipeline_clamps_body_height_by_max_height_when_counting_pages() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;height:500px;max-height:150px}</style>\
         <div>text</div>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_names_pages_opened_by_absolute_boxes_after_the_flow() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page wide{size:300px 100px;margin:0} body{margin:0}</style>\
         <div style='page:wide;position:relative'>text\
         <div style='position:absolute;top:150px;height:10px'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    assert!(
        out.slices
            .iter()
            .all(|slice| slice.page_name.as_deref() == Some("wide"))
    );
}

#[test]
fn pipeline_counts_the_body_after_the_root_margin() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} html{margin-top:60px} body{margin:0;height:60px}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_counts_the_block_end_padding_of_an_auto_height_body() {
    // The padding that does not fit under the content starts the next page, as
    // Chromium prints it: an empty body takes 150px of the second page, one
    // with a box in it has the padding run over the second page and the third.
    for (content, pages) in [
        ("", 2),
        ("<div style='height:20px'>x</div>", 3),
        ("<div style='height:90px'>x</div>", 3),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;padding-bottom:150px}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content:?}");
    }
}

#[test]
fn pipeline_does_not_count_the_edges_that_a_clip_hides_as_pages() {
    // The padding below the box that a clipped container holds is cut away
    // with the rest of it: only the one page is printed, where the same box
    // without the clip has its padding run over the pages after it.
    for (content, pages) in [
        (
            "<div style='height:50px;overflow:hidden'><div style='padding-bottom:30px'>\
             <div style='height:20px'></div><div style='height:170px'></div></div></div>\
             <div style='height:10px'>x</div>",
            1,
        ),
        (
            "<div style='height:50px;overflow:hidden'><div style='padding-bottom:130px'>\
             <div style='height:20px'></div><div style='height:30px'></div></div></div>\
             <div style='height:10px'>x</div>",
            1,
        ),
        (
            "<div style='padding-bottom:30px'>\
             <div style='height:20px'></div><div style='height:170px'></div></div>\
             <div style='height:10px'>x</div>",
            3,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:100px 100px;margin:0}} body{{margin:0}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content:?}");
    }
}

#[test]
fn pipeline_cuts_the_pages_of_pushed_edges_at_the_clip_around_them() {
    // Edges that fit a clipped container where they are but start the next
    // page are cut away at the container's end, which does not move with them:
    // the 300px box takes three pages, not the fourth that 210px of padding
    // from the top of the second page would run to. The container whose
    // height is that of its content grows with them instead. Edges inside
    // edges share the clip, and the outer ones can be left with nothing of it.
    for (content, pages) in [
        (
            "<div style='height:300px;overflow:hidden'><div style='padding-bottom:210px'>\
             <div style='height:80px'></div></div></div>",
            3,
        ),
        (
            "<div style='overflow:hidden'><div style='padding-bottom:210px'>\
             <div style='height:80px'></div></div></div>",
            4,
        ),
        (
            "<div style='height:300px;overflow:hidden'><div style='overflow:hidden'>\
             <div style='padding-bottom:210px'><div style='height:80px'></div></div></div></div>",
            3,
        ),
        (
            "<div style='height:300px;overflow:hidden'><div style='padding-bottom:130px'>\
             <div style='padding-bottom:90px'><div style='height:80px'></div></div></div></div>",
            3,
        ),
        (
            "<div style='height:200px;overflow:hidden'><div style='padding-bottom:60px'>\
             <div style='padding-bottom:60px'><div style='height:80px'></div></div></div></div>",
            2,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:100px 100px;margin:0}} body{{margin:0}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content:?}");
    }
}

#[test]
fn pipeline_named_page_after_paper_fit_box_ignores_absolute_boxes() {
    // The 90px box overflows the 80px page area into the page padding but
    // fits the paper, so it stays on the first page without opening the
    // second. An absolutely positioned box reaching that page must not make
    // the flow look as if it did.
    let page_count = |absolute: &str| {
        let doc = parse(&format!(
            "<style>@page{{size:100px 100px;margin:0;padding:10px}}\
             @page wide{{size:200px 100px;margin:0;padding:10px}} body{{margin:0}}</style>{absolute}\
             <div style='height:90px'>first</div><div style='page:wide;height:10px'>wide</div>"
        ));
        run(&doc).slices.len()
    };
    let without = page_count("");
    let with = page_count("<div style='position:absolute;top:0;height:150px;width:10px'></div>");
    assert_eq!(with, without);
}

#[test]
fn pipeline_counts_boxes_under_boxless_overflow_hidden_elements() {
    // `display: contents` generates no box and so clips nothing.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='position:relative'>text<div style='display:contents;overflow:hidden'>\
         <div style='position:absolute;top:250px;width:10px;height:10px'></div></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 3);
}

#[test]
fn pipeline_resolves_body_percentage_height_against_a_definite_root() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} html{height:500px} body{margin:0;height:100%}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 5);
}

#[test]
fn pipeline_names_continuation_pages_after_the_innermost_box() {
    // The outer box runs onto every page and names them `a`; the nested `b`
    // box starts the second page and runs onto the third and fourth, which
    // take its page type.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page a{size:200px 100px;margin:0}\
         @page b{size:300px 100px;margin:0} body{margin:0}</style>\
         <div style='page:a;height:1000px'><div style='height:50px'></div><div style='page:b;height:250px'></div></div>",
    );
    let out = run(&doc);
    let names: Vec<_> = out
        .slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(
        names[..5],
        [Some("a"), Some("b"), Some("b"), Some("b"), Some("a")],
        "{names:?}"
    );
}

#[test]
fn pipeline_keeps_a_definite_zero_body_height_before_its_padding() {
    // The 50px border box and the 80px child both fit the first page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;height:0;padding-bottom:50px}</style>\
         <div style='height:80px'>x</div>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_does_not_count_a_body_clipped_by_the_viewport() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} html{overflow:hidden} body{margin:0;height:1000px}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_resolves_body_percentage_height_against_a_calc_root() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} html{height:calc(500px)} body{margin:0;height:100%}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 5);
}

#[test]
fn pipeline_constrains_the_auto_body_height_before_its_padding() {
    // The auto height (80px) beats `min-height`, and the padding then
    // reaches the second page; `max-height` caps it back onto the first.
    for (constraint, pages) in [("min-height:50px", 2), ("max-height:40px", 1)] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;{constraint};padding-bottom:40px}}</style>\
             <div style='height:80px'>x</div>"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{constraint}");
    }
}

#[test]
fn pipeline_resolves_body_percentages_against_the_root_used_height() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} html{height:500px;max-height:150px} body{margin:0;height:100%}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_names_tail_pages_after_the_flow_with_its_last_page_type() {
    // The absolutely positioned box reaches the fourth page before the
    // named box changes the page type on the second.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} @page b{size:300px 100px;margin:0} body{margin:0}</style>\
         <div style='position:absolute;top:0;width:10px;height:350px'></div>\
         <div style='height:50px'></div><div style='page:b;height:10px'></div>",
    );
    let out = run(&doc);
    let names: Vec<_> = out
        .slices
        .iter()
        .map(|slice| slice.page_name.as_deref())
        .collect();
    assert_eq!(names, [None, Some("b"), Some("b"), Some("b")]);
}

#[test]
fn pipeline_measures_the_auto_body_from_its_flow_content() {
    // A `display: contents` wrapper's child counts as the body's own; a
    // relative offset does not move the body's end.
    for (content, pages) in [
        (
            "<div style='display:contents'><div style='height:80px'>x</div></div>",
            2,
        ),
        (
            "<div style='position:relative;top:150px;height:20px'>x</div>",
            2,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;padding-bottom:40px}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content}");
    }
}

#[test]
fn pipeline_resolves_root_percentage_heights_against_the_page_area() {
    // The root's percentages resolve against the page area, 100px here; a
    // border-box root gives the body its content box.
    for (css, pages) in [
        ("html{height:200%} body{margin:0;height:100%}", 2),
        (
            "html{height:calc(150% + 50px);box-sizing:border-box;padding-bottom:100px} body{margin:0;height:100%}",
            2,
        ),
        (
            "body{margin:0;height:150px;box-sizing:border-box;padding-bottom:20px}",
            2,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} {css}</style>"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{css}");
    }
}

#[test]
fn pipeline_measures_the_auto_body_without_relative_offsets_and_with_negative_margins() {
    // The body ends after the static position of its last in-flow child,
    // including a negative block-end margin, followed by its padding. Boxes
    // outside the flow do not move that end, but still paint where they are.
    for (content, pages) in [
        (
            // The ordinary body has auto height, so a percentage top,
            // including a calc containing it, is auto (CSS 2.1 9.3.2).
            "<div style='position:relative;top:calc(150px + 1%);height:20px'>x</div>",
            1,
        ),
        (
            "<div style='position:relative;top:150px;height:20px'>x</div>",
            2,
        ),
        (
            "<div style='display:none;height:500px'></div>\
             <div style='position:absolute;height:10px;width:10px'></div>\
             <div style='float:left;height:10px;width:10px'></div>\
             <div style='position:relative;bottom:-150px;height:20px'>x</div>",
            2,
        ),
        ("<div style='height:70px;margin-bottom:-30px'>x</div>", 1),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;padding-bottom:40px}}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{content}");
    }
}

#[test]
fn pipeline_counts_the_pages_a_relatively_positioned_body_paints_on() {
    for (css, pages) in [
        ("body{margin:0;position:relative;top:150px;height:20px}", 2),
        (
            "body{margin:0;position:relative;bottom:-250px;height:20px}",
            3,
        ),
        ("body{margin:0;position:relative;top:10%;height:20px}", 1),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} {css}</style><div style='height:10px'>x</div>"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{css}");
    }
}

#[test]
fn pipeline_opens_a_new_page_for_a_page_type_change_after_overflowing_content() {
    // The tall box continues onto the second page, so the named box after it
    // opens a third, whether it starts partway down the second page or at
    // the top of the third.
    for height in [150, 200] {
        let doc = parse(&format!(
            "<style>@page{{size:100px 100px;margin:0}} @page wide{{size:200px 100px;margin:0}} body{{margin:0}}</style>\
             <div style='height:{height}px'></div><div style='page:wide;height:10px'>wide</div>"
        ));
        assert_eq!(run(&doc).slices.len(), 3, "{height}");
    }
}

#[test]
fn pipeline_caps_a_border_box_auto_body_by_max_height() {
    // Under `border-box` the 100px maximum covers the padding too.
    for (sizing, pages) in [("border-box", 1), ("content-box", 2)] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;box-sizing:{sizing};max-height:100px;padding-bottom:40px}}</style>\
             <div style='height:80px'>x</div>"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{sizing}");
    }
}

#[test]
fn pipeline_leaves_the_last_margin_outside_a_body_with_min_height() {
    // Without block-end edges the child's block-end margin adds no page,
    // whether or not the body has a `min-height`; only a minimum that reaches
    // past the page does.
    for (min_height, pages) in [("80px", 1), ("0", 1), ("130px", 2)] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;min-height:{min_height}}}</style>\
             <div style='height:20px;margin-bottom:100px'>x</div>"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{min_height}");
    }
}

#[test]
fn pipeline_gives_the_head_no_room_when_a_rule_sizes_every_element() {
    // `* { height: 100% }` reaches `<head>`, which has no box. The 100px body
    // fills the first page, and the 300% child that overflows it continues on
    // the second, as the reference prints it.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} \
         *{box-sizing:border-box;margin:0;padding:0;height:100%} \
         body{border:solid orange 10px;padding:10px} div{border:solid gray 10px;height:300%}</style>\
         <div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_does_not_measure_a_display_contents_body() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{display:contents;height:1000px}</style>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_measures_the_auto_body_from_its_collapsed_flow_and_enclosed_floats() {
    // Sibling margins collapse before the body's padding follows the last
    // child; a flow-root body also ends after its floats.
    for (css, content, pages) in [
        (
            "body{margin:0;padding-bottom:10px}",
            "<div style='height:20px;margin-bottom:200px'>x</div><div style='height:10px;margin-top:-200px'>y</div>",
            1,
        ),
        (
            "body{margin:0;padding-bottom:40px;display:flow-root}",
            "<div style='float:left;width:10px;height:80px'></div><div style='height:1px'></div>",
            2,
        ),
        (
            "body{margin:0;padding-bottom:40px}",
            "<div style='float:left;width:10px;height:80px'></div><div style='height:1px'></div>",
            1,
        ),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} {css}</style>{content}"
        ));
        assert_eq!(run(&doc).slices.len(), pages, "{css} {content}");
    }
}

#[test]
fn pipeline_counts_the_pages_a_relatively_positioned_float_paints_on() {
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0}</style>\
         <div style='float:left;position:relative;top:150px;width:10px;height:20px'></div>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_places_floats_after_a_forced_break_clear_of_earlier_pages() {
    // Each page starts with a right float; the floats of earlier pages do
    // not reach the later ones, so every float sits at the right edge.
    let block = "<div style='break-before:page'>\
                 <div class='f' style='float:right;width:100px;height:100px'></div></div>";
    let doc = parse(&format!(
        "<style>@page {{ size: 400px 400px; margin: 0 }} body {{ margin: 0 }}</style>\
         <div><div class='f' style='float:right;width:100px;height:100px'></div></div>{}",
        block.repeat(2)
    ));
    let out = run(&doc);
    assert_eq!(out.slices.len(), 3);
    for page in 0..3 {
        let (document, _) = out.layout_for_page(page);
        let xs: Vec<f32> = document
            .page_fragments(page)
            .filter(|fragment| fragment.rect().width == 100.0)
            .map(|fragment| fragment.rect().x)
            .collect();
        assert_eq!(xs, vec![300.0], "page {page}");
    }
}

#[test]
fn pipeline_places_floats_after_a_named_page_change_clear_of_earlier_pages() {
    // A change of named page forces the break, so the floats before it do
    // not reach the next page either.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div style='page:a'><div class='f'></div></div>\
         <div style='page:b'><div class='f'></div></div>\
         <div style='page:c'><div class='f'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 3);
    for page in 0..3 {
        let (document, _) = out.layout_for_page(page);
        let xs: Vec<f32> = document
            .page_fragments(page)
            .filter(|fragment| fragment.rect().width == 100.0)
            .map(|fragment| fragment.rect().x)
            .collect();
        assert_eq!(xs, vec![300.0], "page {page}");
    }
}

#[test]
fn pipeline_prints_a_hidden_root_on_one_page() {
    let doc = parse(
        "<html style='display:none'><body>\
         <div style='height:2000px'>a</div>\
         <div style='break-before:page'>b <a href='#x'>c</a></div></body></html>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    // The hidden content leaves nothing on the page.
    let (document, cascade) = out.layout_for_page(0);
    assert_eq!(document.page_fragments(0).count(), 0);
    assert!(document.page_text_runs(cascade, 0).is_empty());
    assert_eq!(document.page_links(0).count(), 0);
}

#[test]
fn pipeline_clears_a_forced_break_inside_display_contents_on_both_sides() {
    // The box after the break sits in a `display: contents` wrapper and
    // clears only the left side; the right float of the earlier page still
    // does not reach it.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div>\
         <div style='display:contents'>\
         <div style='break-before:page; clear:left'><div class='f'></div></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    for page in 0..2 {
        let (document, _) = out.layout_for_page(page);
        let xs: Vec<f32> = document
            .page_fragments(page)
            .filter(|fragment| fragment.rect().width == 100.0)
            .map(|fragment| fragment.rect().x)
            .collect();
        assert_eq!(xs, vec![300.0], "page {page}");
    }
}

#[test]
fn pipeline_clears_the_box_after_a_nested_break_after() {
    // The forced break sits on the last box inside a wrapper; the wrapper's
    // next sibling starts the new page clear of the earlier float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div><div style='break-after:page'>a</div></div>\
         <div><div class='f'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    for page in 0..2 {
        let (document, _) = out.layout_for_page(page);
        let xs: Vec<f32> = document
            .page_fragments(page)
            .filter(|fragment| fragment.rect().width == 100.0)
            .map(|fragment| fragment.rect().x)
            .collect();
        assert_eq!(xs, vec![300.0], "page {page}");
    }
}

#[test]
fn pipeline_clears_a_float_right_after_a_forced_break() {
    // The float right after the break goes to the new page clear of the
    // earlier page's float, and the block after it follows it there.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div>\
         <div style='break-after:page'>a</div>\
         <div class='f'></div><div style='height:50px'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let floats: Vec<f32> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    assert_eq!(floats, vec![300.0]);
    assert!(
        document
            .page_fragments(1)
            .any(|fragment| fragment.rect().height == 50.0),
        "the block follows the float onto the new page"
    );
}

#[test]
fn pipeline_lines_up_floats_after_a_forced_break_on_the_new_page() {
    // Only the first float after the break clears the earlier page; the
    // second lines up beside it.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div>\
         <div style='break-after:page'>a</div>\
         <div class='f'></div><div class='f'></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let mut floats: Vec<(f32, f32)> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| (fragment.rect().x, fragment.rect().y))
        .collect();
    floats.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(floats.len(), 2);
    assert_eq!(floats[0].0, 200.0);
    assert_eq!(floats[1].0, 300.0);
    assert_eq!(floats[0].1, floats[1].1);
}

#[test]
fn pipeline_clears_a_named_page_after_leading_text() {
    // The text takes the body's page, so the box on page `b` after it starts
    // a new page clear of the float beside the text.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div>text\
         <div style='page:b'><div class='f'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let xs: Vec<f32> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    assert_eq!(xs, vec![300.0]);
}

#[test]
fn pipeline_clears_a_named_page_after_leading_generated_content() {
    // Generated content before the boxes takes the body's page like text.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         body::before { content: 'x' }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div>\
         <div style='page:b'><div class='f'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let xs: Vec<f32> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    assert_eq!(xs, vec![300.0]);
}

#[test]
fn pipeline_keeps_the_first_page_after_generated_white_space_that_collapses() {
    // White space that collapses away makes no line, but the inline
    // `::before` still puts an anonymous block before the box on page `b`,
    // as an empty inline element does: Chromium prints the unnamed page
    // first and starts a new page for the box, as for preserved white space.
    for (white_space, slices) in [("normal", 2), ("pre", 2)] {
        let doc = parse(&format!(
            "<style>@page {{ size: 400px 400px; margin: 0 }} body {{ margin: 0 }}\
             body::before {{ content: ' '; white-space: {white_space} }}\
             .f {{ float: right; width: 100px; height: 100px }}</style>\
             <div class='f'></div>\
             <div style='page:b'>a</div>"
        ));
        let out = run(&doc);
        assert_eq!(out.slices.len(), slices, "{white_space}");
    }
}

#[test]
fn pipeline_clears_a_named_page_after_generated_content_of_display_contents() {
    // The wrapper generates no box, but its `::before` content still takes
    // the body's page before the box on page `b`.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .w { display: contents } .w::before { content: 'x' }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div>\
         <div class='w'><div style='page:b'><div class='f'></div></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let xs: Vec<f32> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    assert_eq!(xs, vec![300.0]);
}

#[test]
fn pipeline_clears_a_named_page_after_a_float_on_the_previous_page() {
    // A float is no part of the page flow, so the one after the box on page
    // `b` stays on that page, and the box on page `c` after it starts a new
    // page clear of it.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div style='page:b'>a</div><div class='f'></div>\
         <div style='page:c'><div class='f'></div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let positions: Vec<(f32, f32)> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| (fragment.rect().x, fragment.rect().y))
        .collect();
    assert_eq!(positions, vec![(300.0, 0.0)]);
}

#[test]
fn pipeline_keeps_a_named_page_after_a_float_on_its_page() {
    // The float between the boxes on page `b` is no part of the page flow,
    // so they share the page, and the second box lines up beside the float
    // instead of clearing it.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div style='page:b'>a</div><div class='f'></div>\
         <div style='page:b; display:flow-root; height:50px'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let (document, _) = out.layout_for_page(0);
    let block = document
        .page_fragments(0)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the first page");
    assert_eq!(block.rect().width, 300.0);
}

#[test]
fn pipeline_clears_a_named_page_after_a_non_rendered_element() {
    // A `template` element is never rendered, even as `display: contents`, so
    // the box after it still changes page from page `b` and starts the new
    // page clear of the float escaping page `b`.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div style='page:b'><div class='f'></div>a</div>\
         <template style='display:contents'>x</template>\
         <div style='display:flow-root; height:50px'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let block = document
        .page_fragments(1)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the second page");
    assert_eq!(block.rect().width, 400.0);
}

#[test]
fn pipeline_keeps_preserved_white_space_before_a_named_page() {
    // Preserved white space lays out a line on the parent's page, as
    // Chromium prints it, so the parent starts on the first page and its
    // named child starts the second, clear of the float before it.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div>x</div><div class='f'></div>\
         <div style='white-space:pre'>   <div style='page:b; display:flow-root; height:50px'>b</div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let block = document
        .page_fragments(1)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the second page");
    assert_eq!(block.rect().width, 400.0);
}

#[test]
fn pipeline_clears_a_named_page_after_an_inline_replaced_element() {
    // An image with `display: inline` is still an atomic inline, content of
    // its parent's page, so the named block after it changes page and
    // starts the new page clear of the float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div>\
         <div><img style='display:inline; width:10px; height:10px'>\
         <div style='page:b; display:flow-root; height:50px'>b</div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let block = document
        .page_fragments(1)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the second page");
    assert_eq!(block.rect().width, 400.0);
}

#[test]
fn pipeline_clears_a_named_page_after_an_empty_inline_box() {
    // An empty inline box still makes a line on its parent's page, so the
    // named block after it changes page and starts the new page clear of
    // the float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div>\
         <div><span style='padding:0 40px'></span>\
         <div style='page:b; display:flow-root; height:50px'>b</div></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let block = document
        .page_fragments(1)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the second page");
    assert_eq!(block.rect().width, 400.0);
}

#[test]
fn pipeline_ignores_running_elements_between_boxes_on_one_named_page() {
    // A running element generates no box where it stands, so the boxes on
    // page `b` around it share one page and the second stays beside the
    // first one's float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div style='page:b'><div class='f'></div>a</div>\
         <div style='position:running(header)'>h</div>\
         <div style='page:b; display:flow-root; height:50px'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let (document, _) = out.layout_for_page(0);
    let block = document
        .page_fragments(0)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the page");
    assert_eq!(block.rect().width, 300.0);
}

#[test]
fn pipeline_ignores_forced_breaks_on_inline_boxes() {
    // Pagination does not break after an inline box, so the block after it
    // stays beside the float on the same page.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div class='f'></div><span style='break-after:page'>a</span>\
         <div style='display:flow-root; height:50px'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let (document, _) = out.layout_for_page(0);
    let block = document
        .page_fragments(0)
        .find(|fragment| fragment.rect().height == 50.0)
        .expect("the block is on the page");
    assert_eq!(block.rect().width, 300.0);
}

#[test]
fn pipeline_clears_a_forced_break_on_a_block_inside_an_inline_box() {
    // Pagination breaks before the block inside the inline box, so the block
    // starts the new page clear of the earlier page's float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div>\
         <span><div style='break-before:page'><div class='f'></div></div></span>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 2);
    let (document, _) = out.layout_for_page(1);
    let xs: Vec<f32> = document
        .page_fragments(1)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    assert_eq!(xs, vec![300.0]);
}

#[test]
fn pipeline_ignores_a_floats_own_break_before() {
    // The float's own break does not apply, as in Chromium: it stays on the
    // page, beside the earlier float.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div><div>a</div>\
         <div class='f' style='break-before:page'></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let (document, _) = out.layout_for_page(0);
    let mut floats: Vec<f32> = document
        .page_fragments(0)
        .filter(|fragment| fragment.rect().width == 100.0)
        .map(|fragment| fragment.rect().x)
        .collect();
    floats.sort_by(f32::total_cmp);
    assert_eq!(floats, vec![200.0, 300.0]);
}

#[test]
fn pipeline_ignores_a_floats_own_break_after() {
    // The box after the float stays on the same page, beside both floats.
    let doc = parse(
        "<style>@page { size: 400px 400px; margin: 0 } body { margin: 0 }\
         .f { float: right; width: 100px; height: 100px }</style>\
         <div><div class='f'></div></div>\
         <div class='f' style='break-after:page'></div>\
         <div style='height:50px; display:flow-root'>b</div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let (document, _) = out.layout_for_page(0);
    // The body is as tall as the block, so look for the 50px box that is
    // narrowed by the two floats at the top of the page.
    let boxes: Vec<(f32, f32, f32, f32)> = document
        .page_fragments(0)
        .map(|fragment| {
            let rect = fragment.rect();
            (rect.x, rect.y, rect.width, rect.height)
        })
        .collect();
    assert!(boxes.contains(&(300.0, 0.0, 100.0, 100.0)));
    assert!(boxes.contains(&(200.0, 0.0, 100.0, 100.0)));
    assert!(boxes.contains(&(0.0, 0.0, 200.0, 50.0)));
}

#[test]
fn pipeline_counts_the_padding_after_a_bodys_own_lines() {
    // The 60px line and the 60px padding below it reach the second page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;line-height:60px;padding-bottom:60px}</style>x",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_counts_the_padding_after_a_nested_float_in_a_formatting_context_body() {
    // The 80px float inside the first block ends below that block's 1px
    // content and the 1px last block; the flow-root body encloses it, and
    // its 40px padding reaches the second page.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;display:flow-root;padding-bottom:40px}</style>\
         <div><div style='float:left;width:10px;height:80px'></div><div style='height:1px'></div></div>\
         <div style='height:1px'></div>",
    );
    assert_eq!(run(&doc).slices.len(), 2);
}

#[test]
fn pipeline_leaves_out_floats_the_body_does_not_enclose() {
    // A body that is no formatting context of its own lets the nested
    // float overflow it, and a float inside an absolutely positioned box
    // belongs to that box: either way the body ends 41px down the page.
    for (body, wrapper) in [
        ("", ""),
        ("display:flow-root;", "position:absolute;width:20px"),
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;{body}padding-bottom:40px}}</style>\
             <div style='{wrapper}'><div style='float:left;width:10px;height:80px'></div></div>\
             <div style='height:1px'></div>"
        ));
        assert_eq!(run(&doc).slices.len(), 1, "{body} {wrapper}");
    }
}

#[test]
fn pipeline_leaves_a_relative_offset_out_of_a_nested_float_end() {
    // The wrapper's 100px offset moves the 50px float without moving the
    // flow: the body ends 110px down, with its padding, on the first page.
    let doc = parse(
        "<style>@page{size:200px 200px;margin:0} body{margin:0;display:flow-root;padding-bottom:60px}</style>\
         <div style='position:relative;top:100px'><div style='float:left;width:10px;height:50px'></div></div>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_treats_a_percentage_offset_against_an_auto_height_as_auto() {
    // The section's height is auto, so `top: -100%` acts as `auto`: the
    // float ends 160px down and the body, with its padding, at 190px.
    let doc = parse(
        "<style>@page{size:200px 200px;margin:0} body{margin:0;display:flow-root;padding-bottom:30px}</style>\
         <section><div style='height:150px'></div><div style='position:relative;top:-100%'>\
         <div style='float:left;width:10px;height:10px'></div></div></section>",
    );
    assert_eq!(run(&doc).slices.len(), 1);
}

#[test]
fn pipeline_places_a_float_in_an_inline_in_its_paragraph() {
    // Floats in a paragraph sit in the paragraph's coordinates, so the
    // inlines that hold them add no offset: the float ends 130px down,
    // and the body ends with its padding inside the page.
    for paragraph in [
        "a<br>b<span style='float:left;width:10px;height:80px'></span>",
        "a<br>b<span><span style='float:left;width:10px;height:80px'></span></span>",
        "a<br>b<span style='display:contents'><span style='float:left;width:10px;height:80px'></span></span>",
        "<div style='line-height:50px'>a<br>b<span>c<span style='float:left;width:10px;height:80px'></span></span></div>",
        "<div style='line-height:50px'>a<br>b<span style='display:contents'><span style='float:left;width:10px;height:80px'></span></span></div>",
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:300px 300px;margin:0}} body{{margin:0;display:flow-root;padding-bottom:60px;line-height:50px}}</style>{paragraph}"
        ));
        assert_eq!(run(&doc).slices.len(), 1, "{paragraph}");
    }
}

#[test]
fn pipeline_leaves_footnotes_out_of_the_body_end() {
    // A footnote moves to its page's footnote area, so it does not extend
    // the body, whether or not a block of the body holds it.
    for note in [
        "<div style='float:footnote;height:30px'></div>",
        "<div><div style='float:footnote;height:30px'></div></div>",
    ] {
        let doc = parse(&format!(
            "<style>@page{{size:100px 100px;margin:0}} body{{margin:0;display:flow-root;padding-bottom:20px}}</style>{note}"
        ));
        assert_eq!(run(&doc).slices.len(), 1, "{note}");
    }
}

#[test]
fn pipeline_keeps_an_inline_holding_a_float_to_its_line() {
    // CSS 2.1 §10.6.1: a float adds no height to the inline that holds it,
    // so the span keeps its line's height and the normal block stays 100px.
    // The outer flow-root still includes the float's extent and its padding.
    let doc = parse(
        "<!DOCTYPE html><style>@page{size:250px 250px;margin:0} body{margin:0;display:flow-root;padding-bottom:60px}</style>\
         <div style='line-height:50px'>a<br>b<span id=s><span style='float:left;width:10px;height:80px'></span></span></div>",
    );
    let out = run(&doc);
    assert_eq!(out.slices.len(), 1);
    let document = &out.document;
    let height = |tag: &str, nth: usize| {
        (0..document.node_count())
            .filter_map(|i| document.get_node(i))
            .filter(|node| node.tag_name() == Some(tag))
            .nth(nth)
            .expect("element")
            .layout()
            .size
            .height
    };
    assert_eq!(height("div", 0), 100.0);
    assert!(height("span", 0) < 50.0, "{}", height("span", 0));
    assert_eq!(height("body", 0), 190.0);
}

/// The page-flow top of each element with an `id`, in source order.
fn tops_by_id(out: &PipelineOutput, ids: &[&str]) -> Vec<f32> {
    let document = &out.document;
    ids.iter()
        .map(|id| {
            let node = (0..document.node_count())
                .find(|&i| document.get_node(i).and_then(|node| node.attribute("id")) == Some(*id))
                .expect("element with id");
            let mut top = 0.0;
            let mut current = Some(node);
            while let Some(i) = current {
                top += document.get_node(i).expect("node").layout().location.y;
                current = document.layout_parent_of(i);
            }
            top
        })
        .collect()
}

#[test]
fn pipeline_starts_the_page_after_a_named_page_inside_a_static_absolute_box_beside_a_running_float()
{
    // The named box inside the absolutely positioned box left at its static
    // position opens page `x`, so the box after it opens a page of its own,
    // the third, and starts at its top beside the 250px float that runs on
    // onto it.
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;line-height:10px}</style>\
         <div style='float:left;width:50px;height:250px'></div><div style='height:20px'>a</div>\
         <div style='position:absolute;width:200px'><div style='page:x;height:10px'>x</div></div>\
         <div id=after style='height:10px'>after</div>",
    );
    assert_eq!(tops_by_id(&run(&doc), &["after"]), [200.0]);
    // An absolutely positioned box whose content is unnamed passes no page
    // name on, so the two `y` boxes around it share their page.
    // Nor does a monolithic one, here an orthogonal flow, whatever its
    // content's page names.
    for content in ["", "t", "<div>t</div>"] {
        let doc = parse(&format!(
            "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;line-height:10px}}</style>\
             <div style='float:left;width:50px;height:250px'></div>\
             <div id=first style='page:y;height:10px'>a</div>\
             <div style='position:absolute'>{content}</div>\
             <div id=second style='page:y;height:10px'>b</div>"
        ));
        let tops = tops_by_id(&run(&doc), &["first", "second"]);
        assert_eq!(tops[1] - tops[0], 10.0, "{content:?}");
    }
    let doc = parse(
        "<style>@page{size:200px 100px;margin:0} body{margin:0;line-height:10px}</style>\
         <div style='float:left;width:50px;height:250px'></div><div style='height:20px'>a</div>\
         <div style='position:absolute;writing-mode:vertical-rl;height:20px'><div style='page:x;width:10px'>x</div></div>\
         <div id=after style='height:10px'>after</div>",
    );
    assert_eq!(tops_by_id(&run(&doc), &["after"]), [20.0]);
}

#[test]
fn pipeline_clears_floats_after_a_reordered_container_in_pagination_order() {
    // `order` puts the named item last, so the container ends on page `x`
    // and the box after it starts below the 350px float, exactly as when
    // the items come in that order in the source.
    for display in ["flex;flex-direction:column", "grid"] {
        let tops = |items: &str| {
            let doc = parse(&format!(
                "<style>@page{{size:200px 100px;margin:0}} body{{margin:0;line-height:10px}}</style>\
                 <div style='float:left;width:50px;height:350px'></div>\
                 <div style='display:{display}'>{items}</div>\
                 <div id=c style='height:10px'>c</div>"
            ));
            tops_by_id(&run(&doc), &["a", "b", "c"])
        };
        let reordered = tops(
            "<div style='order:2'><div id=a style='page:x;height:10px'>a</div></div>\
             <div id=b style='height:10px;order:1'>b</div>",
        );
        let in_source_order = tops(
            "<div id=b style='height:10px'>b</div>\
             <div><div id=a style='page:x;height:10px'>a</div></div>",
        );
        assert_eq!(reordered, in_source_order, "{display}");
        assert!(reordered[2] >= 350.0, "{display}: {reordered:?}");
    }
}

#[test]
fn page_geometry_that_did_not_settle_is_an_error() {
    use super::super::page_layout::require_settled;
    assert!(require_settled(true).is_ok());
    assert!(matches!(
        require_settled(false),
        Err(RenderError::PageGeometryDidNotConverge { .. })
    ));
}

#[test]
fn more_pages_than_the_limit_is_an_error() {
    use super::super::page_layout::require_within_page_limit;
    assert!(require_within_page_limit(None, u64::MAX).is_ok());
    assert!(require_within_page_limit(Some(2), 2).is_ok());
    assert!(matches!(
        require_within_page_limit(Some(2), 3),
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 2,
            actual: 3,
        })
    ));
}

/// Whether the last layout of this thread kept its paragraphs for a later
/// pass, and how the final pass of `html` got its paragraphs.
fn paragraph_reuse(html: &str) -> (Option<bool>, Option<raikiri_dom::IfcBuildMode>) {
    super::super::page_layout::KEPT_PARAGRAPHS.with(|kept| kept.set(None));
    let out = run(&parse(html));
    assert!(out.slices.len() >= 2, "fixture must paginate");
    (
        super::super::page_layout::KEPT_PARAGRAPHS.with(std::cell::Cell::get),
        out.document.ifc_last_build(),
    )
}

#[test]
fn pages_of_one_geometry_keep_no_paragraphs_for_a_later_pass() {
    let (kept, last_build) = paragraph_reuse(
        "<style>@page { size: 200px 100px; margin: 10px } p { height: 150px }</style>\
             <p>one</p><p>two</p>",
    );
    assert_eq!(kept, Some(false));
    assert_ne!(last_build, Some(raikiri_dom::IfcBuildMode::Retained));
}

#[test]
fn known_first_page_margins_need_only_one_paragraph_build() {
    for margin in ["20px 10px 0", "30px"] {
        let (_, last_build) = paragraph_reuse(&format!(
            "<style>@page {{ size: 200px 100px; margin: 10px }}\
             @page :first {{ margin: {margin} }}\
             p {{ height: 150px }}</style><p>one</p><p>two</p>"
        ));
        // A scheduled second pass would consume the retained paragraphs.
        assert_eq!(last_build, Some(raikiri_dom::IfcBuildMode::Sequential));
    }
}

#[test]
fn named_pages_that_differ_only_in_margins_reuse_the_paragraphs_of_the_first_pass() {
    // Both page areas are 180px by 80px. The page where the second
    // paragraph starts depends on placement and needs a scheduled pass.
    let (kept, last_build) = paragraph_reuse(
        "<style>@page { size: 200px 100px; margin: 10px }\
             @page later { margin: 20px 10px 0 } p + p { page: later }\
             p { height: 150px }</style><p>one</p><p>two</p>",
    );
    assert_eq!(kept, Some(true));
    assert_eq!(last_build, Some(raikiri_dom::IfcBuildMode::Retained));
}

#[test]
fn named_pages_of_different_areas_reuse_the_paragraphs_of_the_first_pass() {
    let (kept, last_build) = paragraph_reuse(
        "<style>@page { size: 200px 100px; margin: 10px }\
             @page later { margin: 30px } p + p { page: later }\
             p { height: 150px }</style><p>one</p><p>two</p>",
    );
    assert_eq!(kept, Some(true));
    assert_eq!(last_build, Some(raikiri_dom::IfcBuildMode::Retained));
}

#[test]
fn pages_of_one_geometry_still_use_the_paragraphs_of_the_placement_probe() {
    // A named page in a grid makes the first-page probe run. It builds the
    // paragraphs, and the layout of the pages only breaks their lines.
    let (kept, last_build) = paragraph_reuse(
        "<style>@page { size: 200px 100px; margin: 10px } @page x { }\
             p { height: 150px }</style>\
             <div style='display:grid'><p style='page:x'>one</p></div><p>two</p>",
    );
    assert_eq!(kept, Some(false));
    assert_eq!(last_build, Some(raikiri_dom::IfcBuildMode::Retained));
}

#[test]
fn pages_with_one_page_context_share_its_cascade_result() {
    let doc = parse(
        "<style>body { margin: 0 }\
             @page { size: 400px 300px; margin: 10px; @top-left { content: 'a' } }\
             div { height: 10px; break-after: page }</style>\
             <div>1</div><div>2</div><div>3</div><div>4</div><div>5</div>",
    );
    let out = run(&doc);
    assert_eq!(out.page_styles.len(), 5);
    // Pages 3 and 5 are right pages after the first, and 2 and 4 are left
    // pages: each pair asks for one page context and gets one result.
    assert!(std::sync::Arc::ptr_eq(
        &out.page_styles[2],
        &out.page_styles[4]
    ));
    assert!(std::sync::Arc::ptr_eq(
        &out.page_styles[1],
        &out.page_styles[3]
    ));
    assert!(!std::sync::Arc::ptr_eq(
        &out.page_styles[0],
        &out.page_styles[2]
    ));
}

/// How many page contexts laying out `html` cascades, and whether the layout
/// took its pages as ones that can differ.
fn page_cascades(html: &str) -> (usize, Option<bool>) {
    super::super::PAGE_CASCADES.with(|count| count.set(0));
    let (kept, _) = paragraph_reuse(html);
    (super::super::PAGE_CASCADES.with(std::cell::Cell::get), kept)
}

#[test]
fn page_names_no_rule_selects_are_not_cascaded_one_by_one() {
    // Inline elements start no page, but their names are still in the
    // document; no `@page` rule selects them.
    let names: String = (0..200)
        .map(|index| format!("<i style='page:n{index}'>{index}</i>"))
        .collect();
    let (cascades, kept) = page_cascades(&format!(
        "<style>@page {{ size: 200px 100px; margin: 10px; @top-left {{ content: 'a' }} }}\
             p {{ height: 150px }}</style><p>{names}</p><p>two</p>"
    ));
    assert_eq!(kept, Some(false));
    assert!(cascades < 10, "{cascades}");
}

#[test]
fn too_many_selected_page_names_lay_out_as_pages_that_differ() {
    let rules: String = (0..100)
        .map(|index| format!("@page n{index} {{ }}"))
        .collect();
    let names: String = (0..100)
        .map(|index| format!("<i style='page:n{index}'>{index}</i>"))
        .collect();
    let (cascades, kept) = page_cascades(&format!(
        "<style>@page {{ size: 200px 100px; margin: 10px }} {rules}\
             p {{ height: 150px }}</style><p>{names}</p><p>two</p>"
    ));
    assert_eq!(kept, Some(true));
    assert!(cascades < 10, "{cascades}");
    // Under the limit the names are compared, and the pages are found alike.
    let (_, kept) = page_cascades(
        "<style>@page { size: 200px 100px; margin: 10px } @page n1 { } @page n2 { }\
             p { height: 150px }</style><p><i style='page:n1'>1</i><i style='page:n2'>2</i></p>\
             <p>two</p>",
    );
    assert_eq!(kept, Some(false));
}

/// One-table WOFF1 file stored uncompressed, enough for the decoder.
fn tiny_woff1() -> Vec<u8> {
    let table = b"ABCDEFGH";
    let mut buf = Vec::new();
    for word in [*b"wOFF", [0; 4], [0, 0, 0, 72], [0, 1, 0, 0], [0, 0, 0, 36]] {
        buf.extend_from_slice(&word);
    }
    buf.extend_from_slice(&[0, 1, 0, 0]);
    buf.extend_from_slice(&[0; 20]);
    buf.extend_from_slice(b"TEST");
    for value in [64u32, 8, 8, 0] {
        buf.extend_from_slice(&value.to_be_bytes());
    }
    buf.extend_from_slice(table);
    buf
}

#[test]
fn renders_sharing_resources_decode_each_web_font_once() {
    #[derive(Default)]
    struct WoffProvider(std::sync::atomic::AtomicUsize);
    impl raikiri_traits::NetworkProvider for WoffProvider {
        fn fetch_one_hop(
            &self,
            request: raikiri_traits::Request,
        ) -> Result<raikiri_traits::FetchOutcome, raikiri_traits::NetworkError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(raikiri_traits::FetchOutcome::Body(
                raikiri_traits::FetchedResource::new(tiny_woff1().into(), request.url)
                    .content_type(Some("font/woff".into())),
            ))
        }
    }
    let provider = WoffProvider::default();
    let resources = RenderResources::new()
        .network_provider(&provider)
        .fonts(super::ahem_fonts());
    let render = || {
        let doc = parse(
            "<style>@font-face{font-family:Web;src:url('https://fonts.test/a.woff')}body{font-family:Web,Ahem}</style><body>XX</body>",
        );
        let result = run_pipeline(
            &doc,
            PageDefaults::default(),
            &LayoutConfig::default(),
            PipelineInputs {
                resources: Some(&resources),
                consumer_properties: &[],
                property_observer: None,
                preload_background_images: true,
                resume: None,
                shared_fetches: None,
            },
        )
        .unwrap();
        assert!(matches!(result, PipelineRun::Completed(_)));
    };
    render();
    assert_eq!(resources.decoded_fonts().len(), 1);
    assert_eq!(resources.decoded_fonts().hits(), 0);
    render();
    assert!(
        resources.decoded_fonts().hits() >= 1,
        "the second document skips the decode"
    );
    // Each document fetches the file again but finds it decoded.
    assert!(provider.0.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    assert_eq!(resources.decoded_fonts().len(), 1);

    // Another provider is another security context: nothing is shared.
    let other = WoffProvider::default();
    let reconfigured = resources.clone().network_provider(&other);
    assert!(reconfigured.decoded_fonts().is_empty());
    assert_eq!(resources.decoded_fonts().len(), 1);
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_strict_confirmation_of_a_truncated_schedule() {
    let (_, work) = crate::rendering_diagnostics::measure(|| {
        pipeline_error_under_page_limit("<p>first</p><p style='break-before:page'>second</p>", 1)
    });
    assert_eq!(work.retries.strict_page_limit, 1);
    assert_eq!(work.retries.geometry_changed, 0);
}
