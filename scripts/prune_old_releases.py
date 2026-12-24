#!/usr/bin/env python3
"""Prune obsolete v2.* GitHub Releases while retaining the newest N by SemVer.

Legacy v4.* (and any non-v2.*) releases are never touched. The currently published
tag is always retained even if its SemVer falls outside the top N.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
import re
import subprocess
import sys

SEMVER_RE = re.compile(
    r"^v?(?P<major>\d+)\.(?P<minor>\d+)\.(?P<patch>\d+)"
    r"(?:-(?P<pre>[0-9A-Za-z.-]+))?"
    r"(?:\+[0-9A-Za-z.-]+)?$"
)


@dataclass(frozen=True)
class _PrePart:
    is_num: bool
    num: int
    text: str

    def __lt__(self, other: _PrePart) -> bool:
        if self.is_num and other.is_num:
            return self.num < other.num
        if self.is_num != other.is_num:
            # Per SemVer 2.0.0: numeric identifiers have lower precedence than non-numeric.
            return self.is_num
        return self.text < other.text


@dataclass(frozen=True)
class _SemverKey:
    valid: bool
    major: int
    minor: int
    patch: int
    is_stable: bool
    pre: tuple[_PrePart, ...]
    raw: str

    def __lt__(self, other: _SemverKey) -> bool:
        if self.valid != other.valid:
            return not self.valid
        if not self.valid:
            return self.raw < other.raw
        if (self.major, self.minor, self.patch) != (other.major, other.minor, other.patch):
            return (self.major, self.minor, self.patch) < (other.major, other.minor, other.patch)
        if self.is_stable != other.is_stable:
            return not self.is_stable
        if self.pre != other.pre:
            return self.pre < other.pre
        return self.raw < other.raw


def parse_semver_key(tag: str) -> _SemverKey:
    m = SEMVER_RE.match(tag.strip())
    if not m:
        return _SemverKey(False, 0, 0, 0, False, (), tag)
    pre_raw = m.group("pre")
    if pre_raw:
        parts: list[_PrePart] = []
        for seg in pre_raw.split("."):
            if seg.isdigit():
                parts.append(_PrePart(True, int(seg), seg))
            else:
                parts.append(_PrePart(False, 0, seg))
        return _SemverKey(
            True,
            int(m.group("major")),
            int(m.group("minor")),
            int(m.group("patch")),
            False,
            tuple(parts),
            tag,
        )
    return _SemverKey(
        True,
        int(m.group("major")),
        int(m.group("minor")),
        int(m.group("patch")),
        True,
        (),
        tag,
    )


def select_v2_releases_to_prune(
    all_tags: list[str],
    *,
    current_tag: str = "",
    keep: int = 5,
) -> list[str]:
    """Return obsolete v2.* tags to delete, keeping the newest `keep` by SemVer descending.

    Non-v2.* tags (such as legacy v4.*) are ignored. `current_tag` is always kept.
    """
    if keep < 1:
        raise ValueError(f"keep must be >= 1, got {keep}")

    seen: set[str] = set()
    v2_tags: list[str] = []
    for raw in all_tags:
        tag = raw.strip()
        if not tag or tag in seen:
            continue
        seen.add(tag)
        if tag.startswith("v2."):
            v2_tags.append(tag)

    v2_sorted = sorted(v2_tags, key=parse_semver_key, reverse=True)
    retained = set(v2_sorted[:keep])
    cur = current_tag.strip()
    if cur:
        retained.add(cur)

    return [tag for tag in v2_sorted if tag not in retained]


def list_release_tags(repo: str, *, limit: int = 100) -> list[str]:
    proc = subprocess.run(
        [
            "gh",
            "release",
            "list",
            "-R",
            repo,
            "--limit",
            str(limit),
            "--json",
            "tagName",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    items = json.loads(proc.stdout or "[]")
    return [str(item.get("tagName") or "") for item in items if isinstance(item, dict)]


def delete_release_tag(repo: str, tag: str) -> None:
    subprocess.run(
        ["gh", "release", "delete", tag, "-R", repo, "--yes"],
        check=False,
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True, help="GitHub repository owner/name")
    parser.add_argument("--current-tag", default="", help="Currently published release tag (always kept)")
    parser.add_argument("--keep", type=int, default=5, help="Number of newest v2.* releases to keep (default: 5)")
    parser.add_argument("--dry-run", action="store_true", help="Print tags that would be pruned without deleting")
    args = parser.parse_args(argv)

    all_tags = list_release_tags(args.repo)
    to_prune = select_v2_releases_to_prune(all_tags, current_tag=args.current_tag, keep=args.keep)
    if not to_prune:
        print(f"No obsolete v2.* releases to prune (keeping latest {args.keep}).")
        return 0

    for old_tag in to_prune:
        if args.dry_run:
            print(f"[dry-run] Would prune obsolete v2 release: {old_tag}")
        else:
            print(f"Pruning obsolete v2 release: {old_tag}")
            delete_release_tag(args.repo, old_tag)
    return 0


if __name__ == "__main__":
    sys.exit(main())
