//! Shared logical-pixel geometry for message painting, media hit testing,
//! cached history rows and archived bubbles. No platform or I/O dependencies.
pub const PAD:i32=12;
pub const TOP:i32=5;
pub const DATE_SPACE:i32=36;
pub const UNREAD_SPACE:i32=36;
pub const BOTTOM_SPACE:i32=6;
pub const GUTTER:i32=20;
const AVATAR:i32=44;
const SHARE:i32=44;
const MAX_MEDIA_HEIGHT:i64=920;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Lane{pub left:i32,pub right:i32}
impl Lane{
    pub fn new(w:i32,side:i32,requested:i32,broadcast:bool)->Self{
        // Only a full-width channel post needs separate outer gutters.
        // Ordinary messages already reserve room for their controls below.
        let request=if broadcast {
            let width=if requested==0{590}else{requested};
            width.min((w-side-104).max(180))
        }else{requested};
        let (left,right)=crate::composer_geometry::axis(w,side,request);
        Self{left,right}
    }
    pub fn width(self)->i32{(self.right-self.left).max(1)}
    pub fn center(self,w:i32)->i32{self.left+(self.width()-w)/2}
    // Align the leading edge with the header avatar on narrow windows.
    // The opposite edge keeps its full gutter for the scrollbar.
    fn leading(self)->i32{if self.width()<480 {12}else{GUTTER}}
    pub fn limit(self,broadcast:bool,avatar:bool,share:bool)->i32{
        if broadcast{return self.width()}
        // Preserve the selection indicator, sharing target and avatar. A
        // long paragraph can use the rest of the reading column.
        (self.width()-self.leading()-GUTTER-if avatar{AVATAR}else{0}-if share{SHARE}else{24}).clamp(1,850)
    }
    // Let long text grow independently of thumbnail and mosaic surfaces.
    // Continue using the existing preview budget outside channels.
    pub fn media_room(self,broadcast:bool,body_room:i32)->i32{
        if broadcast {body_room}
        else {body_room.min((((self.width()-2*GUTTER)*4/5).clamp(110,640)-2*PAD).max(1))}
    }
    pub fn bubble(self,w:i32,service:bool,broadcast:bool,out:bool,avatar:bool)->i32{
        if service{self.center(w)}
        else if broadcast{self.left}
        else if out{self.right-GUTTER-w}
        else{self.left+self.leading()+if avatar{AVATAR}else{0}}
    }
}

pub fn photo_size(width:i32,height:i32,room:i32)->(i32,i32){
    let limit=i64::from(room.clamp(1,850));
    if width<=0||height<=0{return(limit as i32,((limit*3+2)/4).max(1)as i32)}
    let (w,h)=(i64::from(width),i64::from(height));
    // Do not upscale naturally small files. A tall original remains
    // accessible in the full-size viewer; limit just the history preview.
    let fit=limit.min(w);
    let scaled=((fit*h+w/2)/w).max(1);
    if scaled>MAX_MEDIA_HEIGHT{
        return(((MAX_MEDIA_HEIGHT*w+h/2)/h).clamp(1,fit)as i32,MAX_MEDIA_HEIGHT as i32)
    }
    (fit as i32,scaled as i32)
}

