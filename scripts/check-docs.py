"""Check local links in the staged public docs, including case on Windows."""
import posixpath
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode("utf-8")


files = set(git("ls-files", "-z").split("\0")) - {""}
docs = {}
anchors = {}
for path in sorted(files):
    if not (path.endswith(".md") or path == "docs/showcase/index.html"):
        continue
    source = git("show", ":" + path)
    text = re.sub(r"(?ms)^```[^\n]*\n.*?^```\s*$", "", source)
    docs[path] = text
    ids = set(re.findall(r'\bid="([^"]+)"', text))
    for heading in re.findall(r"(?m)^#{1,6}\s+(.+)$", text):
        slug = re.sub(r"[^\w -]", "", heading.lower().strip()).replace(" ", "-")
        anchor, suffix = slug, 0
        while anchor in ids:
            suffix += 1
            anchor = f"{slug}-{suffix}"
        ids.add(anchor)
    anchors[path] = ids

problems = []
count = 0
for path, text in docs.items():
    links = re.findall(r"\]\(([^)\s]+)\)", text)
    links += re.findall(r'\b(?:src|srcset|href)="([^"]+)"', text)
    for link in links:
        url = urlsplit(link)
        if url.scheme or url.netloc:
            continue
        count += 1
        target = posixpath.normpath(posixpath.join(posixpath.dirname(path), unquote(url.path))) if url.path else path
        if target not in files and not any(f.startswith(target + "/") for f in files):
            problems.append(f"{path} has an unresolved local path")
        elif target in anchors and url.fragment and unquote(url.fragment) not in anchors[target]:
            problems.append(f"{path} has a missing section in {target}")

for path in ("README.md", "README.en.md"):
    for block in ("install", "availability"):
        pattern = rf"<!-- mori:{block}:start -->.*?<!-- mori:{block}:end -->"
        if len(re.findall(pattern, docs.get(path, ""), re.S)) != 1:
            problems.append(f"{path} needs one {block} block")

if problems:
    raise SystemExit("\n".join(problems))
print(f"Checked {count} local links in {len(docs)} documents and launch placeholders.")
