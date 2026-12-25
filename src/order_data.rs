//! Stable sidebar ordering. Unchanged rows retain their relative order; only
//! rows whose actual membership/order key changed are removed and reinserted.
use std::{cmp::Reverse,collections::BTreeSet};
pub(crate) type Rank=(Reverse<(i64,i64)>,usize);
pub(crate) fn full(n:usize,mut key:impl FnMut(usize)->Option<Rank>)->Vec<usize>{
 let mut rows=(0..n).filter_map(|i|key(i).map(|k|(k,i))).collect::<Vec<_>>();rows.sort_unstable_by_key(|r|r.0);rows.into_iter().map(|r|r.1).collect()
}
/// `changed` includes every membership and rank change since `old` was
/// built; unchanged rows are sorted and unique. Invalid/unknown model events
/// select the full sort at the caller. Sparse updates avoid O(n) rank loads.
pub(crate) fn merge(old:&[usize],changed:&BTreeSet<usize>,mut key:impl FnMut(usize)->Option<Rank>)->Vec<usize>{
 if changed.is_empty(){return old.to_vec()}
 // For sparse movement the unchanged ranks are already ordered. Copy only
 // integer indices, remove dirty entries, then binary-insert new ranks.
 // Dense batches keep the linear merge; no per-row model lookup on sparse updates.
 if changed.len()<=4 && old.len()>=64 {
   let mut out=old.to_vec();
   for &i in changed{if let Some(at)=out.iter().position(|&j|j==i){out.remove(at);}}
   let mut valid=true;
   for &i in changed{if let Some(rank)=key(i){
       let position=out.partition_point(|&j|match key(j){Some(r)=>r<rank,None=>{valid=false;false}});
       if !valid{break}out.insert(position,i);
   }}
   if valid{return out}
 }
 let mut changed_rows=changed.iter().filter_map(|&i|key(i).map(|k|(k,i))).collect::<Vec<_>>();changed_rows.sort_unstable_by_key(|r|r.0);
 let mut out=Vec::with_capacity(old.len()+changed_rows.len());let mut dirty=changed_rows.into_iter().peekable();
 for &i in old{if changed.contains(&i){continue}let Some(rank)=key(i)else{continue};while dirty.peek().is_some_and(|(k,_)|*k<rank){out.push(dirty.next().unwrap().1);}out.push(i);}
 out.extend(dirty.map(|(_,i)|i));out
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn stable_and_membership(){let mut rows=vec![Some((3,1)),Some((3,1)),Some((6,2)),None,Some((1,1))];let key=|i:usize|rows[i].map(|r|(Reverse(r),i));let old=full(rows.len(),key);assert_eq!(old,vec![2,0,1,4]);rows[1]=Some((7,1));rows[2]=None;rows[3]=Some((3,1));let key=|i:usize|rows[i].map(|r|(Reverse(r),i));let changed=BTreeSet::from([1,2,3]);assert_eq!(merge(&old,&changed,key),full(rows.len(),key));}
 #[test]fn ten_thousand_updates_match_exact_full_sort(){let n=10_000;let mut ranks=(0..n).map(|i|Some((i as i64,i as i64))).collect::<Vec<_>>();let mut order=full(n,|i|ranks[i].map(|r|(Reverse(r),i)));for batch in 0..10{
 let mut changed=BTreeSet::new();for j in 0..100{let i=(batch*733+j*97)%n;ranks[i]=if j%7==0{None}else{Some(((n+batch*100+j)as i64,i as i64))};changed.insert(i);}order=merge(&order,&changed,|i|ranks[i].map(|r|(Reverse(r),i)));assert_eq!(order,full(n,|i|ranks[i].map(|r|(Reverse(r),i))));}}
 #[test]fn sparse_updates_match_exact_full_sort_and_bound_rank_reads(){use std::cell::Cell;let n=10_000;let mut ranks=(0..n).map(|i|Some((i as i64,i as i64))).collect::<Vec<_>>();let mut old=full(n,|i|ranks[i].map(|r|(Reverse(r),i)));
 for size in [1,2,4]{for step in 0..1000{let mut changed=BTreeSet::new();for j in 0..size{let i=(step*733+j*97)%n;ranks[i]=if (step+j)%7==0{None}else{Some(((n+step*size+j)as i64,i as i64))};changed.insert(i);}let calls=Cell::new(0);let key=|i:usize|{calls.set(calls.get()+1);ranks[i].map(|r|(Reverse(r),i))};let next=merge(&old,&changed,key);assert!(calls.get()<=size*20);assert_eq!(next,full(n,|i|ranks[i].map(|r|(Reverse(r),i))));old=next;}}
 }
 #[test]fn benchmark_same_keys_1000_updates(){use std::time::Instant;let n=10_000;let ranks=(0..n).map(|i|Some(((i*97%n)as i64,i as i64))).collect::<Vec<_>>();let key=|i:usize|ranks[i].map(|r|(Reverse(r),i));let old=full(n,key);let mut before=vec![];let mut after=vec![];for j in 0..1000{let start=Instant::now();let order=full(n,key);std::hint::black_box(order);before.push(start.elapsed().as_nanos());let start=Instant::now();let r=key((j*97)%n);let unchanged=r==key((j*97)%n);assert!(unchanged);std::hint::black_box(&old);after.push(start.elapsed().as_nanos());}before.sort_unstable();after.sort_unstable();eprintln!("10k entries, 1000 no-order updates: full p95/p99 {} / {} us; unchanged check {} / {} ns",before[949]/1000,before[989]/1000,after[949],after[989]);}
}
