//! Pure deterministic particle raster, independent of text or window.
pub fn mix(from:u32,to:u32,a:u32)->u32{
    let channel=|shift:u32| {let a=a.min(255);((((from>>shift)&255)*(255-a)+((to>>shift)&255)*a+127)/255)<<shift};
    channel(16)|channel(8)|channel(0)
}
fn hash(mut x:u64)->u32{
    x^=x>>30;x=x.wrapping_mul(0xbf58476d1ce4e5b9);
    x^=x>>27;x=x.wrapping_mul(0x94d049bb133111eb);
    (x^(x>>31))as u32
}
fn intensity(h:u32,phase:u32)->u32{
    // Each speck gently brightens/dims at a distinct phase; no global blink.
    let p=phase.wrapping_add(h>>11)%22;
    let triangle=11-p.abs_diff(11);
    45+(h>>24)%40+triangle*7
}

pub fn raster(pixels:&mut [u32],w:i32,h:i32,dx:i32,dy:i32,cell:i32,grain:i32,seed:u64,bg:u32,ink:u32,phase:u32){
    let cell=cell.max(2);let grain=grain.clamp(1,cell);
    if w<1||h<1||pixels.len()!=(w as usize).saturating_mul(h as usize){return}
    let base=mix(bg,ink,20);pixels.fill(base);
    // Include previous cells when a larger particle crosses a cell boundary.
    let firstx=dx.div_euclid(cell)-1;let firsty=dy.div_euclid(cell)-1;
    let lastx=(dx+w-1).div_euclid(cell);let lasty=(dy+h-1).div_euclid(cell);
    for gy in firsty..=lasty{for gx in firstx..=lastx{
        let seed=seed^(gx as u32 as u64).wrapping_mul(0x9e3779b9)^(gy as u32 as u64).wrapping_mul(0x85ebca77);
        let z=hash(seed);
        let x=gx*cell+(z%cell as u32)as i32-dx;
        let y=gy*cell+((z>>12)%cell as u32)as i32-dy;
        let c=mix(base,ink,intensity(z,phase));
        for yy in y.max(0)..(y+grain).min(h){for xx in x.max(0)..(x+grain).min(w){
            pixels[(yy*w+xx)as usize]=c;
        }}
    }}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn phase_is_bounded_and_varied(){
        let z=hash(123);
        let values=(0..60).map(|p|intensity(z,p)).collect::<Vec<_>>();
        assert!(values.iter().all(|n|(45..=161).contains(n)));
        assert!(values.iter().min()<values.iter().max());
        assert_eq!(intensity(z,0),intensity(z,22));
    }
    #[test]fn clipping_matches_whole_cover_and_animation_changes_pixels(){
        let (w,h)=(73,29);let bg=0x202020;let fg=0xdedede;
        let mut full=vec![0;(w*h)as usize];let mut same=full.clone();let mut later=full.clone();
        raster(&mut full,w,h,0,0,6,2,123,bg,fg,5);
        raster(&mut same,w,h,0,0,6,2,123,bg,fg,5);
        raster(&mut later,w,h,0,0,6,2,123,bg,fg,9);
        assert_eq!(full,same);assert_ne!(full,later);
        let mut cropped=vec![0;17*11];
        raster(&mut cropped,17,11,13,7,6,2,123,bg,fg,5);
        for y in 0..11{for x in 0..17{
            assert_eq!(cropped[y*17+x],full[(7+y)*w as usize+13+x]);
        }}
    }
}
