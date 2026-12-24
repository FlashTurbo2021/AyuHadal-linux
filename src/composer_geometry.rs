//! Logical-pixel geometry shared by the composer. It remains constant across
//! empty/draft states, so action targets do not jump when a message is typed.
pub const HEIGHT: i32 = 52;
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
