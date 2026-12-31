"""Sample a local Tatoeba sentences_CC0.csv export without reading engine data."""

import hashlib
import re
import sys
from pathlib import Path

ALPHABETS = {"rus": "А-Яа-яЁё", "eng": "A-Za-z"}


def sample(source, language):
    letters = ALPHABETS[language]
    pattern = re.compile(rf"""[{letters} ,:;'’"«»\-–—]+[.!?]""")
    rows = {}
    for line in source.decode("utf-8").splitlines():
        number, lang, text, *_ = line.split("\t")
        if lang != language or not pattern.fullmatch(text):
            continue
        if not 4 <= len(re.findall(f"[{letters}]+", text)) <= 18:
            continue
        key = text.casefold()
        row = (int(number), text)
        rows[key] = min(rows.get(key, row), row)
    ranked = sorted(rows.values(), key=lambda row: hashlib.sha256(
        f"IntentShift-v1:{row[0]}".encode()).digest())
    if len(ranked) < 1000:
        raise ValueError(f"{language}: only {len(ranked)} eligible sentences")
    return "".join(f"{i}\t{text}\n" for i, text in ranked[:1000]).encode()


if __name__ == "__main__":
    data = Path(sys.argv[1]).read_bytes()
    print("Source SHA256", hashlib.sha256(data).hexdigest())
    for lang in ALPHABETS:
        path = Path(__file__).with_name(lang + ".tsv")
        output = sample(data, lang)
        path.write_bytes(output)
        print(lang, hashlib.sha256(output).hexdigest())
