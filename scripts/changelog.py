#!/usr/bin/env python3
"""Maintain CHANGELOG.md for the Release PR.

The Release-plz workflow runs these subcommands:

    generate      add the pull requests merged since the last run to the
                  section of the next release
    insert        put that section into CHANGELOG.md under a version heading
    release-body  print the GitHub Release body of a version

and the PR title workflow runs `check-title`.

An entry is the title of a pull request. Its category comes from the
conventional commit type of the title (`fix(style): ...`). Pull requests merged
before titles were checked can lack one; the branch name (`perf/...`) decides
for them.

The section carries a marker comment naming the base tag and the last commit it
covers. A later `generate` starts after that commit and only appends entries:
the text already there is copied as it is, so edits made while reviewing the
Release PR survive, and a deleted entry stays deleted.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

BREAKING = "Breaking changes"
OTHER = "Other"
TYPES = {"feat": "Added", "fix": "Fixed", "perf": "Performance", "revert": OTHER}
CATEGORIES = (BREAKING, "Added", "Fixed", "Performance", OTHER)
# Types that say nothing to a user of the crates, unless marked as breaking.
INTERNAL_TYPES = {"bench", "build", "chore", "ci", "docs", "refactor", "style", "test"}
NO_CHANGES = "No user-visible changes."
CHANGELOG_HEADER = "# Changelog\n\nAll published crates share one version and one changelog.\n"

MARKER_RE = re.compile(r"<!-- changelog: since=(\S+) through=([0-9a-f]{40}) -->")
MERGE_RE = re.compile(r"^Merge pull request #(\d+) from [^/\s]+/(\S+)")
SQUASH_RE = re.compile(r"\(#(\d+)\)$")
TITLE_RE = re.compile(r"^([a-z]+)(?:\(([^)]+)\))?(!)?:\s+(.+)$")
ISSUE_KEY_RE = re.compile(r"\s*\([^()]*\bRAIKIRI-\d+[^()]*\)")
CODE_SPAN_RE = re.compile(r"(`[^`]*`)")
AT_WORD_RE = re.compile(r"(?<![\w`])@[A-Za-z][\w-]*")


def git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def is_ancestor(commit: str, head: str) -> bool:
    result = subprocess.run(
        ["git", "merge-base", "--is-ancestor", commit, head], capture_output=True
    )
    return result.returncode == 0


def latest_release_tag() -> str:
    # The digit keeps raikiri-vrt-v* out.
    tags = git("tag", "--list", "raikiri-v[0-9]*", "--sort=-v:refname").split()
    if not tags:
        sys.exit("no raikiri-v* tag to start from")
    return tags[0]


def marker(since: str, through: str) -> str:
    return f"<!-- changelog: since={since} through={through} -->"


def split_sections(text: str) -> tuple[str, list[tuple[str, str]]]:
    """Split a changelog into its header and (version, body) sections."""
    parts = re.split(r"^## (\S+).*\n?", text, flags=re.M)
    return parts[0], list(zip(parts[1::2], parts[2::2]))


def section_since(text: str, since: str) -> tuple[str, str] | None:
    """The body and last covered commit of the section that starts at `since`."""
    for _, body in split_sections(text)[1]:
        found = MARKER_RE.search(body)
        if found and found[1] == since:
            return body, found[2]
    return None


def visible(body: str) -> str:
    return MARKER_RE.sub("", body).strip()


def parse_log(log: str) -> list[int]:
    """Pull request numbers in a first-parent log of subjects, oldest first."""
    numbers = []
    for subject in log.splitlines():
        if merge := MERGE_RE.match(subject):
            if not merge[2].startswith("release-plz-"):
                numbers.append(int(merge[1]))
        elif squash := SQUASH_RE.search(subject):
            if not subject.startswith("chore: release v"):
                numbers.append(int(squash[1]))
        else:
            print(f"no pull request for commit: {subject}", file=sys.stderr)
    return list(dict.fromkeys(numbers))


def fetch_pull_request(number: int) -> dict:
    return json.loads(
        subprocess.run(
            ["gh", "pr", "view", str(number), "--json", "number,title,headRefName"],
            check=True, stdout=subprocess.PIPE, text=True,
        ).stdout
    )


def parse_title(title: str) -> tuple[str, str | None, bool, str] | None:
    """Type, scope, breaking mark and text of a title with a known type."""
    match = TITLE_RE.match(title.strip())
    if not match or match[1] not in {*TYPES, *INTERNAL_TYPES}:
        return None
    return match[1], match[2], bool(match[3]), match[4]


def clean_text(text: str) -> str:
    """One line without issue keys, comment markers or an `@word` that notifies."""
    text = ISSUE_KEY_RE.sub("", text)
    text = " ".join(text.replace("<!--", "").replace("-->", "").split())
    parts = CODE_SPAN_RE.split(text)
    parts[::2] = [AT_WORD_RE.sub(r"`\g<0>`", part) for part in parts[::2]]
    return "".join(parts)


def entry(pull_request: dict) -> tuple[str, str] | None:
    """The category and bullet of a pull request, or None when it is internal."""
    title = pull_request["title"].strip()
    branch_type = pull_request["headRefName"].split("/")[0]
    kind, scope, breaking, text = parse_title(title) or (branch_type, None, False, title)
    if breaking:
        category = BREAKING
    elif kind in INTERNAL_TYPES:
        return None
    else:
        category = TYPES.get(kind, OTHER)
    prefix = f"**{scope}**: " if scope else ""
    return category, f"- {prefix}{clean_text(text)} (#{pull_request['number']})"


def append_entries(existing: str, new: dict[str, list[str]]) -> str:
    """Add bullets below their category heading and leave other text alone."""
    if not new:
        return existing or NO_CHANGES
    if existing == NO_CHANGES:
        existing = ""
    blocks = [block.strip() for block in re.split(r"^(?=### )", existing, flags=re.M)]
    blocks = [block for block in blocks if block]

    def category(block: str) -> str | None:
        first = block.split("\n", 1)[0]
        return first[4:].strip() if first.startswith("### ") else None

    for rank, name in enumerate(CATEGORIES):
        if name not in new:
            continue
        names = [category(block) for block in blocks]
        if name in names:
            index = names.index(name)
            blocks[index] = "\n".join([blocks[index], *new[name]])
        else:
            later = [i for i, other in enumerate(names) if other in CATEGORIES[rank + 1:]]
            index = later[0] if later else len(blocks)
            blocks.insert(index, "\n".join([f"### {name}", "", *new[name]]))
    return "\n\n".join(blocks)


def insert_section(changelog: str, version: str, section: str) -> str:
    """Put the section first, replacing one with the same version."""
    header, sections = split_sections(changelog or CHANGELOG_HEADER)
    sections = [(name, body) for name, body in sections if name != version]
    sections.insert(0, (version, section))
    return "\n\n".join(
        [header.strip(), *(f"## {name}\n\n{body.strip()}" for name, body in sections)]
    ) + "\n"


def release_body(changelog: str, version: str, crates: list[str]) -> str:
    """The notes of `version`, if there are any, and links to the crates."""
    sections = dict(split_sections(changelog)[1])
    notes = visible(sections.get(version, ""))
    links = "\n".join(
        f"- [{crate}](https://crates.io/crates/{crate}/{version})"
        f" ([docs](https://docs.rs/{crate}/{version}))"
        for crate in crates
    )
    return "\n\n".join(filter(None, [notes, f"### Crates\n\n{links}"])) + "\n"


def published_crates(config: Path) -> list[str]:
    import tomllib

    packages = tomllib.loads(config.read_text())["package"]
    return [package["name"] for package in packages if package.get("publish")]


def command_generate(args) -> int:
    since = latest_release_tag()
    head = git("rev-parse", "HEAD").strip()
    start, existing = since, ""
    if args.previous and args.previous.exists():
        found = section_since(args.previous.read_text(), since)
        if found and is_ancestor(found[1], head):
            existing, start = visible(found[0]), found[1]

    numbers = parse_log(
        git("log", "--first-parent", "--reverse", "--format=%s", f"{start}..{head}")
    )
    print(f"{len(numbers)} new pull requests in {start}..{head}", file=sys.stderr)
    new: dict[str, list[str]] = {}
    for number in numbers:
        if found := entry(fetch_pull_request(number)):
            new.setdefault(found[0], []).append(found[1])
    section = f"{marker(since, head)}\n\n{append_entries(existing, new)}\n"
    args.output.write_text(section)
    print(section)
    return 0


def command_insert(args) -> int:
    current = args.changelog.read_text() if args.changelog.exists() else ""
    args.changelog.write_text(insert_section(current, args.version, args.section.read_text()))
    return 0


def command_release_body(args) -> int:
    changelog = args.changelog.read_text() if args.changelog.exists() else ""
    if args.version not in dict(split_sections(changelog)[1]):
        print(f"::warning::CHANGELOG.md has no section for {args.version}", file=sys.stderr)
    args.output.write_text(
        release_body(changelog, args.version, published_crates(args.config))
    )
    return 0


def command_check_title(args) -> int:
    if parse_title(args.title):
        return 0
    print(
        "::error::The PR title needs a type prefix, for example `fix(style): ...`. "
        f"Listed in the changelog: {', '.join(sorted(TYPES))}. "
        f"Left out: {', '.join(sorted(INTERNAL_TYPES))}. Add `!` for a breaking change."
    )
    return 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    commands = parser.add_subparsers(required=True)

    generate = commands.add_parser("generate")
    generate.add_argument("--previous", type=Path, help="CHANGELOG.md of the open Release PR")
    generate.add_argument("--output", type=Path, required=True)
    generate.set_defaults(run=command_generate)

    insert = commands.add_parser("insert")
    insert.add_argument("--section", type=Path, required=True)
    insert.add_argument("--version", required=True)
    insert.add_argument("--changelog", type=Path, default=Path("CHANGELOG.md"))
    insert.set_defaults(run=command_insert)

    body = commands.add_parser("release-body")
    body.add_argument("--version", required=True)
    body.add_argument("--changelog", type=Path, default=Path("CHANGELOG.md"))
    body.add_argument("--config", type=Path, default=Path("release-plz.toml"))
    body.add_argument("--output", type=Path, required=True)
    body.set_defaults(run=command_release_body)

    title = commands.add_parser("check-title")
    title.add_argument("title")
    title.set_defaults(run=command_check_title)

    args = parser.parse_args()
    return args.run(args)


if __name__ == "__main__":
    sys.exit(main())
