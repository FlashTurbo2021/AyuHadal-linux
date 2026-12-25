//! Eligibility for local diagnostic message history. Unknown or revoked chat
//! access is never treated as permission to save a message.
use serde_json::Value;
use std::collections::BTreeMap;
pub type Key=(i64,i64);
/// Same source bound as the ordinary native bitmap viewer; the complete
/// encoded image, not a reconstruction, is retained only when already local.
pub const MAX_IMAGE_BYTES:usize=8*1024*1024;
pub const MAX_IMAGE_B64:usize=MAX_IMAGE_BYTES.div_ceil(3)*4;
/// Original photography/still sticker outranks a thumbnail, never the reverse.
pub fn image_rank(row:&Value,id:i64)->u8{
    if id<=0||row["spoiler"]==true{return 0}
    if num(&row["original_id"])==id{2}else if num(&row["preview_id"])==id{1}else{0}
}
pub fn current_image_rank(row:&Value)->u8{
    if row["preview"].as_str().is_none_or(|s|s.is_empty()||s.len()>MAX_IMAGE_B64){0}else{row["preview_rank"].as_u64().unwrap_or(1).clamp(1,2)as u8}
}
const MAX_FALLBACK_B64:usize=(2usize*1024*1024).div_ceil(3)*4;
fn usable_fallback(row:&Value)->bool{row["fallback"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=MAX_FALLBACK_B64)}
pub fn needs_image(row:&Value,id:i64)->bool{
    let desired=image_rank(row,id);let current=current_image_rank(row);
    desired>current||desired==1&&current==2&&!usable_fallback(row)
}
pub fn accept_image(row:&mut Value,id:i64,data:&str)->bool{
    let rank=image_rank(row,id);if !needs_image(row,id)||data.is_empty()||data.len()>MAX_IMAGE_B64{return false}
    let current=current_image_rank(row);
    if rank==1&&current==2{if data.len()>MAX_FALLBACK_B64{return false}row["fallback"]=serde_json::json!(data);return true}
    if rank==2&&current==1&&row["preview"].as_str().is_some_and(|s|s.len()<=MAX_FALLBACK_B64){row["fallback"]=row["preview"].clone();}
    row["preview"]=serde_json::json!(data);row["preview_rank"]=serde_json::json!(rank);true
}
pub fn merge_image(old:&Value,new:&mut Value){
    if !old.is_object()||!new.is_object()||new["spoiler"]==true||old["id"]!=new["id"]{return}
    // Keep an exact source only if its ID still belongs to this revision.
    let original=old["original_id"]==new["original_id"]&&num(&old["original_id"])>0;
    let thumb=old["preview_id"]==new["preview_id"]&&num(&old["preview_id"])>0;
    let old_rank=current_image_rank(old);let new_rank=current_image_rank(new);
    if old_rank==2&&new_rank<2&&original{
        if new_rank==1&&new["preview"].as_str().is_some_and(|s|s.len()<=MAX_FALLBACK_B64){new["fallback"]=new["preview"].clone();}
        new["preview"]=old["preview"].clone();new["preview_rank"]=serde_json::json!(2);
    }
    if thumb{
        let fallback=if old_rank==1{old["preview"].as_str().filter(|s|s.len()<=MAX_FALLBACK_B64)}else if usable_fallback(old){old["fallback"].as_str()}else{None};
        if current_image_rank(new)==2&&!usable_fallback(new){if let Some(value)=fallback{new["fallback"]=serde_json::json!(value);}}
        else if current_image_rank(new)==0 {if let Some(value)=fallback{new["preview"]=serde_json::json!(value);new["preview_rank"]=serde_json::json!(1);}else if old_rank==1{new["preview"]=old["preview"].clone();new["preview_rank"]=serde_json::json!(1);}}
    }
}
/// Quota reclamation is loss-aware: demote original to local thumbnail before
/// discarding any thumbnail or metadata. Returns false if no payload to drop.
pub fn demote_image(row:&mut Value,rank:u8)->bool{
    if current_image_rank(row)!=rank{return false}
    let Some(o)=row.as_object_mut()else{return false};
    if rank==2{let fallback=o.remove("fallback").filter(|v|v.as_str().is_some_and(|s|!s.is_empty()&&s.len()<=MAX_FALLBACK_B64));
        if let Some(value)=fallback{o.insert("preview".into(),value);o.insert("preview_rank".into(),serde_json::json!(1));return true}}
    o.remove("preview");o.remove("preview_rank");o.remove("fallback");true
}
pub fn row_image_rank(row:&Value)->u8{["media","article"].iter().map(|field|current_image_rank(&row[*field])).max().unwrap_or_default()}
pub fn demote_row_image(row:&mut Value,rank:u8)->bool{for field in ["media","article"]{if demote_image(&mut row[field],rank){return true}}false}
pub fn image_bytes_valid(bytes:&[u8])->bool{
    (16..=MAX_IMAGE_BYTES).contains(&bytes.len())&&(bytes.starts_with(b"\xff\xd8\xff")||bytes.starts_with(b"\x89PNG\r\n\x1a\n")||bytes.starts_with(b"RIFF")&&bytes.get(8..12)==Some(b"WEBP"))
}

