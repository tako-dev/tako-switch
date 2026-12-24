#!/usr/bin/env python3
"""Unit tests for scripts/push_manifest_commit.py using real local git repos."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT_PATH = Path(__file__).resolve().parent / "push_manifest_commit.py"
SPEC = importlib.util.spec_from_file_location("push_manifest_commit", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


def _git(cwd: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=str(cwd),
        text=True,
        capture_output=True,
        check=True,
    )
    return proc.stdout.strip()


class PushManifestCommitTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.remote = self.root / "remote.git"
        self.seed = self.root / "seed"
        self.remote.mkdir()
        _git(self.remote, "init", "--bare", "--initial-branch=main")
        _git(self.root, "clone", str(self.remote), str(self.seed))
        _git(self.seed, "config", "user.name", "seed-bot")
        _git(self.seed, "config", "user.email", "seed@example.com")

        (self.seed / "manifest" / "agy-cli" / "manifests").mkdir(parents=True)
        (self.seed / "manifest" / "manifest.json").write_text('{"version":"1.0.0"}\n', encoding="utf-8")
        (self.seed / "manifest" / "manifest-canary.json").write_text('{"canary":"1.0.0"}\n', encoding="utf-8")
        (self.seed / "package.json").write_text('{"version":"2.4.28"}\n', encoding="utf-8")
        _git(self.seed, "add", ".")
        _git(self.seed, "commit", "-m", "chore: initial commit")
        _git(self.seed, "push", "-u", "origin", "main")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def _clone(self, name: str, *, depth: int | None = None, branch: str | None = None) -> Path:
        target = self.root / name
        cmd = ["clone"]
        if depth is not None:
            cmd.extend(["--depth", str(depth)])
        if branch is not None:
            cmd.extend(["--branch", branch])
        # Use file:// URI so --depth actually creates a shallow clone.
        cmd.extend([self.remote.as_uri(), str(target)])
        _git(self.root, *cmd)
        return target

    def _push_unrelated_commit_to_remote(
        self,
        rel_path: str,
        content: str,
        msg: str,
        *,
        branch: str = "main",
    ) -> str:
        _git(self.seed, "checkout", branch)
        _git(self.seed, "pull", "--rebase", "origin", branch)
        target = self.seed / rel_path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
        _git(self.seed, "add", rel_path)
        _git(self.seed, "commit", "-m", msg)
        _git(self.seed, "push", "origin", branch)
        return _git(self.seed, "rev-parse", "HEAD")

    def test_no_changes_exits_cleanly_without_commit(self) -> None:
        runner = self._clone("runner-noop")
        before = _git(runner, "rev-parse", "HEAD")
        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json", "manifest/agy-cli/manifests"],
            message="chore(manifest): noop [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)
        self.assertEqual(_git(runner, "rev-parse", "HEAD"), before)

    def test_normal_commit_and_untracked_file_push(self) -> None:
        runner = self._clone("runner-normal")
        (runner / "manifest" / "manifest.json").write_text('{"version":"1.0.1"}\n', encoding="utf-8")
        agy_dir = runner / "manifest" / "agy-cli" / "manifests"
        agy_dir.mkdir(parents=True, exist_ok=True)
        (agy_dir / "index.json").write_text('{"cli":"1.6.4"}\n', encoding="utf-8")

        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json", "manifest/agy-cli/manifests"],
            message="chore(manifest): mirror approved pinned versions [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)

        verifier = self._clone("verify-normal")
        self.assertIn("1.0.1", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))
        self.assertIn("1.6.4", (verifier / "manifest" / "agy-cli" / "manifests" / "index.json").read_text(encoding="utf-8"))

    def test_shallow_clone_rebases_over_concurrent_unrelated_commits(self) -> None:
        """Reproduces the e6c427d Managed Desktop Release Pipeline fetch-first failure."""
        runner = self._clone("runner-shallow", depth=1)
        self.assertEqual(_git(runner, "rev-parse", "--is-shallow-repository"), "true")

        # While the 30-min mirror job runs, multiple unrelated PRs merge to main.
        self._push_unrelated_commit_to_remote("package.json", '{"version":"2.4.29"}\n', "chore(release): bump version to v2.4.29 (#142)")
        self._push_unrelated_commit_to_remote("CHANGELOG.md", "## v2.4.29\n", "docs(changelog): update v2.4.29 (#143)")

        # Mirror job finishes and updates manifest.json + new agy-cli manifest.
        (runner / "manifest" / "manifest.json").write_text('{"version":"2.43.1"}\n', encoding="utf-8")
        agy_dir = runner / "manifest" / "agy-cli" / "manifests"
        agy_dir.mkdir(parents=True, exist_ok=True)
        (agy_dir / "index.json").write_text('{"cli":"1.6.3"}\n', encoding="utf-8")

        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json", "manifest/agy-cli/manifests"],
            message="chore(manifest): mirror approved pinned versions [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)

        verifier = self._clone("verify-shallow")
        self.assertIn("2.4.29", (verifier / "package.json").read_text(encoding="utf-8"))
        self.assertIn("v2.4.29", (verifier / "CHANGELOG.md").read_text(encoding="utf-8"))
        self.assertIn("2.43.1", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))
        self.assertIn("1.6.3", (verifier / "manifest" / "agy-cli" / "manifests" / "index.json").read_text(encoding="utf-8"))

    def test_feature_branch_pushes_to_itself_and_never_touches_main(self) -> None:
        """Non-main workflow_dispatch must never push unreviewed feature commits into refs/heads/main."""
        main_before = _git(self.remote, "rev-parse", "refs/heads/main")

        # Create a feature branch with an unreviewed commit on the remote.
        _git(self.seed, "checkout", "-b", "feat/unreviewed-experiment")
        (self.seed / "UNREVIEWED.txt").write_text("do not merge to main\n", encoding="utf-8")
        _git(self.seed, "add", "UNREVIEWED.txt")
        _git(self.seed, "commit", "-m", "wip: unreviewed feature")
        _git(self.seed, "push", "-u", "origin", "feat/unreviewed-experiment")
        _git(self.seed, "checkout", "main")

        # Shallow clone the feature branch, advance it concurrently, and push manifest update without --branch.
        runner = self._clone("runner-feature", depth=1, branch="feat/unreviewed-experiment")
        self._push_unrelated_commit_to_remote(
            "FEATURE_NOTE.md",
            "concurrent feature update\n",
            "docs: concurrent commit on feature branch",
            branch="feat/unreviewed-experiment",
        )
        _git(self.seed, "checkout", "main")

        (runner / "manifest" / "manifest.json").write_text('{"version":"feature-test"}\n', encoding="utf-8")
        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json"],
            message="chore(manifest): mirror on feature branch [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)

        # main MUST remain untouched.
        self.assertEqual(_git(self.remote, "rev-parse", "refs/heads/main"), main_before)

        verifier = self._clone("verify-feature", branch="feat/unreviewed-experiment")
        self.assertTrue((verifier / "UNREVIEWED.txt").exists())
        self.assertTrue((verifier / "FEATURE_NOTE.md").exists())
        self.assertIn("feature-test", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))

    def test_detached_head_fails_loudly_without_explicit_branch(self) -> None:
        runner = self._clone("runner-detached")
        _git(runner, "checkout", "--detach", "HEAD")
        (runner / "manifest" / "manifest.json").write_text('{"version":"detached"}\n', encoding="utf-8")
        with self.assertRaises(RuntimeError) as ctx:
            MOD.commit_and_push_manifests(
                paths=["manifest/manifest.json"],
                message="chore(manifest): should fail on detached HEAD [skip ci]",
                retry_delay=0.0,
                cwd=runner,
            )
        self.assertIn("--branch", str(ctx.exception))

    def test_autostash_preserves_unstaged_non_target_files_during_rebase(self) -> None:
        """Matches mirror-canary, where render-manifest may dirty manifest.json while only manifest-canary.json is committed."""
        runner = self._clone("runner-canary", depth=1)
        self._push_unrelated_commit_to_remote("package.json", '{"version":"2.4.30"}\n', "chore(release): bump v2.4.30")

        (runner / "manifest" / "manifest.json").write_text('{"dirty_side_effect":true}\n', encoding="utf-8")
        (runner / "manifest" / "manifest-canary.json").write_text('{"canary":"2.44.0"}\n', encoding="utf-8")

        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest-canary.json"],
            message="chore(manifest): mirror canary channel [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)

        verifier = self._clone("verify-canary")
        self.assertIn("2.44.0", (verifier / "manifest" / "manifest-canary.json").read_text(encoding="utf-8"))
        # Non-target manifest.json must NOT have been committed to remote.
        self.assertIn("1.0.0", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))

    def test_conflict_on_same_manifest_aborts_cleanly_without_overwriting_remote(self) -> None:
        runner = self._clone("runner-conflict", depth=1)
        remote_head = self._push_unrelated_commit_to_remote(
            "manifest/manifest.json",
            '{"version":"remote-newer"}\n',
            "chore(manifest): concurrent remote manifest edit",
        )

        (runner / "manifest" / "manifest.json").write_text('{"version":"local-stale"}\n', encoding="utf-8")

        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json"],
            message="chore(manifest): mirror approved pinned versions [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 1)

        # Remote must remain untouched at remote_head, and runner must not be left mid-rebase.
        self.assertEqual(_git(self.remote, "rev-parse", "refs/heads/main"), remote_head)
        self.assertFalse((runner / ".git" / "rebase-merge").exists())
        self.assertFalse((runner / ".git" / "rebase-apply").exists())

    def test_identical_remote_change_exits_zero_idempotently(self) -> None:
        runner = self._clone("runner-idem", depth=1)
        self._push_unrelated_commit_to_remote(
            "manifest/manifest.json",
            '{"version":"2.43.1"}\n',
            "chore(manifest): already pushed identical update",
        )

        (runner / "manifest" / "manifest.json").write_text('{"version":"2.43.1"}\n', encoding="utf-8")

        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json"],
            message="chore(manifest): mirror approved pinned versions [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)

    def test_missing_optional_dir_does_not_block_commit(self) -> None:
        runner = self._clone("runner-missing-dir")
        (runner / "manifest" / "manifest.json").write_text('{"version":"1.0.2"}\n', encoding="utf-8")
        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json", "manifest/agy-cli/manifests"],
            message="chore(manifest): mirror with absent optional dir [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)
        verifier = self._clone("verify-missing-dir")
        self.assertIn("1.0.2", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))

    def test_empty_untracked_optional_dir_commits_staged_files_cleanly(self) -> None:
        """An empty untracked directory in --paths must not crash git commit with pathspec error."""
        runner = self._clone("runner-empty-dir")
        (runner / "manifest" / "agy-cli" / "manifests").mkdir(parents=True, exist_ok=True)
        (runner / "manifest" / "manifest.json").write_text('{"version":"1.0.3"}\n', encoding="utf-8")
        rc = MOD.commit_and_push_manifests(
            paths=["manifest/manifest.json", "manifest/agy-cli/manifests"],
            message="chore(manifest): mirror with empty untracked dir [skip ci]",
            retry_delay=0.0,
            cwd=runner,
        )
        self.assertEqual(rc, 0)
        verifier = self._clone("verify-empty-dir")
        self.assertIn("1.0.3", (verifier / "manifest" / "manifest.json").read_text(encoding="utf-8"))

    def test_non_fast_forward_error_classifier(self) -> None:
        self.assertTrue(MOD.is_non_fast_forward_error("! [rejected] main -> main (fetch first)"))
        self.assertTrue(MOD.is_non_fast_forward_error("error: failed to push some refs\nhint: Updates were rejected (non-fast-forward)"))
        # Commit SHA or temp repo path containing "403" must NOT be misclassified as HTTP 403.
        self.assertTrue(
            MOD.is_non_fast_forward_error(
                "error: cannot lock ref 'refs/heads/main': is at a403bc9 but expected 1234567"
            )
        )
        self.assertTrue(
            MOD.is_non_fast_forward_error(
                "To /tmp/runner-403-test/remote.git\n ! [rejected] main -> main (fetch first)"
            )
        )
        self.assertFalse(MOD.is_non_fast_forward_error("fatal: Authentication failed for 'https://github.com/...'"))
        self.assertFalse(MOD.is_non_fast_forward_error("remote: error: GH006: Protected branch update failed"))
        self.assertFalse(MOD.is_non_fast_forward_error("remote: Permission to tako-dev/tako-switch.git denied (403)"))
        self.assertFalse(MOD.is_non_fast_forward_error("fatal: unable to access 'https://github.com/...': The requested URL returned error: 403"))
        self.assertFalse(MOD.is_non_fast_forward_error("error: RPC failed; HTTP 403 curl 22"))


if __name__ == "__main__":
    unittest.main()
