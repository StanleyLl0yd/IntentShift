"""Compare immutable Git trees on one private sample. Run on Linux."""

import json
import os
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

from prepare import digest

ROOT = Path(__file__).resolve().parents[2]
WORK = Path(sys.argv[1]).resolve()
BASE = "f5677f57b692f5cf5a8cd0973fbe54d42c4fa2aa"
FIXED = "252da6e53204aed1c7358fce061da211789d7fa4"


def variant(label, commit):
    tree = WORK / label
    tree.mkdir()
    with (WORK / "tree.tar").open("wb") as stream:
        subprocess.run(["git", "archive", commit], cwd=ROOT, stdout=stream, check=True)
    subprocess.run(["tar", "xf", WORK / "tree.tar"], cwd=tree, check=True)
    for lang in ("rus", "eng"):
        file = f"{lang}.tsv"
        shutil.copyfile(WORK / file, tree / "benchmarks/corpus" / file)
    if label == "wordfreq":
        for lang in ("ru", "en"):
            file = f"{lang}_common.txt"
            shutil.copyfile(WORK / file, tree / "dictionaries" / file)
    for path in sorted((tree / "dictionaries").glob("*.txt")):
        digest(label + "/" + path.name, path.read_bytes())
    env = dict(os.environ, GIT_SHA=commit, CARGO_TARGET_DIR=str(tree / "target"))
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "intentshift-bench"],
                   cwd=tree, check=True, env=env)
    binary = tree / "target/release/intentshift-bench"
    return binary


def measure(binary):
    rss = WORK / "rss"
    proc = subprocess.run(["/usr/bin/time", "-f", "%M", "-o", rss, binary, "--corpus"],
                          check=True, capture_output=True, cwd=binary.parent)
    raw = json.loads(proc.stdout)
    results = {}
    for lang in ("ru", "en"):
        for mode in ("phrase", "manual", "online"):
            data = raw[lang][mode]
            results[lang + "-" + mode] = {
                k: v for k, v in data.items() if not k.startswith("top_")
            }
    return int(rss.read_text()), results


binaries = {name: variant(name, sha) for name, sha in
            [("initial", BASE), ("fixed", FIXED), ("wordfreq", FIXED)]}
memory = {name: [] for name in binaries}
metrics = {}
for iteration in range(6):
    order = list(binaries)
    for name in order[iteration % 3:] + order[:iteration % 3]:
        peak, counts = measure(binaries[name])
        if metrics.setdefault(name, counts) != counts:
            raise RuntimeError("Non-deterministic report")
        memory[name].append(peak)
for name, binary in binaries.items():
    print("SIZE", name, binary.stat().st_size, "RSS_KiB", memory[name],
          "median", statistics.median(memory[name]))
    for key, data in metrics[name].items():
        print("METRIC", name, key, json.dumps(data, separators=(",", ":")))
