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
const n=messages.length;for(const event of ['web_app_open_link','web_app_open_invoice','web_app_request_phone','web_app_request_location','web_app_request_write_access'])send(event,{});assert.equal(messages.length,n,'unsupported privileged APIs must not reach host');
console.log('Mini App bridge: viewport/theme, buttons, popup, data, privileged-event exclusions OK');
