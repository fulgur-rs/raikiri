use super::*;

/// The batch renderer supplies the independent oracle for this test sink.
struct CheckedRanges<'a> {
    batch: &'a DocumentLayout,
    variable: Exceptions,
    shared_fonts: Option<shodo::font::FontCollection>,
    controller: AbortController,
    validate: bool,
    wrapped: bool,
    staged: u32,
    accepted_ranges: usize,
    discarded: u32,
    delivered: u32,
    sample_rows: Vec<usize>,
}

fn cells(page: Page<'_>) -> Vec<(NodeId, raikiri_traits::PaintRect)> {
    let dom = page.dom();
    page.fragments()
        .filter(|f| dom.local_name(f.node()) == Some("td"))
        .map(|f| (f.node(), f.rect()))
        .collect()
}

impl CheckedRanges<'_> {
    fn check_rendered_page(&self, page: StreamPage<'_>) {
        let actual = page.page();
        let expected = self.batch.page_at(page.index() as usize);
        assert!(
            expected
                .fragments()
                .map(|f| (f.node(), f.rect()))
                .eq(actual.fragments().map(|f| (f.node(), f.rect())))
        );
        assert_eq!(painted_line_roots(expected), painted_line_roots(actual));
    }
}

impl PageSink for &mut CheckedRanges<'_> {
    type Output = StreamSummary;
    fn page(&mut self, page: StreamPage<'_>, _: Vec<ConsumerPropertyEvent>) -> std::io::Result<()> {
        assert_eq!(page.index(), self.delivered);
        self.check_rendered_page(page);
        self.delivered += 1;
        Ok(())
    }
    fn accepts_fixed_table_pages(&self) -> bool {
        true
    }
    fn validates_fixed_table_sample_ranges(&self) -> bool {
        self.validate
    }
    fn validates_wrapped_cells(&self) -> bool {
        if self.variable == Exceptions::QueryRefresh {
            register_latin(self.shared_fonts.as_ref().unwrap());
        }
        self.wrapped
    }
    fn stage_table_page(&mut self, page: StreamPage<'_>) -> std::io::Result<bool> {
        assert_eq!(page.index(), self.staged);
        self.check_rendered_page(page);
        self.staged += 1;
        Ok(true)
    }
    fn stage_table_sample(
        &mut self,
        sample: &DocumentLayout,
        ending: &DocumentLayout,
        rows: &mut TableTextRows<'_>,
    ) -> std::io::Result<Option<u32>> {
        assert!(self.validate);
        self.sample_rows.push(sample.pages().map(body_rows).sum());
        let mut input = Vec::new();
        while input.len() < rows.row_count() {
            input.extend(rows.read_batch()?);
        }
        let middle = body_rows(sample.page_at(1));
        let mut remaining = input.as_slice();
        let mut pages = 0;
        while !remaining.is_empty() {
            let template = if rows.starts_table() && pages == 0 {
                sample.page_at(0)
            } else if rows.ends_table() && remaining.len() <= middle {
                ending.page_at(ending.pages().len() - 1)
            } else {
                sample.page_at(1)
            };
            let Some(batch) = self.batch.page(self.staged) else {
                return Ok(None);
            };
            let Some((page_rows, rest)) = remaining.split_at_checked(body_rows(template)) else {
                return Ok(None);
            };
            let template_cells = cells(template);
            let batch_cells = cells(batch);
            let actual: Vec<_> = page_rows.iter().flatten().collect();
            if page_rows.is_empty()
                || actual.len() != batch_cells.len()
                || actual.len() != template_cells.len()
            {
                return Ok(None);
            }
            for ((cell, (id, batch_rect)), (template_id, template_rect)) in
                actual.into_iter().zip(batch_cells).zip(template_cells)
            {
                // The reference shaped the actual source text with its computed style.
                if cell.cell != id
                    || batch_rect != template_rect
                    || cell.node.and_then(|n| batch.dom().text(n)) != Some(cell.text.as_str())
                    || batch.computed(id).map(|v| v.font_size)
                        != template.computed(template_id).map(|v| v.font_size)
                {
                    return Ok(None);
                }
            }
            self.staged += 1;
            pages += 1;
            remaining = rest;
        }
        self.accepted_ranges += 1;
        Ok(Some(pages))
    }
    fn wants_direct_table(&self) -> bool {
        matches!(
            self.variable,
            Exceptions::Direct
                | Exceptions::DirectRefresh
                | Exceptions::Decline
                | Exceptions::DirectPartial
                | Exceptions::DirectCancel
                | Exceptions::DirectError
                | Exceptions::Variable
        )
    }
    fn stage_direct_table(
        &mut self,
        sample: &DocumentLayout,
        rows: &mut TableTextRows<'_>,
        limit: u32,
    ) -> std::io::Result<Option<u32>> {
        assert!(self.variable != Exceptions::Variable);
        let mut record = Record::default();
        assert!(!PageSink::wants_direct_table(&&mut record));
        assert_eq!((&mut record).stage_direct_table(sample, rows, limit)?, None);
        if matches!(self.variable, Exceptions::Decline | Exceptions::DirectError) {
            self.staged = 1;
            let _ = rows.read_batch()?;
            if self.variable == Exceptions::DirectError {
                return Err(std::io::Error::other("table staging failed"));
            }
            return Ok(None);
        }
        self.stage_variable_table(sample, rows, limit)
    }
    fn stage_variable_table(
        &mut self,
        sample: &DocumentLayout,
        rows: &mut TableTextRows<'_>,
        limit: u32,
    ) -> std::io::Result<Option<u32>> {
        assert!(rows.starts_table() && rows.ends_table());
        assert!(self.validate && self.wrapped);
        self.sample_rows.push(sample.pages().map(body_rows).sum());
        // The default implementation must leave the cursor untouched.
        let mut record = Record::default();
        assert_eq!(
            (&mut record).stage_variable_table(sample, rows, limit)?,
            None
        );
        self.staged = 1;
        if matches!(
            self.variable,
            Exceptions::Partial | Exceptions::DirectPartial
        ) {
            let _ = rows.read_batch()?;
            return Ok(Some(self.batch.page_count()));
        }
        let mut read = 0;
        while read < rows.row_count() {
            let batch = rows.read_batch()?;
            assert!(!batch.is_empty());
            for row in batch {
                assert_eq!(row[0].text, read.to_string());
                read += 1;
            }
        }
        if matches!(self.variable, Exceptions::Cancel | Exceptions::DirectCancel) {
            self.controller.abort();
            return Ok(Some(self.batch.page_count()));
        }
        if self.variable == Exceptions::VariableError {
            return Err(std::io::Error::other("table staging failed"));
        }
        if self.variable == Exceptions::InvalidCount {
            return Ok(Some(0));
        }
        if let Some(fonts) = self.shared_fonts.take() {
            register_latin(&fonts);
        }
        self.staged = self.batch.page_count();
        assert!(self.staged <= limit);
        self.accepted_ranges += 1;
        Ok(Some(self.staged))
    }
    fn discard_staged_table_pages(&mut self) {
        self.discarded += self.staged;
        self.staged = 0;
    }
    fn finish(self, summary: StreamSummary) -> std::io::Result<Self::Output> {
        Ok(summary)
    }
}

