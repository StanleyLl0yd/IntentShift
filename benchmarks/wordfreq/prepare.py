"""Build disposable wordfreq fixtures and an unseen CC0 evaluation set."""

import gzip
import hashlib
import re
import sys
import unicodedata
from pathlib import Path

import msgpack

BLOBS = {
    "ru": "137a297567927a26963adae17e6f3129a91016e5",
    "en": "c754e8ecf6ae76ad2f7c9a47c69be26a26fa8c29",
}
ALPHABET = {"ru": "а-яё", "en": "a-z"}
ROOT = Path(__file__).resolve().parents[2]


def digest(name, data):
    print(name, len(data), hashlib.sha256(data).hexdigest(), flush=True)


def vocabulary(folder, lang):
    data = (folder / f"large_{lang}.msgpack.gz").read_bytes()
    digest("wordfreq-" + lang, data)
    blob = hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()
    if blob != BLOBS[lang]:
        raise ValueError(f"Unexpected wordfreq input for {lang}: {blob}")
    pack = msgpack.unpackb(gzip.decompress(data), raw=False)
    if pack[0]["format"] != "cB" or pack[0]["version"] != 1:
        raise ValueError("Unexpected wordfreq format")
    valid = re.compile(f"[{ALPHABET[lang]}]+")
    words = {}
    for bucket in pack[1:]:
        for token in sorted(bucket):
            word = unicodedata.normalize("NFC", token.lower())
            if not valid.fullmatch(word):
                continue
            words.setdefault(word.replace("ё", "е"), word)
            if len(words) == 50_000:
                output = ("\n".join(words.values()) + "\n").encode()
                digest("forms-" + lang, output)
                (folder / f"{lang}_common.txt").write_bytes(output)
                return
    raise ValueError("Incomplete word list")


def normalized(text):
    return "".join(c for c in text.casefold() if c.isalpha()).replace("ё", "е")


def holdout(folder, lang):
    src = "rus" if lang == "ru" else "eng"
    prior = (ROOT / "benchmarks/corpus" / f"{src}.tsv").read_text(encoding="utf-8")
    ids, seen = set(), set()
    for row in prior.splitlines():
        number, text = row.split("\t")
        ids.add(number)
        seen.add(normalized(text))
    alphabet = ALPHABET[lang]
    allowed = re.compile(rf"""[{alphabet} ,:;'’"«»\-–—]+[.!?]""")
    rows = {}
    with (folder / "cc0").open(encoding="utf-8") as source:
        for line in source:
            number, language, text, *_ = line.rstrip("\r\n").split("\t")
            if language != src or number in ids or not allowed.fullmatch(text.lower()):
                continue
            if not 4 <= len(re.findall(f"[{alphabet}]+", text.lower())) <= 18:
                continue
            key = normalized(text)
            if key in seen:
                continue
            rank = hashlib.sha256(f"IntentShift-blind-20270101:{number}".encode()).digest()
            row = (rank, int(number), text)
            rows[key] = min(rows.get(key, row), row)
    selected = sorted(rows.values())[:1000]
    if len(selected) != 1000:
        raise ValueError(f"Insufficient unseen {src} sentences")
    output = "".join(f"{i}\t{text}\n" for _, i, text in selected).encode()
    digest("blind-" + lang, output)
    (folder / f"{src}.tsv").write_bytes(output)


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    for language in BLOBS:
        vocabulary(directory, language)
    digest("cc0", (directory / "cc0").read_bytes())
    for language in BLOBS:
        holdout(directory, language)
