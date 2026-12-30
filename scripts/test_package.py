"""python -m unittest discover -s scripts -p "test_*.py" """
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package

CARGO = '[workspace]\nmembers = ["core"]\n\n[workspace.package]\nedition = "2021"\nversion = "1.2.3"\n\n[workspace.dependencies]\nserde = { version = "1" }\n'
CHANGELOG = "# Changelog\n\n## [Unreleased]\n\n## [1.2.3] - 2026-01-02\n\n- A new thing.\n\n## [1.2.2] - 2026-01-01\n\n- An old thing.\n"


class Package(unittest.TestCase):
    def tree(self, exe=b"MZ a pretend program", cargo=CARGO, changelog=CHANGELOG):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (root / "dist").mkdir()
        (root / "Cargo.toml").write_text(cargo, encoding="utf-8")
        (root / "CHANGELOG.md").write_text(changelog, encoding="utf-8")
        if exe is not None:
            (root / "dist" / "tool.exe").write_bytes(exe)
        return root

    def test_the_version_is_the_workspace_one_not_a_dependency(self):
        self.assertEqual(package.version(CARGO), "1.2.3")

    def test_a_version_that_is_not_three_numbers_is_refused(self):
        with self.assertRaises(SystemExit):
            package.version(CARGO.replace("1.2.3", "1.2"))

    def test_the_notes_are_this_version_only(self):
        self.assertEqual(package.notes(CHANGELOG, "1.2.3"), "- A new thing.\n")

    def test_no_notes_no_release(self):
        with self.assertRaises(SystemExit):
            package.notes(CHANGELOG, "9.9.9")
        with self.assertRaises(SystemExit):
            package.notes(CHANGELOG, "Unreleased")

    def test_the_zip_holds_the_program_under_its_own_name(self):
        root = self.tree()
        out = package.make_zip("tool", root)
        self.assertEqual(out.name, "tool-1.2.3-win-x64.zip")
        with zipfile.ZipFile(out) as z:
            self.assertEqual(z.namelist(), ["tool.exe"])
            self.assertEqual(z.read("tool.exe"), b"MZ a pretend program")
        self.assertEqual((root / "dist" / "version.txt").read_text(), "1.2.3\n")
        self.assertEqual((root / "dist" / "release.md").read_text(), "- A new thing.\n")

    def test_no_program_no_zip(self):
        with self.assertRaises(SystemExit):
            package.make_zip("tool", self.tree(exe=None))
        with self.assertRaises(SystemExit):
            package.make_zip("tool", self.tree(exe=b"not a program"))

    def test_the_window_must_show_the_same_version(self):
        root = self.tree()
        conf = root / "tauri-app" / "src-tauri"
        conf.mkdir(parents=True)
        (conf / "tauri.conf.json").write_text('{"version": "1.2.2"}', encoding="utf-8")
        with self.assertRaises(SystemExit):
            package.make_zip("tool", root)

    def test_latest_json_is_what_installed_copies_expect(self):
        root = self.tree()
        out = package.make_zip("tool", root)
        Path(str(out) + ".sig").write_text("c2lnbmVk\n", encoding="utf-8")
        data = json.loads(package.make_latest("tool", root).read_text())
        self.assertEqual(data["schema"], 1)
        self.assertEqual(
            data["tools"],
            [
                {
                    "id": "tool",
                    "version": "1.2.3",
                    "url": "https://github.com/builtwithrust/tool/releases/download/v1.2.3/tool-1.2.3-win-x64.zip",
                    "size": out.stat().st_size,
                    "signature": "c2lnbmVk",
                }
            ],
        )
        self.assertIn("SHA-256 of `tool-1.2.3-win-x64.zip`", (root / "dist" / "release.md").read_text())

    def test_an_unsigned_zip_gets_no_latest_json(self):
        root = self.tree()
        package.make_zip("tool", root)
        with self.assertRaises(SystemExit):
            package.make_latest("tool", root)
        self.assertFalse((root / "dist" / "latest.json").exists())

    def test_too_large_for_installed_copies_is_refused(self):
        with self.assertRaises(SystemExit):
            package.manifest("tool", "1.2.3", package.LARGEST + 1, "c2lnbmVk")


if __name__ == "__main__":
    unittest.main()