fn num(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn key(v:&Value)->Key{(num(&v["chat_id"]),num(&v["id"]))}
pub fn restricted_content(v:&Value)->bool{v["is_secret"]==true||v["@type"].as_str().is_none_or(|t|!t.starts_with("message")||t.starts_with("messageExpired")||matches!(t,"messageUnsupported"|"messageStory"))}
pub fn message_allowed(v:&Value)->bool{
    key(v).0!=0&&!crate::secret_data::is_secret(key(v).0)&&key(v).1>0&&v["can_be_saved"]==true&&v["sending_state"].is_null()&&v["scheduling_state"].is_null()
        &&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null()&&!restricted_content(&v["content"])
        &&v["restriction_info"]["restriction_reason"].as_str().unwrap_or_default().trim().is_empty()
        &&v["auto_delete_in"].as_f64().unwrap_or_default()<=0.0&&v["self_destruct_in"].as_f64().unwrap_or_default()<=0.0
}
/// Retain style kinds and positions only, not hidden links or custom payloads.
pub fn style_shape(fmt:&Value)->Value{
    Value::Array(fmt["entities"].as_array().into_iter().flatten().take(256).filter_map(|e|{let kind=e["type"]["@type"].as_str()?;if kind.len()>64{return None}let start=num(&e["offset"]);let len=num(&e["length"]);if start<0||len<=0{return None}Some(serde_json::json!([start,len,kind]))}).collect())
}
/// Keep the visible UTF-16 style runs, but never retain hidden link targets
/// or spoiler payloads. If masking changed text offsets, use the masked text
/// without lossy offset reconstruction.
pub fn visible_format(text:&str,fmt:&Value)->Value{
    let mut entities=Vec::new();let len=text.encode_utf16().count()as i64;
    if fmt["text"].as_str().is_none_or(|old|old==text){for row in fmt["entities"].as_array().into_iter().flatten().take(256){let offset=num(&row["offset"]);let n=num(&row["length"]);if offset<0||n<=0||offset.saturating_add(n)>len{continue}let kind=match row["type"]["@type"].as_str(){Some("textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough"|"textEntityTypeCode"|"textEntityTypePre"|"textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote")=>row["type"]["@type"].as_str().unwrap(),Some("textEntityTypeTextUrl"|"textEntityTypeUrl"|"textEntityTypeMention")=>"textEntityTypeUnderline",Some("textEntityTypePreCode")=>"textEntityTypePre",_=>continue};entities.push(serde_json::json!({"@type":"textEntity","offset":offset,"length":n,"type":{"@type":kind}}));}}
    serde_json::json!({"text":text,"entities":entities})
}
/// Only visually displayed poll totals/labels and inline button captions.
/// No voting identities, option IDs, callbacks, hidden correct answers,
/// explanations, URLs or Mini App launch data survive a deletion.
pub fn social_face(source:&Value)->Value{
    let poll=&source["poll"];
    let face=if poll["@type"]=="poll"{
        let visible=poll["can_see_results"]==true;let quiz=poll["type"]["@type"]=="pollTypeQuiz";
        let options=poll["options"].as_array().map(|a|&a[..a.len().min(100)]).unwrap_or_default();
        let mut order=vec![];for v in poll["option_order"].as_array().into_iter().flatten(){let i=num(v);if i>=0&&(i as usize)<options.len()&&!order.contains(&(i as usize)){order.push(i as usize);}}
        for i in 0..options.len(){if !order.contains(&i){order.push(i);}}
        let rows=order.into_iter().map(|i|{
            let opt=&options[i];let fmt=&opt["text"];let text=crate::rich_semantics::masked(fmt["text"].as_str().unwrap_or_default(),fmt).chars().take(512).collect::<String>();
            let correct=visible&&quiz&&poll["type"]["correct_option_ids"].as_array().is_some_and(|ids|ids.iter().any(|id|num(id)==i as i64));
            serde_json::json!({"label":text,"chosen":opt["is_chosen"]==true,"correct":correct,"wrong":visible&&quiz&&opt["is_chosen"]==true&&!correct,"percent":if visible{serde_json::json!(num(&opt["vote_percentage"]).clamp(0,100))}else{Value::Null},"count":if visible{serde_json::json!(num(&opt["voter_count"]).max(0))}else{Value::Null}})
        }).collect::<Vec<_>>();
        serde_json::json!({"closed":poll["is_closed"]==true,"quiz":quiz,"anonymous":poll["is_anonymous"]==true,"total":num(&poll["total_voter_count"]).max(0),"visible":visible,"options":rows,"explanation_button":poll["type"]["explanation"]["text"].as_str().is_some_and(|s|!s.is_empty()),"voters_button":visible&&poll["is_anonymous"]==false&&poll["can_get_voters"]==true})
    }else{Value::Null};
    let mut keys=vec![];
    if source["markup"]["@type"]=="replyMarkupInlineKeyboard"{for row in source["markup"]["rows"].as_array().into_iter().flatten().take(100){let labels=row.as_array().into_iter().flatten().take(32).filter_map(|button|{let label=button["text"].as_str()?.chars().take(256).collect::<String>();if label.is_empty(){return None}let kind=button["type"]["@type"].as_str().unwrap_or_default();Some(serde_json::json!({"label":label,"enabled":!matches!(kind,"inlineKeyboardButtonTypeDisabled"|"inlineKeyboardButtonTypeBuy"|"keyboardButtonTypeRequestManagedBot"|"")}))}).collect::<Vec<_>>();for part in labels.chunks(4){keys.push(part.to_vec());}}}
    serde_json::json!({"poll":face,"keys":keys})
}
pub(crate) fn size(v:&Value)->usize{
 fn str_size(s:&str)->usize{2+s.len()+s.bytes().map(|b|match b{92|34|10|13|9=>1,0..=31=>5,_=>0}).sum::<usize>()}
 match v{Value::Null=>4,Value::Bool(b)=>if *b{4}else{5},Value::Number(n)=>n.to_string().len(),Value::String(s)=>str_size(s),Value::Array(a)=>2+a.iter().map(size).sum::<usize>()+a.len().saturating_sub(1),Value::Object(o)=>2+o.iter().map(|(k,x)|str_size(k)+1+if matches!(k.as_str(),"preview"|"fallback")&&x.as_str().is_some_and(|s|s.len()>4096){x.as_str().unwrap().len()+2}else{size(x)}).sum::<usize>()+o.len().saturating_sub(1)}
}
/// Incoming metadata without captured payloads may repeat on every history refresh.
/// Compare precisely, ignoring only the three local image fields in media/article.
pub fn repeats_uncaptured_snapshot(old:&Value,new:&Value)->bool{
 fn local(k:&str)->bool{matches!(k,"preview"|"preview_rank"|"fallback")}
 let (Some(a),Some(b))=(old.as_object(),new.as_object())else{return false};
 a.len()==b.len()&&a.iter().all(|(k,x)|{
     let Some(y)=b.get(k)else{return false};if !matches!(k.as_str(),"media"|"article"){return x==y}
     match (x.as_object(),y.as_object()){
       (Some(o),Some(n)) if !n.keys().any(|k|local(k))=>o.iter().filter(|(k,_)|!local(k)).count()==n.len()&&n.iter().all(|(k,v)|o.get(k)==Some(v)),
       _=>x==y,
     }
 })
}
/// Stable comparison ignores the optional cached image bytes and timestamps.
pub fn same_visible_version(a:&Value,b:&Value)->bool{
    a["previous"]==b["previous"]&&a["format"]==b["format"]&&a["styles"]==b["styles"]&&a["media"]["id"]==b["media"]["id"]&&a["media"]["kind"]==b["media"]["kind"]&&a["media"]["name"]==b["media"]["name"]&&a["summary"]==b["summary"]&&a["card"]==b["card"]&&a["article"]["title"]==b["article"]["title"]&&a["article"]["description"]==b["article"]["description"]
}
/// TDLib sends content and edit metadata separately. Match only a genuine
/// edit notification to a changed visible snapshot; polls/locations/checklist
/// state updates without edit metadata are not historical edits.
#[derive(Default)]pub struct EditTracker{
    changes:std::collections::VecDeque<(Key,std::time::Instant,Value,Value,usize)>,
    notices:std::collections::VecDeque<(Key,std::time::Instant,i64)>,bytes:usize,
}
impl EditTracker{
    pub fn prune(&mut self,now:std::time::Instant){let gap=std::time::Duration::from_secs(15);let mut removed=0usize;self.changes.retain(|(_,at,_,_,n)|{let keep=now.saturating_duration_since(*at)<=gap;if !keep{removed=removed.saturating_add(*n)}keep});self.bytes=self.bytes.saturating_sub(removed);self.notices.retain(|(_,at,_)|now.saturating_duration_since(*at)<=gap);}
    pub fn clear_key(&mut self,k:Key){self.retain(|a|a!=k);}
    pub fn retain(&mut self,mut keep:impl FnMut(Key)->bool){let mut removed=0usize;self.changes.retain(|(k,_,_,_,n)|{let yes=keep(*k);if !yes{removed=removed.saturating_add(*n)}yes});self.bytes=self.bytes.saturating_sub(removed);self.notices.retain(|(k,_,_)|keep(*k));}
    pub fn content(&mut self,k:Key,before:Value,after:Value,now:std::time::Instant)->Option<(Value,Value,i64)>{
        self.prune(now);if same_visible_version(&before,&after){return None}
        if let Some(i)=self.notices.iter().position(|(id,_,_)|*id==k){let (_,_,date)=self.notices.remove(i)?;return Some((before,after,date))}
        let n=size(&before).saturating_add(size(&after));self.bytes=self.bytes.saturating_add(n);self.changes.push_back((k,now,before,after,n));while self.changes.len()>128||self.bytes>48*1024*1024{let Some((_,_,_,_,n))=self.changes.pop_front()else{break};self.bytes=self.bytes.saturating_sub(n);}None
    }
    pub fn metadata(&mut self,k:Key,date:i64,now:std::time::Instant)->Option<(Value,Value,i64)>{
        self.prune(now);if date<=0{return None}
        if let Some(i)=self.changes.iter().position(|(id,_,_,_,_)|*id==k){let (_,_,a,b,n)=self.changes.remove(i)?;self.bytes=self.bytes.saturating_sub(n);return Some((a,b,date))}
        self.notices.push_back((k,now,date));while self.notices.len()>128{self.notices.pop_front();}None
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct ChatPolicy{ordinary:bool,protected:bool,ttl:bool,group:Option<(bool,i64)>}
#[derive(Default)]
pub struct Policy{chats:BTreeMap<i64,ChatPolicy>,groups:BTreeMap<(bool,i64),bool>,revision:u64}
impl Policy{
    pub fn revision(&self)->u64{self.revision}
    pub fn access_revoked(&self,id:i64)->bool{self.chats.get(&id).is_some_and(|c|c.group.is_some_and(|g|self.groups.get(&g)==Some(&false)))}
    pub fn allowed(&self,id:i64)->bool{!crate::secret_data::is_secret(id)&&self.chats.get(&id).is_some_and(|c|c.ordinary&&!c.protected&&!c.ttl&&c.group.is_none_or(|g|self.groups.get(&g)==Some(&true)))}
    pub fn denied(&self,id:i64)->bool{crate::secret_data::is_secret(id)||self.chats.get(&id).is_some_and(|c|!c.ordinary||c.protected||c.ttl||c.group.is_some_and(|g|self.groups.get(&g)==Some(&false)))}
    // Notification metadata only: membership is independent of permission to
    // copy, archive, or show message details. Never use this for content access.
    pub(crate) fn notice_cache_size(&self)->usize{self.chats.len().saturating_add(self.groups.len())}
    pub fn notice_member(&self,id:i64)->bool{self.chats.get(&id).is_some_and(|c|(c.ordinary||crate::secret_data::is_secret(id))&&c.group.is_none_or(|g|self.groups.get(&g)==Some(&true)))}
    pub fn notice_verification_request(&self,id:i64)->Option<Value>{
        if id==0||self.access_revoked(id)||self.notice_member(id){return None}
        match self.chats.get(&id).and_then(|c|c.group){
            Some((true,g)) if g!=0=>Some(serde_json::json!({"@type":"getSupergroup","supergroup_id":g})),
            Some((false,g)) if g!=0=>Some(serde_json::json!({"@type":"getBasicGroup","basic_group_id":g})),
            _=>Some(serde_json::json!({"@type":"getChat","chat_id":id}))
        }
    }
    /// View-only protected content is not exportable; expiration/membership loss still revoke.
    pub fn view_denied(&self,id:i64)->bool{crate::secret_data::is_secret(id)||self.chats.get(&id).is_some_and(|c|!c.ordinary||c.ttl||c.group.is_some_and(|g|self.groups.get(&g)==Some(&false)))}
    pub fn verification_request(&self,id:i64)->Option<Value>{
        if id==0||self.denied(id)||self.allowed(id){return None}
        match self.chats.get(&id).and_then(|c|c.group){
            Some((true,g)) if g!=0=>Some(serde_json::json!({"@type":"getSupergroup","supergroup_id":g})),
            Some((false,g)) if g!=0=>Some(serde_json::json!({"@type":"getBasicGroup","basic_group_id":g})),
            _=>Some(serde_json::json!({"@type":"getChat","chat_id":id}))
        }
    }
    /// Update metadata even before the archive's DPAPI data is restored.
    pub fn event(&mut self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or_default();let chat=num(&v["chat_id"]);
        match ty{
            "chat"|"updateNewChat"=>{let c=if ty=="chat"{v}else{&v["chat"]};let id=num(&c["id"]);if id==0{return}let t=&c["type"];let kind=t["@type"].as_str().unwrap_or_default();
                let group=match kind{"chatTypeBasicGroup"=>Some((false,num(&t["basic_group_id"]))),"chatTypeSupergroup"=>Some((true,num(&t["supergroup_id"]))),_=>None};
                let value=ChatPolicy{ordinary:matches!(kind,"chatTypePrivate"|"chatTypeBasicGroup"|"chatTypeSupergroup"),protected:c["has_protected_content"]!=false,ttl:num(&c["message_auto_delete_time"])>0,group};if self.chats.insert(id,value)!=Some(value){self.revision=self.revision.wrapping_add(1);}}
            "updateChatHasProtectedContent"=>{let blocked=v["has_protected_content"]!=false;if let Some(c)=self.chats.get_mut(&chat){if c.protected!=blocked{c.protected=blocked;self.revision=self.revision.wrapping_add(1);}}else if blocked&&chat!=0{self.chats.insert(chat,ChatPolicy{ordinary:false,protected:true,ttl:false,group:None});self.revision=self.revision.wrapping_add(1);}},
            "updateChatMessageAutoDeleteTime"=>{let ttl=num(&v["message_auto_delete_time"])>0;if let Some(c)=self.chats.get_mut(&chat){if c.ttl!=ttl{c.ttl=ttl;self.revision=self.revision.wrapping_add(1);}}else if ttl&&chat!=0{self.chats.insert(chat,ChatPolicy{ordinary:false,protected:false,ttl:true,group:None});self.revision=self.revision.wrapping_add(1);}},
            "updateBasicGroup"|"updateSupergroup"|"basicGroup"|"supergroup"=>{let supergroup=matches!(ty,"supergroup"|"updateSupergroup");let g=if ty.starts_with("update"){&v[if supergroup{"supergroup"}else{"basic_group"}]}else{v};let id=num(&g["id"]);if id==0{return}let s=&g["status"];let member=match s["@type"].as_str().unwrap_or_default(){"chatMemberStatusMember"|"chatMemberStatusAdministrator"=>true,"chatMemberStatusCreator"|"chatMemberStatusRestricted"=>s["is_member"]==true,_=>false};let value=member&&(supergroup||g["is_active"]!=false);if self.groups.insert((supergroup,id),value)!=Some(value){self.revision=self.revision.wrapping_add(1);}}
            _=>{}
        }
    }
}
#[cfg(test)]mod tests{use super::*;use serde_json::json;
    fn chat(id:i64)->Value{json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0})}
    #[test]fn cross_chat_and_revocation(){let mut p=Policy::default();p.event(&chat(1));p.event(&chat(2));assert!(p.allowed(1)&&p.allowed(2));p.event(&json!({"@type":"updateChatMessageAutoDeleteTime","chat_id":1,"message_auto_delete_time":30}));assert!(p.denied(1)&&!p.allowed(1)&&p.allowed(2));p.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":2,"has_protected_content":true}));assert!(p.denied(2));}
    #[test]fn protected_chat_view_is_not_an_export_and_ttl_revokes_view(){let mut p=Policy::default();p.event(&chat(1));p.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":1,"has_protected_content":true}));assert!(p.denied(1));assert!(!p.view_denied(1));p.event(&json!({"@type":"updateChatMessageAutoDeleteTime","chat_id":1,"message_auto_delete_time":30}));assert!(p.view_denied(1));}
    #[test]fn requires_group_access(){let mut p=Policy::default();let mut c=chat(-1);c["type"]=json!({"@type":"chatTypeSupergroup","supergroup_id":42});p.event(&c);assert!(!p.allowed(-1));p.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusMember"}}}));assert!(p.allowed(-1));p.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusLeft"}}}));assert!(p.denied(-1));}
    #[test]fn style_shape_has_no_hidden_url(){let f=json!({"entities":[{"offset":2,"length":4,"type":{"@type":"textEntityTypeTextUrl","url":"https://private.example/token"}}]});let shape=style_shape(&f);assert_eq!(shape,json!([[2,4,"textEntityTypeTextUrl"]]));assert!(!shape.to_string().contains("private"));}
    #[test]fn pair_edit_in_both_orders_without_false_dynamic_changes(){let mut t=EditTracker::default();let now=std::time::Instant::now();let a=json!({"previous":"A"});let b=json!({"previous":"B"});let k=(100,42);assert!(t.content(k,a.clone(),b.clone(),now).is_none());assert!(t.metadata((200,42),100,now).is_none());assert_eq!(t.metadata(k,100,now).unwrap().0,a);assert!(t.metadata(k,101,now).is_none());let c=json!({"previous":"B","styles":[[0,1,"textEntityTypeBold"]]});assert_eq!(t.content(k,b.clone(),c.clone(),now).unwrap().1,c);assert!(t.content(k,c.clone(),json!({"previous":"C"}),now).is_none());assert!(t.metadata(k,102,now+std::time::Duration::from_secs(16)).is_none());}
    #[test]fn archive_preserves_visible_styles_but_not_hidden_targets(){let f=json!({"text":"text xx","entities":[{"offset":0,"length":4,"type":{"@type":"textEntityTypeBold"}},{"offset":5,"length":2,"type":{"@type":"textEntityTypeTextUrl","url":"hidden"}}]});let out=visible_format("text xx",&f);assert_eq!(out["entities"].as_array().unwrap().len(),2);assert!(!out.to_string().contains("hidden"));assert_eq!(visible_format("text ••",&f)["entities"],json!([]));}
    #[test]fn deleted_media_change_is_a_new_version(){let a=json!({"previous":"","media":{"id":12,"kind":"photo"}});let b=json!({"previous":"","media":{"id":13,"kind":"photo"}});assert!(!same_visible_version(&a,&b));let mut c=a.clone();c["media"]["preview"]=json!("data");assert!(same_visible_version(&a,&c));}
    #[test]fn secret_range_never_eligible(){let mut p=Policy::default();let id=crate::secret_data::chat_id(42).unwrap();p.event(&chat(id));assert!(!p.allowed(id)&&p.denied(id));assert!(!message_allowed(&json!({"chat_id":id,"id":1,"can_be_saved":true})));}
    #[test]fn full_local_image_beats_thumb_and_is_never_reused_after_revision(){let mut media=json!({"id":9,"original_id":9,"preview_id":4,"kind":"photo"});assert!(accept_image(&mut media,4,"aGltYWdl"));assert_eq!(current_image_rank(&media),1);assert!(accept_image(&mut media,9,"ZnVsbA=="));assert_eq!(current_image_rank(&media),2);assert!(!accept_image(&mut media,4,"dGh1bWI="));let mut matching=json!({"id":9,"original_id":9,"preview_id":4,"kind":"photo"});merge_image(&media,&mut matching);assert_eq!(matching["preview"],"ZnVsbA==");assert_eq!(matching["fallback"],"aGltYWdl");assert!(demote_image(&mut matching,2));assert_eq!(matching["preview"],"aGltYWdl");assert_eq!(current_image_rank(&matching),1);let mut changed=json!({"id":10,"original_id":10,"preview_id":4,"kind":"photo"});merge_image(&media,&mut changed);assert!(changed["preview"].is_null());let mut hidden=json!({"id":9,"original_id":9,"preview_id":4,"kind":"photo","spoiler":true});merge_image(&media,&mut hidden);assert!(hidden["preview"].is_null());assert!(!accept_image(&mut hidden,9,"ZnVsbA=="));assert!(!accept_image(&mut matching,12,"b3RoZXI="));}
    #[test]fn late_thumbnail_preserves_full_and_quota_drops_pixels_not_geometry(){let mut row=json!({"album":10,"previous":"caption","media":{"id":9,"original_id":9,"preview_id":4,"kind":"photo","width":1200,"height":600}});assert!(accept_image(&mut row["media"],9,"ZnVsbA=="));assert!(needs_image(&row["media"],4));assert!(accept_image(&mut row["media"],4,"aGltYWdl"));assert_eq!(row["media"]["preview"],"ZnVsbA==");assert!(demote_row_image(&mut row,2));assert_eq!(row["media"]["preview"],"aGltYWdl");assert!(demote_row_image(&mut row,1));assert!(row["media"]["preview"].is_null());assert_eq!(row["album"],10);assert_eq!(row["media"]["width"],1200);assert_eq!(row["previous"],"caption");}
    #[test]fn original_fixture_round_trips_above_old_thumbnail_limit(){let bytes=include_bytes!("../fixtures/archive-original.png");assert!(bytes.len()>96*1024&&image_bytes_valid(bytes));let data=crate::calls_data::b64_encode(bytes);let mut row=json!({"id":9,"original_id":9,"preview_id":4,"kind":"photo"});assert!(accept_image(&mut row,9,&data));assert_eq!(crate::calls_data::b64_decode(row["preview"].as_str().unwrap(),MAX_IMAGE_BYTES).unwrap().as_slice(),bytes);}
    #[test]fn invalid_unsupported_image_sources_rejected(){assert!(!image_bytes_valid(b"fake"));assert!(!image_bytes_valid(b"RIFF0000WAVE1234"));assert!(image_bytes_valid(b"\xff\xd8\xff0123456789ABCDEF"));}
    #[test]fn expired_story_and_view_once_never_candidates(){for content in ["messageExpiredPhoto","messageExpiredVideo","messageStory","messageUnsupported"] {assert!(!message_allowed(&json!({"chat_id":3,"id":1,"can_be_saved":true,"content":{"@type":content}})));}let mut photo=json!({"chat_id":3,"id":1,"can_be_saved":true,"content":{"@type":"messagePhoto"}});photo["self_destruct_type"]=json!({"@type":"messageSelfDestructTypeImmediately"});assert!(!message_allowed(&photo));}
    #[test]fn archived_social_face_never_contains_actions_or_hidden_poll_results(){let source=json!({"poll":{"@type":"poll","id":321,"can_see_results":false,"type":{"@type":"pollTypeQuiz","correct_option_ids":[0],"explanation":{"text":"hidden solution"}},"options":[{"id":"option-private","text":{"text":"A"},"voter_count":1234,"vote_percentage":77}]},"markup":{"@type":"replyMarkupInlineKeyboard","rows":[[{"text":"Click","type":{"@type":"inlineKeyboardButtonTypeCallback","data":"secret callback"}}]]}});let face=social_face(&source);assert!(face["poll"]["options"][0]["count"].is_null());assert!(face["poll"]["options"][0]["correct"]==false);assert_eq!(face["keys"][0][0]["label"],"Click");for forbidden in ["option-private","hidden solution","1234","secret callback","321"]{assert!(!face.to_string().contains(forbidden));}}
    #[test]fn no_expiring_or_protected(){let mut v=json!({"chat_id":2,"id":3,"can_be_saved":true,"content":{"@type":"messageText"}});assert!(message_allowed(&v));v["auto_delete_in"]=json!(30.0);assert!(!message_allowed(&v));v["auto_delete_in"]=json!(0);v["self_destruct_in"]=json!(0.5);assert!(!message_allowed(&v));v["self_destruct_in"]=json!(0);v["can_be_saved"]=json!(false);assert!(!message_allowed(&v));}
}