fn exercise(
    page_height: usize,
    exceptional: bool,
    late_wrap: bool,
    validate: bool,
) -> (Vec<usize>, usize, u32) {
    exercise_text(
        page_height,
        exceptional,
        late_wrap.then_some("WWW WWWWW"),
        validate,
        "ok",
    )
}

fn exercise_text(
    page_height: usize,
    exceptional: bool,
    late_text: Option<&str>,
    validate: bool,
    ordinary: &str,
) -> (Vec<usize>, usize, u32) {
    exercise_with_wrapping(
        page_height,
        if exceptional {
            Exceptions::Single
        } else {
            Exceptions::None
        },
        late_text,
        validate,
        ordinary,
        false,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Exceptions {
    None,
    Single,
    Alternating,
    Variable,
    Partial,
    Direct,
    DirectRefresh,
    VariableRefresh,
    QueryRefresh,
    Decline,
    DirectPartial,
    DirectCancel,
    DirectError,
    VariableError,
    InvalidCount,
    Cancel,
}

fn exercise_with_wrapping(
    page_height: usize,
    exceptions: Exceptions,
    late_text: Option<&str>,
    validate: bool,
    ordinary: &str,
    wrapped: bool,
) -> (Vec<usize>, usize, u32) {
    exercise_width(
        page_height,
        exceptions,
        late_text,
        validate,
        ordinary,
        wrapped,
        "120px",
    )
}

fn exercise_width(
    page_height: usize,
    exceptions: Exceptions,
    late_text: Option<&str>,
    validate: bool,
    ordinary: &str,
    wrapped: bool,
    width: &str,
) -> (Vec<usize>, usize, u32) {
    let rows: String = (0..1400)
        .map(|i| {
            let text = if matches!(
                exceptions,
                Exceptions::Variable
                    | Exceptions::VariableRefresh
                    | Exceptions::Partial
                    | Exceptions::InvalidCount
                    | Exceptions::VariableError
                    | Exceptions::Cancel
            ) && i % 31 < 15
                || exceptions == Exceptions::Alternating && i % 2 == 1
            {
                "ok".into()
            } else if exceptions == Exceptions::Single && i == 600 {
                "long word ".repeat(7)
            } else if i == 1250 {
                late_text.unwrap_or(ordinary).into()
            } else {
                ordinary.into()
            };
            format!("<tr><td>{i}</td><td>{text}</td></tr>")
        })
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:300px {page_height}px;margin:0}}body{{margin:0;font-size:12px}}table{{width:{width};table-layout:fixed;border-spacing:0}}td{{height:16px}}tr{{break-inside:avoid}}</style><!--{}--><table><thead><tr><th>ID<th>Value</thead><tbody>{rows}</tbody></table>",
        " ".repeat(55000)
    );
    let resources = if wrapped {
        // Fix the advance at one em so the two three-letter words occupy
        // separate lines regardless of the host's font configuration.
        let fonts = crate::FontCollectionBuilder::new()
            .system_fonts(false)
            .font_bytes(
                "Ahem",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
                ))
                .to_vec(),
            )
            .build()
            .unwrap();
        RenderResources::new()
            .fonts(fonts)
            .stylesheet("body { font-family: Ahem }")
    } else {
        RenderResources::new()
    };
    let resources = if exceptions == Exceptions::Alternating {
        resources.stylesheet("td { height: 40px }")
    } else {
        resources
    };
    let doc = crate::parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(batch) = layout(
        &doc,
        Default::default(),
        Default::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("batch layout aborted")
    };
    if wrapped {
        assert!(
            batch
                .page_at(1)
                .text_runs()
                .iter()
                .any(|run| run.line.index == 1)
        );
    }
    let controller = AbortController::new();
    let config = LayoutConfig::builder()
        .signal(Some(controller.signal.clone()))
        .build();
    let mut sink = CheckedRanges {
        controller,
        batch: &batch,
        variable: exceptions,
        shared_fonts: matches!(
            exceptions,
            Exceptions::DirectRefresh | Exceptions::VariableRefresh | Exceptions::QueryRefresh
        )
        .then(|| resources.inline_engine_fonts()),
        validate,
        wrapped,
        staged: 0,
        accepted_ranges: 0,
        discarded: 0,
        delivered: 0,
        sample_rows: vec![],
    };
    let mut stream = StreamingLayout::new(&resources, Default::default(), config, &mut sink);
    for chunk in html.as_bytes().chunks(8192) {
        stream.feed(chunk).unwrap();
    }
    let result = stream.finish();
    if matches!(
        exceptions,
        Exceptions::DirectError | Exceptions::VariableError
    ) {
        assert!(
            matches!(result, Err(RenderError::Io(e)) if e.to_string() == "table staging failed")
        );
        assert_eq!(sink.staged + sink.delivered, 0);
        return (sink.sample_rows, sink.accepted_ranges, sink.discarded);
    }
    let result = result.unwrap();
    if matches!(exceptions, Exceptions::Cancel | Exceptions::DirectCancel) {
        assert!(matches!(result, StreamStatus::Aborted));
        assert_eq!(sink.staged + sink.delivered, 0);
        return (sink.sample_rows, sink.accepted_ranges, sink.discarded);
    }
    let result = completed(result);
    if matches!(
        exceptions,
        Exceptions::DirectRefresh | Exceptions::VariableRefresh
    ) {
        assert!(sink.shared_fonts.is_none());
        assert_eq!(sink.delivered, batch.page_count());
        assert_eq!(sink.discarded, batch.page_count());
    }
    if exceptions == Exceptions::QueryRefresh {
        assert_eq!(sink.delivered, batch.page_count());
    }
    assert_eq!(result.page_count, batch.page_count());
    assert_eq!(sink.staged + sink.delivered, batch.page_count());
    (sink.sample_rows, sink.accepted_ranges, sink.discarded)
}

