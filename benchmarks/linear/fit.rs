use intentshift_core::{smart::*,Language::*};
use std::io::{self,BufRead};
fn main(){
    let mut samples=Vec::new();
    for row in io::stdin().lock().lines().map_while(Result::ok){
        let Some((lang,text))=row.split_once('\t') else{continue};
        let (l,t)=if lang=="en"{(En,Ru)}else{(Ru,En)};
        let parts:Vec<_>=text.split_whitespace().collect();
        for n in [1,2,parts.len()]{
            let phrase=parts[..n].join(" ");
            let wrong=convert(&phrase,l);
            samples.push((features(&phrase,&wrong,l),0.));
            samples.push((features(&wrong,&phrase,t),1.));
        }
    }
    let mut w=[0.0_f64;27];
    let mut seed=42_u64;
    for epoch in 0..16{
        let eta=0.07/(1.+epoch as f64);
        for i in (1..samples.len()).rev(){
            seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            samples.swap(i,((seed>>16) as usize)%(i+1));
        }
        for (x,y) in &samples{
            let z:f64=x.iter().zip(w).map(|(a,b)|a*b).sum();
            let e=y-1./(1.+(-z).exp());
            for (v,a) in w.iter_mut().zip(x){*v+=eta*(e*a-0.0001**v)}
        }
    }
    println!("{w:?}");
}
