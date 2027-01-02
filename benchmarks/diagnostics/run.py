"""Aggregate diagnostics on known data. No fitting or held-out input."""
from pathlib import Path
import collections,json,subprocess,sys
linear=Path("benchmarks/linear")
source=(linear/"run.py").read_text()
exec(source[:source.index('for f in ["fit","runner"]')])
assert digest(linear/"frozen.json")=="b0cd1e4a3405a9a2837f96bdaddd954f87ac72ca3a363af31a02f979c55d9075"
w=json.loads((linear/"frozen.json").read_text())["weights"]
smart=core/"smart.rs"
a=smart.read_text()
c=(linear/"model.rs").read_text()
# Keep the original scorer up to its strict threshold.
scorer=c[c.index("fn native"):c.index("    if score<=threshold")]
scorer=scorer.replace("fn evaluate(s:&str)->Decision","pub fn candidate(s:&str)->(f64,String)").replace("Decision::keep(ReasonCode::LowMarginAbstain,0.)",'(-1e9,s.to_owned())')
# Reuse the token proposals only to calculate vetoes, never as positive votes.
flags=a[a.index("        let tokens = tokenize(slice, self.online);"):a.index("        if !self.manual\n            && !self.online")]
guards=a[a.index("        let mut proposals: Vec<Proposal>"):a.index("        self.resolve_gates(")]
assert guards.count("*proposal = Proposal::keep(")==2
guards=guards.replace("*proposal = Proposal::keep(","blocked=true; *proposal = Proposal::keep(")
flags=flags.replace("all_letter_protected","_all_letter_protected")
flags=flags[:flags.index("        if tokens.is_empty()")]+flags[flags.index("        let n = tokens.len();"):]
smart.write_text(a+f"\nconst BASE:bool=false; const W:[f64;27]={w};\n"+scorer+"""
    (score,s[..range.start].to_owned()+&out+&s[range.end..])
}
pub fn veto(slice:&str)->u8 {
    if ambiguous_command(slice){return 1}
    let spans=protect::detect_protected(slice);
    Planner{base:0,spans:&spans,mode:Mode::Automatic,manual:false,online:false,tentative_last:false}.veto(slice)
}
impl Planner<'_>{
    fn veto(&self,slice:&str)->u8{
"""+flags+"""
        if has_protected_or_tech {return 2}
        let mut blocked=false;
"""+guards+"""
        if !blocked {0} else if n==2 {3} else {4}
    }
}
""")
shutil.copyfile("benchmarks/diagnostics/probe.rs",core/"bin/probe.rs")
run(["cargo","build","--locked","--release","-p","intentshift-core","--bin","probe"],cwd=tree)
data=tree/"benchmarks/corpus"
cases=[]
def add(task,group,lang,pattern,s):
    cases.append((task,group,lang,pattern,s))
for lang in ["ru","en"]:
    for line in (data/("rus.tsv" if lang=="ru" else "eng.tsv")).read_text().splitlines():
        s=line.split("\t")[1]
        for pat in ["all","clean","start","end","prefix","suffix"]:
            add("manual","v1",lang,pat,s)
for form in ["short","original"]:
    for row in (work/(form+".tsv")).read_text().splitlines():
        lang,s=row.split("\t")
        for pat in ["all","clean"]:
            add("phrase",form,lang,pat,s)
for group in ["clean","reserve","chat","chat_reserve"]:
    for row in (data/(group+".tsv")).read_text().splitlines():
        lang,*cat,s=row.split("\t")
        for task in ["manual","phrase"]:
            add(task,"control",lang,"clean",s)
            if task=="phrase":add(task,"src-"+group,lang,"clean",s)
            if cat:add(task,"cat-"+cat[0],lang,"clean",s)
for cmd in "ls cp mv rm cd du df ps wc ln sh vi cat git pwd sed awk ssh tar cut env man top tee".split():
    for arg in "ghbd. ghjdth. gjcvjnh. data. test. file.".split():
        for task in ["manual","phrase"]:add(task,"cmd","en","clean",cmd+" "+arg)
