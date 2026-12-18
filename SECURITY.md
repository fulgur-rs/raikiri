# Security policy

## Supported versions

Raikiri is pre-1.0. Security fixes go into the latest release of each
published crate only; older versions are not patched.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub:
**Security → Report a vulnerability** on
<https://github.com/fulgur-rs/raikiri/security/advisories/new>.
Do not open a public issue for a vulnerability.

Include the affected crate and version, a minimal input (HTML, CSS, SVG,
font or image) that reproduces the problem, and what you observed (crash,
time, memory). We aim to acknowledge a report within a week.

## Scope

Raikiri parses, styles, lays out and paints documents that may come from
untrusted sources. The following are treated as security issues:

- A panic, abort, stack overflow or undefined behavior caused by input.
- Time or memory use that grows without bound, or far beyond the size of the
  input, while the limits in `RenderLimits`, `ResourceLimits` and the other
  `*Limits` types are left at their defaults.
- A resource load that bypasses the `ResourcePolicy` or the network and
  file access the embedding application configured.
- A RustSec advisory that affects a dependency of a published crate.

Setting a limit to `None` (unlimited) or installing a permissive
`ResourcePolicy` is the embedding application's decision; problems that
appear only under such settings are bugs, not vulnerabilities.

## How dependencies and workflows are checked

- `cargo-deny` (`deny.toml`, `.github/workflows/deny.yml`) checks RustSec
  advisories, yanked crates, licenses and dependency sources on pull requests
  that change dependencies, on every push to `main` and weekly.
- `zizmor` (`.github/workflows/workflow-audit.yml`) audits the GitHub Actions
  workflows. Actions are pinned to commit SHAs and Dependabot updates them.
