"""Frozen aggregate-only evaluation on a temporary checkout."""
import collections
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys

work = Path(sys.argv[1])
root = Path.cwd()
base = "ada01a11b088b5d07c2f2e9ce5c6c608d189b7bd"
tree = work / "engine"
tree.mkdir()
corpus = root / "benchmarks/corpus"

def run(args, **kw):
    return subprocess.run(args, check=True, **kw)

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def norm(text):
    return "".join(c for c in text.casefold() if c.isalpha()).replace("ё", "е")

cc0 = work / "cc0"
print("CC0", digest(cc0), flush=True)
if digest(cc0) != "5ac7f364195ccee894e76185fc9505b7ed9c1a1b554e69b1a0760668a5f57106":
    raise ValueError("Unexpected snapshot")

seen = set()
for p in corpus.glob("*.tsv"):
    for row in p.read_text().splitlines():
        seen.add(norm(row.split("\t")[-1]))
for p in [*root.glob("crates/core/**/*.rs"), *root.glob("benchmarks/cli/src/*.rs")]:
    seen.update(norm(s) for s in re.findall(r'"([^"\n]{3,80})"', p.read_text()))
for x in ["ща", "щас"]:
    for y in "гляну приду буду иду проверю отвечу напишу посмотрю вернусь скажу".split():
        seen.add(norm(x+y))
seen.update(map(norm, ["not yet", "yes yet"]))
groups = {"rus": ["я мы", "ты вы", "он она оно они"], "eng": ["i we", "you", "he she it they"]}
patterns = {lang: re.compile("[" + alphabet + "]+(?: [" + alphabet + "]+){1,2}[.!?]")
            for lang, alphabet in [("rus", "а-яё"), ("eng", "a-z")]}
buckets = collections.defaultdict(dict)
with cc0.open() as stream:
    for row in stream:
        i, lang, text, *_ = row.rstrip("\r\n").split("\t")
        if lang not in groups or not patterns[lang].fullmatch(text.lower()):
            continue
        key = norm(text)
        if key in seen:
            continue
        clean = text[:-1].lower()
        head = clean.split()[0]
        person = next((j+1 for j,g in enumerate(groups[lang]) if head in g.split()), 0)
        rank = hashlib.sha256(("IS-short-v1:" + i).encode()).hexdigest()
        group = buckets[lang,person]
        item = (rank, i, clean, text)
        group[key] = min(group.get(key, item), item)

rows = []
labels = []
for lang in groups:
    for person in range(4):
        chosen = sorted(buckets[lang,person].values())[:200]
        if not chosen:
            raise ValueError("Empty group")
        print("STRATUM", lang, person, len(chosen))
        for _, i, clean, original in chosen:
            labels.append((lang,person))
            rows.append(("ru" if lang == "rus" else "en",clean,original))
for n, form in enumerate(["short","original"],1):
    p = work / (form+".tsv")
    p.write_text("".join(f"{r[0]}\t{r[n]}\n" for r in rows))
    pins = {"short":"beef6d9d41cda2ce6938f5489583a8c40b5063a49cfe66f3dd18f47864f4c149",
            "original":"6c9653d04c35e7c812737fec4d67218f05f178698d991149c2050fbefd0a8354"}
    if digest(p) != pins[form]:
        raise ValueError("Frozen cohort changed")
    print("SAMPLE", form, digest(p), len(rows), flush=True)

def build(label, sha, large, drop=""):
    with (work / "src.tar").open("wb") as stream:
        run(["git","archive",sha],stdout=stream)
    run(["tar","xf",work/"src.tar","-C",tree])
    for lang in ["ru","en"]:
        path = tree / "dictionaries" / (lang+"_common.txt")
        if large:
            shutil.copyfile(work/path.name, path)
        print("DICT",label,lang,digest(path))
    for form in ["short","original"]:
        shutil.copyfile(work/(form+".tsv"),tree/"benchmarks/corpus"/(form+".tsv"))
    bench = tree/"benchmarks/cli/src/corpus.rs"
    src = bench.read_text().replace('        "chat": chat(','''        "short": chat(include_str!("../../corpus/short.tsv"), &mut HashSet::new())?,
        "original": chat(include_str!("../../corpus/original.tsv"), &mut HashSet::new())?,
        "chat": chat(''').replace('"lang": lang, "exact": answers.map', '''"still": answers.each_ref().map(|s| s == &wrong),
            "lang": lang, "exact": answers.map''')
    bench.write_text(src)
    for path in (tree/"dictionaries").glob("*_common.txt"):
        path.touch()
    smart = tree/"crates/core/src/smart.rs"
    code = smart.read_text()
    if drop:
        start = code.index("fn "+drop+"(")
        start = code.index("{",start)+1
        end = code.index("\n}",start)
        smart.write_text(code[:start] + ("\n    None" if drop=="completed_russian" else "\n    false") + code[end:])
    smart.touch()
    (tree/"benchmarks/cli/src/main.rs").touch()
    run(["cargo","build","--release","--locked","-p","intentshift-bench"],cwd=tree,
        env=dict(os.environ,GIT_SHA=sha))
    binary = work/label
    shutil.copy2(tree/"target/release/intentshift-bench",binary)
    if large and not drop:
        proc = subprocess.run(["cargo","test","--locked","-p","intentshift-core","--no-fail-fast"],cwd=tree,capture_output=True,text=True)
        print("TEST",label,proc.returncode,re.findall(r"^test ([\w:]+) \.\.\. FAILED",proc.stdout,re.M),flush=True)
    return binary

