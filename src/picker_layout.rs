//! DPI-independent geometry. Only rows crossing the viewport are enumerated.
pub const HEADER:i32=105;
pub const BAR:i32=38;
pub const TITLE:i32=26;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Grid {pub columns:usize,pub width:i32,pub cell_h:i32}
#[derive(Clone,Copy,Debug)]
pub struct Band {pub top:i32,pub count:usize,pub grid:Grid}
impl Band {
    pub fn height(self)->i32 {TITLE+self.count.div_ceil(self.grid.columns) as i32*self.grid.cell_h+6}
    pub fn cell(self,index:usize)->[i32;4] {
        let w=self.grid.width/self.grid.columns as i32;
        [index as i32%self.grid.columns as i32*w,self.top+TITLE+index as i32/self.grid.columns as i32*self.grid.cell_h,w,self.grid.cell_h]
    }
    pub fn visible(self,scroll:i32,view:i32)->std::ops::Range<usize> {
        let row=(scroll-self.top-TITLE).max(0)/self.grid.cell_h;
        let end=(scroll+view-self.top-TITLE).max(0).div_euclid(self.grid.cell_h)+1;
        (row as usize*self.grid.columns).min(self.count)..(end as usize*self.grid.columns).min(self.count)
    }
    pub fn hit(self,x:i32,y:i32)->Option<usize> {
        let cw=self.grid.width/self.grid.columns as i32;
        let y=y-self.top-TITLE;
        if x<0 || cw<=0 || x>=cw*self.grid.columns as i32 || y<0{return None}
        let n=(y/self.grid.cell_h) as usize*self.grid.columns+(x/cw) as usize;
        (n<self.count).then_some(n)
    }
}
pub fn bands(counts:&[(usize,Grid)])->(Vec<Band>,i32) {
    let mut at=0;
    let mut out=Vec::with_capacity(counts.len());
    for &(count,grid) in counts {
        let band=Band{top:at,count,grid};
        at+=band.height();
        out.push(band);
    }
    (out,at)
}
pub fn scroll_limit(content:i32,view:i32)->i32 {(content-view).max(0)}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn dense_grid_visible_and_hit_same_coordinates(){
        let g=Grid{columns:9,width:324,cell_h:36};
        let (b,total)=bands(&[(10,g),(3781,g)]);
        assert_eq!(b[0].height(),104);
        assert!(total>15000);
        let b=b[1];let cell=b.cell(901);
        assert_eq!(b.hit(cell[0]+2,cell[1]+4),Some(901));
        assert!(b.visible(cell[1],300).contains(&901));
        assert!(b.visible(cell[1],300).len()<=99);
        assert_eq!(b.hit(325,cell[1]),None);
        assert_eq!(scroll_limit(total,400),total-400);
    }
}
