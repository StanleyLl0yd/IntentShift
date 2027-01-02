def report(name,binary):
    for form,data in [("short",dev.splitlines()[:len(rows)]),("original",dev.splitlines()[len(rows):]),("blind",long.splitlines()),("controls",controls.splitlines())]:
        raw,_,_,span=evaluate(binary,"\n".join(data)+"\n")
        for lang in ["ru","en"]:
            print("TABLE",name,form,lang,counts([x for x,line in zip(raw,data) if line.startswith(lang)]),span)
def regression(name):
    run(["cargo","build","--release","--locked","-p","intentshift-bench"],cwd=tree)
    cli=tree/"target/release/intentshift-bench"
    raw=json.loads(run([cli,"--corpus"],cwd=tree,capture_output=True).stdout)
    for lang in ["ru","en"]:
        result=[]
        for mode in ["phrase","manual","online"]:
            row=raw[lang][mode]
            result.append([row["sentence"][k]["count"] for k in ["corrected","mixed","unchanged","false_positives"]]+[row["corrected"]["total"]]+[row[k]["count"] for k in ["corrected","partial","false_positives"]])
        print("TABLE",name,"v1",lang,result,0)
    for k in ["clean","reserve","commands","chat","chat_reserve","pairs","yet"]:
        data=raw[k]
        if isinstance(data,dict): data=list(data.values())
        print("GUARD",name,k,len(data),[[sum(r.get(f,[0]*3)[j] for r in data) for j in range(3)] for f in ["changed","exact"]])
    path=work/"synthetic.json"
    run([cli,"--seed","42","--samples","4000","--json",path],cwd=tree,capture_output=True)
    obj=json.loads(path.read_text())
    print("CURATED",name,[obj["curated"][k] for k in ["passed","total","keep_false_positives","keep_cases","protected_violations"]],obj["session_controller"]["failed"])
    print("CODE",name,[(sum(r["category"]==cat for r in list(raw["clean"].values())+list(raw["reserve"].values())),[sum(r["changed"][i] for r in list(raw["clean"].values())+list(raw["reserve"].values()) if r["category"]==cat) for i in range(3)]) for cat in ["code","command","technical"]])
    for row in obj["interfaces"]:
        print("SYN",name,row["interface"],[[w[k] for k in ["corrected","total","false_positives","clean"]] for w in row["words"]],[[row[g][k] for k in keys] for g,keys in [("fix_overall",["correct","total","protected_violations","abstained"]),("keep_overall",["false_positives","total","protected_violations"])]])

params=scripts/"frozen.json"
print("PARAMETERS",digest(params),params.stat().st_size)
spec=json.loads(params.read_text())
assert spec["train"]==hashlib.sha256(train.encode()).hexdigest()
for lang in ["ru","en"]:
    def overlap(data):
        lines=[s.split("\t")[1].lower().rstrip("!?.").split() for s in data.splitlines() if s.startswith(lang+"\t")]
        return [{w for line in lines for w in line},{(line[0],len(line)) for line in lines},{norm(" ".join(line)) for line in lines}]
    print("OVERLAP",lang,[(len(a&b),len(b)) for a,b in zip(overlap(train),overlap(dev))])
for name in "ABC":
    binary=variant(name,spec["weights"],spec.get(name,0))
    report(name,binary)
    regression(name)
    print("BINARY",name,binary.stat().st_size,digest(binary))
metrics=collections.defaultdict(list)
for i in range(7):
    for name in ("ABC","BCA","CAB")[i%3]:
        _,rss,times,span=evaluate(work/name,dev)
        metrics[name].append([rss]+sum(times,[]))
        print("RUN",name,i,rss,times,span)
for name in "ABC":
    print("MEDIAN",name,[statistics.median(c) for c in zip(*metrics[name])])

# Attribute false edits at the preceding grid point. Frozen parameters stay unchanged.
for name,cut in [("B",4),("C",12)]:
    diag=variant(name,spec["weights"],cut)
    raw,_,_,_=evaluate(diag,dev+controls)
    offset=0
    for part,size in [("short",len(rows)),("original",len(rows))]+[(k,len((tree/f"benchmarks/corpus/{k}.tsv").read_text().splitlines())) for k in ["clean","reserve","chat","chat_reserve"]]+[("commands",144)]:
        data=raw[offset:offset+size]
        print("DIAG",name,cut,part,len(data),sum(any(x[1::6]) for x in data),[sum(x[i] for x in data) for i in (1,7,13)])
        offset+=size
    assert offset==len(raw)
