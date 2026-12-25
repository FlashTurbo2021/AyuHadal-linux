//! Pure local interface preference policy; no account/MCP fields.
pub const TEXT_SCALES:[u16;5]=[90,100,110,125,130];
pub fn next_scale(scale:u16)->u16{TEXT_SCALES[(TEXT_SCALES.iter().position(|s|*s==scale).unwrap_or(1)+1)%TEXT_SCALES.len()]}
pub fn sidebar(width:i32,requested:u16)->i32{if requested==0{return(width*29/100+64).clamp(308,410).min((width-360).max(248))}i32::from(requested).clamp(248,(width-360).clamp(248,600))}
pub fn profile_label(mode:u8)->&'static str{match mode{1=>"Игры / OBS",2=>"Работа",3=>"Ноутбук",_=>"Свои настройки"}}
pub fn profile_policy(mode:u8,build:bool,motion:bool,avatars:bool,thumbs:bool)->(bool,bool,bool){if build{return(false,false,false)}match mode{1=>(false,avatars,false),2=>(false,avatars,thumbs),3=>(false,false,false),_=>(motion,avatars,thumbs)}}
fn luminance(c:u32)->f64{let lin=|v:u32|{let a=v as f64/255.;if a<=0.04045{a/12.92}else{((a+0.055)/1.055).powf(2.4)}};0.2126*lin(c>>16&255)+0.7152*lin(c>>8&255)+0.0722*lin(c&255)}
pub fn contrast(a:u32,b:u32)->f64{let(a,b)=(luminance(a),luminance(b));(a.max(b)+0.05)/(a.min(b)+0.05)}
pub fn contrast_candidate(accent:u32,first:u32,second:u32)->bool{contrast(accent,first)>=contrast(accent,second)}
#[cfg(test)]mod tests{use super::*;#[test]fn contrast_and_layout_policy(){assert!(contrast(0xf5f5f5,0x101010)>=4.5);assert!(contrast(0x0a0a0a,0xefefef)>=4.5);assert_eq!(sidebar(710,600),350);assert_eq!(sidebar(2048,600),600);assert_eq!(next_scale(125),130);assert_eq!(next_scale(130),90);assert_eq!(profile_policy(0,true,true,true,true),(false,false,false));assert_eq!(profile_policy(2,false,true,true,true),(false,true,true));}}
