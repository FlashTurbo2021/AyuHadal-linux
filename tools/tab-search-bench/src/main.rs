#![allow(dead_code)]
// The actual shipping search/scoring files. Only unrelated Trail's dependency
// on the TDLib secret-ID predicate is supplied as its exact pure equivalent.
mod secret_data{pub fn is_secret(chat:i64)->bool{chat.checked_sub(-2_000_000_000_000).and_then(|id|i32::try_from(id).ok()).is_some_and(|id|id!=0)}}
#[path="../../../src/nav_data.rs"]mod nav_data;
#[path="../../../src/tab_search_data.rs"]mod tab_search_data;
use tab_search_data::*;
use nav_data::PreparedQuery;
use std::{cmp::Reverse,collections::HashSet,hint::black_box,time::{Duration,Instant}};
fn legacy_score(title:&str,detail:&str,query:&str)->Option<i32>{let q=query.trim().to_lowercase();if q.is_empty(){return Some(0)}let title=title.to_lowercase();let detail=detail.to_lowercase();let mut score=0;for word in q.split_whitespace(){if title==word{score+=100}else if title.starts_with(word){score+=50}else if title.contains(word){score+=24}else if detail.contains(word){score+=8}else{return None}}Some(score)}
fn legacy(rows:&[Candidate],q:&str)->Vec<Key>{let mut out=vec![];for c in rows{let title=c.topic.map_or_else(||c.chat.to_owned(),|t|format!("{} · {t}",c.chat));let detail=detail(c.topic.is_some(),c.opened);
 if let Some(score)=legacy_score(&title,detail,q){out.push((score,c.date,c.key,title,detail.to_owned()));}}
 out.sort_by_key(|r|(Reverse(r.0),Reverse(r.1)));out.truncate(PAGE);out.into_iter().map(|r|r.2).collect()}
fn median(mut xs:Vec<Duration>)->f64{xs.sort();xs[xs.len()/2].as_secs_f64()*1000.0}
fn main(){
 let names=(0..10000).map(|i|format!("Чат {i} рабочая встреча Москва • проект")).collect::<Vec<_>>();
 let topics=(0..10000).map(|i|format!("Тема {i}: техническое обсуждение")).collect::<Vec<_>>();
 let mut candidates=Vec::new();for i in 0..names.len(){let candidate=Candidate{key:(i as i64+1,0),chat:&names[i],topic:None,date:i as i64,opened:i%1000==0,current:i==0,chat_idx:i,topic_idx:None};candidates.push(candidate);candidates.push(Candidate{key:(i as i64+1,7),topic:Some(&topics[i]),topic_idx:Some(0),..candidate});}
 let empty=HashSet::new();let inputs=["р","ра","раб","рабочая","рабочая тема","техническое обсуждение"];
 // Prove identical top-page ranks before measuring; all inputs nonempty.
 let mut cache=Cache::default();
 for q in inputs{let before=legacy(&candidates,q);let(after,_)=page(&mut cache,&PreparedQuery::new(q),candidates.iter().copied(),&empty,PAGE);assert_eq!(before,after.iter().map(|h|h.key).collect::<Vec<_>>(),"{q}");}
 let(mut old,mut cold,mut warm)=(vec![],vec![],vec![]);
 for _ in 0..20{
    let start=Instant::now();for q in inputs{black_box(legacy(&candidates,q));}old.push(start.elapsed());
    let start=Instant::now();let mut fresh=Cache::default();for q in inputs{black_box(page(&mut fresh,&PreparedQuery::new(q),candidates.iter().copied(),&empty,PAGE));}cold.push(start.elapsed());
    let start=Instant::now();for q in inputs{black_box(page(&mut cache,&PreparedQuery::new(q),candidates.iter().copied(),&empty,PAGE));}warm.push(start.elapsed());
 }
 let(old,cold,warm)=(median(old),median(cold),median(warm));println!("20,000 candidates, 6 Unicode query edits, 20 runs; exact top-150 parity confirmed. Median ms: legacy {old:.3}; new cold sequence {cold:.3} ({:.2}x); new warm sequence {warm:.3} ({:.2}x)",old/cold,old/warm);
}
