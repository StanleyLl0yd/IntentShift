fn hybrid(i: &SmartInput<'_>) -> (bool, String) {
    let s = i.fragment;
    let mut latin = false;
    let mut cyr = false;
    let mut other = false;
    for ch in s.chars().filter(|ch| ch.is_alphabetic()) {
        match ch {
            'a'..='z' | 'A'..='Z' => latin = true,
            'а'..='я' | 'А'..='Я' | 'ё' | 'Ё' => cyr = true,
            _ => other = true,
        }
    }
    if other || latin == cyr {
        return (false, apply_decision(s, &smart::decide(i)).unwrap());
    }
    if matches!(smart::veto(s), 1..=3) {
        return (true, s.to_owned());
    }
    let (score, y) = smart::candidate(s);
    (true, if score > 2.0 { y } else { s.to_owned() })
}

fn compare(group: &str, id: &str, lang: &str, input: &str, expected: &str, layout: LayoutId) {
    let i = SmartInput {fragment: input, active_range: None, current_layout: layout, mode: Mode::Automatic};
    let a = apply_decision(input, &smart::decide(&i)).unwrap();
    let (model, h) = hybrid(&i);
    if !model { assert!(a == h); }
    let spans = protect::detect_protected(input);
    let broken = |out: &str| spans.iter().any(|p| {
        let start = input[..p.range.start].chars().count();
        let src = &input[p.range.start..p.range.end];
        !out.chars().skip(start).take(src.chars().count()).eq(src.chars())
    });
    let cause = if !model {"rules"} else if h!=input {"edited"} else {
        match smart::veto(input) {
            1 => "command", 2 if !spans.is_empty() => "protected", 2 => "tech",
            3 => "pair", _ => "score_or_range",
        }
    };
    println!("{}", serde_json::json!([group,id,lang,input,expected,a,h,model,broken(&a),broken(&h),cause]));
}

fn experiment() {
    use std::io::BufRead;
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let parts: Vec<_> = line.splitn(5, '\t').collect();
        let [group,id,lang,pattern,truth] = parts[..] else { panic!("format") };
        let (native,other,dir) = if lang=="ru" {
            (LayoutId::RuJcuken,LayoutId::UsQwerty,Direction::RuToEn)
        } else {
            (LayoutId::UsQwerty,LayoutId::RuJcuken,Direction::UsToRu)
        };
        let half=truth.split_inclusive(char::is_whitespace).count()/2;
        let mut last=false;
        let mut input=String::new();
        for (k,w) in truth.split_inclusive(char::is_whitespace).enumerate() {
            last=match pattern {
                "all"=>true, "prefix"=>k<half, "suffix"=>k>=half,
                "odd"=>k%2==0, "even"=>k%2==1, "clean"=>false, _=>panic!("pattern"),
            };
            if last {input.push_str(&layout::convert(w,dir))} else {input.push_str(w)}
        }
        compare(group,id,lang,&input,truth,if last {other} else {native});
    }
    let cases=generate_cases(4000,42,&build_pools());
    let mut stats:[[WordCounts;2];2]=Default::default();
    for (n,c) in cases.iter().enumerate() {
        let en=matches!(c.direction,"ru_to_en"|"keep_en");
        let g=format!("syn-{}-{}",c.kind,if c.keep {"clean"} else {"all"});
        compare(&g,&(n+1).to_string(),if en {"en"} else {"ru"},&c.input,&c.expected,c.layout);
        let i=SmartInput {fragment:&c.input,active_range:None,current_layout:c.layout,mode:Mode::Automatic};
        stats[0][usize::from(en)].score(c,&apply_decision(&c.input,&smart::decide(&i)).unwrap());
        stats[1][usize::from(en)].score(c,&hybrid(&i).1);
    }
    eprintln!("CLI {}",serde_json::to_string(&stats).unwrap());
}
