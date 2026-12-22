# WPT expectations

These files describe how Raikiri evaluates the pinned Web Platform Tests
(WPT). Keep each file limited to one outcome policy:

| File | Meaning |
| --- | --- |
| `raikiri-baseline.txt` | Tests expected to pass. A result other than `PASS` is a regression. |
| `expected-failures.txt` | Exact tests that still run and currently produce a known, deterministic failure. |
| `known-issues.txt` | Tests outside current scope. Matching tests are skipped. A directory prefix ends in `/`. |
| `print-scope.txt` | `css/<area>/` prefixes that matter for print. The WPT dashboard counts reftests in these areas; areas without print meaning go in `known-issues.txt`. |
| `tracked-areas.txt` | `css/<area>/` prefixes outside the print scope whose results are still tracked. The WPT dashboard shows them in a separate table, outside the in-scope pass rate. |
| `quarantine.txt` | Tests with intermittent failures, scoped by platform and renderer. |
| `deprecated.txt` | Tests excluded from evaluation, such as known crashers. |
| `tracked-wpt.txt` | Informational test tracking categories. |
| `meta-assert-baseline.txt` | Separate reviewed results for tests without a reftest. |

## CI

The `WPT baseline` workflow (`.github/workflows/wpt-baseline.yml`) runs
nightly and on manual dispatch. It fetches the pinned WPT checkout, validates
these files, and runs `run-baseline-report --strict` over the pass baseline and
every expected-failure id on Linux with the bundled WPT fonts. A new `FAIL`,
`XPASS`, or `ERROR` fails the run; the job summary lists them.

The `WPT vacuity sweep` workflow
(`.github/workflows/wpt-vacuity-sweep.yml`) runs weekly and on manual
dispatch. It audits every runnable reftest that none of these files lists with
`audit-vacuous-passes` (see "Promoting sweep passes") and lists the `KEEP` ids
in its job summary. It only reports; promotion stays a reviewed change. A test
whose audit runs out of memory or never finishes is listed with the verdict
`CRASH`; the rest of the sweep still completes.

## Interpreting baseline PASS

The pass baseline records reproducible output equality or parsing assertions,
not a count of supported features. Invalid-value parsing tests can pass because
an unsupported property is rejected; they do not prove valid-value parsing,
cascade, layout, or painting. Keep these negative guards without claiming
feature coverage.

The following visual guards also remain in the baseline without a feature
coverage claim (remeasured at pinned WPT `97ea26e2`, EXACT 800x600, bundled
fonts; `raikiri-spike-0vv.99` records the measurements):

| Test suffix | Why PASS does not establish the named feature |
| --- | --- |
| `css-pseudo/active-selection-056.html` | The selected content has no visible ink. |
| `css-backgrounds/border-radius-shorthand-002.html` | Both sides ignore elliptical radii. |
| `css-backgrounds/fieldset-inset-shadow.html` | Both sides omit inset shadows. |
| `css-backgrounds/box-shadow-body.html` | Removing test-side shadows still produces PASS. |
| `css-backgrounds/box-shadow-overlapping-002.html` | Removing test-side shadows still produces PASS. |
| `css-backgrounds/box-shadow-overlapping-004.html` | Removing test-side shadows still produces PASS. |

In contrast, removing test-side shadows from `box-shadow-005.html` and
`box-shadow-overlapping-003.html` produces 2780 and 60000 mismatched pixels,
respectively. Those two pairs provide positive evidence for their outer shadow
cases; they do not establish complete box-shadow conformance.

## Promoting sweep passes

A test that passes in a sweep is not promoted on that result alone. Run
`audit-vacuous-passes` over the candidate ids first; it re-runs each id and
probes every passing `rel=match` reference:

```sh
cargo run --release --locked -p raikiri-wpt --bin audit-vacuous-passes -- \
    --wpt-root target/wpt --ids candidates.txt --output audit.tsv --jobs 4
```

| Verdict | Meaning |
| --- | --- |
| `KEEP` | Passes and survives every probe. Promotion candidate. |
| `VACUOUS-BLANK` | The reference also matches an empty document. |
| `VACUOUS-UNSTYLED` | The reference still matches after removing the test's subject properties (named in its file name or `rel=help` links), the properties the reference never uses, or the declarations the reference does not repeat. |
| `VACUOUS-MISMATCH-ONLY` | The test has only `rel=mismatch` references. |
| `INCONCLUSIVE` | A probe failed to render, so the PASS could not be judged. |
| `NOT-PASS` | The test does not pass. |

Only inline author declarations are ablated, so `KEEP` with "no test-only
inline declarations" rests on markup or external-stylesheet differences. The
subject-property probe also rejects negative tests whose subject correctly has
no effect; promote one of those only after reviewing it individually.

