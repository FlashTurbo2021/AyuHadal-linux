//! Pure validation and cleanup identity tracking for explicitly initiated
//! live-location messages. Never infer another device's share from a chat.
use serde_json::{json,Value};
use std::collections::BTreeMap;
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Point{pub latitude:f64,pub longitude:f64,pub accuracy:f64}
impl Point{
    pub fn new(lat:f64,lon:f64,accuracy:f64)->Option<Self>{
        (lat.is_finite()&&lon.is_finite()&&accuracy.is_finite()&&(-90.0..=90.0).contains(&lat)&&(-180.0..=180.0).contains(&lon)&&(0.0..=100_000.0).contains(&accuracy))
            .then_some(Self{latitude:lat,longitude:lon,accuracy})
    }
    pub fn payload(self,period:i32)->Option<Value>{
        if !(60..=86400).contains(&period){return None}
        Some(json!({"@type":"liveLocation","location":{"@type":"location","latitude":self.latitude,"longitude":self.longitude,"horizontal_accuracy":self.accuracy},"live_period":period,"heading":0,"proximity_alert_radius":0}))
    }
}
pub fn number(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn message_key(v:&Value)->Option<(i64,i64)>{
    let key=(number(&v["chat_id"]),number(&v["id"]));
    (key.0!=0&&key.1>0&&v["is_outgoing"]==true&&v["content"]["@type"]=="messageLiveLocation").then_some(key)
}
fn expiry(msg:&Value,fallback:i64)->i64{let exp=number(&msg["content"]["expires_in"]);let date=number(&msg["date"]);let period=number(&msg["content"]["location"]["live_period"]);if date>0&&(60..=86400).contains(&period)&&exp>0{date.saturating_add(period).max(fallback)}else{fallback}}
pub fn stopped_message(v:&Value,key:(i64,i64))->bool{
    number(&v["chat_id"])==key.0&&number(&v["id"])==key.1&&v["is_outgoing"]==true&&
        (v["content"]["@type"]=="messageLocation"||(v["content"]["@type"]=="messageLiveLocation"&&v["content"]["expires_in"].as_i64()==Some(0)))
}
pub fn cancel_pending(chat:i64,id:i64,token:u64)->Value{json!({"@type":"deleteMessages","chat_id":chat,"message_ids":[id],"revoke":true,"@extra":{"op":"live_cancel_pending","chat":chat,"id":id,"token":token}})}
pub fn edit(chat:i64,id:i64,location:Option<Value>,op:&str,token:u64)->Value{
    json!({"@type":"editMessageLiveLocation","chat_id":chat,"message_id":id,"reply_markup":null,"location":location.unwrap_or(Value::Null),"@extra":{"op":op,"chat":chat,"id":id,"token":token}})
}
#[derive(Default)]
pub struct Cleanup{
    pending:BTreeMap<u64,(i64,i64)>, // token → chat, absolute authorized expiry
    temporary:BTreeMap<(i64,i64),i64>, // temporary message identity → expiry
    finals:BTreeMap<(i64,i64),i64>,
    early:BTreeMap<(i64,i64),Option<((i64,i64),i64)>>,
}
impl Cleanup{
    pub fn before(&mut self,v:&Value,now:i64){
        if v["@type"]=="sendMessage"&&v["input_message_content"]["@type"]=="inputMessageLiveLocation"{
            let token=v["@extra"]["live_location_token"].as_u64().unwrap_or_default();
            let chat=number(&v["chat_id"]);let period=number(&v["input_message_content"]["location"]["live_period"]);
            if token!=0&&chat!=0&&(60..=86400).contains(&period){self.pending.insert(token,(chat,now.saturating_add(period)));}
        }
    }
    pub fn observe(&mut self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or_default();let ex=&v["@extra"];
        if let Some(token)=ex["live_location_token"].as_u64(){
            if let Some((chat,exp))=self.pending.remove(&token){
                if ty=="message"{
                    if let Some(key)=message_key(v).filter(|k|k.0==chat){
                        if v["sending_state"]["@type"]=="messageSendingStatePending"{
                            if let Some(earlier)=self.early.remove(&key){if let Some((final_key,actual_exp))=earlier{self.finals.insert(final_key,actual_exp.max(exp));}}
                            else{self.temporary.insert(key,exp);}
                        }else if v["sending_state"].is_null(){self.finals.insert(key,expiry(v,exp));}
                    }
                }
            }
        }
        match ty{
            "updateNewMessage"=>{
                let msg=&v["message"];let send_id=number(&msg["sending_state"]["sending_id"]);
                if send_id>0&&msg["sending_state"]["@type"]=="messageSendingStatePending"{
                    if let Some((chat,exp))=self.pending.get(&(send_id as u64)).copied(){
                        if let Some(key)=message_key(msg).filter(|k|k.0==chat){self.temporary.insert(key,exp);}
                    }
                }
            }
            "updateMessageSendSucceeded"|"updateMessageSendFailed"=>{
                let m=&v["message"];let old=(number(&m["chat_id"]),number(&v["old_message_id"]));
                if let Some(exp)=self.temporary.remove(&old){
                    let final_state=if ty=="updateMessageSendSucceeded"{message_key(m).filter(|k|k.0==old.0).map(|key|(key,expiry(m,exp)))}else{None};
                    if let Some((key,exp))=final_state{self.finals.insert(key,exp);}
                    // If the direct response is still pending, reconcile it
                    // once it supplies this exact temporary ID.
                    if self.pending.values().any(|(chat,_)|*chat==old.0)&&self.early.len()<16{self.early.insert(old,final_state);}
                }else if self.pending.values().any(|(chat,_)|*chat==old.0)&&self.early.len()<16{
                    let final_state=if ty=="updateMessageSendSucceeded"{message_key(m).filter(|k|k.0==old.0).map(|key|(key,expiry(m,0)))}else{None};
                    if final_state.is_some()||ty=="updateMessageSendFailed"{self.early.insert(old,final_state);}
                }
            }
            "updateMessageContent"=>{let key=(number(&v["chat_id"]),number(&v["message_id"]));let content=&v["new_content"];if content["@type"]=="messageLocation"||(content["@type"]=="messageLiveLocation"&&content["expires_in"].as_i64()==Some(0)){self.finals.remove(&key);}},
            "updateDeleteMessages"=>{let chat=number(&v["chat_id"]);if v["is_permanent"]==true&&v["from_cache"]!=true{for id in v["message_ids"].as_array().into_iter().flatten(){self.finals.remove(&(chat,number(id)));self.temporary.remove(&(chat,number(id)));}}},
            _=>{}
        }
        if matches!(ex["op"].as_str(),Some("live_stop"|"live_cleanup"))&&ty=="message"&&
            stopped_message(v,(number(&ex["chat"]),number(&ex["id"]))){
            self.finals.remove(&(number(&ex["chat"]),number(&ex["id"])));
        }
        if self.pending.is_empty(){self.early.clear();}
    }
    pub fn remove(&mut self,key:(i64,i64)){self.finals.remove(&key);self.temporary.remove(&key);}
    pub fn pending(&self)->bool{!self.pending.is_empty()||!self.temporary.is_empty()}
    pub fn finals(&self,now:i64)->Vec<(i64,i64)>{self.finals.iter().filter(|(_,exp)|**exp>now).map(|(k,_)|*k).collect()}
    pub fn prune(&mut self,now:i64){self.finals.retain(|_,exp|*exp>now);self.temporary.retain(|_,exp|*exp>now);self.pending.retain(|_,(_,exp)|*exp>now);}
    pub fn temporary(&self,now:i64)->Vec<(i64,i64)>{self.temporary.iter().filter(|(_,exp)|**exp>now).map(|(k,_)|*k).collect()}
    pub fn values(&self)->Value{json!(self.finals.iter().map(|((chat,id),exp)|json!([chat,id,exp,false])).chain(self.temporary.iter().map(|((chat,id),exp)|json!([chat,id,exp,true]))).collect::<Vec<_>>())}
    pub fn restore(&mut self,value:&Value,now:i64){
        for row in value.as_array().into_iter().flatten().take(16){
            let key=(number(&row[0]),number(&row[1]));let exp=number(&row[2]);
            if key.0!=0&&key.1>0&&exp>now&&exp<=now+86400{if row[3]==true{self.temporary.insert(key,exp);}else{self.finals.insert(key,exp);}}
        }
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn late_ack_and_restart(){
        let mut c=Cleanup::default();
        let point=Point::new(55.,37.,25.).unwrap();
        c.before(&json!({"@type":"sendMessage","chat_id":9,"input_message_content":{"@type":"inputMessageLiveLocation","location":point.payload(900)},"@extra":{"live_location_token":3}}),10);
        c.observe(&json!({"@type":"updateNewMessage","message":{"chat_id":9,"id":4,"is_outgoing":true,"sending_state":{"@type":"messageSendingStatePending","sending_id":3},"content":{"@type":"messageLiveLocation"}}}));
        assert_eq!(c.temporary(11),vec![(9,4)]);
        let mut recovered=Cleanup::default();recovered.restore(&c.values(),11);assert_eq!(recovered.temporary(11),vec![(9,4)]);
        c.observe(&json!({"@type":"updateMessageSendSucceeded","old_message_id":4,"message":{"chat_id":9,"id":22,"is_outgoing":true,"content":{"@type":"messageLiveLocation"}}}));
        c.observe(&json!({"@type":"message","chat_id":9,"id":4,"is_outgoing":true,"sending_state":{"@type":"messageSendingStatePending"},"content":{"@type":"messageLiveLocation"},"@extra":{"live_location_token":3}}));
        assert_eq!(c.finals(11),vec![(9,22)]);assert!(!c.pending());
    }
    #[test]fn only_owned_tracked_locations(){
        let mut c=Cleanup::default();
        let p=Point::new(55.,37.,25.).unwrap();assert!(Point::new(f64::NAN,37.,1.).is_none());assert!(p.payload(59).is_none());
        c.before(&json!({"@type":"sendMessage","chat_id":7,"input_message_content":{"@type":"inputMessageLiveLocation","location":p.payload(900)},"@extra":{"live_location_token":8}}),10);
        c.observe(&json!({"@type":"message","chat_id":7,"id":4,"is_outgoing":true,"sending_state":{"@type":"messageSendingStatePending"},"content":{"@type":"messageLiveLocation"},"@extra":{"live_location_token":8}}));
        c.observe(&json!({"@type":"updateMessageSendSucceeded","old_message_id":4,"message":{"chat_id":7,"id":10,"is_outgoing":true,"content":{"@type":"messageLiveLocation"}}}));
        c.observe(&json!({"@type":"updateMessageSendSucceeded","old_message_id":5,"message":{"chat_id":7,"id":11,"is_outgoing":true,"content":{"@type":"messageLiveLocation"}}}));
        assert_eq!(c.finals(11),vec![(7,10)]);assert!(c.finals(1000).is_empty());
        c.observe(&json!({"@type":"message","chat_id":7,"id":10,"is_outgoing":true,"content":{"@type":"messageLiveLocation","expires_in":0},"@extra":{"op":"live_stop","chat":7,"id":10}}));
        assert!(c.finals(12).is_empty());
    }
}
