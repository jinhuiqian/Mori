"""Redaction and Android permission checks use only synthetic, in-memory data."""
import runpy
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CHECK = runpy.run_path(str(ROOT / "scripts/check-privacy.py"))


class Review(unittest.TestCase):
    def setUp(self):
        self.findings = []

    def report(self, label, origin, line):
        self.findings.append(label)

    def test_private_publisher_files(self):
        for name in ("password.dpapi", "vault/backup.pkcs12", "release.p12", "release-line.json"):
            CHECK["inspect_name"](name, name, self.report)
        self.assertEqual(self.findings, ["private-filename"] * 3)

    def test_private_workspace_and_upgrade_copies(self):
        names = ["x/.mori-upgrade/saved-11/before/themeMode",
                 r"no_backup\mori-upgrade\pending\before\files\x",
                 "shared_prefs/bridge.xml", "workspace/clipboard-history.bin",
                 "todo/device/state.bin.bak", "screenshots/index.bin",
                 "island-background.bin", "archive/island-background.bin.123.tmp",
                 r"Copy\ISLAND-BACKGROUNDS\image.frames", "island-backgrounds/x.light",
                 "export/" + "a" * 32 + ".frames", "f" * 32 + ".light"]
        for name in names + ["assets/native/Translation/VoxNexus/NOTICE", "src/upgrade.rs"]:
            CHECK["inspect_name"](name, name, self.report)
        self.assertEqual(self.findings, ["private-storage"] * len(names))

    def test_separate_ascii_and_utf16_strings(self):
        fake = "ghp_" + "A" * 36
        CHECK["inspect_bytes"](b"record\0" + fake.encode() + b"\0next", "a", self.report, True)
        CHECK["inspect_bytes"](fake.encode("utf-16-le"), "b", self.report, True)
        CHECK["inspect_bytes"](b"ghp_" + b"A" * 15 + b"\0" + b"A" * 21, "c", self.report)
        self.assertEqual(self.findings, ["access-token", "access-token"])

    def test_workflow_log_is_checked_without_extracting_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "run.zip"
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("job.txt", "Authorization: Bearer " + "a" * 24)
                archive.writestr("link.txt", "https://example.org/?sig=" + "b" * 28)
                archive.writestr("pair.txt", "mori://pair?host=test&token=" + "c" * 64)
                archive.writestr("masked.txt", "Authorization: Bearer ***")
            CHECK["actions_log"](path, self.report)
            self.assertEqual(list(Path(tmp).iterdir()), [path])
        self.assertCountEqual(self.findings, ["auth-header", "signed-download", "pairing-uri"])

    def test_public_entries_require_expected_permissions(self):
        doc = ET.parse(ROOT / "apps/android/app/src/main/AndroidManifest.xml").getroot()
        CHECK["android_surface"](doc, self.report)
        self.assertFalse(self.findings)
        attr = "{http://schemas.android.com/apk/res/android}"
        receiver = next(r for r in doc.findall("application/receiver") if r.get(attr + "name") == ".SmsReceiver")
        receiver.attrib.pop(attr + "permission")
        ET.SubElement(doc, "uses-permission", {attr + "name": "android.permission.READ_SMS"})
        CHECK["android_surface"](doc, self.report)
        self.assertCountEqual(self.findings, ["component-export-or-permission", "expanded-private-access"])


if __name__ == "__main__":
    unittest.main()
