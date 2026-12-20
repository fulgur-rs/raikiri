use super::*;
use std::cell::Cell;

struct CountingClasses {
    attrs: Vec<(String, String)>,
    opt_in: bool,
    calls: Cell<usize>,
    attributes: Cell<usize>,
    tokens: Cell<usize>,
    sources: Cell<usize>,
}

impl StyleElement for CountingClasses {
    fn tag_name(&self) -> &str {
        "p"
    }
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs.iter().find_map(|(name, value)| {
            self.attributes.set(self.attributes.get() + 1);
            (name == local).then_some(value.as_str())
        })
    }
    fn has_class(&self, class: &str) -> bool {
        self.check(class, false)
    }
    fn has_class_ascii_case_insensitive(&self, class: &str) -> bool {
        self.check(class, true)
    }
    fn class_attribute_for_matching(&self) -> Option<&str> {
        self.sources.set(self.sources.get() + 1);
        self.opt_in.then(|| self.attr("class").unwrap_or(""))
    }
}

impl CountingClasses {
    fn new(c: usize, a: usize, opt_in: bool) -> Self {
        let mut attrs = (0..a)
            .map(|i| (format!("a{i}"), String::new()))
            .collect::<Vec<_>>();
        attrs.push((
            "class".into(),
            (0..c)
                .map(|i| format!("c{i}"))
                .collect::<Vec<_>>()
                .join(" "),
        ));
        Self {
            attrs,
            opt_in,
            calls: Cell::new(0),
            attributes: Cell::new(0),
            tokens: Cell::new(0),
            sources: Cell::new(0),
        }
    }
    fn check(&self, class: &str, folded: bool) -> bool {
        self.calls.set(self.calls.get() + 1);
        self.attr("class").is_some_and(|value| {
            value.split([' ', '\t', '\n', '\r', '\x0c']).any(|token| {
                self.tokens.set(self.tokens.get() + 1);
                if folded {
                    token.eq_ignore_ascii_case(class)
                } else {
                    token == class
                }
            })
        })
    }
}

fn compound(c: usize) -> String {
    (0..c).map(|i| format!(".c{i}")).collect()
}

fn match_classes(
    elem: &impl StyleElement,
    source: &str,
    quirks: StyleQuirksMode,
    limit: Option<u64>,
) -> (Result<Option<Specificity>, CascadeError>, u64) {
    let doc = TestDoc::new();
    let list = crate::parse_selector_list(source).unwrap();
    let caches = MatchCaches::with_work_limit(limit);
    let ctx = MatchContext::new(&doc, quirks, None, false, &caches);
    let result = match_complex_selector_list(&list, ctx, elem, StyleNodeId::new(1), &[]);
    (result, caches.work.count())
}

#[test]
fn many_class_compound_reads_opted_in_attribute_once_after_warmup() {
    for a in [0, 32, 128] {
        for c in [32, 128] {
            let elem = CountingClasses::new(c, a, true);
            assert!(
                match_classes(&elem, &compound(c), StyleQuirksMode::NoQuirks, None)
                    .0
                    .unwrap()
                    .is_some()
            );
            assert!(elem.calls.get() <= 3);
            assert!(elem.attributes.get() <= 4 * (a + 1));
            assert!(elem.tokens.get() <= 3 * c);
        }
    }
}

#[test]
fn custom_class_methods_and_short_or_failing_compounds_keep_their_path() {
    struct Virtual;
    impl StyleElement for Virtual {
        fn tag_name(&self) -> &str {
            "p"
        }
        fn has_class(&self, class: &str) -> bool {
            class == "virtual"
        }
        fn has_class_ascii_case_insensitive(&self, class: &str) -> bool {
            class.eq_ignore_ascii_case("virtual")
        }
    }
    for mode in [
        StyleQuirksMode::NoQuirks,
        StyleQuirksMode::LimitedQuirks,
        StyleQuirksMode::Quirks,
    ] {
        assert!(
            match_classes(&Virtual, &".virtual".repeat(32), mode, None)
                .0
                .unwrap()
                .is_some()
        );
    }
    let elem = CountingClasses::new(128, 32, false);
    assert!(
        match_classes(&elem, &compound(128), StyleQuirksMode::NoQuirks, None)
            .0
            .unwrap()
            .is_some()
    );
    assert_eq!(elem.calls.get(), 128);
    assert_eq!(elem.sources.get(), 1);
    assert_eq!(elem.attributes.get(), 128 * 33);
    for c in [1, 2, 3] {
        let elem = CountingClasses::new(128, 32, true);
        assert!(
            match_classes(&elem, &compound(c), StyleQuirksMode::NoQuirks, None)
                .0
                .unwrap()
                .is_some()
        );
        // An opted-in value is read once and scanned in place.
        assert_eq!(elem.calls.get(), 0);
        assert_eq!(elem.sources.get(), 1);
        assert_eq!(elem.attributes.get(), 33);
    }
    let elem = CountingClasses::new(128, 32, true);
    assert!(
        match_classes(
            &elem,
            &".missing".repeat(128),
            StyleQuirksMode::NoQuirks,
            None
        )
        .0
        .unwrap()
        .is_none()
    );
    assert_eq!(elem.calls.get(), 0);
    assert_eq!(elem.sources.get(), 1);
    assert_eq!(elem.attributes.get(), 33);
}