def measure(binary):
    rss = work/"rss"
    report = json.loads(run(["/usr/bin/time","-f","%M","-o",rss,binary,"--corpus"],
                            cwd=work,capture_output=True).stdout)
    return int(rss.read_text()),report

def summary(name,r):
    for lang in ["ru","en"]:
        for n,mode in enumerate(["phrase","manual","online"]):
            s = r[lang][mode]
            print("FULL",name,lang,mode,*[s["sentence"][k]["count"] for k in ["corrected","mixed","unchanged","false_positives"]],
                  *[s[k]["count"] for k in ["corrected","unchanged","false_positives"]])
            for field in ["short","original","chat","chat_reserve","pairs"]:
                sample = [x for x in r[field] if x["lang"]==lang]
                if sample:
                    print("GROUP",name,lang,mode,field,len(sample),*[sum(x[k][n] for x in sample) for k in ["exact","still","changed"]])
            for field in ["commands", "yet"]:
                if lang == "en":
                    sample = r[field]
                    print("GROUP",name,lang,mode,field,len(sample),*[sum(x[k][n] for x in sample) for k in ["exact","still","changed"]])
            for field in ["clean","reserve"]:
                print("CLEAN",name,lang,mode,field,sum(x["changed"][n] for x in r[field].values() if x["lang"]==lang))
            if name in ("M0","large"):
                for p in range(4):
                    sample = [x for x,(_,g) in zip(r["short"],labels) if x["lang"]==lang and g==p]
                    print("PERSON",name,lang,mode,p,len(sample),*[sum(x[k][n] for x in sample) for k in ["exact","still","changed"]])
    sys.stdout.flush()

binaries = {name:build(name,base,name=="large") for name in ["M0","large"]}
memory = collections.defaultdict(list)
# Freeze the synthetic generator on M0 without polluting the size and RSS comparison.
cli = tree / "benchmarks/cli/src/main.rs"
for lang in ["ru","en"]:
    filename = lang+"_common.txt"
    shutil.copyfile(root/"dictionaries"/filename,tree/"dictionaries"/("fixed_"+filename))
    cli.write_text(cli.read_text().replace("/"+filename,"/fixed_"+filename))
run(["cargo","build","--release","--locked","-p","intentshift-bench"],cwd=tree)
for name,binary in [("M0",binaries["M0"]),("large",tree/"target/release/intentshift-bench")]:
    path = work / (name+".json")
    proc = subprocess.run([binary, "--seed","42","--samples","4000","--json",path],
                          cwd=work,capture_output=True)
    if path.exists():
        metrics = json.loads(path.read_text())
        for interface in metrics["interfaces"]:
            print("SYNTH",name,interface["interface"],json.dumps(interface["words"],separators=(",",":")))
    else:
        print("SYNTH_MISSING",name,proc.returncode)
for i in range(6):
    for name in list(binaries)[::1 if i%2==0 else -1]:
        peak, report = measure(binaries[name])
        if not i:
            summary(name,report)
        memory[name].append(peak)
for name, binary in binaries.items():
    print("RESOURCE",name,binary.stat().st_size,memory[name],statistics.median(memory[name]),flush=True)
summary("M0_no_inflection",measure(build("M0_no_inflection",base,False,"inflected_pair"))[1])
for drop in ["inflected_pair","supported_pair","completed_russian"]:
    binary = build(drop,base,True,drop)
    summary(drop,measure(binary)[1])