pub type BoxDip=[i32;4];
/// Up to ten media per Telegram album. Store only relative, immutable tile
/// rectangles with the cached row. Draw and hit-test the exact same geometry.
#[derive(Debug)]
pub struct Mosaic{pub width:i32,pub height:i32,tiles:[BoxDip;10],len:usize}
impl Mosaic{
    pub fn at(&self,x:i32,y:i32)->impl Iterator<Item=BoxDip>+'_ {
        self.tiles[..self.len].iter().map(move |&[dx,dy,w,h]|[x+dx,y+dy,w,h])
    }
}
/// A landscape video followed by three photos gets its own row. Preserve
/// the video frame and distribute integer remainders over the square tiles.
pub fn video_album(dimensions:&[(i32,i32)],room:i32)->Mosaic{
    let [(w,h),_,_,_]=dimensions else{return mosaic(dimensions,room)};
    if w<=h||*h<=0{return mosaic(dimensions,room)}
    const GAP:i32=2;
    let width=room.clamp(24,850);
    let video_h=((i64::from(width)*i64::from(*h)+i64::from(*w)/2)/i64::from(*w)).max(1) as i32;
    let usable=width-2*GAP;
    let strip_h=(usable+1)/3;
    let mut result=Mosaic{width,height:video_h+GAP+strip_h,tiles:[[0;4];10],len:4};
    result.tiles[0]=[0,0,width,video_h];
    for i in 0..3 {
        let tile_w=(i+1)*usable/3-i*usable/3;
        result.tiles[i as usize+1]=[i*usable/3+i*GAP,video_h+GAP,tile_w,strip_h];
    }
    result
}
pub fn mosaic(dimensions:&[(i32,i32)],room:i32)->Mosaic{
    const GAP:i32=4;
    let width=room.clamp(24,850);
    let n=dimensions.len().min(10);
    let mut result=Mosaic{width,height:0,tiles:[[0;4];10],len:n};
    if n==0{return result}
    let mut ratio=[1000i32;10];
    for (i,&(w,h)) in dimensions[..n].iter().enumerate(){if w>0&&h>0{ratio[i]=((i64::from(w)*1000/i64::from(h)).clamp(500,2500))as i32;}}
    // Small dynamic program, no heap allocations. Prefer balanced justified
    // rows. Never put a trailing single thumbnail into a tiny leftover slot.
    let target=(width/2).clamp(125,270);
    let max_height=if n==2{540}else{360};
    let mut cost=[i64::MAX;11];let mut take=[1usize;10];cost[n]=0;
    for i in (0..n).rev(){
        let mut sum=0;
        for k in 1..=3.min(n-i){
            sum+=ratio[i+k-1];
            let room=(width-GAP*(k as i32-1)).max(k as i32);
            let raw=room*1000/sum;
            let h=raw.clamp(1,max_height);
            let delta=i64::from(h-target);
            let overflow=i64::from((raw-max_height).max(0));
            let penalty=if k==1&&n>1{if i+k==n{15_000}else{8_000}}else{0};
            let c=delta*delta+overflow*overflow/4+penalty+cost[i+k];
            if c<cost[i]{cost[i]=c;take[i]=k;}
        }
    }
    let(mut i,mut y)=(0,0);
    while i<n{
        let k=take[i];let sum: i32=ratio[i..i+k].iter().sum();
        let usable=width-GAP*(k as i32-1);
        let h=(usable*1000/sum).clamp(1,max_height);
        let mut x=0;let mut remaining=usable;let mut rest=sum;
        for j in i..i+k{
            let last=j+1==i+k;
            let w=if last{remaining}else{(remaining*ratio[j]/rest).clamp(1,remaining-(i+k-j-1)as i32)};
            result.tiles[j]=[x,y,w,h];x+=w+GAP;remaining-=w;rest-=ratio[j];
        }
        y+=h; i+=k;if i<n{y+=GAP;}
    }
    result.height=y;result
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn wide_channel_and_centered_dm_share_lane_and_margins(){
        for w in [710,1100,1920,2560]{
            let side=265;let lane=Lane::new(w,side,850,true);
            assert!(lane.left>=side&&lane.right<=w-40);
            assert_eq!(lane.bubble(lane.limit(true,false,true),false,true,false,false),lane.left);
            let normal=Lane::new(w,side,850,false);
            assert_eq!(normal.width(),(w-side).min(850));
            let b=normal.limit(false,true,true);
            let x=normal.bubble(b,false,false,false,true);
            assert!(x>=normal.left+normal.leading()+AVATAR&&x+b+SHARE<=normal.right-GUTTER);
            assert_eq!(normal.bubble(b,false,false,true,false)+b,normal.right-GUTTER);
            assert!(normal.limit(false,false,false)+normal.leading()+GUTTER+24<=normal.width());
            assert!(normal.media_room(false,normal.width())<=640-2*PAD);
            assert_eq!(lane.media_room(true,lane.width()-2*PAD),lane.width()-2*PAD);
        }
    }
    #[test]fn photos_follow_width_without_distortion_or_unbounded_tall_preview(){
        assert_eq!(photo_size(1920,1080,500),(500,281));
        assert_eq!(photo_size(1920,1080,820),(820,461));
        assert_eq!(photo_size(1080,1920,500),(500,889));
        assert_eq!(photo_size(400,4000,500),(92,920));
        assert_eq!(photo_size(100,800,500),(100,800));
        assert_eq!(photo_size(0,0,300),(300,225));
        assert_eq!(photo_size(1,i32::MAX,400),(1,920));
    }
    #[test]fn video_album_keeps_the_full_frame_above_three_equal_photos(){
        let mut dims=[(1920,1080),(800,1200),(1200,800),(400,400)];
        for width in [24,96,257,344,431,590,850]{
            let m=video_album(&dims,width);
            let r:Vec<_>=m.at(12,21).collect();
            assert_eq!(r.len(),4);
            assert_eq!(r[0],[12,21,width,(width*9+8)/16]);
            let top=r[0][1]+r[0][3]+2;
            assert!(r[1..].iter().all(|tile|tile[1]==top&&(tile[2]-tile[3]).abs()<=1&&tile[1]+tile[3]==21+m.height));
            assert_eq!(r[1][0],12);
            assert!(r[1..].windows(2).all(|pair|pair[0][0]+pair[0][2]+2==pair[1][0]));
            assert_eq!(r[3][0]+r[3][2],12+width);
        }
        for shape in [(1080,1920),(0,0),(1024,1024)] {
            dims[0]=shape;
            assert_eq!(video_album(&dims,590).tiles,mosaic(&dims,590).tiles);
        }
    }
    #[test]fn album_tiles_fill_each_row_and_never_overlap(){
        for n in 2..=10{
            for width in [24,96,260,344,590,826]{
                let dims=[(1080,1920),(1920,1080),(100,100),(800,1200),(1200,800),(800,600),(1,10000),(10000,1),(600,900),(900,600)];
                let m=mosaic(&dims[..n],width);let r:Vec<_>=m.at(10,20).collect();
                assert_eq!(r.len(),n);
                assert!(r.iter().all(|t|t[0]>=10&&t[1]>=20&&t[2]>0&&t[3]>0&&t[0]+t[2]<=10+width&&t[1]+t[3]<=20+m.height));
                for (i,a) in r.iter().enumerate(){for b in r.iter().skip(i+1){assert!(a[0]+a[2]<=b[0]||b[0]+b[2]<=a[0]||a[1]+a[3]<=b[1]||b[1]+b[3]<=a[1]);}}
                for row_y in r.iter().map(|r|r[1]){assert_eq!(r.iter().filter(|r|r[1]==row_y).map(|r|r[0]+r[2]).max(),Some(10+width));}
            }
        }
        assert!(mosaic(&[(1600,900),(1600,900)],826).height>mosaic(&[(1600,900),(1600,900)],344).height);
    }
}
