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
// Preserve the previously separate channel-width preference. Ordinary chats
// get a centered reading column only through the new explicit opt-in.
pub fn reading_width(selected:bool,channel:bool,wide_channel:bool,center_chats:bool)->i32{
    if !selected{return 0}if channel{if wide_channel{850}else{590}}else if center_chats{850}else{0}
}
// Center only when the viewport is wider than the chosen reading width.
// Channel share buttons live beside posts, never beside the composer.
pub fn axis(w:i32,side:i32,channel_width:i32)->(i32,i32){
    if channel_width<=0 || channel_width>=w-side{return(side,w)}
    let width=channel_width;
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
            editor:[side+52,h-40-extra,(w-side-180).max(1),28+extra],
            attach:[side+8,y,40,44],
            preview:[w-124,y,36,44],
            emoji:[w-88,y,40,44],
            send:[w-48,y,44,44],
        }
    }
    // The total extra height includes both wrapped lines and the optional
    // limit hint. The native control must only receive the wrapped lines.
    pub fn with_counter(mut self, height:i32)->Self {
        let reserved = height.clamp(0, (self.editor[3]-28).max(0));
        self.editor[1] += reserved;
        self.editor[3] -= reserved;
        self
    }

    // RichEdit aligns its first line to the top of the control. Keep the
    // font's line center on the same axis as the attachment and send icons.
    pub fn at_scale(mut self,scale:u16)->Self {
        self.editor[1]+=editor_inset(scale);
        self
    }

    pub fn counter_height(&self, side:i32, scale:u16, caption:bool, over:bool, digits:usize)->i32 {
        let room = self.editor[0]+self.editor[2]-side-16;
        let spare=if over {5usize.saturating_sub(digits) as i32*8*i32::from(scale)/100} else {0};
        if room < counter_width(scale,caption,over)-spare { 48 } else { 24 }
    }

    pub fn counter_rect(&self, side:i32, height:i32, scale:u16, caption:bool, over:bool)->[i32;4] {
        let [x,y,w,_]=self.editor;
        let right = x+w;
        let left = (right-counter_width(scale,caption,over)).max(side+16);
        [left, y-editor_inset(scale)-height-8, (right-left).max(1), height]
    }
}
fn editor_inset(scale:u16)->i32 {
    let line=(20*i32::from(scale)+50)/100;
    ((28-line+1)/2).clamp(0,5)
}
// Allow up to five digits (the native character limit is 65 536). In a
// narrow reading column the hint may use the left margin above the tools.
fn counter_width(scale:u16,caption:bool,over:bool)->i32 {
    let width=match (caption,over) {
        (false,false)=>132,
        (true,false)=>152,
        (false,true)=>176,
        (true,true)=>196,
    };
    (width*i32::from(scale)+99)/100
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn legacy_wide_channel_never_enables_centered_ordinary_chats(){
        assert_eq!(reading_width(true,false,true,false),0);assert_eq!(reading_width(true,true,true,false),850);assert_eq!(reading_width(true,true,false,true),590);assert_eq!(reading_width(true,false,false,true),850);assert_eq!(reading_width(false,false,true,true),0);
    }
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
        for requested in [590,850] {
            assert_eq!(axis(710,350,requested),(350,710));
            let c=Composer::new(710,465,350,0);
            assert_eq!(c.editor[2],180);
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
    #[test]
    fn limit_hint_never_moves_the_native_editor_or_covers_its_tools() {
        for width in [360,402,710,1280,1920] {
            for requested in [0,590,850] {
                let side=308;
                let (left,right)=axis(width+side,side,requested);
                for scale in [90,100,110,125,130] {
                    for lines in 1..=5 {
                        let extra=(lines-1)*((22*i32::from(scale)+50)/100);
                        let regular=Composer::new(right,465,left,extra).at_scale(scale);
                        let height=regular.counter_height(side,scale,true,true,5);
                        let c=Composer::new(right,465,left,extra+height).with_counter(height).at_scale(scale);
                        assert_eq!(regular,c);
                        let line=(20*i32::from(scale)+50)/100;
                        assert!((c.editor[1]+extra+line/2-c.send[1]-c.send[3]/2).abs()<=1);
                        let [x,y,w,h]=c.counter_rect(side,height,scale,true,true);
                        assert!(x>=side+12 && x+w==c.editor[0]+c.editor[2]);
                        assert!(y>=465-HEIGHT-extra-height && y+h<=c.editor[1]);
                        assert!(y+h<=c.attach[1] && x+w<=c.preview[0] && x+w<c.emoji[0]);
                    }
                }
            }
        }
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Bands{pub body_top:i32,pub context_top:i32,pub sender_top:i32}
impl Bands{pub fn new(h:i32,extra:i32,context:bool,sender:bool)->Self{let body_top=h-HEIGHT-extra;let context_top=body_top-if context{48}else{0};let sender_top=context_top-if sender{26}else{0};Self{body_top,context_top,sender_top}}}
#[test]fn bands_share_exact_edges(){for extra in [0,22,44,66,88]{for context in [false,true]{for sender in [false,true]{let b=Bands::new(600,extra,context,sender);assert_eq!(b.body_top,600-HEIGHT-extra);assert_eq!(b.body_top-b.context_top,if context{48}else{0});assert_eq!(b.context_top-b.sender_top,if sender{26}else{0});}}}}

/// The same logical rectangles feed paint, pointer and accessibility.
pub fn retry_rect(w:i32,side:i32,top:i32)->[i32;4]{
    let width=(w-side-40).clamp(1,448);
    [side+(w-side-width)/2,top+8,width,44]
}
pub fn selection_cells(right:i32,y:i32)->[[i32;4];4]{std::array::from_fn(|i|[right-16-192+i as i32*48,y,48,HEIGHT])}
pub fn combined_bar(left:i32,right:i32,y:i32)->[[i32;4];4]{let mid=left+(right-left)/2;[[left+8,y,(mid-left-40).max(1),48],[mid-32,y,32,48],[mid+5,y,(right-mid-38).max(1),48],[right-32,y,32,48]]}
#[test]fn context_cells_are_disjoint(){for (l,r) in [(265,710),(665,1515)]{let a=combined_bar(l,r,100);for i in 0..3{assert!(a[i][0]+a[i][2]<=a[i+1][0]);}let s=selection_cells(r,200);for i in 0..3{assert_eq!(s[i][0]+s[i][2],s[i+1][0]);}assert_eq!(retry_rect(r,l,100)[1],108);}}
