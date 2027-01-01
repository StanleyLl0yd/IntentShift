"""Compare fixed-size physical-key strata with the target branch."""

import json
import sys
from pathlib import Path


def rows(directory):
    def read(name):
        return json.loads((Path(directory) / name).read_text(encoding="utf-8"))

    corpus = read("corpus.json")
    synthetic = read("report.json")
    result = {}
    for mode in synthetic["interfaces"]:
        name = mode["interface"].split("_")[0]
        result["keep/" + name] = [mode["keep_overall"]["false_positives"]]
        for index, lang in enumerate(("ru", "en")):
            key = f"{lang}/{name}"
            row = corpus[lang][name]
            sentence = row["sentence"]
            result["speech/" + key] = [
                row["corrected"]["total"], row["corrected"]["count"],
                row["false_positives"]["count"], sentence["mixed"]["count"],
                sentence["false_positives"]["count"], sentence["corrected"]["count"],
                sentence["unchanged"]["count"], row["partial"]["count"],
                row["unchanged"]["count"], row["clean_nonletter_edits"],
            ]
            words = mode["words"][index]
            result["synthetic/" + key] = [
                words["total"], words["corrected"], words["false_positives"], words["clean"]
            ]
    if len(result) != 15:
        sys.exit("Missing strata")
    for split in ("clean", "reserve"):
        for lang in ("ru", "en"):
            sample = [r for r in corpus[split].values() if r["lang"] == lang]
            if len(sample) != ({"ru": 65, "en": 66} if split == "clean" else {"ru": 24, "en": 23})[lang]:
                sys.exit("Incomplete controls")
            for i, mode in enumerate(("phrase", "manual", "online")):
                result[f"keep/{split}/{lang}/{mode}"] = [
                    sum(row["changed"][i] for row in sample)
                ]
    for split, size in (("chat", 40), ("chat_reserve", 12)):
        for lang in ("ru", "en"):
            sample = [r for r in corpus[split] if r["lang"] == lang]
            if len(sample) != size:
                sys.exit("Incomplete chat sample")
            for i, mode in enumerate(("phrase", "manual", "online")):
                result[f"{split}/{lang}/{mode}"] = [
                    size, sum(r["exact"][i] for r in sample),
                    sum(r["changed"][i] for r in sample), size
                ]
    pairs = corpus["pairs"]
    if len(pairs) != 20:
        sys.exit("Incomplete pairs")
    for i, mode in enumerate(("phrase", "manual", "online")):
        result[f"pairs/ru/{mode}"] = [
            len(pairs), sum(r["exact"][i] for r in pairs),
            sum(r["changed"][i] for r in pairs), len(pairs)
        ]
    for key, size in (("commands", 144), ("yet", 2)):
        sample = corpus[key]
        if len(sample) != size:
            sys.exit("Incomplete short-context sample")
        for i, mode in enumerate(("phrase", "manual", "online")):
            result[f"{key}/en/{mode}"] = [
                size, sum(r["exact"][i] for r in sample) if key == "yet" else 0,
                sum(r["changed"][i] for r in sample), size
            ]
    causes = corpus["ru"]["online_mixed_causes"]
    if len(corpus["ru"]["online_mixed_ids"]) != sum(causes.values()):
        sys.exit("Missing mixed sentence IDs")
    if sum(causes.values()) != result["speech/ru/online"][3]:
        sys.exit("Incomplete RU online classification")
    print("RU online mixed", sys.argv[2], causes)
    return result, corpus


def compare(current, reference):
    errors = []
    for key, base in reference.items():
        now = current[key]
        if key.startswith("keep/"):
            failed = now[0] > base[0]
        else:
            failed = now[0] != base[0] or now[1] < base[1] or now[2] > base[2]
            if key.startswith("speech/"):
                failed |= now[3] > base[3] or now[4] > base[4] or now[9] > base[9]
                failed |= sum(now[i] for i in (3, 5, 6)) != 1000
            else:
                failed |= now[3] != base[3]
        if failed:
            errors.append(f"{key} regression: {base} -> {now}")
    if errors:
        sys.exit("\n".join(errors))


actual, head = rows(sys.argv[1])
print("PHYSICAL", sys.argv[2], json.dumps(actual, separators=(",", ":")))
if len(sys.argv) > 3:
    baseline, base = rows(sys.argv[3])
    compare(actual, baseline)
    for lang in ("ru", "en"):
        if set(head[lang]["online_false_ids"]) - set(base[lang]["online_false_ids"]):
            sys.exit(f"New clean online edits: {lang}")
    mixed = head["ru"]["online_mixed_ids"]
    unchanged = set(head["ru"]["online_unchanged_ids"])
    for cause in base["ru"]["online_mixed_causes"]:
        ids = {i for i, group in base["ru"]["online_mixed_ids"].items() if group == cause}
        print("RU online cohort", cause, "total", len(ids), "exact", len(ids - mixed.keys() - unchanged),
              "mixed", len(ids & mixed.keys()), "unchanged", len(ids & unchanged))
