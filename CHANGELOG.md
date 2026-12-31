# Changelog

All published crates share one version and one changelog.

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
