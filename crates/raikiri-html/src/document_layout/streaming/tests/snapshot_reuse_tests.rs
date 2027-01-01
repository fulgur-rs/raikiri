use super::*;

#[test]
fn source_snapshot_recycling_stops_for_late_fixed_and_absolute_content() {
    for position in ["fixed", "absolute"] {
        let resources = RenderResources::new();
        let mut record = Record::default();
        let mut stream = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            &mut record,
        )
        .checkpoint_bytes(1000);
        stream
            .feed(format!("<body style='position: relative'>{}", paragraphs(60)).as_bytes())
            .expect("prefix");
        assert!(stream.progress.delivered > 0);
        assert!(stream.recycled_snapshot.is_some());
        stream
            .feed(format!("<div style='position: {position}; top: 0'>late</div>").as_bytes())
            .expect("late content");
        stream.checkpoint().expect("late checkpoint");
        assert!(stream.recycled_snapshot.is_none());
        stream.feed(paragraphs(2).as_bytes()).expect("suffix");
        stream.checkpoint().expect("fallback checkpoint");
        assert!(stream.recycled_snapshot.is_none());
        let summary = completed(stream.finish().expect("finish"));
        let ignored = ignored(&summary);
        assert_eq!(ignored.len(), 1);
        let late = ignored[0].0.expect("late node");
        assert!(record.pages.iter().all(|(_, nodes)| !nodes.contains(&late)));
    }
}

#[test]
fn source_snapshot_recycling_recovers_after_a_missing_arena() {
    let resources = RenderResources::new();
    let mut record = Record::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut record,
    )
    .checkpoint_bytes(1000);
    stream.feed(paragraphs(60).as_bytes()).expect("prefix");
    assert!(stream.recycled_snapshot.take().is_some());
    for _ in 0..2 {
        stream.feed(paragraphs(2).as_bytes()).expect("suffix");
        stream.checkpoint().expect("checkpoint");
        assert!(stream.recycled_snapshot.is_some());
    }
    let summary = completed(stream.finish().expect("finish"));
    assert_eq!(record.pages.len(), summary.page_count as usize);
    assert!(ignored(&summary).is_empty());
}

#[test]
fn a_stream_only_reuses_the_cascade_of_a_compatible_snapshot() {
    let resources = RenderResources::new();
    let mut record = Record::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        &mut record,
    );
    let reusable = |stream: &StreamingLayout<'_, '_, &mut Record>| {
        let document = stream
            .settings
            .cascade(stream.input.sink().snapshot(), true, None, &[], &[])
            .unwrap()
            .document;
        let (LayoutStatus::Completed(layout), _) = stream
            .settings
            .try_layout(&document, None)
            .unwrap()
            .unwrap()
        else {
            panic!("aborted");
        };
        document.cascade.element_generation() == layout.out.cascade.element_generation()
    };
    stream.feed(b"<p>plain</p>").unwrap();
    assert!(reusable(&stream));
    stream
        .feed(b"<p style='width:calc(1px + 10vw)'>late</p>")
        .unwrap();
    assert!(!reusable(&stream));
}

#[test]
fn layout_limits_still_apply_to_a_stream_snapshot() {
    let resources = RenderResources::new();
    let mut record = Record::default();
    let config = LayoutConfig::builder()
        .limits(
            RenderLimits::builder()
                .max_cascade_declarations(Some(0))
                .build(),
        )
        .build();
    let mut stream = StreamingLayout::new(&resources, PageDefaults::default(), config, &mut record);
    stream.feed(b"<p>test</p>").unwrap();
    assert!(matches!(
        stream.finish(),
        Err(RenderError::LimitExceeded {
            kind: LimitKind::CascadeDeclarations,
            limit: 0,
            actual: 1..,
        })
    ));
}
