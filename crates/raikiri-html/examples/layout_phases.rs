//! Per-phase layout work for a width round trip and one local edit.

#[cfg(not(all(debug_assertions, feature = "rendering-diagnostics")))]
fn main() -> Result<(), &'static str> {
    Err("use cargo run -p raikiri-html --example layout_phases --features rendering-diagnostics")
}

#[cfg(all(debug_assertions, feature = "rendering-diagnostics"))]
fn main() -> Result<(), String> {
    enabled::run()
}

#[cfg(all(debug_assertions, feature = "rendering-diagnostics"))]
mod enabled {
    use raikiri_dom::layout::phases::{self, Profile};
    use raikiri_dom::{build_shared_collection, layout_single_page};
    use raikiri_html::{ParseOptions, build_cascaded, parse, rendering_diagnostics};
    use raikiri_traits::PageBox;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::fmt::Write;

    struct Counting;

    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    thread_local! {
        static TRAFFIC: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    }

    fn record(ptr: *mut u8, size: usize) -> *mut u8 {
        if !ptr.is_null() {
            let _ = TRAFFIC.try_with(|traffic| {
                let (count, bytes) = traffic.get();
                traffic.set((count.saturating_add(1), bytes.saturating_add(size as u64)));
            });
        }
        ptr
    }

    // SAFETY: All operations delegate to System with the caller's arguments.
    // Updating the thread-local counters neither allocates nor unwinds.
    #[allow(unsafe_code)]
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: The caller provides the allocation layout.
            record(unsafe { System.alloc(layout) }, layout.size())
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: The caller provides the allocation layout.
            record(unsafe { System.alloc_zeroed(layout) }, layout.size())
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: The pointer and layout belong to the delegated allocation.
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            // SAFETY: The original pointer and layout and new size are unchanged.
            record(unsafe { System.realloc(ptr, layout, size) }, size)
        }
    }

    fn fixture(kind: &str, rows: usize) -> String {
        let mut html = String::from(
            "<!doctype html><style>body,p{margin:0}body{font:10px/12px Ahem}td{padding:0}</style>",
        );
        let table = matches!(kind, "auto" | "fixed");
        if table {
            write!(
                html,
                "<table style='width:100%;table-layout:{kind};border-spacing:0'>"
            )
            .unwrap();
        }
        for i in 0..rows {
            match kind {
                "paragraphs" => write!(html, "<p>Row {i} with enough words to wrap</p>"),
                "spans" => write!(
                    html,
                    "<p>Row {i}<span style='color:blue'> with enough words to wrap</span></p>"
                ),
                _ => write!(
                    html,
                    "<tr><td>Row {i}</td><td>some words to wrap</td><td>{i}</td></tr>"
                ),
            }
            .unwrap();
        }
        if table {
            html.push_str("</table>");
        }
        html
    }

    fn report(kind: &str, rows: usize, step: &str, width: f32, profile: Profile) {
        for (phase, sample) in [
            ("total", profile.total),
            ("collect", profile.collect),
            ("shape", profile.shape),
            ("install", profile.install),
            ("intrinsic", profile.intrinsic),
            ("lines", profile.lines),
            ("measure_requests", profile.measure_requests),
            ("measure", profile.measure),
            ("place_requests", profile.place_requests),
            ("place", profile.place),
            ("cell_widths", profile.cell_widths),
            ("cell_width_checks", profile.cell_width_checks),
        ] {
            println!(
                "{kind},{rows},{step},{width},{phase},{},{},{},{}",
                sample.calls,
                sample.elapsed.as_nanos(),
                sample.allocations,
                sample.requested_bytes,
            );
        }
    }

    pub(super) fn run() -> Result<(), String> {
        const USAGE: &str = "expected paragraphs, spans, auto or fixed and a positive row count";
        let mut args = std::env::args().skip(1);
        let kind = args.next().unwrap_or_else(|| "paragraphs".to_owned());
        let rows = args
            .next()
            .map_or(Ok(1000), |n| n.parse::<usize>())
            .map_err(|_| USAGE)?;
        if rows == 0
            || !matches!(kind.as_str(), "paragraphs" | "spans" | "auto" | "fixed")
            || args.next().is_some()
        {
            return Err(USAGE.to_owned());
        }

        let html = fixture(&kind, rows);
        let mut doc = parse(html.as_bytes(), &ParseOptions::new()).unwrap();
        let ahem = include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf");
        let fonts = build_shared_collection(vec![("Ahem".to_owned(), ahem.to_vec().into())], false)
            .unwrap();
        doc.dom.set_font_collection(fonts);
        doc.dom.set_ifc_parallel_build(false);
        let text = (0..doc.dom.node_count())
            .filter(|&id| {
                doc.dom
                    .get_node(id)
                    .and_then(|node| node.text_content())
                    .is_some_and(|s| s.starts_with("Row "))
            })
            .nth(rows / 2)
            .expect("middle text node");

        println!("fixture,rows,step,width_px,phase,calls,elapsed_ns,allocations,requested_bytes");
        let mut page = PageBox::new();
        page.height = 1_000_000.0;
        for (step, width) in [
            ("initial", 600.0),
            ("same", 600.0),
            ("narrow", 220.0),
            ("wide", 600.0),
            ("edit", 600.0),
        ] {
            if step == "edit" {
                doc.dom.set_character_data(text, "edited").unwrap();
            }
            doc.dom.mark_in_document_flags();
            let cascade = build_cascaded(&doc).unwrap();
            page.width = width;
            let ((result, work), profile) = phases::measure(
                || TRAFFIC.get(),
                || {
                    rendering_diagnostics::measure(|| {
                        layout_single_page(&mut doc.dom, &cascade, page)
                    })
                },
            );
            result.unwrap();
            eprintln!("{step} {:?}", work.layout);
            report(&kind, rows, step, width, profile);
        }
        Ok(())
    }
}
