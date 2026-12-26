use super::*;

#[test]
fn cancellation_does_not_restart_the_full_layout() {
    let result =
        TrialError::Layout(LayoutError::Aborted).recover(|| panic!("must propagate cancellation"));
    assert!(matches!(result, Err(LayoutError::Aborted)));
}

#[test]
fn lookahead_includes_the_rest_of_the_run_and_guards_its_head() {
    let groups = Groups {
        simple_paragraphs: false,
        shell: [0, 1, 2],
        nodes: (3..11).collect(),
        units: [0, 1, 2, 3, 3, 3, 3, 7]
            .into_iter()
            .enumerate()
            .map(|(i, run_head)| Group {
                nodes: i..i + 1,
                run_head,
                keep_previous: false,
            })
            .collect(),
        spans: Vec::new(),
    };
    // Skip the first sibling and request four. The final two siblings
    // of the connected run must also be present in the extracted arena.
    let (ids, guard) = groups.window(1, 5, |_| None);
    assert_eq!(ids, [0, 1, 2, 4, 5, 6, 7, 8, 9]);
    assert_eq!(guard, Some(5));
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_only_repeated_window_work() {
    use crate::render::{NoopReplacedResolver, PipelineInputs, PipelineRun, run_pipeline};
    use crate::rendering_diagnostics::measure;

    let html = format!(
        "<style>p {{margin:0;break-before:page}}</style><body>{}",
        "<p>text</p>".repeat(12)
    );
    let doc =
        crate::parse_html_with_resources(html.as_bytes(), &crate::RenderResources::new()).unwrap();
    let PipelineRun::Completed(out) = run_pipeline(
        &doc,
        Default::default(),
        &Default::default(),
        PipelineInputs {
            resources: None,
            consumer_properties: &[],
            property_observer: None,
            preload_background_images: false,
            resume: None,
            shared_fetches: None,
        },
    )
    .unwrap() else {
        panic!("layout failed")
    };
    let first = &out.document;
    let cascade = &out.cascade;
    let inputs = ContinuationInputs {
        pristine: first,
        cascade_for_page: &|_| cascade.clone(),
        page_geometries: &|pages| vec![out.geometries[0]; pages.len()],
        resolver: &NoopReplacedResolver,
        base_url: None,
        max_pages: None,
        abort_check: &|| false,
        skipped: &[],
        warnings: None,
    };
    // Uniform widths fail eligibility. Alternating widths pass it, but the
    // first laid-out window resolves back to uniform widths and is discarded.
    for started in [false, true] {
        let mut sizes = out.geometries.clone();
        if started {
            for size in sizes.iter_mut().skip(1).step_by(2) {
                size.content_box.width -= 50.0;
            }
        }
        let (_, work) = measure(|| {
            let Err(error) = attempt(
                &inputs,
                first,
                0,
                cascade,
                &mut out.slices.clone(),
                &mut sizes,
                &|_, ids| cascade.extract(ids),
            ) else {
                panic!("expected fallback")
            };
            error.recover(|| Ok(Vec::new())).unwrap();
        });
        assert_eq!(!work.schedules.is_empty(), started);
        assert_eq!(work.retries.compact_fallback, u64::from(started));
        assert_eq!(work.retry_count(), u64::from(started));
    }

    // A supplied step can be wrong even when enough steps are available.
    let mut sizes = out.geometries.clone();
    for size in sizes.iter_mut().skip(1).step_by(2) {
        size.content_box.width -= 50.0;
    }
    sizes[2].content_box.height -= 10.0;
    let (_, work) = measure(|| {
        let _ = attempt(
            &inputs,
            first,
            0,
            cascade,
            &mut out.slices.clone(),
            &mut sizes,
            &|_, ids| cascade.extract(ids),
        );
    });
    assert_eq!(work.retries.height_changed, 1);

    let start = first.page_start(cascade, 1).unwrap();
    let redo = Redo {
        page: 1,
        start,
        content_before: first.page_content_before(cascade, 1, start.token),
        slices: out.slices[1..].to_vec(),
        geometries: out.geometries[1..].to_vec(),
    };
    let mut copies = vec![Continuation {
        first_page: 1,
        document: first.clone(),
        cascade: cascade.clone(),
        beside_floats: false,
    }];
    let left_out = LeftOut::new(&inputs, first, cascade, out.slices.len());
    let (page, work) = measure(|| {
        redo_window(
            &inputs,
            &left_out,
            first,
            cascade,
            &mut out.slices.clone(),
            &mut out.geometries.clone(),
            &mut copies,
            &mut vec![Some(redo)],
        )
        .unwrap()
    });
    assert_eq!(page, Some(1));
    assert_eq!(work.retries.window_expansion, 1);
    assert_eq!(work.retry_count(), 1);
}
