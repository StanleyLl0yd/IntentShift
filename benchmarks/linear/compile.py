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
    if name!="A":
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


binary=variant("A",[0.0]*27)
inputs=""
for line in zip(*[(tree/f"benchmarks/corpus/{lang}.tsv").read_text().splitlines() for lang in ["rus","eng"]]):
    for lang,row in zip(["ru","en"],line):
        inputs+=lang+"\t"+row.split("\t")[1]+"\n"
for i in range(7):
    results,rss,times,violations=evaluate(binary,inputs)
    if i==0:
        print("BASELINE",base,binary.stat().st_size,counts(results[::2]),counts(results[1::2]))
    print("RESOURCES",rss,times,violations)
for name in "BC":
    variant(name,[0.0]*27,0.0)
build("fit")