#[test]
fn validated_fixed_ranges_use_the_small_or_expanded_sample() {
    for (height, size) in [(300, 144), (1650, 512)] {
        let (samples, accepted, discarded) = exercise(height, true, false, true);
        assert_eq!(samples, [size, size]);
        assert_eq!(accepted, 2);
        assert_eq!(discarded, 0);
    }
}

#[test]
fn a_short_wrapping_replacement_declines_and_replays_all_fixed_pages() {
    let (samples, accepted, discarded) = exercise(300, true, true, true);
    assert_eq!(samples, [144, 144]);
    assert_eq!(accepted, 1);
    assert!(discarded > 0);
}

#[test]
fn fixed_ranges_require_opt_in_and_an_interior_sample_page() {
    assert!(!Shared::default().validates_fixed_table_sample_ranges());
    assert!(!Shared::default().validates_wrapped_cells());
    for (height, exceptional, validate) in
        [(300, true, false), (300, false, false), (12000, true, true)]
    {
        let result = exercise(height, exceptional, false, validate);
        assert_eq!(result, (vec![], 0, 0));
    }
}

#[test]
fn a_uniform_fixed_table_reuses_one_validated_range() {
    assert_eq!(exercise(300, false, false, true), (vec![144], 1, 0));
}

#[test]
fn a_late_short_wrap_discards_pages_from_the_unfinished_range() {
    let (samples, accepted, discarded) = exercise(300, false, true, true);
    assert_eq!(samples, [144]);
    assert_eq!(accepted, 0);
    assert!(discarded > 0);
}

