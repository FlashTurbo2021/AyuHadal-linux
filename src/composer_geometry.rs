//! Logical-pixel geometry shared by the composer. It remains constant across
//! empty/draft states, so action targets do not jump when a message is typed.
pub const HEIGHT: i32 = 52;
pub fn scale(n:i32,dpi:i32)->i32{
    ((n as i64*dpi as i64+if n>=0{48}else{-48})/96)as i32
}
pub fn hit_unit(n:i32,dpi:i32)->i32{
    let mut dip=((n as i64*96).div_euclid(dpi as i64))as i32;
    while scale(dip+1,dpi)<=n{dip+=1}
    while scale(dip,dpi)>n{dip-=1}
    dip
}
// Centered reading column, retaining a gutter for sharing and the scrollbar.
pub fn axis(w:i32,side:i32,channel_width:i32)->(i32,i32){
    if channel_width==0{return(side,w)}
    let width=channel_width.min((w-side-80).max(270)).min(w-side);
    let left=side+(w-side-width)/2;
    (left,left+width)
}
pub fn contains(r:[i32;4],x:i32,y:i32)->bool{
    (r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y)
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Composer {
    pub editor: [i32;4],
    pub attach: [i32;4],
    pub preview: [i32;4],
    pub emoji: [i32;4],
    pub send: [i32;4],
}
impl Composer {
    pub fn new(w:i32,h:i32,side:i32,extra:i32)->Self{
        let y=h-48;
        Self {
            editor:[side+48,h-37-extra,(w-side-174).max(1),25+extra],
            attach:[side+4,y,40,44],
            preview:[w-120,y,36,44],
            emoji:[w-84,y,40,44],
            send:[w-44,y,40,44],
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn centered_channel_axis_matches_composer_at_real_widths(){
        for w in [710, 1366,1920,2560]{
            let side=(w*29/100).clamp(265,345);
            let mut previous=0;
            for requested in [590,850] {
                let (left,right)=axis(w,side,requested);
                assert!(left>=side&&right<=w);
                assert!((left+right-side-w).abs()<=1);
                assert!(right-left>=previous);
                previous=right-left;
                let c=Composer::new(right,600,left,44);
                assert!(c.editor[0]>=left&&c.send[0]+c.send[2]<=right);
                assert!(c.editor[0]+c.editor[2]<=c.preview[0]);
            }
            assert_eq!(axis(w,side,0),(side,w));
        }
    }
    #[test]fn every_fractional_dpi_pixel_is_in_the_drawn_half_open_cell(){
        for dpi in [96,120,144,192] {
            for x in -100..=2000 {
                let dip=hit_unit(x,dpi);
                assert!(scale(dip,dpi)<=x&&x<scale(dip+1,dpi),"{dpi}/{x}/{dip}");
            }
        }
    }
    #[test]fn composer_has_disjoint_editor_and_controls(){
        for (w,h,side) in [(710,465,265),(1351,800,345),(2048,1152,345)] {
            for extra in [0,22,44,88]{
                let c=Composer::new(w,h,side,extra);
                assert!(c.attach[0]+c.attach[2]<=c.editor[0]);
                assert!(c.editor[0]+c.editor[2]<=c.preview[0]);
                assert_eq!(c.preview[0]+c.preview[2],c.emoji[0]);
                assert_eq!(c.emoji[0]+c.emoji[2],c.send[0]);
                assert!(c.send[0]+c.send[2]<=w);
                assert!(c.editor[1]>=h-HEIGHT-extra);
                assert!(c.editor[1]+c.editor[3]<=h);
                assert!(c.editor[2]>=200);
                assert_eq!(c.emoji,Composer::new(w,h,side,0).emoji);
            }
        }
    }
}
