#!/usr/bin/env python3
"""Offline, redacted preflight for the staged tree, reachable history and archives."""
from __future__ import annotations

import argparse
import collections
import hashlib
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BAD_NAME = re.compile(
    r"(?i)(?:^|/)(?:\.env(?:\..+)?|(?:key|keystore|local)\.properties|google-services\.json|"
    r"companion\.bin|identity\.bin|devices\.bin|pairing\.(?:json|bin)|.*-pair\.txt|"
    r"adbkey(?:\.pub)?|[^/]*signing\.properties|local\.defaults\.properties|"
    r"[^/]*\.(?:keystore|jks|bks|p12|pkcs12|dpapi|pfx|pem|der|key|gguf|(?:sqlite\d*|db)(?:-shm|-wal)?|hprof|dmp))$"
)
PRIVATE_STORAGE = re.compile(
    r"(?i)(?:^|/)(?:(?:\.mori-upgrade|no_backup|shared_prefs|clipboard-history|island-backgrounds|"
    r"MoriData|Mori\.Native(?:\.Imported-[^/]+)?)/|"
    r"(?:island-background\.bin(?:\..*\.tmp)?|[0-9a-f]{32}\.(?:frames|light)|"
    r"clipboard-history\.bin|clipboard-pins\.bin|work-environments\.bin|drop-shelf\.json|"
    r"todo/(?:[^/]+/)?state\.bin[^/]*|Favorites/favorites\.json|(?:transfers|screenshots)/index\.bin)$)"
)
RULES = {
    "private-key": rb"-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----",
    "access-token": rb"\b(?:gh[pousr]_[0-9a-zA-Z]{30,}|github_pat_[a-zA-Z0-9_]{50,}|"
                    rb"hf_[a-zA-Z0-9]{28,}|AKIA[A-Z0-9]{16}|AIza[\w-]{35}|sk-[A-Za-z0-9_-]{32,})\b",
    "webhook": rb"https://(?:hooks\.slack\.com/services|discord(?:app)?\.com/api/webhooks)/[\w/-]{20,}",
    "basic-url": rb"(?i)https?://[^\s/<>:@]{1,100}:[^\s/@<>]{4,100}@",
    "credential-literal": rb"""(?i)\b(?:api[_-]?key|client[_-]?secret|storepassword|keypassword|"""
                          rb"""access[_-]?token|auth[_-]?token|password)['"]?\s*[:=]\s*['"][a-z0-9+_./=-]{12,}['"]""",
    "personal-path": rb"""(?i)\b(?:[a-z]:[/\\]+users[/\\]+|/home/|/Users/)[\w.-]+[/\\]""",
    "pairing-uri": rb"(?i)mori://pair\?[^\s\"'<>]{0,2048}\btoken=[a-f0-9]{64}\b",
    "auth-header": rb"(?i)\bauthorization:\s*(?:bearer|basic)\s+[a-z0-9+/._=-]{16,}",
    "signed-download": rb"(?i)[?&](?:x-amz-signature|x-goog-signature|sig|access_token)=[a-z0-9+/_%-]{24,}",
}
CHECKS = [(label, re.compile(pattern)) for label, pattern in RULES.items()]


def git(*args: str) -> bytes:
    return subprocess.check_output(["git", "-c", "core.quotepath=false", *args], cwd=ROOT)


def inspect_name(name: str, origin: str, report) -> None:
    name = name.replace("\\", "/")
    if PRIVATE_STORAGE.search(name):
        report("private-storage", origin, 0)
    if BAD_NAME.search(name) and name.split("/")[-1] != ".env.example":
        report("private-filename", origin, 0)


def inspect_bytes(data: bytes, origin: str, report, binary: bool = False) -> None:
    # Preserve NUL boundaries in the original scan. Also recognize wide
    # strings embedded in Windows binaries and UTF-16 diagnostic output.
    scan_patterns(data, origin, report, binary)
    if b"\0" in data:
        # Collapse UTF-16 ASCII runs only. Stripping all NULs could join
        # adjacent, unrelated strings or hide a token boundary.
        for run in WIDE.finditer(data):
            scan_patterns(run.group()[::2], origin, report, True)


WIDE = re.compile(rb"(?:[\x09\x0a\x0d\x20-\x7e]\x00){8,}")


