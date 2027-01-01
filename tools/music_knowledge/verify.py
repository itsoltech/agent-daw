"""Check the public catalog offline. Optionally compare it with a private export."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import unicodedata
from zipfile import ZipFile

CATALOG = Path(__file__).resolve().parents[2] / "crates/library/knowledge/catalog.json"
# Change only after reviewing all changed fields, including search-only keywords.
EDITION_SHA256 = "840e837661fe7646a32fb3cac6f268f6517d59212f18087484ae80bd5955fdbf"
EXPORT_SHA256 = "1e75a8de11dd0a43220555f7640c5233b1cfed6fd2aedc1c3226bbdecd9114b8"
FIELDS = {"id", "kind", "title", "area", "review", "body", "keywords", "source"}
KINDS = {"T": "technique", "G": "guide", "P": "prompt", "V": "plugin"}
# Also catch links in plain text and markup. Local device IDs use builtin:name.
UNPUBLISHED = re.compile(
    r'://|www\.|\b[\w-]+\.[a-z]{2,}\b|mailto:|[@<>\[\]"“”«»]|'
    r'\b(?:interview(?:ed)?|endorsed by|in the style of|as recorded by)\b',
    re.IGNORECASE,
)


def check_edition(text):
    catalog = json.loads(text)
    if set(catalog) != {"entries"}:
        raise ValueError("Unexpected catalog metadata")
    entries = {}
    links = set()
    for item in catalog["entries"]:
        code = item["id"]
        if not re.fullmatch(r"[TGPV][0-9]{3}", code) or code in entries:
            raise ValueError("Invalid or repeated catalog ID")
        entries[code] = item
        expected = FIELDS | ({"round"} if code.startswith("T") else set())
        if set(item) != expected or item["kind"] != KINDS[code[0]]:
            raise ValueError(f"{code} has unexpected fields or kind")
        for field in FIELDS:
            value = item[field]
            if not isinstance(value, str) or not value.strip():
                raise ValueError(f"{code} has an invalid {field}")
            normalized = unicodedata.normalize("NFKC", value)
            if UNPUBLISHED.search(normalized) or any(
                not ch.isprintable() and ch != "\n" for ch in normalized
            ):
                raise ValueError(f"Check links, quotes or attribution in {code} {field}")
            links.update(re.findall(r"\b[TGPV][0-9]{3}\b", value))
    if links - entries.keys():
        raise ValueError("An entry refers to an unavailable ID")
    # Hash the actual text, so extra data or a duplicate JSON key also fails.
    if hashlib.sha256(text.encode()).hexdigest() != EDITION_SHA256:
        raise ValueError("Catalog changed. Complete editorial review before updating the digest.")
    return entries


def phrases(text):
    # A conservative review trigger, never a copyright threshold.
    words = re.findall(r"\w+", unicodedata.normalize("NFKC", text).casefold())
    for i in range(len(words) - 5):
        yield tuple(words[i:i + 6])


def check_export(entries, path):
    with ZipFile(path) as archive:
        # Pin the complete corpus, independent of ZIP order, filenames and timestamps.
        documents = [n for n in archive.namelist() if n.endswith((".md", ".csv", ".json", ".jsonl"))]
        digests = sorted(hashlib.sha256(archive.read(n)).digest() for n in documents)
        if hashlib.sha256(b"".join(digests)).hexdigest() != EXPORT_SHA256:
            raise ValueError("The export differs from the reviewed snapshot")
        selection, = [name for name in documents if name.endswith(".jsonl")]
        approved = [json.loads(row) for row in archive.read(selection).splitlines()]
        rounds = {e["id"]: e["round"] for e in entries.values() if e["kind"] == "technique"}
        if rounds != {e["id"]: e["runda"] for e in approved}:
            raise ValueError("Technique IDs or rounds differ from the selected families")

        # Keep excerpts, source names and links out of logs even on failure.
        public = {phrase: code for code, entry in entries.items() for field in FIELDS
                  for phrase in phrases(entry[field])}
        for name in documents:
            for phrase in phrases(archive.read(name).decode()):
                if phrase in public:
                    raise ValueError(f"Review text overlap in {public[phrase]}")
    print(f"Verified IDs and rounds for {len(rounds)} techniques. Compared {len(documents)} documents.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=Path, help="Private full research ZIP")
    args = parser.parse_args()
    edition = check_edition(CATALOG.read_text(encoding="utf-8"))
    print(f"Verified the editorial snapshot of {len(edition)} entries.")
    if args.archive:
        check_export(edition, args.archive)