#[test]
fn a_predicted_late_wrap_keeps_both_validated_ranges() {
    assert_eq!(
        exercise_text(300, false, Some("wide wide wide wide"), true, "ok"),
        (vec![144, 144], 2, 0)
    );
}

#[test]
fn repeated_narrow_text_can_reuse_the_sample_despite_the_width_estimate() {
    assert_eq!(
        exercise_text(300, false, None, true, "iiiiiiiiiiii"),
        (vec![144], 1, 0)
    );
}

#[test]
fn short_multibyte_cells_require_a_validating_sink() {
    assert_eq!(
        exercise_text(300, false, None, true, "商品"),
        (vec![144], 1, 0)
    );
    assert_eq!(
        exercise_text(300, false, None, false, "商品"),
        (vec![], 0, 0)
    );
}

#[test]
fn wide_multibyte_cells_fall_back_to_rendered_pages() {
    assert_eq!(
        exercise_text(300, false, None, true, "商品番号一覧"),
        (vec![], 0, 0)
    );
}

#[test]
fn measured_narrow_letters_keep_a_different_value_in_the_same_range() {
    assert_eq!(
        exercise_text(300, false, Some("iiiiiiiiiiil"), true, "iiiiiiiiiiii"),
        (vec![144], 1, 0)
    );
}

