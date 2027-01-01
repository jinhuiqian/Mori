"""Refresh bundled notices from Cargo's cache and a Gradle release artifact report.

No build-time network access. Public POM retrieval is opt-in, only for reviewed
group IDs. Keep the cache and Gradle's absolute paths outside version control.
"""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
import json
import os
import re
import subprocess
import tomllib
from urllib.request import urlopen
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
NOTICES = ROOT / "assets/notices"
TARGETS = {
    "windows": ["x86_64-pc-windows-msvc"],
    "android": ["aarch64-linux-android", "armv7-linux-androideabi", "x86_64-linux-android"],
}
APACHE = ROOT / "assets/native/Translation/Licenses/apache-2.0.txt"


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def text(path):
    return path.read_text(encoding="utf-8-sig").strip()


def write(path, data):
    path.write_text(data.rstrip() + "\n", encoding="utf-8", newline="\n")


def rust_report(platform):
    manifest = ROOT / f"apps/rust/mori-{platform}/Cargo.toml"
    lock = tomllib.loads(text(manifest.with_suffix(".lock")))
    crates = {(p["name"], p["version"]): p["checksum"] for p in lock["package"] if "checksum" in p}
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry"
    packages = {}
    for target in TARGETS[platform]:
        tree = subprocess.check_output([
            "cargo", "tree", "--offline", "--locked", "--target", target,
            "--manifest-path", str(manifest), "--edges", "normal,build",
            "--prefix", "none", "--format", "{p}|{l}",
        ], encoding="utf-8")
        for line in tree.splitlines():
            pkg, license_id = line.removesuffix(" (*)").split("|")
            name, version, *_ = pkg.split()
            version = version.removeprefix("v")
            if (name, version) not in crates:
                if name.startswith("mori-") and (ROOT / "apps/rust" / name / "Cargo.toml").is_file():
                    continue
                raise ValueError(f"Review non-registry source {name}")
            if not license_id:
                raise ValueError(f"Review missing SPDX metadata: {name}")
            packages[name, version] = license_id

    # Preserve distinct copyright lines, AND obligations and nested notices.
    # Use exact text equality, not just the declared license name, to deduplicate.
    texts = {}
    lines = ["Rust dependencies — " + platform, "",
             "Resolved normal and build dependencies (a conservative inventory).",
             "The numbers refer to the license texts and copyright notices below.", ""]
    for (name, version), license_id in sorted(packages.items()):
        stem = name + "-" + version
        sources = []
        for p in (cache / "src").glob("*/" + stem):
            archive = cache / "cache" / p.parent.name / (stem + ".crate")
            if archive.is_file() and digest(archive) == crates[name, version]:
                sources.append(p)
        if len(sources) != 1:
            raise ValueError(f"Cannot match Cargo.lock archive: {stem}")
        source = sources[0]
        files = sorted(p for p in source.rglob("*") if p.is_file() and
                       re.match(r"^(licen[cs]e|copying|copyright|notice|unlicense|patents)([.-]|$)", p.name, re.I))
        refs = []
        for path in files:
            content = text(path)
            if content:
                number = texts.setdefault(content, len(texts) + 1)
                refs.append(f"{path.relative_to(source).as_posix()} [{number}]")
        if not refs and stem == "yasna-0.5.2" and "Apache-2.0" in license_id:
            # This crate's README and manifest dual-license it without a separate file.
            if "MIT/Apache-2.0" not in text(source / "README.md"):
                raise ValueError("Review yasna license")
            number = texts.setdefault(text(APACHE), len(texts) + 1)
            refs.append(f"Masaki Hara, Apache-2.0 option [{number}]")
        if not refs:
            raise ValueError(f"Review missing license files: {stem}")
        lines.extend([f"{name} {version} — {license_id}", f"https://crates.io/crates/{name}/{version}",
                      "  " + ", ".join(refs), ""])
    for content, number in texts.items():
        lines.extend([f"===== [{number}] =====", "", content, ""])
    return "\n".join(lines)


def pom_licenses(group, name, version, cache, allow_fetch, depth=0):
    if depth > 6 or not all(re.fullmatch(r"[a-zA-Z0-9_.-]+", field) for field in (group, name, version)):
        raise ValueError("Invalid Maven coordinates")
    if group.startswith("androidx."):
        host = "https://dl.google.com/dl/android/maven2/"
    elif group.startswith(("org.jetbrains", "org.jspecify", "com.google.")):
        host = "https://repo.maven.apache.org/maven2/"
    else:
        raise ValueError(f"Review new Maven group {group}")
    url = host + group.replace(".", "/") + f"/{name}/{version}/{name}-{version}.pom"
    path = cache / f"{group}-{name}-{version}.pom"
    if not path.exists() and allow_fetch:
        with urlopen(url, timeout=15) as response:
            data = response.read(2_000_000)
        ET.fromstring(data)
        path.write_bytes(data)
    root = ET.parse(path)
    if root.findtext("{*}artifactId") != name or root.findtext("{*}groupId", group) != group:
        raise ValueError(f"Maven metadata mismatch for {name}")
    evidence = [url]
    terms = root.findall("{*}licenses/{*}license")
    if not terms:
        parent = [root.findtext("{*}parent/{*}" + field) for field in ("groupId", "artifactId", "version")]
        if not all(parent):
            raise ValueError(f"Review missing POM license: {name}")
        licenses, inherited = pom_licenses(*parent, cache, allow_fetch, depth + 1)
        return licenses, evidence + inherited
    licenses = []
    for item in terms:
        label = item.findtext("{*}name", "")
        link = item.findtext("{*}url", "")
        if "Apache" in label and "2.0" in label and "apache.org/licenses/LICENSE-2.0" in link:
            licenses.append("Apache-2.0")
        elif label == "BSD License" and "chromium.googlesource.com/libyuv/" in link:
            licenses.append("BSD-3-Clause (see libyuv.txt)")
        else:
            raise ValueError(f"Review license for {name}: {label} {link}")
    return licenses, evidence


def android_report(report, cache, allow_fetch):
    cache.mkdir(parents=True, exist_ok=True)
    items = {}
    for row in json.loads(text(report)):
        key = row["group"], row["name"], row["version"]
        value = digest(Path(row["file"]))
        if items.setdefault(key, value) != value:
            raise ValueError(f"More than one artifact for {key}")
    if not items:
        raise ValueError("Empty runtime classpath")
    lines = ["Mori — Android release runtime classpath", "",
             "Component licenses from published Maven metadata, including inherited terms.",
             "This inventory is taken before shrinking. See also Apache-2.0.txt and libyuv.txt.", ""]
    for key, checksum in sorted(items.items()):
        licenses, urls = pom_licenses(*key, cache, allow_fetch)
        lines += [":".join(key), " AND ".join(licenses), "SHA-256 " + checksum, *urls, ""]
    return "\n".join(lines)


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--gradle-report", required=True, type=Path)
    parser.add_argument("--pom-cache", required=True, type=Path)
    parser.add_argument("--fetch-poms", action="store_true")
    args = parser.parse_args()
    reports = {NOTICES / p / "Rust.txt": rust_report(p) for p in TARGETS}
    reports[NOTICES / "android/Android.txt"] = android_report(
        args.gradle_report, args.pom_cache, args.fetch_poms)
    for path, data in reports.items():
        write(path, data)
        print(path.relative_to(ROOT))


if __name__ == "__main__":
    main()
