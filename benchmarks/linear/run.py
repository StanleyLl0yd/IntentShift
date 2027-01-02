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
project = Path.cwd()
scripts = project / "benchmarks/linear"
root = work / "dev-source"
root.mkdir()
subprocess.run("git archive a2d764ff8aae8c6bfde9e96c7d715f29a3c58763 | tar xf - -C "+str(root),shell=True,check=True)
base = "aae642921743b4f9a99255561b8d39424968728f"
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
if digest(cc0) != "58198c00ab3edc43bcd4e61773c7a84ad68e815534df7e3b69544573a4a585af":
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
    print("SAMPLE", form, digest(p), len(rows), flush=True)


os.chdir(project)
run(["bash","-ec",f"git archive {base} | tar xf - -C {tree}"])
core=tree/"crates/core/src"
(core/"bin").mkdir(exist_ok=True)
for f in ["fit","runner"]:
    shutil.copyfile(scripts/(f+".rs"),core/"bin"/(f+".rs"))
weights=core/"weights.rs"
os.environ["GIT_SHA"]=base
def build(name):
    proc=run(["cargo","build","--release","--locked","-p","intentshift-core","--bin",name],cwd=tree)
    return tree/"target/release"/name

def variant(name,w,cut=None):
    if name=="A":
        (core/"smart.rs").write_bytes(run(["git","show",base+":crates/core/src/smart.rs"],capture_output=True).stdout)
    else:
        shutil.copyfile(scripts/"model.rs",core/"smart.rs")
        threshold='static V:std::sync::OnceLock<f64>=std::sync::OnceLock::new(); *V.get_or_init(||std::env::args().nth(1).unwrap().parse().unwrap())' if cut is None else repr(float(cut))
        weights.write_text(f'const BASE:bool={str(name=="B").lower()};const W:[f64;27]={w};fn threshold()->f64{{{threshold}}}')
    binary=work/name
    shutil.copy2(build("runner"),binary)
    return binary

def evaluate(binary,inputs,cut=None):
    args=[str(binary)]+([] if cut is None else [str(cut)])
    rss=work/"rss"
    proc=run(["/usr/bin/time","-o",rss,"-f","%M",*args],input=inputs,text=True,capture_output=True)
    parsed=[[int(x) for x in line.split()] for line in proc.stdout.splitlines()]
    assert len(parsed)==len(inputs.splitlines()) and all(len(r)==18 for r in parsed)
    times=[list(map(int,l.split()[1:])) for l in proc.stderr.splitlines() if l.startswith("TIME ")]
    return parsed,int(rss.read_text()),times,proc.stderr.count("SPAN")

def counts(data):
    out=[]
    for i in [0,6,12]:
        out.append([sum(x[i]==v for x in data) for v in [2,1,0]]+[sum(x[j] for x in data) for j in range(i+1,i+6)])
    return out

dev=(work/"short.tsv").read_text()+(work/"original.tsv").read_text()
seen.update(norm(x.split("\t")[1]) for x in dev.splitlines())
for path in (tree/"benchmarks/corpus").glob("*.tsv"):
    seen.update(norm(x.split("\t")[-1]) for x in path.read_text().splitlines())
controls=""
for name in ["clean","reserve","chat","chat_reserve"]:
    for line in (tree/f"benchmarks/corpus/{name}.tsv").read_text().splitlines():
        p=line.split("\t")
        controls+=p[0]+"\t"+p[-1]+"\n"
for cmd in "ls cp mv rm cd du df ps wc ln sh vi cat git pwd sed awk ssh tar cut env man top tee".split():
    for arg in "ghbd. ghjdth. gjcvjnh. data. test. file.".split():
        controls+=f"en\t{cmd} {arg}\n"
seen.update(norm(x.split("\t")[1]) for x in controls.splitlines())

if (scripts/"final.py").exists():
    exec((scripts/"final.py").read_text())
    sys.exit()

prior={lang:{norm(x.split("\t")[1]) for x in (corpus/(lang+".tsv")).read_text().splitlines()} for lang in groups}
blind=collections.defaultdict(dict)
pool=collections.defaultdict(dict)
for line in cc0.open():
    i,lang,s,*_=line.rstrip("\r\n").split("\t")
    if lang not in groups: continue
    alphabet="а-яё" if lang=="rus" else "a-z"
    key=norm(s)
    if 4<=len(re.findall(f"[{alphabet}]+",s.lower()))<=18 and re.fullmatch(rf"""[{alphabet} ,:;'’"«»\-–—]+[.!?]""",s.lower()):
        if key not in prior[lang]:
            rank=hashlib.sha256(f"IntentShift-blind-20270101:{i}".encode()).digest()
            item=(rank,int(i),s)
            blind[lang][key]=min(blind[lang].get(key,item),item)
    if key in seen or not re.fullmatch(rf"[{alphabet}]+(?: [{alphabet}]+){{1,9}}[.!?]",s.lower()): continue
    rank=hashlib.sha256(("IntentShift-linear-v1"+i).encode()).hexdigest()
    item=(rank,s)
    pool[lang][key]=min(pool[lang].get(key,item),item)
train=""
long=""
for lang in groups:
    selected=sorted(blind[lang].values())[:1000]
    pin=hashlib.sha256("".join(f"{i}\t{t}\n" for _,i,t in selected).encode()).hexdigest()
    print("BLIND",lang,pin,len(selected))
    long+="".join(f"{lang[:2]}\t{t}\n" for _,i,t in selected)
    seen.update(norm(t) for _,i,t in selected)
    chosen=sorted(v for k,v in pool[lang].items() if k not in seen)[:30000]
    print("TRAIN",lang,len(chosen),collections.Counter(len(s.split()) for _,s in chosen))
    for _,s in chosen:
        for t in (s,s[:-1].lower()):
            train+=lang[:2]+"\t"+t+"\n"
print("TRAIN_HASH",hashlib.sha256(train.encode()).hexdigest())
def report(name,binary):
    for form,data in [("short",dev.splitlines()[:len(rows)]),("original",dev.splitlines()[len(rows):]),("blind",long.splitlines()),("controls",controls.splitlines())]:
        raw,_,_,span=evaluate(binary,"\n".join(data)+"\n")
        for lang in ["ru","en"]:
            print("TABLE",name,form,lang,counts([x for x,line in zip(raw,data) if line.startswith(lang)]),span)
report("A",variant("A",[0.0]*27,0))
