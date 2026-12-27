//! Pure local interface preference policy; no account/MCP fields.
#[path = "visual_data/colors.rs"]
pub(crate) mod colors;
pub(crate) const MAX_PALETTE: u8 = colors::MAX_PALETTE;

pub(crate) fn palette_name(id: u8) -> &'static str { colors::palette(id).0 }

pub(crate) fn accent_label(rgb: Option<u32>) -> String {
    match rgb {
        None => "Из палитры".into(),
        Some(c) => colors::ACCENTS.iter().find(|row| row.1 == c).map(|row| row.0.to_owned())
            .unwrap_or_else(|| format!("#{c:06X}")),
    }
}

pub const TEXT_SCALES:[u16;5]=[90,100,110,125,130];
pub fn next_scale(scale:u16)->u16{TEXT_SCALES[(TEXT_SCALES.iter().position(|s|*s==scale).unwrap_or(1)+1)%TEXT_SCALES.len()]}
pub fn sidebar(width:i32,requested:u16)->i32{if requested==0{return(width*29/100+64).clamp(308,410).min((width-360).max(248))}i32::from(requested).clamp(248,(width-360).clamp(248,600))}
pub fn profile_label(mode:u8)->&'static str{match mode{1=>"Игры / OBS",2=>"Работа",3=>"Ноутбук",_=>"Свои настройки"}}
pub fn profile_policy(mode:u8,build:bool,motion:bool,avatars:bool,thumbs:bool)->(bool,bool,bool){if build{return(false,false,false)}match mode{1=>(false,avatars,false),2=>(false,avatars,thumbs),3=>(false,false,false),_=>(motion,avatars,thumbs)}}
fn luminance(c: u32) -> f64 {
    if c == 0 { return 0.0 }
    if c == 0xffffff { return 1.0 }
    let linear = |v: u32| {
        let a = v as f64/255.0;
        if a <= 0.04045 { a/12.92 } else { ((a+0.055)/1.055).powf(2.4) }
    };
    0.2126*linear(c>>16&255) + 0.7152*linear(c>>8&255) + 0.0722*linear(c&255)
}
fn ratio(a: f64, b: f64) -> f64 { (a.max(b)+0.05)/(a.min(b)+0.05) }
pub fn contrast(a: u32, b: u32) -> f64 { ratio(luminance(a),luminance(b)) }
pub fn contrast_candidate(accent: u32, first: u32, second: u32) -> bool {
    let bg = luminance(accent);
    ratio(bg,luminance(first)) >= ratio(bg,luminance(second))
}
#[cfg(test)]mod tests{use super::*;#[test]fn contrast_and_layout_policy(){assert!(contrast(0xf5f5f5,0x101010)>=4.5);assert!(contrast(0x0a0a0a,0xefefef)>=4.5);assert_eq!(sidebar(710,600),350);assert_eq!(sidebar(2048,600),600);assert_eq!(next_scale(125),130);assert_eq!(next_scale(130),90);assert_eq!(profile_policy(0,true,true,true,true),(false,false,false));assert_eq!(profile_policy(2,false,true,true,true),(false,true,true));}}
