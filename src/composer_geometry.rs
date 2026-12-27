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
        // The visible 40-unit circle has the same 8-unit outer inset as
        // the field. Its 44-unit hit target stays fixed on the last line.
        let y=h-HEIGHT+4;
        // Keep the text area stable as the draft gains links or wraps.
        // A 360-unit pane gets 200 units of native editing width even with
        // all four controls present. RichEdit can also reserve a scrollbar.
        // Grow the two outer gutters on alternating steps. Making the
        // window wider must never reduce the text area and rewrap a line.
        let spare = (w-side-360).max(0);
        let send=w-50;
        let emoji=send-36-(spare/8).min(8);
        let preview=emoji-32;
        let editor=side+40+((spare+4)/8).min(12);
        Self {
            editor:[editor,y+8-extra,(preview-editor-2).max(1),28+extra],
            attach:[side+8,y,(editor-side-8).min(40),44],
            preview:[preview,y,32,44],
            emoji:[emoji,y,send-emoji,44],
            send:[send,y,44,44],
        }
    }
    // The edit, reply/attachment and sender rows share one solid surface.
    // Counter and wrapped lines only change its upper edge.
    pub fn field(&self, top:i32)->[i32;4] {
        let [x,y,_,h]=self.attach;
        [x,top+4,(self.send[0]-x-4).max(1),(y+h-top-4).max(1)]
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

    // At the five-line panel cap, a small font can fit a sixth full
    // line in the existing space. Never reserve a fraction of a line.
    pub fn visible_rows(&self, scale:u16, available:i32, advance:i32)->i32 {
        let step = (22 * i32::from(scale) + 50) / 100;
        let lines = 1 + (self.editor[3] - 28) / step;
        if lines < 5 || advance <= 0 { lines } else { (available / advance).max(5) }
    }

    // RESIZE_INPUT derives the wrapped height from RichEdit's visual line
    // count. with_counter() already removed any hint rows. Use the existing
    // right gutter, so showing the button never reflows the fourth line.
    pub fn article(&self, scale:u16)->Option<[i32;4]> {
        let advance = (20 * i32::from(scale) + 50) / 100;
        let lines = self.visible_rows(scale, self.editor[3], advance);
        if lines < 4 { return None }
        let first = self.editor[1] - editor_inset(scale) + (self.editor[3] - (lines-1)*advance + 1)/2;
        let width=(self.send[0]-self.preview[0]-8).min(66);
        Some([self.preview[0], first-15, width, 30])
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
            assert_eq!(c.editor[2],200);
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
        for (w,h,side) in [(710,465,350),(710,465,265),(1351,800,345),(2048,1152,345)] {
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
    fn narrow_editor_grows_monotonically_without_shifting_the_send_button() {
        let mut previous=0;
        for width in 360..=600 {
            let c=Composer::new(350+width,465,350,116);
            assert!(c.editor[2]>=200 && c.editor[2]>=previous);
            assert!(c.attach[2]>=32 && c.emoji[2]>=36 && c.preview[2]>=32);
            assert_eq!(c.send[0]+50,350+width);
            assert!(c.article(130).unwrap()[2]>=60);
            previous=c.editor[2];
        }
    }

    #[test]
    fn field_and_action_keep_equal_margins_and_one_last_line_axis() {
        for width in [360, 402, 590, 850, 1439] {
            let left = 350;
            let right = left + width;
            for percent in [90, 100, 110, 125, 130] {
                for extra in [0, 24, 48, 88, 132] {
                    let bands = Bands::new(465, extra, true, true);
                    let c = Composer::new(right, 465, left, extra).at_scale(percent);
                    let [x, y, w, h] = c.field(bands.sender_top);
                    assert_eq!(x - left, right - (c.send[0] + c.send[2] - 2));
                    assert_eq!(x + w + 6, c.send[0] + 2);
                    assert_eq!(y - bands.sender_top, 465 - y - h);
                    assert!(c.editor[0] > x && c.editor[1] > bands.body_top);
                    assert!(c.editor[1] + c.editor[3] <= y + h);
                    for r in [c.attach, c.preview, c.emoji, c.send] {
                        assert_eq!(r[1] + r[3] / 2, 465 - HEIGHT / 2);
                    }
                    let [reply, cancel, files, remove] = combined_bar(left, right, bands.context_top);
                    assert!(reply[2] >= 100 && files[2] >= 100);
                    assert!(reply[0] + reply[2] <= cancel[0]);
                    assert!(files[0] + files[2] <= x + w);
                    assert_eq!(remove[0] + remove[2] / 2, c.send[0] + c.send[2] / 2);
                    assert!(remove[1] + remove[3] <= c.send[1]);
                }
            }
        }
    }

    #[test]
    fn article_uses_visual_lines_and_never_occupies_the_link_or_counter_slot() {
        for percent in [90, 100, 110, 125, 130] {
            let step = (22 * i32::from(percent) + 50) / 100;
            for lines in 1..=5 {
                for hint in [0, 24, 48] {
                    let extra = (lines-1)*step + hint;
                    let c = Composer::new(710, 465, 350, extra).with_counter(hint).at_scale(percent);
                    assert_eq!(c.article(percent).is_some(), lines >= 4);
                    if let Some([x, y, w, h]) = c.article(percent) {
                        assert!(x > c.editor[0] + c.editor[2]);
                        assert!(x + w <= c.send[0] - 8);
                        assert!(y >= 465 - HEIGHT - extra + hint);
                        assert!(y + h < c.preview[1] && y + h < c.emoji[1]);
                        let advance=(20*i32::from(percent)+50)/100;
                        let visible=c.visible_rows(percent,c.editor[3],advance);
                        assert_eq!(visible, if lines==5 && percent==90 { 6 } else { lines });
                        let center=2*465-HEIGHT-(lines-1)*step-(visible-1)*advance;
                        assert!((2*y+h-center).abs()<=1);
                    }
                }
            }
        }
    }

    #[test]
    fn notifications_have_a_centered_and_exact_hit_target_at_fractional_dpi() {
        for width in [360, 401, 590, 850, 1777] {
            for percent in [90, 100, 110, 125, 130] {
                let area = notification_rect(350, 350 + width, 413, percent);
                let [x, y, w, h] = area;
                assert!((x * 2 + w - 700 - width).abs() <= 1);
                assert!(x >= 358 && x + w <= 350 + width - 8);
                assert_eq!(y + h / 2, 413 + HEIGHT / 2);
                for dpi in [96, 120, 144, 168, 192] {
                    let hit = |a, b| contains(area, hit_unit(a, dpi), hit_unit(b, dpi));
                    let (l, t) = (scale(x, dpi), scale(y, dpi));
                    let (r, b) = (scale(x + w, dpi), scale(y + h, dpi));
                    assert!(hit(l, t) && hit(r - 1, b - 1));
                    assert!(!hit(l - 1, t) && !hit(l, t - 1));
                    assert!(!hit(r, b - 1) && !hit(r - 1, b));
                }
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
pub fn selection_cells(right:i32,y:i32)->[[i32;4];4] {
    std::array::from_fn(|i|[right-4-192+i as i32*48,y,48,HEIGHT])
}
pub fn combined_bar(left:i32,right:i32,y:i32)->[[i32;4];4] {
    let mid=left+(right-left-42)/2;
    [
        [left+16,y,(mid-left-32).max(1),48],
        [mid-16,y,32,48],
        [mid+22,y,(right-mid-84).max(1),48],
        [right-50,y,44,48],
    ]
}
pub fn notification_rect(left:i32,right:i32,y:i32,scale:u16)->[i32;4] {
    let width=(72+156*i32::from(scale)/100).min((right-left-16).max(1));
    [left+(right-left-width)/2,y+6,width,40]
}
#[test]fn context_cells_are_disjoint(){for (l,r) in [(265,710),(665,1515)]{let a=combined_bar(l,r,100);for i in 0..3{assert!(a[i][0]+a[i][2]<=a[i+1][0]);}let s=selection_cells(r,200);for i in 0..3{assert_eq!(s[i][0]+s[i][2],s[i+1][0]);}assert_eq!(retry_rect(r,l,100)[1],108);}}
