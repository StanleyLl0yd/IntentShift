use intentshift_core::{smart::*,types::*,layout::{self,Direction},protect};
use std::{io::{self,BufRead},time::Instant};

fn apply(mut s:String,d:Decision)->String{
    if let Action::Replace(e)=d.action{
        assert!(e.range.slice(&s)==Some(&e.expected_original));
        if protect::overlaps_protected(e.range,&protect::detect_protected(&s)){
            if protect::detect_protected(&s).iter().any(|p|e.range.start<p.range.end && p.range.start<e.range.end &&
                !e.replacement.contains(&s[p.range.start..p.range.end])){eprintln!("SPAN");}
        }
        s.replace_range(e.range.start..e.range.end,&e.replacement);
    }
    s
}
fn process(s:&str,mut l:LayoutId,m:usize,times:&mut Vec<u128>)->String{
    if m==2 {
        let mut p=String::new();
        for chunk in format!("{s} ").split_inclusive(char::is_whitespace){
            p.push_str(chunk);
            let start=Instant::now();
            let d=decide_online_prefix(&p,l,Mode::Automatic);
            times.push(start.elapsed().as_nanos());
            if let NextLayout::Switch(next)=d.next_layout{l=next}
            p=apply(p,d);
        }
        p.pop();
        p
    }else{
        let start=Instant::now();
        let d=if m==0{decide(&SmartInput{fragment:s,active_range:None,current_layout:l,mode:Mode::Automatic})}
        else{decide_manual(&ManualInput{fragment:s,target_range:None,cursor_utf16:s.encode_utf16().count(),selection_utf16:None,current_layout:l})};
        times.push(start.elapsed().as_nanos()/s.split_whitespace().count().max(1) as u128);
        apply(s.to_owned(),d)
    }
}
fn main(){
    let mut times:[Vec<u128>;3]=Default::default();
    for row in io::stdin().lock().lines().map_while(Result::ok){
        let Some((lang,s))=row.split_once('\t') else{continue};
        let (l,t,dir)=if lang=="ru"{(LayoutId::RuJcuken,LayoutId::UsQwerty,Direction::RuToEn)}
            else{(LayoutId::UsQwerty,LayoutId::RuJcuken,Direction::UsToRu)};
        let wrong=layout::convert(s,dir);
        for (m,ts) in times.iter_mut().enumerate(){
            let out=process(&wrong,t,m,ts);
            let clean=process(s,l,m,ts);
            let status=if out==s{2}else if out==wrong{0}else{1};
            let mut stats=[0;4];
            for (((w,o),a),c) in s.split_whitespace().zip(wrong.split_whitespace()).zip(out.split_whitespace()).zip(clean.split_whitespace()){
                stats[0]+=1;
                stats[1]+=usize::from(w==a);
                stats[2]+=usize::from(w!=a&&a!=o);
                stats[3]+=usize::from(w!=c);
            }
            print!("{status} {} {} {} {} {} ",usize::from(clean!=s),stats[0],stats[1],stats[2],stats[3]);
        }
        println!();
    }
    for mut t in times{
        let cold=t[0];
        let n=t.len();
        let data=&mut t[200.min(n/2)..];
        data.sort_unstable();
        eprintln!("TIME {cold} {} {} {}",data[data.len()/2],data[data.len()*95/100],data[data.len()*99/100]);
    }
}
