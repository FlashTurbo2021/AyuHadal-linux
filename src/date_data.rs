//! Date entity schema from pinned TDLib ba53e6aefe05047ca11c476bfad519c5d580e7d5
//! (td/generate/scheme/td_api.tl; td/telegram/FormattedDate.cpp).
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Precision {
    #[default]
    None,
    Short,
    Long,
}
impl Precision {
    pub fn from_index(index: i32) -> Self {
        match index { 1 => Self::Short, 2 => Self::Long, _ => Self::None }
    }
    pub fn index(self) -> usize { self as usize }
    fn parse(value: &Value) -> Option<Self> {
        match value["@type"].as_str() {
            None if value.is_null() => Some(Self::None),
            Some("dateTimePartPrecisionNone") => Some(Self::None),
            Some("dateTimePartPrecisionShort") => Some(Self::Short),
            Some("dateTimePartPrecisionLong") => Some(Self::Long),
            _ => None,
        }
    }
    fn json(self) -> Value {
        json!({"@type": match self {
            Self::None => "dateTimePartPrecisionNone",
            Self::Short => "dateTimePartPrecisionShort",
            Self::Long => "dateTimePartPrecisionLong",
        }})
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    Original,
    Relative,
    Absolute { date: Precision, time: Precision, weekday: bool },
}
impl Style {
    pub fn parse(value: &Value) -> Option<Self> {
        if value.is_null() { return Some(Self::Original); }
        match value["@type"].as_str()? {
            "dateTimeFormattingTypeRelative" => Some(Self::Relative),
            "dateTimeFormattingTypeAbsolute" => {
                let date=Precision::parse(&value["date_precision"])?;
                let time=Precision::parse(&value["time_precision"])?;
                let weekday=value["show_day_of_week"]==true;
                // TDLib serializes an all-none flags value as null.
                if date==Precision::None && time==Precision::None && !weekday {
                    Some(Self::Original)
                } else { Some(Self::Absolute { date,time,weekday }) }
            },
            _=>None,
        }
    }
    pub fn json(self)->Value{
        match self {
            Self::Original=>Value::Null,
            Self::Relative=>json!({"@type":"dateTimeFormattingTypeRelative"}),
            Self::Absolute{date:Precision::None,time:Precision::None,weekday:false}=>Value::Null,
            Self::Absolute{date,time,weekday}=>json!({
                "@type":"dateTimeFormattingTypeAbsolute",
                "date_precision":date.json(),
                "time_precision":time.json(),
                "show_day_of_week":weekday,
            })
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DateEntity { pub unix_time:i32, pub style:Style }
impl DateEntity {
    pub fn parse(value:&Value)->Option<Self>{
        if value["@type"]!="textEntityTypeDateTime"{return None}
        let ts=value["unix_time"].as_i64().or_else(||value["unix_time"].as_str()?.parse().ok())?;
        let ts=i32::try_from(ts).ok().filter(|n|*n>0)?;
        Some(Self {unix_time:ts,style:Style::parse(&value["formatting_type"])?})
    }
    pub fn json(self)->Value{
        json!({"@type":"textEntityTypeDateTime","unix_time":self.unix_time,"formatting_type":self.style.json()})
    }
}
pub fn relative(unix_time:i32,now:i64)->String{
    let delta=i64::from(unix_time).saturating_sub(now);
    let elapsed=delta.unsigned_abs();
    let (n,unit)=if elapsed>=31_536_000 {(elapsed/31_536_000,["год","года","лет"])}
        else if elapsed>=2_592_000 {(elapsed/2_592_000,["месяц","месяца","месяцев"])}
        else if elapsed>=86_400 {(elapsed/86_400,["день","дня","дней"])}
        else if elapsed>=3_600 {(elapsed/3_600,["час","часа","часов"])}
        else if elapsed>=60 {(elapsed/60,["минуту","минуты","минут"])}
        else {(elapsed,["секунду","секунды","секунд"])};
    let word=if (11..=14).contains(&(n%100)){unit[2]}else{
        match n%10{1=>unit[0],2..=4=>unit[1],_=>unit[2]}
    };
    if delta>0 {format!("через {n} {word}")}
    else if delta<0 {format!("{n} {word} назад")}
    else {"сейчас".into()}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub year:u16,pub month:u16,pub day:u16,pub weekday:u16,
    pub hour:u16,pub minute:u16,pub second:u16,
}
pub fn absolute(parts:Parts, date:Precision,time:Precision,weekday:bool)->Option<String>{
    let month=["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"]
        .get(parts.month.checked_sub(1)? as usize)?;
    let mut out=Vec::new();
    if weekday{
        out.push(["воскресенье","понедельник","вторник","среда","четверг","пятница","суббота"].get(parts.weekday as usize)?.to_string());
    }
    match date{
        Precision::None=>{},
        Precision::Short=>out.push(format!("{:02}.{:02}.{:02}",parts.day,parts.month,parts.year%100)),
        Precision::Long=>out.push(format!("{} {} {}",parts.day,month,parts.year)),
    }
    match time{
        Precision::None=>{},
        Precision::Short=>out.push(format!("{:02}:{:02}",parts.hour,parts.minute)),
        Precision::Long=>out.push(format!("{:02}:{:02}:{:02}",parts.hour,parts.minute,parts.second)),
    }
    (!out.is_empty()).then(||out.join(", "))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn exact_tdlib_schema_and_bounds(){
        let d=DateEntity{unix_time:1_766_000_000,style:Style::Absolute{date:Precision::Long,time:Precision::Short,weekday:true}};
        let v=d.json();
        assert_eq!(v["unix_time"],1_766_000_000);
        assert_eq!(v["formatting_type"]["time_precision"]["@type"],"dateTimePartPrecisionShort");
        assert_eq!(v["formatting_type"]["date_precision"]["@type"],"dateTimePartPrecisionLong");
        assert_eq!(DateEntity::parse(&v),Some(d));
        let original=DateEntity{style:Style::Original,..d};
        assert!(original.json()["formatting_type"].is_null());
        assert_eq!(DateEntity::parse(&original.json()),Some(original));
        for n in [0i64,-1,i64::from(i32::MAX)+1]{
            assert!(DateEntity::parse(&json!({"@type":"textEntityTypeDateTime","unix_time":n})).is_none());
        }
    }
    #[test]fn display_ru_variants(){
        assert_eq!(relative(60,0),"через 1 минуту");
        assert_eq!(relative(60,180),"2 минуты назад");
        assert_eq!(relative(1_000,1_011),"11 секунд назад");
        let p=Parts{year:2026,month:12,day:24,weekday:4,hour:15,minute:5,second:1};
        assert_eq!(absolute(p,Precision::Long,Precision::Long,true),Some("четверг, 24 декабря 2026, 15:05:01".into()));
        assert_eq!(absolute(p,Precision::Short,Precision::None,false),Some("24.12.26".into()));
        assert_eq!(absolute(p,Precision::None,Precision::None,false),None);
    }
}
