use super::*;

struct Icon;

impl raikiri_traits::ReplacedResolver for Icon {
    fn resolve(
        &self,
        _: raikiri_traits::ResolverRequest<'_>,
    ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
        Ok(raikiri_traits::ResolvedIntrinsic::new(
            raikiri_traits::IntrinsicBox::new(7.0, 5.0),
            raikiri_traits::ResolveDisposition::Ok,
        ))
    }
}

struct Check<'a> {
    batch: &'a DocumentLayout,
    delivered: u32,
    pending: Vec<u32>,
    provisional: Vec<(f32, f32)>,
    rebuilt: Vec<u32>,
}

impl PageSink for &mut Check<'_> {
    type Output = StreamSummary;

    fn page(&mut self, page: StreamPage<'_>, _: Vec<ConsumerPropertyEvent>) -> std::io::Result<()> {
        assert_eq!(page.index(), self.delivered);
        self.delivered += 1;
        let expected = self.batch.page(page.index()).unwrap();
        let runs = |p: &Page<'_>| {
            p.text_runs()
                .iter()
                .map(|r| (r.origin, r.text.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(runs(&page.page()), runs(&expected));
        let boxes = page.page().margin_boxes();
        if boxes.iter().any(|b| !b.deferred.is_empty()) {
            self.pending.push(page.index());
            let header = boxes.iter().find(|b| b.running.is_some()).unwrap();
            let count = boxes.iter().find(|b| !b.deferred.is_empty()).unwrap();
            self.provisional.push((header.rect.width, count.rect.width));
        } else {
            assert_eq!(
                format!("{boxes:?}"),
                format!("{:?}", expected.margin_boxes())
            );
        }
        Ok(())
    }

    fn page_count_margins(
        &mut self,
        page: &Page<'_>,
        boxes: &[MarginBox],
    ) -> std::io::Result<bool> {
        let (old_header, old_count) = self.provisional[self.rebuilt.len()];
        self.rebuilt.push(page.index());
        let expected = self.batch.page(page.index()).unwrap().margin_boxes();
        assert_eq!(format!("{boxes:?}"), format!("{expected:?}"));
        let n = self.batch.page_count();
        let chapter = if page.index() < n / 2 { "A" } else { "B" };
        let header = boxes.iter().find(|b| b.running.is_some()).unwrap();
        assert_eq!(header.content, chapter);
        assert!(
            boxes
                .iter()
                .any(|b| b.content == format!("Chapter {chapter}"))
        );
        let count = boxes.iter().find(|b| b.content == n.to_string()).unwrap();
        assert!(
            header.rect.width > old_header,
            "{} {old_header}",
            header.rect.width
        );
        assert!(count.rect.width < old_count);
        let placed = page.margin_box_running_element(header).unwrap().unwrap();
        assert_eq!(
            placed.layout.width(),
            header.running.as_ref().unwrap().content_box.width
        );
        check_header(&placed.layout.page(), chapter);
        Ok(page.index().is_multiple_of(2))
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

fn check_header(page: &Page<'_>, chapter: &str) {
    assert!(page.text_runs().iter().any(|run| run.text == chapter));
    assert!(
        page.links()
            .any(|link| link.target == "https://example.org/")
    );
    let (_, cascade, _, _) = page.paint_inputs();
    assert!(page.fragments().any(|f| {
        let color = cascade.computed[f.node().0 as usize].background_color;
        (color.r, color.g, color.b, color.a) == (255, 255, 0, 255)
    }));
    let image = page
        .fragments()
        .find(|f| f.kind() == raikiri_dom::FragmentKind::Replaced)
        .unwrap()
        .rect();
    assert_eq!((image.width, image.height), (7.0, 5.0));
}

#[test]
fn final_margins_restore_chapters_across_digit_boundaries() {
    for (n, force_retry) in [(10, false), (100, false), (1000, false), (100, true)] {
        let mut html = String::from(
            "<!doctype html><style>@page{size:320px 60px;margin:20px 0;@top-left{content:element(book)} @top-right{content:counter(pages)} @bottom-center{content:string(ch)}} body,p,header{margin:0;font:10px/20px serif}header{position:running(book);background:yellow;border-bottom:1px solid}p.A{string-set:ch 'Chapter A'}p.B{string-set:ch 'Chapter B'}</style><body>",
        );
        let mut ends = Vec::new();
        for i in 0..n {
            if i == 0 || i == n / 2 {
                let chapter = if i == 0 { "A" } else { "B" };
                html.push_str(&format!("<header><a href='https://example.org/'><img src='https://example.org/icon.png'>{chapter}</a></header><p class={chapter}>{i}</p>"));
            } else {
                html.push_str(&format!("<p>{i}</p>"));
            }
            if i + 1 == n / 2 || i + 1 == n - 1 {
                ends.push(html.len());
            }
        }
        let resources = RenderResources::new().replaced_resolver(&Icon);
        let doc = crate::parse_html_with_resources(html.as_bytes(), &resources).unwrap();
        let LayoutStatus::Completed(batch) = layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new().resources(&resources),
        )
        .unwrap() else {
            panic!("aborted");
        };
        let page = batch.page(0).unwrap();
        let boxes = page.margin_boxes();
        let header = boxes.iter().find(|b| b.running.is_some()).unwrap();
        check_header(
            &page
                .margin_box_running_element(header)
                .unwrap()
                .unwrap()
                .layout
                .page(),
            "A",
        );
        assert_eq!(batch.page_count(), n);

        let mut check = Check {
            batch: &batch,
            delivered: 0,
            pending: Vec::new(),
            provisional: Vec::new(),
            rebuilt: Vec::new(),
        };
        let mut input = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            &mut check,
        )
        .checkpoint_bytes(html.len() + 1);
        let mut start = 0;
        for end in ends {
            input.feed(&html.as_bytes()[start..end]).unwrap();
            input.flush_pages().unwrap();
            start = end;
        }
        input.feed(&html.as_bytes()[start..]).unwrap();
        let before_finish = input.settings.resumed.get();
        assert!(before_finish > 0, "{n}");
        if force_retry {
            input.progress.resume.as_mut().unwrap().start.offset += 37.0;
        }
        let summary = completed(input.finish().unwrap());
        #[cfg(feature = "streaming-diagnostics")]
        {
            let stats = &summary.diagnostics;
            assert_eq!(
                stats.resumed_layouts,
                before_finish as u64 + u64::from(!force_retry)
            );
            assert_eq!(
                stats.resume_attempts - stats.resumed_layouts,
                u64::from(force_retry)
            );
        }
        assert_eq!(summary.page_count, n);
        assert_eq!(check.delivered, n);
        assert!(check.pending.len() > (n / 2) as usize);
        assert_eq!(check.rebuilt, check.pending);
        let retained: Vec<_> = check.pending.into_iter().filter(|i| i % 2 == 1).collect();
        assert_eq!(
            summary
                .page_count_margin_boxes
                .iter()
                .map(|p| p.0)
                .collect::<Vec<_>>(),
            retained
        );
        assert_eq!(summary.page_count_running_elements.len(), retained.len());
        for entry in &summary.page_count_running_elements {
            let layout = &summary.page_count_running_layouts[entry.layout];
            check_header(&layout.page(), if entry.page < n / 2 { "A" } else { "B" });
        }
    }
}
