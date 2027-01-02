"""Known Phrase inputs only. Build in an extracted main tree."""
from pathlib import Path
import collections,json,subprocess,sys
diag=Path("benchmarks/diagnostics/run.py").read_text()
exec(diag[:diag.index('shutil.copyfile("benchmarks/diagnostics')])
data=tree/"benchmarks/corpus"
folder=Path("benchmarks/hybrid")
cli=tree/"benchmarks/cli/src/main.rs"
code=cli.read_text()
assert code.count("fn main() {")==1
cli.write_text(code.replace("fn main() {",'''fn main() {
    if std::env::args().nth(1).as_deref()==Some("--hybrid") {
        experiment();
        return;
    }''')+"\n"+(folder/"hybrid.rs").read_text())
run(["cargo","build","--locked","--release","-p","intentshift-bench"],cwd=tree)
cases=[]
def add(group,id,lang,s,patterns=("all","clean")):
    for pat in patterns:
        cases.append(f"{group}-{pat}\t{id}\t{lang}\t{pat}\t{s}\n")
for lang in ["ru","en"]:
    for line in (data/("rus.tsv" if lang=="ru" else "eng.tsv")).read_text().splitlines():
        ident,s=line.split("\t")
        add("v1",ident,lang,s,("all","clean","prefix","suffix","odd","even"))
for form in ["short","original"]:
    for i,line in enumerate((work/(form+".tsv")).read_text().splitlines(),1):
        lang,s=line.split("\t")
        add(form,i,lang,s)
# Replay only the frozen #26 sampler and its pins.
sampler=source[source.index("prior={"):source.index("    strata=")]
sampler=sampler[:sampler.index("    if key in seen or")]+sampler[sampler.index('train=[]'):]
exec(sampler+'    for _,ident,s in selected: add("blind",ident,lang[:2],s)\n')
known=set()
for group in ["clean","reserve","chat","chat_reserve"]:
    for i,line in enumerate((data/(group+".tsv")).read_text().splitlines(),1):
        lang,*cat,s=line.split("\t")
        known.add(s)
        add(group+("-"+cat[0] if cat else ""),i,lang,s,("clean",) if cat else ("all","clean"))
for i,s in enumerate(["not yet","yes yet"],1):add("yet",i,"en",s)
for x in ["ща","щас"]:
    for y in "гляну приду буду иду проверю отвечу напишу посмотрю вернусь скажу".split():
        add("pairs",len(cases),"ru",x+" "+y)
for cmd in "ls cp mv rm cd du df ps wc ln sh vi cat git pwd sed awk ssh tar cut env man top tee".split():
    for arg in "ghbd. ghjdth. gjcvjnh. data. test. file.".split():
        s=cmd+" "+arg
        known.add(s)
        add("legacy",len(cases),"en",s,("clean",))
matrix=(folder/"matrix.tsv").read_text().splitlines()
print("MATRIX",len(matrix),digest(folder/"matrix.tsv"))
assert len(set(matrix))==len(matrix)==120
for i,row in enumerate(matrix,1):
    g,s=row.split("\t")
    if s in known:print("DUPLICATE",i)
    add("new-"+g,i,"ru" if re.search("[а-яёА-ЯЁ]",s) else "en",s,("clean",))
known.update(row.split("\t")[1] for row in matrix)
extra=(folder/"extra.tsv").read_text().splitlines()
assert len(extra)==32
for i,row in enumerate(extra,1):
    g,s=row.split("\t")
    assert s not in known
    known.add(s)
    add("extra-"+g,i,"ru" if re.search("[а-яёА-ЯЁ]",s) else "en",s,("clean",))
proc=run([tree/"target/release/intentshift-bench","--hybrid"],input="".join(cases),text=True,capture_output=True)
print(proc.stderr.strip())
records=proc.stdout.splitlines()
assert len(records)==len(cases)+4000
summary=collections.defaultdict(lambda:[0]*17)
causes=collections.Counter()
damage=[]
for row in records:
    group,id,lang,x,s,a,h,model,va,vh,cause=json.loads(row)
    causes[group,lang,cause]+=1
    clean=group.endswith("-clean")
    if clean: assert s==x
    assert len(x)==len(s)==len(a)==len(h)
    key=(group,lang)
    for name,y,broken in [("A",a,va),("H",h,vh)]:
        c=summary[key+(name,)]
        wrong=fixed=correct=lost=0
        for w,t,o in zip(x.split(),s.split(),y.split(),strict=True):
            if w==t:
                correct+=1
                lost+=int(o!=w)
            else:
                wrong+=1
                fixed+=int(o==t)
        positions=[i+1 for i,(w,t,o) in enumerate(zip(x,s,y)) if w==t!=o]
        metrics=[1,model,y==s,y==x,y!=x and y!=s,wrong,fixed,correct,lost,lost>0,broken,bool(positions),len(positions),y!=x and clean,a==s and h!=s,h==s and a!=s,a!=h]
        for j,k in enumerate(metrics):c[j]+=int(k)
        if positions or broken:
            public=not group.startswith(("v1-","blind-","short-","original-"))
            damage.append([group,id,lang,name,positions,broken,*([x,y,s] if public else [])])
for (g,l,why),n in sorted(causes.items()):
    if g.endswith("-all"):print("ROUTE",g,l,why,n)
for key,c in sorted(summary.items()):print("ROW",*key,*c)
print("DAMAGE",len(damage))
for row in damage:print("LOSS",json.dumps(row,ensure_ascii=False,separators=(",",":")))
(work/"damage.json").write_text(json.dumps(damage,ensure_ascii=False,indent=2))
