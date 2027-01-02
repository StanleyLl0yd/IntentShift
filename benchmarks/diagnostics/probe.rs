use intentshift_core::{smart::*, types::*,layout::{self,Direction},protect};
use std::io::{self,BufRead};

fn apply(s:&str,d:Decision)->String {
    let mut result=s.to_string();
    if let Action::Replace(e)=d.action{
        assert!(e.range.slice(s)==Some(&e.expected_original));
        result.replace_range(e.range.start..e.range.end,&e.replacement);
    }
    result
}
fn main(){
    for line in io::stdin().lock().lines().map_while(Result::ok){
        let mut cols=line.splitn(4,'\t');
        let task=cols.next().unwrap();
        let ru=cols.next().unwrap()=="ru";
        let pattern=cols.next().unwrap();
        let truth=cols.next().unwrap();
        let (native,other,dir,back)=if ru {
            (LayoutId::RuJcuken,LayoutId::UsQwerty,Direction::RuToEn,Direction::UsToRu)
        } else {
            (LayoutId::UsQwerty,LayoutId::RuJcuken,Direction::UsToRu,Direction::RuToEn)
        };
        let half=truth.split_inclusive(char::is_whitespace).count()/2;
        let mut last=false;
        let mut input=String::new();
        for (i,w) in truth.split_inclusive(char::is_whitespace).enumerate(){
            last=match pattern{"prefix"=>i<half,"suffix"=>i>=half,"all"=>true,"end"=>i%2==0,"start"=>i%2==1,_=>false};
            if last{input.push_str(&layout::convert(w,dir))}else{input.push_str(w)}
        }
        let s=&input;
        let active=if last{other}else{native};
        if task=="phrase" {
            let a=apply(s,decide(&SmartInput{fragment:s,active_range:None,current_layout:active,mode:Mode::Automatic}));
            let (score,out)=candidate(s);
            println!("{s}\t{a}\t{score}\t{}\t{out}",veto(s));
            continue;
        }
        let manual=|target_range|apply(s,decide_manual(&ManualInput{fragment:s,target_range,cursor_utf16:s.encode_utf16().count(),selection_utf16:None,current_layout:active}));
        let range=Range{start:0,end:s.len()};
        let spans=protect::detect_protected(s);
        let blocked=protect::overlaps_protected(range,&spans);
        let force=|d|if blocked{s.clone()}else{layout::convert(s,d)};
        let answers=[manual(None),manual(Some(range)),force(if last{back}else{dir}),force(back)];
        print!("{s}\t{}\t{}",u8::from(last),u8::from(blocked));
        for a in answers {
            let broken=spans.iter().any(|p|{
                let n=s[..p.range.start].chars().count();
                let text=&s[p.range.start..p.range.end];
                !a.chars().skip(n).take(text.chars().count()).eq(text.chars())
            });
            print!("\t{}\t{a}",u8::from(broken));
        }
        println!();
    }
}
