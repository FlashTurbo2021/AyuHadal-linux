//! Pure bounded parser for TDLib's Telegram statisticalGraphData, plus
//! on-demand native GDI rendering. Values and series names are server data.
use serde_json::Value;
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::{RECT,POINT},Graphics::Gdi::*};
#[derive(Clone,Debug)]pub struct Series{pub label:String,pub color:u32,pub values:Vec<f64>,bar:bool,area:bool}
#[derive(Clone,Debug)]pub struct Chart{pub x:Vec<i64>,pub series:Vec<Series>,stacked:bool,percentage:bool,scaled:bool}
pub fn parse(input:&str)->Option<Chart>{
 if input.len()>2*1024*1024{return None}
 let v:Value=serde_json::from_str(input).ok()?;
 let columns=v["columns"].as_array()?;if columns.len()<2||columns.len()>17{return None}
 let mut x=None;let mut series=vec![];let mut names=std::collections::BTreeSet::new();
 for col in columns{
    let col=col.as_array()?;let name=col.first()?.as_str()?;if name.len()>64||!names.insert(name)||col.len()<2||col.len()>5001{return None}
    let kind=v["types"][name].as_str()?;
    if kind=="x"{if x.is_some(){return None}let v=col[1..].iter().map(|n|n.as_i64().filter(|n|(-4_000_000_000_000_000..=4_000_000_000_000_000).contains(n))).collect::<Option<Vec<_>>>()?;if v.windows(2).any(|p|p[0]>=p[1]){return None}x=Some(v);}
    else if matches!(kind,"line"|"bar"|"area"){
        let values=col[1..].iter().map(|n|n.as_f64().filter(|n|n.is_finite()&&n.abs()<=1e15)).collect::<Option<Vec<_>>>()?;
        let label=v["names"][name].as_str().unwrap_or(name).chars().filter(|c|!c.is_control()).take(100).collect();
        let color=v["colors"][name].as_str().and_then(|s|s.strip_prefix('#')).filter(|s|s.len()==6).and_then(|s|u32::from_str_radix(s,16).ok()).unwrap_or(0x5ca9e8);
        series.push(Series{label,color,values,bar:kind=="bar",area:kind=="area"});
    }else{return None}
 }
 let x=x?;if series.is_empty()||series.iter().any(|s|s.values.len()!=x.len()){return None}
 let stacked=v["stacked"]==true;let percentage=v["percentage"]==true;let scaled=v["y_scaled"]==true;
 if (stacked||percentage)&&series.iter().any(|s|s.values.iter().any(|v|*v<0.)){return None}
 Some(Chart{x,series,stacked,percentage,scaled})
}
fn color_value(rgb:u32)->u32{crate::gdi::rgb(rgb)}
fn bounds(values:impl Iterator<Item=f64>)->(f64,f64){let(mut lo,mut hi)=(0f64,0f64);for n in values{lo=lo.min(n);hi=hi.max(n)}if hi<=lo{hi=lo+1.}(lo,hi)}
impl Chart{
 pub fn label_x(&self,i:usize)->String{let x=self.x[i];if (946684800000..=4102444800000).contains(&x){crate::date_ui::local_date_time(x/1000)}else{x.to_string()}}
 fn total(&self,i:usize)->f64{self.series.iter().map(|s|s.values[i]).sum()}
 fn value(&self,s:usize,i:usize)->f64{let v=self.series[s].values[i];if self.percentage{let sum=self.total(i);if sum>0.{100.*v/sum}else{0.}}else{v}}
 pub fn text(&self,page:usize)->String{
    let start=(page*16).min(self.x.len().saturating_sub(1));let end=(start+16).min(self.x.len());let mut out=String::new();
    for (i,s) in self.series.iter().enumerate(){out.push_str(&format!("● {} (#{:06X}) · последнее {:.2}{}\n",s.label,s.color,self.value(i,self.x.len()-1),if self.percentage{"%"}else{""}));}
    out.push_str(&format!("\nТочные значения {}–{} из {}\n",start+1,end,self.x.len()));
    for i in start..end{out.push_str(&format!("{} · ",self.label_x(i)));for (s,v) in self.series.iter().enumerate(){out.push_str(&format!("{}: {:.2}{}; ",v.label,self.value(s,i),if self.percentage{"%"}else{""}));}out.push('\n');}out
 }
 pub unsafe fn paint(&self,dc:HDC,rect:RECT){
    let t=crate::view::theme();let bg=CreateSolidBrush(color_value(t.field));FillRect(dc,&rect,bg);DeleteObject(bg);
    let r=RECT{left:rect.left+52,top:rect.top+16,right:rect.right-12,bottom:rect.bottom-28};if r.right-r.left<50||r.bottom-r.top<40{return}
    let steps=(r.right-r.left).max(1)as usize;let n=self.x.len();let sample_count=n.min(steps.max(2));let indices=(0..sample_count).map(|i|i*(n-1)/sample_count.saturating_sub(1).max(1)).collect::<Vec<_>>();
    let common=if self.percentage{(0.,100.)}else if self.stacked{bounds((0..n).map(|i|self.total(i)))}else{bounds(self.series.iter().flat_map(|s|s.values.iter().copied()))};
    let axis=CreatePen(PS_SOLID,1,color_value(t.line));let old=SelectObject(dc,axis);
    SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,color_value(t.secondary));
    for d in 0..=4{let y=r.bottom-(r.bottom-r.top)*d/4;MoveToEx(dc,r.left,y,null_mut());LineTo(dc,r.right,y);
       let val=common.0+(common.1-common.0)*f64::from(d)/4.;let text=if self.scaled{"".into()}else if val.abs()>=10000.{format!("{:.1}k",val/1000.)}else{format!("{val:.0}")};
       let wide:Vec<_>=text.encode_utf16().collect();if !wide.is_empty(){TextOutW(dc,rect.left+3,y-8,wide.as_ptr(),wide.len()as i32);}
    }
    SelectObject(dc,old);DeleteObject(axis);
    let xpos=|i:usize|r.left+if n>1{(((self.x[i]-self.x[0])as f64/(self.x[n-1]-self.x[0])as f64)*(r.right-r.left-1)as f64).round()as i32}else{(r.right-r.left)/2};
    let mut lower=vec![0.;n];
    for (si,s) in self.series.iter().enumerate(){
        let (lo,hi)=if self.scaled&&!self.stacked&&!self.percentage{bounds(s.values.iter().copied())}else{common};
        let ypos=|v:f64|r.bottom-(((v-lo)/(hi-lo)).clamp(0.,1.)*(r.bottom-r.top)as f64).round()as i32;
        let points=indices.iter().map(|i|POINT{x:xpos(*i),y:ypos(lower[*i]+self.value(si,*i))}).collect::<Vec<_>>();
        let color=if crate::visual_system::high_contrast(){t.ink}else{s.color};let pen=CreatePen(PS_SOLID,2,color_value(color));let oldp=SelectObject(dc,pen);
        if s.bar{let brush=CreateSolidBrush(color_value(color));let width=((r.right-r.left)/sample_count.max(1)as i32).max(1);
            for (p,i) in points.iter().zip(&indices){let low=ypos(lower[*i]);let rect=RECT{left:(p.x-width/2).max(r.left),right:(p.x+width.div_euclid(2)+1).min(r.right),top:p.y.min(low),bottom:p.y.max(low).max(p.y.min(low)+1)};FillRect(dc,&rect,brush);}DeleteObject(brush);
        }else if s.area||self.stacked{let mut poly=points.clone();poly.extend(indices.iter().rev().map(|i|POINT{x:xpos(*i),y:ypos(lower[*i])}));let brush=CreateSolidBrush(color_value(color));let oldb=SelectObject(dc,brush);Polygon(dc,poly.as_ptr(),poly.len()as i32);SelectObject(dc,oldb);DeleteObject(brush);}
        else if points.len()>1{Polyline(dc,points.as_ptr(),points.len()as i32);}else if let Some(p)=points.first(){Ellipse(dc,p.x-2,p.y-2,p.x+3,p.y+3);}
        SelectObject(dc,oldp);DeleteObject(pen);
        if self.stacked||self.percentage{for i in 0..n{lower[i]+=self.value(si,i);}}
    }
    let left=self.label_x(0);let right=self.label_x(n-1);let mut l=RECT{left:r.left,top:r.bottom+4,right:r.right,bottom:rect.bottom};let mut rr=l;
    let left:Vec<_>=left.encode_utf16().collect();let right:Vec<_>=right.encode_utf16().collect();
    DrawTextW(dc,left.as_ptr(),left.len()as i32,&mut l,DT_LEFT|DT_SINGLELINE|DT_NOPREFIX);DrawTextW(dc,right.as_ptr(),right.len()as i32,&mut rr,DT_RIGHT|DT_SINGLELINE|DT_NOPREFIX);
 }
}
#[cfg(test)]mod tests{use super::*;#[test]fn real_graph_values_and_malformed_rejected(){let g=parse(r##"{"columns":[["x",1,2],["y0",10,20],["y1",30,20]],"types":{"x":"x","y0":"area","y1":"area"},"names":{"y0":"A","y1":"B"},"colors":{"y0":"#FF0000","y1":"#00FF00"},"stacked":true,"percentage":true}"##).unwrap();assert_eq!(g.value(0,0),25.);assert_eq!(g.value(1,1),50.);assert!(g.text(0).contains("25.00%"));assert!(parse(r#"{"columns":[["x",2,1],["a",3,4]],"types":{"x":"x","a":"line"}}"#).is_none());}}