def scan_patterns(data: bytes, origin: str, report, binary: bool) -> None:
    for label, pattern in CHECKS:
        for match in pattern.finditer(data):
            if label == "basic-url" and origin.endswith("apps/rust/mori-windows/src/workspace/desktop/link/tests.rs"):
                # Only the single URL deliberately rejected by this unit test.
                start = data.rfind(b"\n", 0, match.start()) + 1
                if data[start:].split(b"\n", 1)[0].strip() == b'"https://' + b'user:password@example.org",':
                    continue
            report(label, origin, 0 if binary else data.count(b"\n", 0, match.start()) + 1)
            break


def sources(history: bool, report) -> None:
    objects = {}
    for entry in git("ls-files", "--stage", "-z").split(b"\0"):
        if not entry:
            continue
        info, raw = entry.split(b"\t", 1)
        mode, oid, stage = info.split()
        name = os.fsdecode(raw)
        if stage != b"0" or mode not in (b"100644", b"100755"):
            report("unexpected-index-entry", name, 0)
        inspect_name(name, name, report)
        objects[oid] = name
    if history:
        if git("rev-parse", "--is-shallow-repository").strip() == b"true":
            raise SystemExit("History audit requires a full local clone")
        for line in git("rev-list", "--objects", "--all").splitlines():
            oid, _, raw = line.partition(b" ")
            name = os.fsdecode(raw)
            origin = f"{oid[:10].decode()} {name}"
            inspect_name(name, origin, report)
            objects.setdefault(oid, origin)
        # A rename or a later deletion must not hide a forbidden path that
        # shared its blob with an unrelated file.
        for raw in set(git("log", "--all", "--name-only", "--format=", "-z").split(b"\0")):
            if raw:
                inspect_name(os.fsdecode(raw), "history " + os.fsdecode(raw), report)
    seen = collections.Counter()
    with subprocess.Popen(["git", "cat-file", "--batch"], cwd=ROOT,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        for oid, origin in objects.items():
            proc.stdin.write(oid + b"\n")
            proc.stdin.flush()
            actual, kind, size = proc.stdout.readline().split()
            raw = proc.stdout.read(int(size))
            if actual != oid or len(raw) != int(size) or proc.stdout.read(1) != b"\n":
                raise SystemExit("Incomplete Git object read")
            if kind == b"tree":
                continue
            seen[kind.decode()] += 1
            inspect_bytes(raw, origin, report, b"\0" in raw)
        proc.stdin.close()
        if proc.wait():
            raise SystemExit("Git object scan failed")
    print("Scanned local objects", dict(seen))


def actions_log(path: Path, report) -> None:
    """Scan an exported Actions log in memory without extracting any member."""
    with zipfile.ZipFile(path) as archive:
        entries = [i for i in archive.infolist() if not i.is_dir()]
        if not entries or sum(i.file_size for i in entries) > (256 << 20):
            raise SystemExit("Empty or oversized workflow log archive")
        for index, entry in enumerate(entries):
            origin = f"workflow log #{index + 1}"
            inspect_bytes(archive.read(entry), origin, report)
    print("Scanned workflow log", len(entries), "entries")


def package(path: Path, report) -> None:
    markers = {os.fsencode(str(ROOT)).lower(), os.fsencode(ROOT.as_posix()).lower()}
    seen = set()
    with zipfile.ZipFile(path) as archive:
        for entry in archive.infolist():
            name = entry.filename.replace("\\", "/")
            key = name.casefold()
            # Android's resource shrinker uses distinct case-sensitive paths.
            # Windows archives must also reject case-insensitive collisions.
            unique = name if path.suffix.lower() == ".apk" else key
            parts = name.rstrip("/").split("/")
            if (unique in seen or name.startswith("/") or ":" in name
                    or any(part in ("", ".", "..") for part in parts)
                    or ((entry.external_attr >> 16) & 0o170000) == 0o120000):
                report("unsafe-entry", name, 0)
            seen.add(unique)
            inspect_name(name, name, report)
            if entry.is_dir():
                continue
            data = archive.read(entry)
            built = key.endswith(("mori.exe", "mori-setup.exe", "morivox.dll", "morivox-avx2.dll", "libmori_android.so", ".dex"))
            if built:
                raw = data.lower().replace(b"\0", b"")
                if any(marker in raw for marker in markers):
                    report("absolute-build-root", name, 0)
            inspect_bytes(data, name, report, True)
    print("Scanned archive", path.name, len(seen), "entries")


def android_surface(document, report) -> None:
    root = "apps/android/app/src/main/AndroidManifest.xml"
    attr = "{http://schemas.android.com/apk/res/android}"
    manifest = document.find("application")
    if manifest is None or any(manifest.get(attr + name) != "false"
                               for name in ("allowBackup", "fullBackupContent", "usesCleartextTraffic")):
        report("manifest-privacy", root, 0)
        return
    if manifest.get(attr + "dataExtractionRules") != "@xml/mori_data_extraction_rules":
        report("manifest-rules", root, 0)
    # App-owned entry points only. New public components and any expansion
    # from incoming messages to stored SMS need an explicit privacy review.
    expected = {
        ("activity", ".MainActivity"): None,
        ("activity", ".FileTransferActivity"): None,
        ("receiver", ".SmsReceiver"): "android.permission.BROADCAST_SMS",
        ("service", ".OtpNotifications"): "android.permission.BIND_NOTIFICATION_LISTENER_SERVICE",
        ("service", ".MoriAccessibilityService"): "android.permission.BIND_ACCESSIBILITY_SERVICE",
    }
    exported = {}
    for component in manifest:
        if component.tag not in ("activity", "activity-alias", "service", "receiver", "provider"):
            continue
        flag = component.get(attr + "exported")
        if flag not in ("true", "false"):
            report("implicit-component-export", root, 0)
        if flag == "true":
            exported[(component.tag, component.get(attr + "name"))] = component.get(attr + "permission")
    if exported != expected:
        report("component-export-or-permission", root, 0)
    for permission in document:
        if permission.tag.startswith("uses-permission") and permission.get(attr + "name") in (
            "android.permission.READ_SMS", "android.permission.SEND_SMS",
            "android.permission.MANAGE_EXTERNAL_STORAGE", "android.permission.QUERY_ALL_PACKAGES",
        ):
            report("expanded-private-access", root, 0)


def extraction_rules(report) -> None:
    root = "apps/android/app/src/main/"
    android_surface(ET.fromstring(git("show", ":" + root + "AndroidManifest.xml")), report)
    policy = ET.fromstring(git("show", ":" + root + "res/xml/mori_data_extraction_rules.xml"))
    domains = {"root", "file", "database", "sharedpref", "external", "device_root",
               "device_file", "device_database", "device_sharedpref"}
    for mode in ("cloud-backup", "device-transfer", "cross-platform-transfer"):
        sections = policy.findall(mode)
        if len(sections) != 1 or {n.get("domain") for n in sections[0].findall("exclude")
                                  if n.get("path") == "."} != domains:
            report("incomplete-backup-exclusions", mode, 0)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--history", action="store_true")
    parser.add_argument("--package", action="append", type=Path, default=[])
    parser.add_argument("--actions-log", action="append", type=Path, default=[],
                        help="Inspect a local GitHub Actions log ZIP without extracting it")
    parser.add_argument("--packages-only", action="store_true", help="Scan packages after the source job has passed")
    args = parser.parse_args()
    if args.packages_only and (not (args.package or args.actions_log) or args.history):
        parser.error("--packages-only requires an archive and cannot be used with --history")
    issues = set()

    def report(label, origin, line):
        # Filenames can themselves contain account or device information.
        # Correlate repeated findings without reflecting the name in CI.
        if (label in {"private-storage", "private-filename", "unsafe-entry"}
                or PRIVATE_STORAGE.search(origin) or BAD_NAME.search(origin)
                or any(pattern.search(os.fsencode(origin)) for _, pattern in CHECKS)):
            origin = "path-" + hashlib.sha256(os.fsencode(origin)).hexdigest()[:12]
        issues.add((label, origin, line))

    if not args.packages_only:
        sources(args.history, report)
        extraction_rules(report)
    for path in args.package:
        package(path, report)
    for path in args.actions_log:
        actions_log(path, report)
    for label, origin, line in sorted(issues):
        print(f"{label}: {origin}" + (f":{line}" if line else ""))
    print("Review findings:", len(issues))
    return int(bool(issues))


if __name__ == "__main__":
    sys.exit(main())