The 2026-10-12 sweep promotion audited 14,465 runnable, unregistered reftests
at pinned WPT `97ea26e2` on Linux: 5,956 passed, of which 752 were blank,
2,486 unstyled, and 151 mismatch-only. The 2,567 `KEEP` ids, identical in two
runs, form the 2026-10-12 section of `raikiri-baseline.txt`.

The first weekly sweep, at Raikiri `b0130e7`, reported 358 new `KEEP` ids.
All 358 were `KEEP` again in two runs at the next main commit and form the
2026-10-13 section.

The 2026-12-22 sweep, at Raikiri `3ac0ed0`, audited 11,357 unregistered
runnable reftests: 4,872 passed, of which 571 were blank, 2,829 unstyled, and
174 mismatch-only. All 1,298 `KEEP` ids were `KEEP` again in a second run. Two
of them pass only without local resources (the `run-baseline-report` detail
column), so they are recorded in `expected-failures.txt` instead, where such a
PASS reports as `XFAIL`; the other 1,296 form the 2026-12-22 section. Check
that detail column before promoting: the baseline accepts a PASS in either
resource mode, so a weak PASS would hide a failure with resources.

## Expected failures

`expected-failures.txt` uses one exact test id per row:

```text
<test_id> | <reason> | <issue_id> | <added_date> | <review_by>
```

`<issue_id>` is a Plane work item id (`RAIKIRI-<n>`) or a legacy local Beads
id (`raikiri-spike-*`). Both dates use `YYYY-MM-DD`. The test id is a root-relative WPT path. To track
a query variant, append its exact declared query string, preserving its order
and spelling:

```text
css/css-text/example-001.html?class=halt,vrl | Raikiri output differs from the pinned reference | RAIKIRI-<n> | 2026-10-04 | 2026-12-31
```

This row shows the field shape only; replace the placeholder with the issue
that tracks the specific test failure.

Wildcards, directory prefixes, fragments, and normalized or reordered queries
are not accepted. Query variants are separate ids from the base test URL.
The current in-process baseline report executes query variants for reftests;
query variants under `css/**/parsing/*` are reported as `ERROR` until the
testharness runner can execute them.

The expected-failure rule is applied after execution:

| Actual result | Reported result |
| --- | --- |
| Pixel mismatch or failed assertion | `XFAIL` |
| Pass only without local resources | `XFAIL` |
| Pass | `XPASS` |
| Render, resource, or harness error | `ERROR` |
| Skip | `SKIP` |

A reftest whose page matches its reference only when images, support
stylesheets, and web fonts are left out reports `PASS` with the note "passes
only without local resources". The pass baseline accepts such a pass, but an
expected-failure row records the failure with the resources loaded, so the
row reports `XFAIL` until the test matches with them.

`XFAIL` is visible as a failure and never counts as `PASS`. `XPASS` means the
record is stale: remove it and promote the id to the pass baseline when the
test is in scope. `--strict` on `run-baseline-report` exits non-zero for
`FAIL`, `XPASS`, or `ERROR`; recorded `XFAIL` remains visible and does not make
that report fail.

An exact expected-failure id can override a matching directory-prefix entry
in `known-issues.txt`, so the test runs and its result stays visible. Exact
conflicts with the pass baseline, `deprecated.txt`, `quarantine.txt`, or an
exact `known-issues.txt` row are rejected by `validate-expectations`.
Deprecated and quarantined tests remain excluded even if a matching
expected-failure row exists.

## Adding and reviewing an entry

1. Reproduce the exact test URL and confirm a stable assertion or pixel
   mismatch. Do not record a render, network, font-loading, or harness error as
   an expected failure.
2. Track the cause in a Raikiri Plane work item. Do not open an upstream
   issue for this workflow.
3. Add one exact test id with a concise reason, issue id, added date, and
   review date. Do not add a directory-wide entry or move a whole failing
   suite here without case-by-case triage.
4. Run the expectation validator and the affected test variant:

   ```sh
   cargo run --locked -p raikiri-wpt --bin validate-expectations
   cargo run --locked -p raikiri-wpt --bin run-baseline-report -- \
       --only 'css/css-text/example-001.html?class=halt,vrl'
   ```

   The default baseline report also runs every id in
   `expected-failures.txt`. Add `--strict` when using that report as a gate.
5. Review each active entry by `review_by`. If it still fails for the same
   reason, update the issue and review date. If it passes, remove the row and
   add the exact id to `raikiri-baseline.txt` when it belongs in the pass set.
6. Remove entries when the issue is resolved, the test is obsolete, or the
   behavior is no longer in scope. Do not leave a closed issue attached to an
   active exception.

