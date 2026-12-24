//! Local, conservative auth-secret detection for *derived previews only*.
//! No network, no credential extraction, no clipboard reads, no persistence,
//! no change to the original message, its entities, send or full copy path.
pub const HIDDEN:&str="Служебное сообщение · код скрыт";
const SERVICES:[i64;4]=[777000,489000,4244000,42777];
pub fn service(id:i64)->bool{SERVICES.contains(&id)}
/// Normalize only to identify the context of a code. Strip direction and
/// zero-width marks so common formatting can't accidentally defeat matching.
/// Keep a space for punctuation; CJK text is otherwise unchanged. This string
/// is local scratch, never sent or logged.
fn normalized(s:&str)->String{
    let mut out=String::new();let mut sep=false;
    for ch in s.chars(){
        let c=match ch{ '\u{ff01}'..='\u{ff5e}'=>char::from_u32(ch as u32-0xfee0).unwrap_or(ch),_=>ch};
        if matches!(c,'\u{00ad}'|'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{0300}'..='\u{036f}'){continue}
        if c.is_alphanumeric(){if sep&&!out.is_empty(){out.push(' ');}sep=false;for lower in c.to_lowercase(){out.push(lower);}}
        else{sep=true;}
    }
    out
}
/// Unicode decimal digit ranges covering scripts commonly seen in login SMS
/// (Rust's `char::is_numeric` also accepts non-decimal symbols; use only Nd).
fn digit(c:char)->bool{matches!(c,'0'..='9'|'\u{0660}'..='\u{0669}'|'\u{06f0}'..='\u{06f9}'|'\u{07c0}'..='\u{07c9}'|'\u{0966}'..='\u{096f}'|'\u{09e6}'..='\u{09ef}'|'\u{0a66}'..='\u{0a6f}'|'\u{0ae6}'..='\u{0aef}'|'\u{0b66}'..='\u{0b6f}'|'\u{0be6}'..='\u{0bef}'|'\u{0c66}'..='\u{0c6f}'|'\u{0ce6}'..='\u{0cef}'|'\u{0d66}'..='\u{0d6f}'|'\u{0de6}'..='\u{0def}'|'\u{0e50}'..='\u{0e59}'|'\u{0ed0}'..='\u{0ed9}'|'\u{1040}'..='\u{1049}'|'\u{17e0}'..='\u{17e9}'|'\u{1810}'..='\u{1819}'|'\u{ff10}'..='\u{ff19}'|'\u{1d7ce}'..='\u{1d7ff}')}
fn standalone_code(s:&str)->bool{
    let mut n=0;let mut other=false;
    for c in s.trim().chars(){if digit(c){n+=1;}else if !c.is_whitespace()&&!matches!(c,'-'|'–'|'—'|'‐'|'‑'|'\u{200b}'..='\u{200f}'|'\u{2060}'|'\u{feff}') {other=true;break;}}
    !other&&(4..=8).contains(&n)
}
fn has_number(s:&str)->bool{
    let mut n=0;
    for c in s.chars(){if digit(c){n+=1;if n>=4{return true}}else if !matches!(c,' '|'-'|'–'|'‐'|'‑'|'\u{200b}'..='\u{200f}'|'\u{2060}'|'\u{feff}') {n=0;}}
    false
}
fn token(hay:&str,needle:&str)->bool{
    // ASCII/slavic lexical markers must not match a fragment of e.g.
    // `NOTPOWER`; multiword and non-segmented CJK markers are searched in
    // normalized context. No regex or secret token extraction is performed.
    if needle.contains(' ')||needle.chars().any(|c|matches!(c,'\u{3040}'..='\u{30ff}'|'\u{3400}'..='\u{9fff}'|'\u{ac00}'..='\u{d7af}')) {hay.contains(needle)}
    else {hay.split_whitespace().any(|w|w==needle)}
}
pub fn sensitive(chat:i64,sender:i64,text:&str)->bool{
    if service(chat)||service(sender)||text==HIDDEN{return true}
    if standalone_code(text){return true}
    let n=normalized(text);
    // Strong phrases deliberately hide the entire preview, even for codes
    // represented by mixed letters/digits, line wraps, or later in the text.
    let strong=[
        "login code","log in code","sign in code","signing in code","verification code","confirmation code","authentication code","authorization code","security code","telegram code","one time password","one time code","two factor code","2fa code","your otp","otp","passcode","code to log in","code to sign in","do not share this code","never share this code","your pin code",
        "код входа","код для входа","код подтверждения","код для подтверждения","код верификации","проверочный код","код проверки","одноразовый код","одноразовый пароль","код авторизации","код аутентификации","код безопасности","код телеграм","код telegram","код доступа","не сообщайте код","не передавайте код","не делитесь кодом","не сообщайте этот код","не передавайте этот код","код из смс",
        "код входу","код підтвердження","код перевірки","код авторизації","одноразовий код","не повідомляйте код","не діліться кодом","код пацвярджэння","код уваходу",
        "anmeldecode","bestätigungscode","bestatigungscode","sicherheitscode","verifizierungscode","einmalpasswort","einmalcode","code de verification","code de vérification","code de connexion","code de sécurité","code de securite","code de confirmation","mot de passe unique","code à usage unique","code a usage unique","código de verificación","codigo de verificacion","código de confirmación","codigo de confirmacion","código de seguridad","codigo de seguridad","código de acceso","codigo de acceso","código de início de sesión","código de login","codigo de login","código de verificação","codigo de verificacao","código de confirmação","codigo de confirmacao","senha de uso único","codice di verifica","codice di accesso","codice di sicurezza","codice monouso","kod weryfikacyjny","kod potwierdzający","kod potwierdzajacy","kod logowania","kod jednorazowy","verificatiecode","inlogcode","bevestigingscode","doğrulama kodu","dogrulama kodu","giriş kodu","giris kodu","tek kullanımlık kod","kode verifikasi","kode masuk","kode konfirmasi","mã xác minh","mã đăng nhập","mã xác thực","รหัสยืนยัน","รหัสเข้าสู่ระบบ",
        "رمز التحقق","رمز تسجيل الدخول","رمز التأكيد","رمز الأمان","كود التحقق","رمز الدخول","كلمة مرور لمرة واحدة","کد تأیید","کد ورود","קוד אימות","קוד התחברות","קוד חד פעמי","सत्यापन कोड","लॉगिन कोड","ओटीपी","验证码","驗證碼","验证代码","驗證代碼","登录码","登入碼","登录验证码","登陆验证码","一次性密码","一次性密碼","認証コード","確認コード","ログインコード","ワンタイムパスワード","인증번호","인증 코드","인증코드","로그인 코드","일회용 비밀번호",
    ];
    static STRONG:std::sync::OnceLock<Vec<String>>=std::sync::OnceLock::new();let tagged=STRONG.get_or_init(||strong.iter().map(|word|normalized(word)).collect()).iter().any(|word|token(&n,word));
    // Lower-confidence phrases need an actual numeric run (avoids hiding
    // ordinary discussions of source code and order/track numbers).
    let weak=["your code","sms code","temporary code","your password","do not share","never share","to sign in","to log in","для входа","для підтвердження","для подтверждения","код действует","ваш код","твой код","ваш пароль","не сообщайте никому","не передавайте никому","su código","tu código","seu código","votre code","dein code","ihr code","il tuo codice","twój kod","رمزك","کد شما","你的代码","您的代碼","あなたのコード"];
    static WEAK:std::sync::OnceLock<Vec<String>>=std::sync::OnceLock::new();let result=tagged||has_number(text)&&WEAK.get_or_init(||weak.iter().map(|word|normalized(word)).collect()).iter().any(|word|token(&n,word));
    // A code-bearing preview buffer should not unnecessarily survive in a
    // second allocated normalized string.
    let mut n=n;unsafe{for b in n.as_bytes_mut(){std::ptr::write_volatile(b,0);}}
    result
}
/// Assess original source and sender before truncation or spoiler masking.
/// `display` is already spoiler-masked by the caller. Prevent a short quote
/// or first-line preview from losing the context that identified its OTP.
pub fn redact(chat:i64,sender:i64,source:&str,display:&str)->String{
    if sensitive(chat,sender,source)||(display!=source&&sensitive(chat,sender,display)){HIDDEN.into()}else{display.into()}
}
/// Legacy archived quotes may lack their original message. In that preview
/// only, a short mixed token carrying digits is also treated cautiously.
pub fn orphan_quote(chat:i64,sender:i64,quote:&str,label:&str)->String{
    let text=if quote.is_empty(){label}else{quote};let compact=text.trim();let length=compact.chars().count();let code_like=(4..=10).contains(&length)&&compact.chars().all(|c|c.is_alphanumeric())&&compact.chars().any(digit)&&compact.chars().any(|c|c.is_alphabetic());
    if code_like||sensitive(chat,sender,label)||sensitive(chat,sender,text){HIDDEN.into()}else{text.into()}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn fake_codes_multilingual_and_formats(){for text in ["Your verification code is 123456","Use 123456 to sign in","Код 123456 для входа","Код для входа:\n 000 777","КОД\u{200b} ПОДТВЕРЖДЕНИЯ: A1B2C3","Ваш код: 123-456","OTP: ZXQA77","Код підтвердження: ٠١٢٣٤٥","Bestätigungscode: 000000","Código de verificación: १२३४५६","Votre code de connexion: X-TEST","验证码：１２３４５６","認証コード 123456","인증번호: 123456","رمز التحقق ١٢٣٤٥٦","कृपया सत्यापन कोड १२३४५६","123-456","１２３４５６","12345"]{assert!(sensitive(50,0,text),"not detected: {text}");assert_eq!(redact(50,0,text,"only first line"),HIDDEN);}}
    #[test]fn ordinary_and_non_extracting(){for text in ["заказ 123456", "Обсуждаю исходный код программы", "Order number 123456", "shipment 20261224", "Git commit 123456", "встреча 15:30", "ваш заказ готов", "ordinary message", "OTPioneer project"]{assert_eq!(redact(12,1,text,text),text);}}
    #[test]fn service_and_source_context_before_excerpt(){assert_eq!(redact(777000,0,"unlabelled", "123"),HIDDEN);assert_eq!(redact(42,489000,"no code present","normal"),HIDDEN);assert_eq!(redact(42,0,"Your verification code follows after\na long header\nA9XQ","A9XQ"),HIDDEN);assert_eq!(redact(42,0,"Your code is 000123", "Your code is 000123"),HIDDEN);assert_eq!(redact(42,0,HIDDEN,HIDDEN),HIDDEN);assert_eq!(orphan_quote(42,0,"A9XQ",""),HIDDEN);assert_eq!(orphan_quote(42,0,"обычная цитата",""),"обычная цитата");}
    #[test]fn do_not_mutate_original_or_normal_copy(){let original="Login code: 123456".to_string();let preview=redact(1,0,&original,&original);assert_eq!(preview,HIDDEN);assert_eq!(original,"Login code: 123456");}
}
