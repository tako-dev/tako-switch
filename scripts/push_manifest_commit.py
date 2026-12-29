#!/usr/bin/env python3
"""Commit and push manifest changes with fetch/rebase retry on non-fast-forward race.

Long-running mirror jobs in `.github/workflows/sync-manifest.yml` can take 20-240
minutes to upload desktop installers to R2 / DogeCloud OSS. During that window,
unrelated PRs (e.g. release version bumps) frequently merge into `main`, causing
a bare `git push` to fail with `! [rejected] main -> main (fetch first)`.

This helper:
  1. Resolves the target branch from `--branch` or the currently checked-out
     branch via `git symbolic-ref --short HEAD` (never silently defaulting a
     feature branch or detached HEAD onto `main`).
  2. Stages only the explicitly specified manifest paths and commits only the
     actual staged files reported by `git diff --cached --name-only -z`.
  3. Pushes to `<remote> HEAD:refs/heads/<branch>`.
  4. On non-fast-forward rejection, fetches the latest remote branch (unshallowing
     on demand for `actions/checkout` depth=1 clones), runs `git rebase --autostash`,
     and retries push up to `--max-attempts` times.
  5. Aborts the rebase and fails loudly if a genuine merge conflict occurs on the
     manifest files (never force-pushes or overwrites remote manifest edits).
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from pathlib import Path
from typing import Sequence


NON_FAST_FORWARD_MARKERS = (
    "non-fast-forward",
    "fetch first",
    "stale info",
    "cannot lock ref",
    "[rejected]",
)

NON_RETRYABLE_AUTH_MARKERS = (
    "permission",
    "authentication failed",
    "protected branch",
    "http 403",
    "(403)",
    "returned error: 403",
    "status 403",
    "error 403",
)


def _run_git(
    args: Sequence[str],
    *,
    cwd: Path | None = None,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        ["git", *args],
        cwd=str(cwd) if cwd is not None else None,
        text=True,
        capture_output=True,
    )
    if check and proc.returncode != 0:
        detail = (proc.stderr or proc.stdout or "").strip()
        raise RuntimeError(f"git {' '.join(args)} failed (exit {proc.returncode}): {detail}")
    return proc


def is_non_fast_forward_error(output: str) -> bool:
    lowered = output.lower()
    if any(marker in lowered for marker in NON_RETRYABLE_AUTH_MARKERS):
        return False
    return any(marker in lowered for marker in NON_FAST_FORWARD_MARKERS)


def has_path_changes(paths: Sequence[str], *, cwd: Path | None = None) -> bool:
    proc = _run_git(["status", "--porcelain", "-uall", "--", *paths], cwd=cwd)
    return bool(proc.stdout.strip())


def resolve_target_branch(branch: str | None, *, cwd: Path | None = None) -> str:
    if branch is not None:
        cleaned = branch.strip()
        if not cleaned:
            raise ValueError("--branch must not be empty")
        return cleaned
    proc = _run_git(["symbolic-ref", "--short", "HEAD"], cwd=cwd, check=False)
    if proc.returncode != 0 or not proc.stdout.strip():
        detail = (proc.stderr or proc.stdout or "detached HEAD").strip()
        raise RuntimeError(
            f"cannot resolve target branch from HEAD ({detail}); pass --branch explicitly"
        )
    return proc.stdout.strip()


def _is_shallow_repo(*, cwd: Path | None = None) -> bool:
    proc = _run_git(["rev-parse", "--is-shallow-repository"], cwd=cwd, check=False)
    return proc.returncode == 0 and proc.stdout.strip().lower() == "true"


def _fetch_remote_branch(remote: str, branch: str, *, cwd: Path | None = None) -> None:
    if _is_shallow_repo(cwd=cwd):
        print(f"[push-manifest] shallow clone detected; unshallowing from {remote}...", flush=True)
        unshallow = _run_git(["fetch", "--unshallow", remote], cwd=cwd, check=False)
        if unshallow.returncode != 0:
            detail = (unshallow.stderr or unshallow.stdout or "").strip()
            print(
                f"[push-manifest] --unshallow returned {unshallow.returncode} ({detail}); "
                "continuing with explicit branch fetch",
                flush=True,
            )
    _run_git(
        ["fetch", remote, f"+refs/heads/{branch}:refs/remotes/{remote}/{branch}"],
        cwd=cwd,
    )


def commit_and_push_manifests(
    *,
    paths: Sequence[str],
    message: str,
    remote: str = "origin",
    branch: str | None = None,
    user_name: str = "tako-bot",
    user_email: str = "bot@shiroha.tech",
    max_attempts: int = 5,
    retry_delay: float = 2.0,
    no_change_message: str = "No manifest changes to commit.",
    cwd: Path | None = None,
) -> int:
    if not paths:
        raise ValueError("paths must not be empty")
    if max_attempts < 1:
        raise ValueError("max_attempts must be >= 1")

    target_branch = resolve_target_branch(branch, cwd=cwd)

    if not has_path_changes(paths, cwd=cwd):
        print(no_change_message, flush=True)
        return 0

    _run_git(["config", "user.name", user_name], cwd=cwd)
    _run_git(["config", "user.email", user_email], cwd=cwd)

    repo_root = cwd if cwd is not None else Path.cwd()
    tracked_out = _run_git(["ls-files", "--", *paths], cwd=cwd).stdout.splitlines()
    tracked_set = set(tracked_out)
    active_paths = [
        p
        for p in paths
        if (repo_root / p).exists()
        or p in tracked_set
        or any(t.startswith(p.rstrip("/") + "/") for t in tracked_set)
    ]
    if not active_paths:
        print(no_change_message, flush=True)
        return 0

    _run_git(["add", "--", *active_paths], cwd=cwd)

    staged_raw = _run_git(
        ["diff", "--cached", "--name-only", "-z", "--", *active_paths],
        cwd=cwd,
    ).stdout
    staged_paths = [p for p in staged_raw.split("\0") if p]
    if not staged_paths:
        print(no_change_message, flush=True)
        return 0

    _run_git(["commit", "-m", message, "--", *staged_paths], cwd=cwd)
    head_sha = _run_git(["rev-parse", "--short", "HEAD"], cwd=cwd).stdout.strip()
    print(f"[push-manifest] created commit {head_sha}: {message}", flush=True)

    remote_ref = f"refs/remotes/{remote}/{target_branch}"
    for attempt in range(1, max_attempts + 1):
        push_proc = _run_git(
            ["push", remote, f"HEAD:refs/heads/{target_branch}"],
            cwd=cwd,
            check=False,
        )
        if push_proc.returncode == 0:
            pushed_sha = _run_git(["rev-parse", "--short", "HEAD"], cwd=cwd).stdout.strip()
            print(
                f"[push-manifest] pushed {pushed_sha} to {remote}/{target_branch} "
                f"(attempt {attempt}/{max_attempts})",
                flush=True,
            )
            return 0

        combined_err = "\n".join(part for part in (push_proc.stdout, push_proc.stderr) if part).strip()
        if not is_non_fast_forward_error(combined_err):
            print(
                f"[push-manifest] push failed with non-retryable error:\n{combined_err}",
                file=sys.stderr,
                flush=True,
            )
            return 1

        if attempt >= max_attempts:
            print(
                f"[push-manifest] push still rejected after {max_attempts} attempts:\n{combined_err}",
                file=sys.stderr,
                flush=True,
            )
            return 1

        print(
            f"[push-manifest] push rejected (attempt {attempt}/{max_attempts}), "
            f"fetching {remote}/{target_branch} and rebasing...",
            flush=True,
        )
        _fetch_remote_branch(remote, target_branch, cwd=cwd)

        rebase_proc = _run_git(
            ["rebase", "--autostash", remote_ref],
            cwd=cwd,
            check=False,
        )
        if rebase_proc.returncode != 0:
            rebase_err = "\n".join(part for part in (rebase_proc.stdout, rebase_proc.stderr) if part).strip()
            _run_git(["rebase", "--abort"], cwd=cwd, check=False)
            print(
                f"[push-manifest] rebase onto {remote}/{target_branch} failed "
                f"(aborted to protect remote changes):\n{rebase_err}",
                file=sys.stderr,
                flush=True,
            )
            return 1

        ahead_proc = _run_git(["rev-list", "--count", f"{remote_ref}..HEAD"], cwd=cwd)
        if ahead_proc.stdout.strip() == "0":
            print(
                f"[push-manifest] {remote}/{target_branch} already contains identical manifest changes; "
                "nothing left to push.",
                flush=True,
            )
            return 0

        if retry_delay > 0:
            time.sleep(retry_delay)

    return 1


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Commit manifest paths and push to branch with rebase retry on non-fast-forward race."
    )
    parser.add_argument("-m", "--message", required=True, help="Git commit message")
    parser.add_argument("--paths", nargs="+", required=True, help="Repo-relative paths to stage and commit")
    parser.add_argument("--remote", default="origin", help="Git remote name (default: origin)")
    parser.add_argument(
        "--branch",
        default=None,
        help="Target remote branch (default: auto-detect current branch via git symbolic-ref --short HEAD)",
    )
    parser.add_argument("--user-name", default="tako-bot", help="Git commit author/committer name")
    parser.add_argument("--user-email", default="bot@shiroha.tech", help="Git commit author/committer email")
    parser.add_argument("--max-attempts", type=int, default=5, help="Maximum push attempts (default: 5)")
    parser.add_argument("--retry-delay", type=float, default=2.0, help="Seconds to wait before retry (default: 2.0)")
    parser.add_argument(
        "--no-change-message",
        default="No manifest changes to commit.",
        help="Message printed when no changes exist in --paths",
    )
    args = parser.parse_args(argv)
    try:
        return commit_and_push_manifests(
            paths=args.paths,
            message=args.message,
            remote=args.remote,
            branch=args.branch,
            user_name=args.user_name,
            user_email=args.user_email,
            max_attempts=args.max_attempts,
            retry_delay=args.retry_delay,
            no_change_message=args.no_change_message,
        )
    except Exception as exc:
        print(f"[push-manifest] fatal error: {exc}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
