use crate::{dict,layout,morph,ngrams,protect};
use crate::layout::Direction;
use crate::types::*;
include!("weights.rs");

#[derive(Clone,Copy,Debug)]
pub struct SmartInput<'a> {
    pub fragment:&'a str, pub active_range:Option<Range>,pub current_layout:LayoutId,pub mode:Mode,
}
#[derive(Clone,Copy,Debug)]
pub struct ManualInput<'a> {
    pub fragment:&'a str,pub target_range:Option<Range>,pub cursor_utf16:usize,
    pub selection_utf16:Option<Utf16Range>,pub current_layout:LayoutId,
}
fn native(c:char,l:Language)->bool {
    match l {Language::En=>c.is_ascii_alphabetic(),Language::Ru=>matches!(c,'а'..='я'|'А'..='Я'|'ё'|'Ё')}
}
pub fn convert(s:&str,l:Language)->String {
    layout::convert(s,if l==Language::En {Direction::UsToRu}else{Direction::RuToEn})
}
fn flag(x:bool)->f64{if x{1.}else{0.}}
fn lexical(s:&str,l:Language)->[f64;10] {
    let mut x=[0.;10];
    let mut n=0.0_f64;
    for token in s.split_whitespace(){
        let w=token.trim_matches(|c:char|!native(c,l));
        n+=1.;
        let score=ngrams::score(l,token);
        x[0]+=score/10.;
        if BASE {continue}
        x[1]+=ngrams::score(l,w)/10.;
        x[2]+=flag(if l==Language::En {dict::is_en(w)}else{dict::is_ru(w)});
        x[3]+=morph::lookup(l,w).unwrap_or_default();
        x[4]+=flag(w.chars().any(|c|if l==Language::En {"aeiouy".contains(c)}else{"аеёиоуыэюя".contains(c)}));
        x[5]+=flag(w.len()!=token.len());
        x[6]+=flag(w.chars().count()<3);
        x[7]+=flag(w.is_empty());
        x[8]+=flag(w.chars().any(|c|!native(c,l)));
        x[9]+=flag(dict::is_tech(w));
    }
    for a in &mut x {*a/=n.max(1.0_f64);}
    x
}
pub fn features(s:&str,y:&str,l:Language)->[f64;27]{
    let t=if l==Language::En {Language::Ru}else{Language::En};
    let a=lexical(&s.to_lowercase(),l);
    let b=lexical(&y.to_lowercase(),t);
    let mut x=[0.;27];
    x[0]=(b[0]-a[0])*10.;
    if BASE {return x}
    x[1..11].copy_from_slice(&a);
    x[11..21].copy_from_slice(&b);
    x[21]=1.;
    x[22]=flag(l==Language::Ru);
    x[23]=flag(s.ends_with(['.','!','?']));
    x[24]=flag(y.ends_with(['.','!','?']));
    x[25]=(s.split_whitespace().count().min(8) as f64)/8.;
    x[26]=(s.chars().count().min(40) as f64)/40.;
    x
}
fn evaluate(s:&str)->Decision{
    let keep=||Decision::keep(ReasonCode::LowMarginAbstain,0.);
    let body=s.trim_end();
    let Some(c)=body.chars().rev().find(|c|c.is_alphabetic()) else{return keep()};
    let l=if native(c,Language::En){Language::En}else if native(c,Language::Ru){Language::Ru}else{return keep()};
    let start=body.char_indices().rev().find(|(_,c)|c.is_alphabetic()&&!native(*c,l))
        .map_or(0,|(i,c)|i+c.len_utf8());
    if start!=0 && !body[start..].starts_with(char::is_whitespace){return keep()}
    let text=body[start..].trim_start();
    let range=Range{start:body.len()-text.len(),end:body.len()};
    if protect::overlaps_protected(range,&protect::detect_protected(s)){return keep()}
    let out=convert(text,l);
    let x=features(text,&out,l);
    let score=if BASE{x[0]}else{x.iter().zip(W).map(|(x,w)|x*w).sum()};
    if score<=threshold(){return keep()}
    let target=if l==Language::En{LayoutId::RuJcuken}else{LayoutId::UsQwerty};
    Decision::replace(range,text.into(),out,NextLayout::Switch(target),0.5,ReasonCode::NgramContextAgreement)
}
pub fn decide(i:&SmartInput<'_>)->Decision{
    if i.mode==Mode::Manual||i.active_range.is_some(){return Decision::keep(ReasonCode::SafetyContextBlocked,0.)}
    evaluate(i.fragment)
}
pub fn decide_manual(i:&ManualInput<'_>)->Decision{
    if i.target_range.is_some_and(|r|r.start!=0||r.end!=i.fragment.len())||i.selection_utf16.is_some()||i.cursor_utf16!=i.fragment.encode_utf16().count(){return Decision::keep(ReasonCode::SafetyContextBlocked,0.)}
    evaluate(i.fragment)
}
pub fn decide_online_prefix(s:&str,_:LayoutId,mode:Mode)->Decision{
    if mode==Mode::Manual||s.rsplit(['\n','\r']).next().unwrap_or_default().split_whitespace().any(|w|w=="="){
        return Decision::keep(ReasonCode::ProtectedFragment,0.)
    }
    evaluate(s)
}