Use `known-issues.txt` when the test should not run because it is outside the
product scope. Use `quarantine.txt` only for intermittent behavior. Neither
file is a substitute for tracking a deterministic failure that should keep
running.

## First-letter evidence

The non-floating first-letter pins cover punctuation with combining characters,
symbols, and generated text. Bundled-Ahem native tests also compare every pixel
with independent fixed rectangles and verify the original DOM byte offsets.
The old `first-letter-003.html` pin was fully occluded: its PASS did not prove
that the floated pseudo-element was drawn. Floating drop-cap layout is tracked
by `raikiri-spike-0vv.124` and currently returns an explicit unsupported error.

The pinned `first-letter-space-not-selected.html` reference removes styling
that current Chromium applies to the letters after Unicode spaces. Both
Chromium 152 and Raikiri mismatch that unmodified reference. The dated exact
expected failure in `RAIKIRI-1470` keeps this result visible while
avoiding a vacuous PASS from dropping the entire first-letter rule.


## Pinned-reference review, 2026-11-05

RAIKIRI-1468 rechecked the six exact comparisons below at WPT commit
`97ea26e26a2aac3eec7e770650b25e7049ed4a4e`. All remain XFAIL in Raikiri,
with no XPASS or ERROR. Chromium 151.0.7922.34 and 152.0.7977.82 also
mismatch every unmodified reference. This review did not rerun Chromium 153.
RAIKIRI-1470 tracks the next review, or an earlier one when the pin
or upstream tests change. The original added dates are preserved.

In the table, `trim` means
`css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html`.
`letter` means `css/css-backgrounds/first-letter-space-not-selected.html`.
Pixel counts are the number of pixels with any channel difference in an
800 by 600 screenshot; both Chromium versions produced the same counts.

| Exact comparison | Chromium different pixels | Raikiri different pixels |
| --- | ---: | ---: |
| `trim` | 2905 | 2892 |
| `trim?class=halt,htb` | 2905 | 2892 |
| `trim?class=chws,htb` | 2905 | 2892 |
| `trim?class=halt,vrl` | 2588 | 2767 |
| `trim?class=chws,vrl` | 2588 | 2767 |
| `letter` | 12031 | 8849 |

The trim test omits a `text-spacing-trim` declaration; its reference uses
`space-all` and explicit `halt`/`vhal` font features. The letter reference
omits the first-letter styling after Unicode spaces that Chromium applies.
Chromium's mismatch supports keeping these pinned-reference exceptions;
it does not prove that every Raikiri pixel difference has the same cause.
None of these results qualifies for promotion to the pass baseline.

### Recheck, 2026-12-03

RAIKIRI-1470 reran the six comparisons at the same WPT commit on Raikiri
main `f670a62`: all six are still XFAIL with the same pixel counts as in the
table above, with no XPASS or ERROR. Chromium 158.0.8127.36 (Playwright,
loopback HTTP, 800 by 600 at device scale 1, `document.fonts.ready` and two
animation frames before each full screenshot, no failed requests) also
mismatches every unmodified reference: 2877 pixels for the three horizontal
`trim` comparisons, 2627 for the two vertical ones and 12031 for `letter`.
The next review is due by 2027-02-05.

For the Chromium comparison, serve the unmodified pinned checkout over
loopback HTTP, use an 800 by 600 viewport at device scale 1 and screen media,
and apply each exact query to both the test and its `rel=match` reference.
Via the DevTools protocol, wait for `Page.loadEventFired`,
`document.fonts.ready`, and two animation frames before
`Page.captureScreenshot` with `captureBeyondViewport: false`. The selected
halt/chws web font reported `loaded`; no HTTP resource requests failed.
Compare the full screenshots with zero tolerance. The reported pixel counts
were obtained from ImageMagick's difference image after converting it to
grayscale and thresholding at zero; its HDRI `AE` metric is fractional and
was not used as a pixel count.

Reproduce the Raikiri check with the pinned WPT fonts available at
`target/wpt` (created by `scripts/wpt/fetch.sh`):

```sh
cargo run --locked -p raikiri-wpt --bin run-baseline-report -- \
  --wpt-root target/wpt --strict \
  --only 'css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html' \
  --only 'css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html?class=halt,htb' \
  --only 'css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html?class=chws,htb' \
  --only 'css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html?class=halt,vrl' \
  --only 'css/css-text/text-spacing-trim/text-spacing-trim-trim-all-001.html?class=chws,vrl' \
  --only 'css/css-backgrounds/first-letter-space-not-selected.html'
```

A missing-font error is an invalid run, not XFAIL evidence. Recheck the
browser version, font loading, and resources on every review. If an exact
Raikiri comparison passes with resources loaded, remove its expected-failure row
and move its exact id to the pass baseline; otherwise update its reason and
review date. Keep an open tracking issue attached to every active exception.