#[test]
fn a_short_row_in_a_wrapped_column_reuses_both_neighboring_ranges() {
    let (samples, accepted, discarded) =
        exercise_with_wrapping(300, Exceptions::None, Some("ok"), true, "aaa bbb", true);
    assert_eq!(samples, [144, 144]);
    assert_eq!(accepted, 2);
    assert_eq!(discarded, 0);
}

#[test]
fn dense_wrapping_offers_the_whole_table_to_a_validating_sink() {
    let (samples, accepted, discarded) =
        exercise_with_wrapping(300, Exceptions::Alternating, None, true, "aaa bbb", true);
    assert_eq!(samples, [144]);
    assert_eq!(accepted, 1);
    assert_eq!(discarded, 0);
}

#[test]
fn variable_pages_require_complete_consumption_and_a_valid_count() {
    for mode in [
        Exceptions::Variable,
        Exceptions::Partial,
        Exceptions::InvalidCount,
    ] {
        let (samples, accepted, discarded) =
            exercise_with_wrapping(300, mode, None, true, "aaa bbb", true);
        assert_eq!(samples, [144]);
        assert_eq!(accepted, usize::from(mode == Exceptions::Variable));
        assert_eq!(discarded, u32::from(mode != Exceptions::Variable));
    }
}

#[test]
fn abort_after_variable_staging_discards_output() {
    assert_eq!(
        exercise_with_wrapping(300, Exceptions::Cancel, None, true, "aaa bbb", true),
        (vec![144], 0, 1)
    );
}

#[test]
fn fixed_samples_refresh_after_querying_the_sink() {
    let result = exercise_with_wrapping(300, Exceptions::QueryRefresh, None, true, "aaa bbb", true);
    assert_eq!(result, (vec![], 0, 0));
}

#[test]
fn fixed_samples_refresh_after_accepting_all_rows() {
    for mode in [Exceptions::DirectRefresh, Exceptions::VariableRefresh] {
        let (samples, accepted, _) = exercise_with_wrapping(300, mode, None, true, "aaa bbb", true);
        assert_eq!(samples, [144]);
        assert_eq!(accepted, 1);
    }
}

#[test]
fn direct_pagination_commits_or_restarts_at_the_first_row() {
    let run = |mode| exercise_with_wrapping(300, mode, None, true, "aaa bbb", true);
    assert_eq!(run(Exceptions::Direct), (vec![144], 1, 0));
    assert_eq!(run(Exceptions::Decline), (vec![144], 1, 1));
    assert_eq!(run(Exceptions::DirectPartial), (vec![144, 144], 1, 1));
    assert_eq!(run(Exceptions::DirectCancel), (vec![144], 0, 1));
    assert_eq!(run(Exceptions::DirectError), (vec![], 0, 1));
}

#[test]
fn variable_staging_error_after_the_last_row_discards_output() {
    assert_eq!(
        exercise_with_wrapping(300, Exceptions::VariableError, None, true, "aaa bbb", true),
        (vec![144], 0, 1)
    );
}

#[test]
fn percentage_width_fixed_table_reuses_a_validated_range() {
    for width in ["100%", "50%", "120%"] {
        let result = exercise_width(300, Exceptions::None, None, true, "ok", false, width);
        assert_eq!(result, (vec![144], 1, 0), "{width}");
    }
}
