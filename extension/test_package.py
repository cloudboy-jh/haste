import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

from package import package


class PackageTest(unittest.TestCase):
    def test_repeatable_archive_includes_only_loadable_worker_and_runtime_modules(self):
        with TemporaryDirectory() as directory:
            first = Path(directory) / "first.zip"
            second = Path(directory) / "nested" / "second.zip"
            package(first)
            package(second)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with ZipFile(first) as archive:
                self.assertIsNone(archive.testzip())
                manifest = json.loads(archive.read("manifest.json"))
                worker = manifest["background"]["service_worker"]
                self.assertCountEqual(archive.namelist(), ["manifest.json", worker, "tabs.mjs", "display.mjs"])
                self.assertEqual(manifest["incognito"], "not_allowed")
                self.assertNotIn("content_scripts", manifest)
                self.assertNotIn("host_permissions", manifest)
                self.assertNotIn("externally_connectable", manifest)


if __name__ == "__main__":
    unittest.main()
