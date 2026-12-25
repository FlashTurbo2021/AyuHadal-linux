//! Pure adaptive call layout. Native controls use exactly these bounds.
pub fn button_rects(w:i32,h:i32,n:usize,text_scale:u16)->(i32,Vec<[i32;4]>){
    if n==0{return (h-12,Vec::new())}
    let min=(126*i32::from(text_scale)/100).clamp(112,200);let cols=((w-24)/min).max(1).min(n as i32)as usize;let rows=n.div_ceil(cols);let row_h=(42*i32::from(text_scale)/100).clamp(42,64);
    let top=h-12-rows as i32*(row_h+6);let mut out=Vec::new();
    for row in 0..rows{let count=(n-row*cols).min(cols);let step=((w-24)/count as i32).clamp(1,205);let x=(w-step*count as i32)/2;for col in 0..count{out.push([x+col as i32*step+3,top+row as i32*(row_h+6),step-6,row_h]);}}
    (top,out)
}
pub fn call_header_height(scale:u16)->i32{(94*i32::from(scale)/100).clamp(94,150)}
#[cfg(test)]mod tests{use super::*;#[test]fn native_footer_stays_inside_window_and_never_overlaps(){for w in [515,680,860,1200]{for h in [470,630,900]{for scale in [90,100,110,125,130]{for n in 1..=9{let (top,r)=button_rects(w,h,n,scale);assert!(top>=call_header_height(scale)+60);assert_eq!(r.len(),n);assert!(r.iter().all(|q|q[0]>=0&&q[1]>=top&&q[2]>0&&q[3]>0&&q[0]+q[2]<=w&&q[1]+q[3]<=h));for(i,a)in r.iter().enumerate(){for b in &r[i+1..]{assert!(a[0]+a[2]<=b[0]||b[0]+b[2]<=a[0]||a[1]+a[3]<=b[1]||b[1]+b[3]<=a[1]);}}}}}}}#[test]fn empty_end_state_keeps_footer(){assert_eq!(button_rects(515,470,0,100),(458,vec![]));}}
