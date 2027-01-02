# Changelog

All published crates share one version and one changelog.

## 0.0.27

<!-- changelog: since=raikiri-v0.0.26 through=9b0f9d5a54c47c7492594aef3ed5e2e3667d2389 -->

### Performance

- **dom**: skip repeated page-break scans in tables without row spans (#2943)
- **dom**: reduce layout cache memory for table cells (#2944)

## 0.0.26

<!-- changelog: since=raikiri-v0.0.25 through=e9b864ba290b59bd3c7faa0f1c71f3c79e01660a -->

### Performance

- **style**: reuse text styles across alternating inline parents (#2923)
- **html**: resume paragraphs with simple emphasis without remeasuring (#2924)
- **dom**: reduce memory for table cells with a single text source (#2926)
- **dom**: reduce memory for paragraphs without boxes or column placements (#2927)
- **dom**: reduce line layout memory for plain paragraphs and table cells (#2928)
- **dom**: allocate column and gap data only for boxes that use it (#2931)
- **dom**: reduce memory for boxes without grid placement or reordered children (#2932)
- **dom**: reduce memory for parsed and cloned nodes without intrinsic size limits (#2933)
- **dom**: reduce layout cache memory for large tables (#2934)
- **dom**: reduce memory for paginated text without fragment clips (#2935)
- **dom**: reduce page fragment memory for tables and inline text (#2936)
- **dom**: reduce memory for text candidates during pagination (#2938)
- **dom**: reduce memory for boxes without cached layout results (#2939)
- **dom**: reduce layout memory by sharing neutral text styles (#2940)
- **dom**: reduce memory for repeated non-atomic inline styles (#2941)
- **dom**: reduce excess memory when projecting page fragments (#2942)

## 0.0.25

<!-- changelog: since=raikiri-v0.0.24 through=f98d889d8305baca41f1cc5978b9a914dc59e2f9 -->

### Fixed

- **pagination**: drop row border spacing at page breaks (#2908)
- **layout**: keep table cell text offsets stable across relayout (#2922)

### Performance

- **layout**: reuse prepared box styles across cells and blocks (#2909)
- **layout**: reuse cell indices for collapsed border resolution (#2912)
- **layout**: reduce memory use for ordinary inline text (#2920)
- **layout**: skip unnecessary table, column and writing mode work (#2921)

## 0.0.24

<!-- changelog: since=raikiri-v0.0.23 through=a032e9b2154802ba194b7cbefdc1813838848537 -->

### Fixed

- **style**: accept two positions on a linear or radial color stop (#2898)
- **layout**: resolve target-counter() and target-counters() (#2900)
- **print**: alternate left and right sizes past the schedule when settling page geometry (#2902)
- **style**: preserve distinct `@font-face` rules within a family (#2907)
- **layout**: break outer table rows between nested table rows (#2910)
- **style**: honor nonzero width attributes on table cells (#2913)
- **layout**: reserve collapsed borders around repeated table headers (#2917)

### Performance

- Measure layout phases in the debug diagnostics harness (#2895)
- Reuse screen paragraphs for unchanged single-text table cells (#2897)
- Reuse unchanged screen paragraphs with inline text and elements (#2901)
- Invalidate retained paragraphs when target counters change (#2903)
- Return the source document's root ID from layout windows (#2905)
- Release the previous layout before resolving target counters again (#2906)
