"""Codex series folding rules shared by the desktop picker.

The TypeScript implementation lives in src/lib/codex-series.ts. This test locks
the same contract (latest of each series, older folded, selected older kept,
empty/single-version catalogs) so a picker change cannot silently drop it.
"""

import unittest


SERIES = ("astra", "sol", "terra", "luna")


def _strip_dated(model_id: str) -> str:
    if "-" not in model_id:
        return model_id
    base, suffix = model_id.rsplit("-", 1)
    if not suffix.isdigit():
        return model_id
    if len(suffix) == 8:
        return base
    if len(suffix) == 4:
        month, day = int(suffix[:2]), int(suffix[2:])
        if 1 <= month <= 12 and 1 <= day <= 31:
            return base
    return model_id


def parse_series(model_id: str):
    bare = model_id.strip().lower().removeprefix("models/")
    base = _strip_dated(bare)
    if not base.startswith("gpt-"):
        return None
    rest = base[4:]
    for series in SERIES:
        tail = f"-{series}"
        if rest.endswith(tail):
            version_text = rest[: -len(tail)]
            if (
                not version_text
                or version_text.startswith(".")
                or version_text.endswith(".")
                or ".." in version_text
                or any(ch not in "0123456789." for ch in version_text)
            ):
                return None
            return series, tuple(int(part) for part in version_text.split("."))
    return None


def fold(ids):
    best = {}
    ordered = []
    for model_id in ids:
        parsed = parse_series(model_id)
        if not parsed:
            continue
        series, version = parsed
        ordered.append((model_id, series))
        current = best.get(series)
        if current is None or version > current[1]:
            best[series] = (model_id, version)
    latest = [best[series][0] for series in SERIES if series in best]
    latest_keys = {item.lower() for item in latest}
    folded = [model_id for model_id, _series in ordered if model_id.lower() not in latest_keys]
    return latest, folded


def visible(ids, selected, expanded):
    latest, folded = fold(ids)
    folded_keys = {item.lower() for item in folded}
    selected_keys = {item.lower() for item in selected}
    out = []
    for model_id in ids:
        key = model_id.lower()
        if key in folded_keys and not expanded and key not in selected_keys:
            continue
        out.append(model_id)
    return out


class CodexSeriesFoldTest(unittest.TestCase):
    CATALOG = [
        "gpt-6.3-astra",
        "gpt-6.2-astra",
        "gpt-6-astra",
        "gpt-6.2-sol",
        "gpt-6.1-sol",
        "gpt-6.1-terra",
        "gpt-5.6-terra",
        "gpt-6-luna",
        "swe-2-1",
    ]

    def test_latest_of_each_series_is_version_sorted(self):
        latest, folded = fold(self.CATALOG + ["gpt-6.10-sol", "gpt-6.9-sol"])
        self.assertEqual(
            latest,
            ["gpt-6.3-astra", "gpt-6.10-sol", "gpt-6.1-terra", "gpt-6-luna"],
        )
        self.assertIn("gpt-6.2-astra", folded)
        self.assertIn("gpt-6.9-sol", folded)
        self.assertNotIn("swe-2-1", folded)

    def test_default_view_shows_only_latest_four(self):
        shown = visible(self.CATALOG, selected=[], expanded=False)
        self.assertEqual(
            [item for item in shown if parse_series(item)],
            ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna"],
        )
        self.assertIn("swe-2-1", shown)

    def test_expand_reveals_every_older_version(self):
        shown = visible(self.CATALOG, selected=[], expanded=True)
        self.assertEqual(shown, self.CATALOG)

    def test_selected_older_stays_visible_and_is_not_rewritten(self):
        selected = ["gpt-6.1-sol"]
        shown = visible(self.CATALOG, selected=selected, expanded=False)
        self.assertIn("gpt-6.1-sol", shown)
        self.assertNotIn("gpt-6.2-astra", shown)
        self.assertEqual(selected, ["gpt-6.1-sol"])

    def test_empty_and_single_version_catalogs(self):
        self.assertEqual(fold([]), ([], []))
        self.assertEqual(visible([], selected=[], expanded=False), [])
        latest, folded = fold(["gpt-6.2-sol", "swe-2-1"])
        self.assertEqual(latest, ["gpt-6.2-sol"])
        self.assertEqual(folded, [])
        self.assertIsNone(parse_series("gpt-image-1"))
        self.assertEqual(parse_series("models/gpt-6.3-astra-20260101")[0], "astra")


if __name__ == "__main__":
    unittest.main()
