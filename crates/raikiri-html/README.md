# raikiri-html

The HTML and XHTML entry points: parsing, cascade assembly, resource handoff, and the layout entry point that returns an owned `DocumentLayout` of pages to draw.

raikiri is a Rust HTML/CSS paged layout and rendering foundation, developed to
replace the layout engine of [Fulgur](https://github.com/fulgur-rs/fulgur).
`raikiri-html` is one of the crates that Fulgur builds on. The 0.0.x releases make no
promise of API stability: any release may change the public API.

- Repository: <https://github.com/fulgur-rs/raikiri>
- License: MIT OR Apache-2.0

## Rendering diagnostics

Enable the default-off `rendering-diagnostics` feature on `raikiri-html`.
Wrap parsing and layout together in `raikiri_html::rendering_diagnostics::measure(|| ...)`.
For streaming, create, feed and finish the stream inside that closure on one
thread. The return value pairs the closure's result with its operation counts.
Nested scopes have independent counters. The feature also enables the existing
`StreamSummary::diagnostics` for snapshot, resume and table statistics.

The example compares the same document in batch and streaming mode. It emits
the page and delivery trace on stdout and counts on stderr. Run from the
workspace root with the bundled Ahem font. The arguments select the fixture,
target page count and feed size in bytes.

```bash
export TMPDIR="$HOME/tmp" RAYON_NUM_THREADS=4
mkdir -p "$TMPDIR"
trace=$(mktemp -d -p "$TMPDIR")
trap 'rm -f "$trace/off" "$trace/on"; rmdir "$trace"' EXIT
cargo run --locked -p raikiri-html --example rendering_diagnostics \
  -- paragraphs 1000 65536 > "$trace/off"
cargo run --locked -p raikiri-html --example rendering_diagnostics \
  --features rendering-diagnostics -- paragraphs 1000 65536 > "$trace/on"
cmp "$trace/off" "$trace/on"
```

Other fixtures are `alternate` (left pages are narrower), `table` and `late`
(a fixed box arrives at the end). Use enough input to cross a checkpoint.
The example checks page geometry, glyphs, text and event order across modes
before reporting streaming/batch ratios. For `late`, streaming can omit a box
after delivery, so compare the builds within each mode only. The trace also
includes feed boundaries, page events, warnings and completion. The trace
and debug formatting make this example unsuitable for timing.

- `retry_count()` counts additional attempts inside the instrumented loops.
  A new checkpoint, measuring pass or ordinary continuation is not a retry.
  Column and float changes can trigger the same pagination retry.
- `schedules` includes every completed comparison, with zero-based pass numbers
  and the synthetic lead removed. `resume_accuracy()` uses the first comparison
  of successful stream resumes. An overestimate can succeed. A height mismatch
  can require another pass even when the count is exact. The optional shadow
  estimate scales the previous observed page count by the ratio of new input
  bytes, rounding up. It never changes the schedule or the delivery boundary.
- Cascade counts reuse the selector and declaration budgets of completed walks.
  Layout visits include hits in the child layout cache. Paragraph counts use
  completed batches in source order, excluding shared paragraphs. Line work
  sums serial calls and parallel prebreak jobs, including unused results.
  These counts describe engine calls, not internal font or line-break searches.
  Cache reuse and thread count can change physical work.

### Layout phases

Use `layout_phases` to find which part of single-page layout repeats work
after a width change or a local edit. Choose `paragraphs`, `spans`, `auto`
or `fixed`. The second argument sets the paragraph or table row count.

```bash
cargo run --locked -p raikiri-html --example layout_phases \
  --features rendering-diagnostics -- paragraphs 1000
cargo run --locked -p raikiri-html --example layout_phases \
  --features rendering-diagnostics -- auto 1000
```

The example uses bundled Ahem and serial paragraph layout. It runs the same
document at 600, 600, 220 and 600 CSS pixels, replaces the middle text node's
data, then lays it out once more at 600. Every step has a fresh cascade.
The measured interval covers layout only. Stdout is CSV with calls, elapsed
nanoseconds, successful allocation requests and cumulative requested bytes
per phase. Reallocations count their full new size. Stderr gives the existing
paragraph, character and line counters for each step.

Compare `measure_requests` and `place_requests` with `measure` and `place`
to see how often box requests reach dispatch. Some requests return early or
start further probes, so the difference alone cannot give a cache hit count.
Clearing hidden boxes counts towards neither size nor placement.
`cell_widths` counts intrinsic cell width requests, including cache hits.
On a hit, a debug assertion measures the cell again to check its answer.
`cell_width_checks` isolates those checks. They also contribute to the
size request and dispatch counts. Release builds skip the checks.
`intrinsic` covers paragraph sizing. It uses the sizes of inline boxes
measured before that phase starts.
`collect` covers element roots, including explicit table cells. It excludes
anonymous table cells and standalone text items.
`shape` counts newly built inline layout candidates. A single candidate can
shape multiple paragraphs for block-level generated content.
`lines` counts inline layout segments, each of which can contain multiple
lines. Recursive calls count individually. Their time and allocations are
charged once to the outermost call.
Different phases overlap. Use `total` for the whole pass.

The phase probes require both debug assertions and `rendering-diagnostics`.
The counting allocator belongs to this example only and samples the driving
thread. Use a separate uninstrumented release build for speed comparisons
and the memory benchmarks in `raikiri-bench` for peak live heap.

### Reference observation

On the paragraph fixture above (base revision `b842bcb39` plus instrumentation,
200 × 200 CSS px, 180,159 input bytes, 10,000 paragraphs, 1,000 pages,
four Rayon threads), the two successful resumes had 407 and 512 steps for
366 and 274 pages. Neither needed a schedule retry. The second shadow estimate
was 275. These are operation counts for this fixture, independent of the
end-to-end latency target.

| Operation | Batch | Stream | Stream / batch |
| --- | ---: | ---: | ---: |
| Cascade nodes | 40,012 | 83,656 | 2.091 |
| Selector tests | 1,380,496 | 2,886,378 | 2.091 |
| Layout node visits | 10,003 | 10,034 | 1.003 |
| Shaped characters | 110,000 | 110,275 | 1.002 |
| Next-line calls including prebreak | 20,000 | 20,050 | 1.002 |

Here the extra work is concentrated in repeated cascade walks by ratio.
The counts alone cannot rank the stages by elapsed time. Other trace checks
used one Rayon thread and arguments `alternate 50 4096`, `table 260 8192` and
`late 400 4096`.

All four traces matched byte for byte with the feature off and on. Repeating
the paragraph case with one Rayon thread gave the same trace, shaped character
counts and total next-line calls. With four threads, prebreak contributed 9,984
batch calls and 9,623 streaming calls to those totals.