#[test]
fn indexed_class_comparison_preserves_whitespace_and_quirks_and_mutations() {
    for mode in [
        StyleQuirksMode::NoQuirks,
        StyleQuirksMode::LimitedQuirks,
        StyleQuirksMode::Quirks,
    ] {
        for value in [
            (0..32)
                .map(|i| format!("c{i}"))
                .collect::<Vec<_>>()
                .join(" \t\n\r\x0c"),
            (0..32)
                .map(|i| format!("C{i}"))
                .collect::<Vec<_>>()
                .join(" "),
            format!(
                "{} Ä",
                (0..32)
                    .map(|i| format!("c{i}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            format!(
                "{} c0\u{00a0}c1",
                (2..32)
                    .map(|i| format!("c{i}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        ] {
            for selector in [
                compound(32),
                format!("{}.ä", compound(32)),
                format!("{}.Ä", compound(32)),
            ] {
                let mut standard = CountingClasses::new(32, 0, false);
                standard.attrs[0].1 = value.clone();
                let expected = match_classes(&standard, &selector, mode, None).0.unwrap();
                standard.opt_in = true;
                assert_eq!(
                    match_classes(&standard, &selector, mode, None).0.unwrap(),
                    expected
                );
                standard.attrs[0].1.clear();
                assert!(
                    match_classes(&standard, &selector, mode, None)
                        .0
                        .unwrap()
                        .is_none()
                );
            }
        }
    }
}

#[test]
fn class_index_reservation_has_exact_and_rejected_bulk_work_boundaries() {
    let elem = CountingClasses::new(128, 0, true);
    let source = ".c127".repeat(16);
    let len = elem.attrs[0].1.len();
    // Three warmup checks and five whole-value scans, then the reservation.
    let scans = 8 * class_index::scan_work(len);
    let expected = 16 + scans + len as u64;
    assert_eq!(
        match_classes(&elem, &source, StyleQuirksMode::NoQuirks, Some(expected)).1,
        expected
    );
    assert!(
        match_classes(
            &elem,
            &source,
            StyleQuirksMode::NoQuirks,
            Some(expected - 1)
        )
        .0
        .is_err()
    );
    let elem = CountingClasses::new(128, 0, true);
    let (result, used) = match_classes(&elem, &source, StyleQuirksMode::NoQuirks, Some(16 + scans));
    assert!(result.is_err());
    assert_eq!(used, 9 + scans);
    assert_eq!(elem.calls.get(), 0);
    assert_eq!(elem.attributes.get(), 1);
    let elem = CountingClasses::new(128, 0, true);
    assert!(
        match_classes(&elem, &source, StyleQuirksMode::NoQuirks, Some(0))
            .0
            .is_err()
    );
    assert_eq!(elem.calls.get(), 0);
    assert_eq!(elem.attributes.get(), 0);
}

#[test]
fn byte_or_token_oversize_falls_back_without_missing_late_tokens() {
    for count in [512, 513] {
        let elem = CountingClasses::new(count, 0, true);
        assert!(
            match_classes(&elem, &compound(count), StyleQuirksMode::NoQuirks, None)
                .0
                .unwrap()
                .is_some()
        );
        assert_eq!(elem.calls.get(), 0);
    }
    for bytes in [63, 64, 65_536, 65_537] {
        let mut elem = CountingClasses::new(4, 0, true);
        elem.attrs[0].1 = format!("c0 c1 c2 c3{}", " ".repeat(bytes - 11));
        assert_eq!(elem.attrs[0].1.len(), bytes);
        assert!(
            match_classes(&elem, &compound(4), StyleQuirksMode::NoQuirks, None)
                .0
                .unwrap()
                .is_some()
        );
        assert_eq!(elem.calls.get(), 0);
    }
}

#[test]
fn actual_class_operations_scale_with_tokens_instead_of_compound_squared() {
    for c in [8, 32, 128] {
        for a in [0, 32, 128] {
            let fallback = CountingClasses::new(c, a, false);
            let indexed = CountingClasses::new(c, a, true);
            assert!(
                match_classes(&fallback, &compound(c), StyleQuirksMode::NoQuirks, None)
                    .0
                    .unwrap()
                    .is_some()
            );
            class_index::reset_stats();
            assert!(
                match_classes(&indexed, &compound(c), StyleQuirksMode::NoQuirks, None)
                    .0
                    .unwrap()
                    .is_some()
            );
            let (tokens, hashed_bytes, comparisons) = class_index::stats();
            let (raw_tokens, raw_bytes) = class_index::raw_stats();
            assert_eq!(fallback.tokens.get(), c * (c + 1) / 2);
            if c >= 32 {
                assert_eq!(tokens, c);
                assert!(indexed.tokens.get() + raw_tokens + tokens + comparisons < c * 10);
                assert_eq!(indexed.attributes.get(), a + 1);
            } else {
                assert_eq!(tokens, 0);
            }
            println!(
                "CLASS_OPS c={c} a={a} old_attrs={} new_attrs={} old_tokens={} new_fallback_tokens={} index_tokens={tokens} index_hash_bytes={hashed_bytes} index_equalities={comparisons} raw_tokens={raw_tokens} raw_bytes={raw_bytes}",
                fallback.attributes.get(),
                indexed.attributes.get(),
                fallback.tokens.get(),
                indexed.tokens.get()
            );
        }
    }
}

#[test]
fn adaptive_short_compounds_skip_unamortized_index() {
    for a in [0, 128] {
        for required in [4, 8] {
            for source in [compound(required), ".c127".repeat(required)] {
                let elem = CountingClasses::new(128, a, true);
                class_index::reset_stats();
                let (result, work) = match_classes(&elem, &source, StyleQuirksMode::NoQuirks, None);
                assert!(result.unwrap().is_some());
                // Only scans that reach the last token pay a whole value.
                let full = class_index::scan_work(elem.attrs[a].1.len());
                let full_scans = if source.starts_with(".c127") {
                    required
                } else {
                    0
                };
                assert_eq!(work, required as u64 + full_scans as u64 * full);
                assert_eq!(class_index::stats().0, 0);
                assert_eq!(elem.calls.get(), 0);
                assert_eq!(elem.attributes.get(), a + 1);
            }
        }
    }
}

#[test]
fn adaptive_short_compounds_stay_unindexed_inside_long_chains() {
    let mut doc = TestDoc::new();
    let mut parent = 0;
    let mut ancestors = Vec::new();
    for _ in 0..20 {
        parent = doc.push_element(parent, "p", None);
        ancestors.push(StyleNodeId::new(parent as u64));
    }
    let subject = doc.push_element(parent, "p", None);
    for required in [4, 8] {
        for source in [compound(required), ".c127".repeat(required)] {
            let elem = CountingClasses::new(128, 128, true);
            let list =
                crate::parse_selector_list(&format!("{}{source}", "p > ".repeat(20))).unwrap();
            let caches = MatchCaches::with_work_limit(None);
            let ctx = MatchContext::new(&doc, StyleQuirksMode::NoQuirks, None, false, &caches);
            class_index::reset_stats();
            assert!(
                match_complex_selector_list(
                    &list,
                    ctx,
                    &elem,
                    StyleNodeId::new(subject as u64),
                    &ancestors
                )
                .unwrap()
                .is_some()
            );
            assert_eq!(class_index::stats().0, 0);
            assert_eq!(elem.calls.get(), 0);
            assert_eq!(elem.attributes.get(), 129);
        }
    }
}

/// Writes the selector for one class token, and the mode to match it in.
type SelectorForm = (fn(usize) -> String, StyleQuirksMode);

#[test]
fn every_rule_pays_for_the_class_value_bytes_it_compares() {
    // A value large enough that each comparison is many units, within the
    // index size (raw scans) and above it (scan-only).
    for count in [4_096, 16_384] {
        let elem = CountingClasses::new(count, 0, true);
        let len = elem.attrs[0].1.len();
        let rules = 64;
        // One rule per class near the end of the value, so each comparison
        // scans almost all of it.
        let tokens = (count - rules..count).collect::<Vec<_>>();
        let forms: [SelectorForm; 5] = [
            // Five classes: three warmup scans, then two raw or scan-only
            // scans, all before an index could pay for itself.
            (
                |i| (i - 4..=i).map(|i| format!(".c{i}")).collect(),
                StyleQuirksMode::NoQuirks,
            ),
            (
                |i| (i - 4..=i).map(|i| format!(".C{i}")).collect(),
                StyleQuirksMode::Quirks,
            ),
            (|i| format!("[class~=c{i}]"), StyleQuirksMode::NoQuirks),
            (|i| format!("[class~=C{i} i]"), StyleQuirksMode::NoQuirks),
            (|i| format!("[class*=c{i}]"), StyleQuirksMode::NoQuirks),
        ];
        for (form, quirks) in forms {
            let doc = TestDoc::new();
            let lists = tokens
                .iter()
                .map(|&i| crate::parse_selector_list(&form(i)).unwrap())
                .collect::<Vec<_>>();
            let run = |limit: Option<u64>| {
                let caches = MatchCaches::with_work_limit(limit);
                for list in &lists {
                    let ctx = MatchContext::new(&doc, quirks, None, false, &caches);
                    if match_complex_selector_list(list, ctx, &elem, StyleNodeId::new(1), &[])?
                        .is_none()
                    {
                        panic!("{} must match", form(count - 1));
                    }
                }
                Ok::<_, CascadeError>(caches.work.count())
            };
            // Every class test or attribute comparison scans past all but
            // the last few hundred bytes.
            let scans = if form(count - 1).starts_with('.') {
                5
            } else {
                1
            };
            let paid = class_index::scan_work(len - 1024) * scans * rules as u64;
            let used = run(None).unwrap();
            assert!(used >= paid, "{}: {used} < {paid}", form(count - 1));
            assert!(
                run(Some(paid / 2)).is_err(),
                "{} ran past its selector work limit",
                form(count - 1)
            );
        }
    }
}
