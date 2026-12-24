#!/usr/bin/env python3
"""Prune obsolete v2.* GitHub Releases while retaining the newest N by SemVer.

Legacy v4.* (and any non-v2.*) releases are never touched. The currently published
tag and any GitHub release marked ``isLatest=true`` are always retained even if
their SemVer falls outside the top N.
"""

from __future__ import annotations

import argparse
from collections.abc import Iterable, Sequence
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


@dataclass(frozen=True)
class ReleaseInfo:
    tag_name: str
    is_latest: bool = False


def select_v2_releases_to_prune(
    all_releases: Sequence[str | ReleaseInfo],
    *,
    current_tag: str = "",
    keep: int = 5,
    latest_tags: Iterable[str] = (),
) -> list[str]:
    """Return obsolete v2.* tags to delete, keeping the newest `keep` by SemVer descending.

    Non-v2.* tags (such as legacy v4.*) are ignored. `current_tag` and every release
    marked `isLatest=true` (via `ReleaseInfo.is_latest` or `latest_tags`) are always
    retained in union with the newest `keep` v2.* releases.
    """
    if keep < 1:
        raise ValueError(f"keep must be >= 1, got {keep}")

    seen: set[str] = set()
    v2_tags: list[str] = []
    protected: set[str] = set()
    for entry in all_releases:
        if isinstance(entry, ReleaseInfo):
            tag = entry.tag_name.strip()
            if entry.is_latest and tag:
                protected.add(tag)
        else:
            tag = str(entry).strip()
        if not tag or tag in seen:
            continue
        seen.add(tag)
        if tag.startswith("v2."):
            v2_tags.append(tag)

    for raw in latest_tags:
        t = raw.strip()
        if t:
            protected.add(t)

    cur = current_tag.strip()
    if cur:
        protected.add(cur)

    v2_sorted = sorted(v2_tags, key=parse_semver_key, reverse=True)
    retained = set(v2_sorted[:keep]) | protected

    return [tag for tag in v2_sorted if tag not in retained]


def parse_release_list_json(raw_json: str) -> list[ReleaseInfo]:
    items = json.loads(raw_json or "[]")
    releases: list[ReleaseInfo] = []
    for item in items:
        if not isinstance(item, dict):
            continue
        tag = str(item.get("tagName") or "").strip()
        if not tag:
            continue
        releases.append(ReleaseInfo(tag_name=tag, is_latest=bool(item.get("isLatest"))))
    return releases


def list_releases(repo: str, *, limit: int = 100) -> list[ReleaseInfo]:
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
            "tagName,isLatest",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    return parse_release_list_json(proc.stdout)


def list_release_tags(repo: str, *, limit: int = 100) -> list[str]:
    return [rel.tag_name for rel in list_releases(repo, limit=limit)]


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

    all_releases = list_releases(args.repo)
    to_prune = select_v2_releases_to_prune(all_releases, current_tag=args.current_tag, keep=args.keep)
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
