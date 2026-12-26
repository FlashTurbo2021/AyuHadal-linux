// Run with Node.js. Extract and exercise the real Mini App document bridge;
// no WebView install, network, account or browser is needed for this fixture.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync(require('node:path').join(__dirname, '../src/miniapp.rs'), 'utf8');
const match = source.match(/const BRIDGE:&str=r#"([\s\S]*?)"#;/);
assert.ok(match, 'real bridge source should be embedded');
const theme = {bg_color:'#181818',button_color:'#4584c7',button_text_color:'#ffffff',bottom_bar_bg_color:'#222222'};
const script = match[1].replace('__HADAL_THEME__', JSON.stringify(theme));
const events=[], messages=[];
class Element {
  constructor(tag) { this.tag=tag;this.children=[];this.style={};this.handlers={}; }
  appendChild(child) { this.children.push(child); }
  replaceChildren(...items) { this.children=items; }
  addEventListener(event,cb) { this.handlers[event]=cb; }
}
const document={body:new Element('body'),hidden:false,handlers:{},createElement:tag=>new Element(tag),addEventListener(e,cb){this.handlers[e]=cb;}};
const win={Telegram:{WebView:{receiveEvent:(t,d)=>events.push([t,d])}},chrome:{webview:{postMessage:v=>messages.push(v)}},addEventListener(){}};
win.top=win;
vm.runInNewContext(script,{window:win,document,innerHeight:600});
const send=(event,data)=>win.TelegramWebviewProxy.postEvent(event,JSON.stringify(data));
send('web_app_ready',{});
assert.ok(events.some(([t,d])=>t==='theme_changed'&&d.theme_params.button_color===theme.button_color));
assert.ok(events.some(([t,d])=>t==='viewport_changed'&&d.height===600));
send('web_app_setup_main_button',{text:'Send',is_visible:true,is_active:true});
send('web_app_setup_secondary_button',{text:'Cancel',is_visible:true,is_active:true,position:'top'});
const [bar,head]=document.body.children;
assert.equal(bar.children.length,2);assert.equal(bar.children[0].textContent,'Cancel');
bar.children[0].handlers.click();bar.children[1].handlers.click();
assert.ok(events.some(([t])=>t==='main_button_pressed'));assert.ok(events.some(([t])=>t==='secondary_button_pressed'));
assert.ok(events.some(([t,d])=>t==='content_safe_area_changed'&&d.bottom===102));
send('web_app_setup_back_button',{is_visible:true});assert.equal(head.children.length,1);head.children[0].handlers.click();assert.ok(events.some(([t])=>t==='back_button_pressed'));
send('web_app_setup_closing_behavior',{need_confirmation:true});assert.equal(messages.at(-1).type,'web_app_setup_closing_behavior');
send('web_app_open_popup',{message:'Test',buttons:[{type:'ok',id:'ok'}]});assert.equal(messages.at(-1).type,'web_app_open_popup');
send('web_app_data_send',{data:'fixture'});assert.equal(messages.at(-1).type,'web_app_data_send');
send('web_app_switch_inline_query',{query:'кот',chat_types:['users']});assert.equal(messages.at(-1).type,'web_app_switch_inline_query');
send('web_app_open_tg_link',{path_full:'/channel/42'});assert.equal(messages.at(-1).type,'web_app_open_tg_link');
// The bridge forwards requests for native decisions. It must not grant
// permissions or report a successful download from the page itself.
for (const [type, data] of [
  ['web_app_open_link', {url:'https://example.org/'}],
  ['web_app_request_phone', {}],
  ['web_app_request_write_access', {}],
  ['web_app_request_file_download', {url:'https://example.org/item',file_name:'item.txt'}],
  ['web_app_invoke_custom_method', {req_id:'r1',method:'test',params:{}}],
]) {
  const before = messages.length;
  const replies = events.length;
  send(type, data);
  assert.equal(messages.length, before + 1, type);
  assert.deepEqual(JSON.parse(JSON.stringify(messages.at(-1))), {type, data});
  assert.equal(events.length, replies, 'only a native decision may resolve ' + type);
}

// Unsupported or unavailable features never reach the native host.
const before = messages.length;
send('web_app_open_invoice', {slug:'test'});
send('web_app_request_location', {});
assert.equal(events.at(-1)[0], 'location_requested');
assert.equal(events.at(-1)[1].available, false);
send('web_app_read_text_from_clipboard', {req_id:'c1'});
assert.deepEqual(JSON.parse(JSON.stringify(events.at(-1))), ['clipboard_text_received', {req_id:'c1'}]);
send('web_app_biometry_request_access', {});
assert.equal(events.at(-1)[1].access_granted, false);
send('web_app_secure_storage_get_key', {req_id:'s1',key:'test'});
assert.deepEqual(JSON.parse(JSON.stringify(events.at(-1))), ['secure_storage_failed', {req_id:'s1',error:'UNSUPPORTED'}]);
send('web_app_unknown', {});
assert.equal(messages.length, before);

const child = {top:win};
vm.runInNewContext(script, {window:child,document,innerHeight:600});
assert.equal(child.TelegramWebviewProxy, undefined);
console.log('Mini App bridge passed theme, buttons, native consent requests, unsupported features and subframes.');
