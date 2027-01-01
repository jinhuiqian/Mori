"""Rebuild the two indexed dictionaries shipped with Mori. Python stdlib, no network.

Usage: python scripts/build-translation-dictionaries.py path/to/ecdict.csv path/to/cedict.zip
Sources, changes and licenses: assets/native/Translation/Licenses/NOTICE.txt.
The already built files are sufficient for normal builds. Review the licenses and refresh
the pins and attribution together when using a new upstream snapshot.
"""
import csv
import hashlib
import io
import re
import struct
import sys
import zipfile
import zlib
from pathlib import Path

OUTPUT = Path(__file__).resolve().parents[1] / "assets/native/Translation/Dictionaries"
EN_HASH = "d1ecbdf9ee2b920afb6f430ca6b6bb9f559588cf0dff86e04bd255f9390843cc"
ZH_HASH = "c88b1b444c34a9378e178466df72f88c6d032f9d691b2ced77b4f419ce92bc21"
BUCKETS = 4096


def verified(path, expected):
    file = Path(path)
    if hashlib.sha256(file.read_bytes()).hexdigest() != expected:
        raise ValueError(f"{file} is not the expected snapshot")
    return file


def english(source):
    seen = set()
    with source.open(encoding="utf-8-sig", newline="") as stream:
        for row in csv.DictReader(stream):
            raw = row["word"].strip()
            word = raw.lower()
            if not re.fullmatch(r"[a-z][a-z '-]{0,46}[a-z]", word) or word in seen:
                continue
            translation = row["translation"].strip()
            if not re.search("[一-鿿]", translation):
                continue
            # Omit obscure proper names, specialist-only abbreviations and long fragments.
            common = row["tag"] or row["bnc"] not in ("", "0") or row["frq"] not in ("", "0")
            if not common and (raw != word or (not row["phonetic"] and " " not in word)):
                continue
            if word.count(" ") > 2 or (not common and translation.startswith(("[医]", "[化]", "[法]"))):
                continue
            lines = []
            for line in re.split(r"\\n|[\r\n]", translation):
                line = line.strip().replace("\t", " ")
                if not line or (lines and line.startswith("[")):
                    continue
                if len(line) <= 110 and re.search("[一-鿿]", line):
                    lines.append(line)
            if not lines:
                continue
            seen.add(word)
            phone = row["phonetic"].strip().replace("ә", "ə").replace("'", "ˈ")
            yield word, phone, *lines[:4]


def chinese(source):
    # Prefer the common senses of a spelling over names or cross-references.
    senses = {}
    pattern = re.compile(r"\S+ (\S+) \[.+?\] /(.+)/")
    with zipfile.ZipFile(source) as archive, archive.open("cedict_ts.u8") as entries:
        for line in io.TextIOWrapper(entries, encoding="utf-8"):
            match = pattern.match(line)
            if not match:
                continue
            word, definitions = match.groups()
            if not re.fullmatch("[㐀-鿿]{1,8}", word):
                continue
            terms = []
            for term in definitions.split("/"):
                if term.startswith(("CL:", "surname ", "variant of ", "see ", "also written ",
                                    "old variant", "abbr. for ", "erhua form")):
                    continue
                if len(term) <= 85 and re.search("[a-zA-Z]", term):
                    terms.append(term.replace("\t", " "))
            if terms:
                rank = int(terms[0][0].isupper()) + int(terms[0].startswith("("))
                senses.setdefault(word, []).append((rank, terms))
    for word, entries in senses.items():
        items = dict.fromkeys(term for _, terms in sorted(entries, key=lambda e: e[0]) for term in terms)
        yield word, "", *list(items)[:5]


def write_index(name, entries):
    # FNV-1a/UTF-8, with an independent zlib stream per bucket. Only one small
    # block needs to be read for a lookup, and collisions are compared in full.
    buckets = [[] for _ in range(BUCKETS)]
    count = 0
    for entry in entries:
        code = 2166136261
        for byte in entry[0].encode():
            code = ((code ^ byte) * 16777619) & 0xffffffff
        buckets[code % BUCKETS].append(("\t".join(entry) + "\n").encode())
        count += 1
    offsets = [8 + 4 * (BUCKETS + 1)]
    data = bytearray()
    for bucket in buckets:
        raw = b"".join(sorted(bucket))
        if len(raw) > 65536:
            raise ValueError("Dictionary bucket exceeds the runtime limit")
        compressed = zlib.compress(raw, 9)
        offsets.append(offsets[-1] + len(compressed))
        data.extend(compressed)
    OUTPUT.mkdir(parents=True, exist_ok=True)
    with (OUTPUT / name).open("wb") as target:
        target.write(struct.pack("<4sI", b"MTD1", BUCKETS))
        target.write(struct.pack(f"<{len(offsets)}I", *offsets))
        target.write(data)
        print(name, count, "headwords,", target.tell(), "bytes")


if __name__ == "__main__":
    en = verified(sys.argv[1], EN_HASH)
    zh = verified(sys.argv[2], ZH_HASH)
    write_index("en-zh.dict", english(en))
    write_index("zh-en.dict", chinese(zh))