for lang,s in [("ru","ща ага"),("en","aka vs"),("ru","ок ща гляну"),("en","k8s svc ns pod"),("en","ls ghbd.")]:
    add("phrase","probe",lang,"clean",s)
for lang,s in [("ru","я уже дома."),("ru","привет, как дела"),("en","hello, my friend"),("ru","привет, мир"),("ru","как дела?"),("en","we are home."),("ru","проверь файл завтра"),("en","send this today"),("ru","привет мир"),("en","hello world"),("en","git status"),("ru","смотри https://example.org")]:
    for pat in ["clean","start","end"]:add("manual","demo",lang,pat,s)
inputs="".join(f"{task}\t{lang}\t{pat}\t{s}\n" for task,g,lang,pat,s in cases)
out=run([tree/"target/release/probe"],input=inputs,text=True,capture_output=True).stdout.splitlines()
assert len(out)==len(cases)
manual=collections.defaultdict(collections.Counter)
phr=collections.defaultdict(list)
for (task,g,lang,pat,s),row in zip(cases,out):
    x,*rest=row.split("\t")
    if task=="phrase":
        base_ans,score,veto,y=rest
        if g=="probe":
            print("PROBE",s,score,veto,int(base_ans!=s))
            continue
        if g.startswith("cat-"):continue
        phr[g,lang,pat].append((s,x,base_ans,float(score),int(veto),y))
        continue
    last,blocked,*answers=rest
    if g=="demo":
        print("DEMO",pat,json.dumps([x,answers[1],answers[3],answers[5]],ensure_ascii=False))
        continue
    for j,name in enumerate(["A","S","F","D"]):
        broken,y=answers[2*j:2*j+2]
        key=(g,lang,pat if pat in ("all","clean","prefix","suffix") else ("wrongLast" if last=="1" else "rightLast"),name)
        c=manual[key]
        c["N"]+=1
        c["E"]+=int(y==s)
        c["K"]+=int(y==x)
        c["P"]+=int(y!=x and y!=s)
        c["B"]+=int(blocked)
        c["V"]+=int(broken)
        c["L"]+=int(any(a.isalpha() and a==b!=d for a,b,d in zip(s,x,y)))
        c["M"]+=int(any(not a.isalpha() and a==b!=d for a,b,d in zip(s,x,y)))
        lost=0
        for a,b,d in zip(s.split(),x.split(),y.split(),strict=True):
            if a==b:
                c["T"]+=1
                lost+=int(a!=d)
            else:
                c["W"]+=1
                c["R"]+=int(a==d)
        c["H"]+=int(lost>0)
        c["Z"]+=lost
        if name in ("F","D"):assert not int(broken)
for key,c in sorted(manual.items()):
    print("M",*key,*[c[k] for k in "NEKPBVLMTHZWR"])
for key,items in sorted(phr.items()):
    if key[0].startswith("src-"):
        print("SOURCE",*key,len(items),[sum(score>cut and guard in (0,4) and x!=y for s,x,a,score,guard,y in items) for cut in [-2,-1,0,1,2]])
        continue
    print("VETO",*key,*[sum(r[4]==j for r in items) for j in range(5)])
    def measure(variant,cut):
        e=k=p=0
        for s,x,a,score,guard,y in items:
            out=a if variant=="A" else y if score>cut and (variant=="C" or not guard or (variant=="Pair" and guard==4)) else x
            e+=out==s
            k+=out==x
            p+=out!=x and out!=s
        return [e,k,p]
    print("BASE",*key,len(items),*measure("A",0))
    if key[2]=="all":
        print("REASONS",*key,[sum(guard==4 and score>2 and y==s and x.endswith(ch) for s,x,a,score,guard,y in items) for ch in ["/","&","!"]])
    for cut in range(-2,17):
        print("P",*key,cut,*measure("C",cut),*measure("G",cut),*measure("Pair",cut))
