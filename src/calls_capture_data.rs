//! Bounded pure I420 conversion for screen capture.
pub const WIDTH:u16=1280; pub const HEIGHT:u16=720; pub const FPS:u8=15;
fn fit(w:usize,h:usize)->(usize,usize){if w*HEIGHT as usize>h*WIDTH as usize{(WIDTH as usize,((h*WIDTH as usize/w)&!1).max(2))}else{(((w*HEIGHT as usize/h)&!1).max(2),HEIGHT as usize)}}
// Letterbox in I420; pitch is authoritative. Bounded buffer, no image file.
pub fn i420(src:&[u8],pitch:usize,w:usize,h:usize,out:&mut Vec<u8>)->bool{
 if w==0||h==0||pitch<w*4||src.len()<pitch.saturating_mul(h){return false}
 let ow=WIDTH as usize;let oh=HEIGHT as usize;let plane=ow*oh;out.resize(plane*3/2,128);out[..plane].fill(16);out[plane..].fill(128);
 let (dw,dh)=fit(w,h);let ox=((ow-dw)/2)&!1;let oy=((oh-dh)/2)&!1;
 for y in (0..dh).step_by(2){for x in (0..dw).step_by(2){let mut su=0;let mut sv=0;for yy in 0..2{for xx in 0..2{let sx=(x+xx)*w/dw;let sy=(y+yy)*h/dh;let i=sy*pitch+sx*4;let b=i32::from(src[i]);let g=i32::from(src[i+1]);let r=i32::from(src[i+2]);out[(oy+y+yy)*ow+ox+x+xx]=(((66*r+129*g+25*b+128)>>8)+16).clamp(16,235)as u8;su+=((-38*r-74*g+112*b+128)>>8)+128;sv+=((112*r-94*g-18*b+128)>>8)+128;}}let i=((oy+y)/2)*(ow/2)+(ox+x)/2;out[plane+i]=(su/4).clamp(16,240)as u8;out[plane+plane/4+i]=(sv/4).clamp(16,240)as u8;}}
 true
}

#[cfg(test)]mod tests{use super::*;#[test]fn conversion_pitch_letterbox_and_bounds(){let mut out=vec![];let mut src=vec![0u8;32];for y in 0..2{for x in 0..2{src[y*16+x*4+2]=255;}}assert!(i420(&src,16,2,2,&mut out));assert_eq!(out.len(),WIDTH as usize*HEIGHT as usize*3/2);assert_eq!(out[0],16);assert_eq!(out[WIDTH as usize*100+WIDTH as usize/2],82);assert!(!i420(&src,2,2,2,&mut out));}}
