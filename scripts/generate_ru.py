"""Rebuild the bundled Russian list without external resources."""

import argparse
from pathlib import Path

SOURCE = Path(__file__).with_name("ru_stems.txt")
OUTPUT = SOURCE.resolve().parents[1] / "dictionaries/ru_common.txt"


def adjective(lemma):
    stem, ending = lemma[:-2], lemma[-2:]
    if ending not in {"ий", "ый", "ой"}:
        raise ValueError(lemma)
    yield lemma
    if lemma == "третий":
        stem += "ь"
        endings = "я ю его е ей ем ему и им ими их"
    else:
        velar = stem[-1] in "кгх"
        hushing = stem[-1] in "жшчщ"
        soft = ending == "ий" and not (velar or hushing)
        feminine = "яя юю" if soft else "ая ую"
        singular = "его ее ей ем ему" if ending == "ий" and not velar else "ого ое ой ом ому"
        plural = "ие им ими их" if soft or velar or hushing else "ые ым ыми ых"
        endings = f"{feminine} {singular} {plural}"
    for suffix in endings.split():
        yield stem + suffix


def generate():
    blocks = SOURCE.read_text(encoding="utf-8").strip().split("\n\n")
    priority = []
    words = set()
    for block in blocks:
        header, data = block.split("\n", 1)
        if not header.startswith("[") or not header.endswith("]"):
            raise ValueError(header)
        stems = data.split()
        if header == "[priority]":
            priority.extend(stems)
        elif header == "[fixed]":
            words.update(stems)
        elif header == "[adjective]":
            for lemma in stems:
                words.update(adjective(lemma))
        else:
            for ending in header[1:-1].split():
                words.update(stem if ending == "-" else stem + ending for stem in stems)
    result = priority + sorted(words.difference(priority))
    for word in result:
        if not all("а" <= c <= "я" or c == "ё" for c in word):
            raise ValueError(word)
    if not priority or len(result) != len(set(result)):
        raise ValueError("Invalid priority list")
    return ("\n".join(result) + "\n").encode("utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    content = generate()
    if args.check:
        if OUTPUT.read_bytes() != content:
            raise SystemExit("Run python3 scripts/generate_ru.py to refresh ru_common.txt")
    else:
        OUTPUT.write_bytes(content)
