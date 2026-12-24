from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import unittest
from unittest import mock

SPEC = importlib.util.spec_from_file_location(
    "prune_old_releases",
    Path(__file__).resolve().parent / "prune_old_releases.py",
)
assert SPEC and SPEC.loader
mod = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = mod
SPEC.loader.exec_module(mod)


class PruneOldReleasesTests(unittest.TestCase):
    def test_retains_five_newest_v2_by_semver_descending_and_ignores_v4(self) -> None:
        tags = [
            "v4.1.0",
            "v4.0.0",
            "v2.4.8",
            "v2.4.9",
            "v2.4.10",
            "v2.4.25",
            "v2.4.26",
            "v2.4.27",
            "v2.4.28",
            "v2.4.28-rc.1",
            "v1.9.9",
        ]
        pruned = mod.select_v2_releases_to_prune(tags, current_tag="v2.4.28", keep=5)
        # Top 5 by semver descending: v2.4.28, v2.4.28-rc.1, v2.4.27, v2.4.26, v2.4.25
        self.assertEqual(pruned, ["v2.4.10", "v2.4.9", "v2.4.8"])

    def test_always_protects_current_tag_even_if_older_semver(self) -> None:
        tags = [
            "v2.4.24",
            "v2.4.25",
            "v2.4.26",
            "v2.4.27",
            "v2.4.28",
            "v2.4.29",
            "v2.4.23",
        ]
        pruned = mod.select_v2_releases_to_prune(tags, current_tag="v2.4.23", keep=5)
        self.assertEqual(pruned, ["v2.4.24"])

    def test_five_or_fewer_v2_releases_prunes_nothing(self) -> None:
        tags = ["v2.4.24", "v2.4.25", "v2.4.26", "v2.4.27", "v2.4.28", "v4.2.0"]
        self.assertEqual(mod.select_v2_releases_to_prune(tags, current_tag="v2.4.28", keep=5), [])

    def test_semver_ordering_handles_numeric_vs_alpha_prerelease(self) -> None:
        tags = [
            "v2.5.0-alpha.2",
            "v2.5.0-alpha.10",
            "v2.5.0-1",
            "v2.5.0-beta.1",
            "v2.5.0",
            "v2.4.99",
            "v2.4.100",
        ]
        pruned = mod.select_v2_releases_to_prune(tags, current_tag="v2.5.0", keep=5)
        # Order desc: v2.5.0, v2.5.0-beta.1, v2.5.0-alpha.10, v2.5.0-alpha.2, v2.5.0-1, v2.4.100, v2.4.99
        self.assertEqual(pruned, ["v2.4.100", "v2.4.99"])

    def test_protects_is_latest_release_even_after_five_staged_candidates(self) -> None:
        # Scenario: v2.4.28 is the active production `isLatest=true` release, while
        # 5 newer `promote_latest=false` RC / staged candidates were published above it.
        releases = [
            mod.ReleaseInfo("v2.4.29-rc.5", is_latest=False),
            mod.ReleaseInfo("v2.4.29-rc.4", is_latest=False),
            mod.ReleaseInfo("v2.4.29-rc.3", is_latest=False),
            mod.ReleaseInfo("v2.4.29-rc.2", is_latest=False),
            mod.ReleaseInfo("v2.4.29-rc.1", is_latest=False),
            mod.ReleaseInfo("v2.4.28", is_latest=True),
            mod.ReleaseInfo("v2.4.27", is_latest=False),
            mod.ReleaseInfo("v4.1.0", is_latest=False),
        ]
        pruned = mod.select_v2_releases_to_prune(
            releases,
            current_tag="v2.4.29-rc.5",
            keep=5,
        )
        # Top 5 (rc.5..rc.1) U {current_tag} U {isLatest=v2.4.28} are retained; only v2.4.27 is pruned.
        self.assertEqual(pruned, ["v2.4.27"])

    def test_protects_union_of_top_keep_current_tag_and_latest_tags(self) -> None:
        tags = [
            "v2.4.30",
            "v2.4.29",
            "v2.4.28",
            "v2.4.27",
            "v2.4.26",
            "v2.4.25",
            "v2.4.24",
            "v2.4.23",
        ]
        pruned = mod.select_v2_releases_to_prune(
            tags,
            current_tag="v2.4.24",
            keep=5,
            latest_tags=["v2.4.25"],
        )
        # Top 5 (v2.4.30..v2.4.26) + current_tag (v2.4.24) + latest_tags (v2.4.25) retained.
        self.assertEqual(pruned, ["v2.4.23"])

    def test_list_releases_queries_tag_name_and_is_latest_fields(self) -> None:
        fake_proc = mock.Mock(
            stdout='[{"tagName":"v2.4.29-rc.1","isLatest":false},{"tagName":"v2.4.28","isLatest":true}]'
        )
        with mock.patch.object(mod.subprocess, "run", return_value=fake_proc) as run_mock:
            releases = mod.list_releases("tako-dev/tako-switch", limit=50)

        cmd = run_mock.call_args.args[0]
        self.assertIn("--json", cmd)
        json_arg = cmd[cmd.index("--json") + 1]
        self.assertEqual(json_arg, "tagName,isLatest")
        self.assertEqual(
            releases,
            [
                mod.ReleaseInfo("v2.4.29-rc.1", is_latest=False),
                mod.ReleaseInfo("v2.4.28", is_latest=True),
            ],
        )

    def test_main_deletes_only_selected_tags_and_preserves_is_latest(self) -> None:
        deleted: list[tuple[str, str]] = []
        with mock.patch.object(
            mod,
            "list_releases",
            return_value=[
                mod.ReleaseInfo("v2.4.29-rc.5", is_latest=False),
                mod.ReleaseInfo("v2.4.29-rc.4", is_latest=False),
                mod.ReleaseInfo("v2.4.29-rc.3", is_latest=False),
                mod.ReleaseInfo("v2.4.29-rc.2", is_latest=False),
                mod.ReleaseInfo("v2.4.29-rc.1", is_latest=False),
                mod.ReleaseInfo("v2.4.28", is_latest=True),
                mod.ReleaseInfo("v2.4.23", is_latest=False),
                mod.ReleaseInfo("v4.0.1", is_latest=False),
            ],
        ):
            with mock.patch.object(
                mod,
                "delete_release_tag",
                side_effect=lambda repo, tag: deleted.append((repo, tag)),
            ):
                rc = mod.main(
                    ["--repo", "tako-dev/tako-switch", "--current-tag", "v2.4.29-rc.5", "--keep", "5"]
                )
        self.assertEqual(rc, 0)
        self.assertEqual(deleted, [("tako-dev/tako-switch", "v2.4.23")])


if __name__ == "__main__":
    unittest.main()
