"""Compare each fixed corpus stratum independently."""

import json
import sys
from pathlib import Path


def load(name):
    return json.loads(Path(__file__).with_name(name).read_text(encoding="utf-8"))


baseline = load("sentences.json")
limits = load("sentence_limits.json")
current = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
errors = []
for language in ("ru", "en"):
    for mode in ("phrase", "manual", "online"):
        row = current[language][mode]
        sentence = row["sentence"]
        ref = baseline[language][mode]
        prefix = f"{language}/{mode}"
        if sum(sentence[key]["count"] for key in ("corrected", "mixed", "unchanged")) != 1000:
            errors.append(f"{prefix}: invalid sentence counts")
        for key, actual in (
            ("mixed", sentence["mixed"]),
            ("clean_sentences", sentence["false_positives"]),
            ("clean_words", row["false_positives"]),
        ):
            limit = ref[key]
            latest = limits[language][mode][key]
            maximum = min(limit["count"], latest["count"])
            if actual["total"] != limit["total"] or actual["count"] > maximum:
                errors.append(f"{prefix}/{key}: {actual['count']} vs {maximum}")
if errors:
    sys.exit("\n".join(errors))
