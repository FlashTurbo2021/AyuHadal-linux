use crate::{credentials, td};
use serde_json::{json, Value};

#[path="sensitive.rs"]
mod sensitive;
pub use sensitive::{clear_value, wipe};
pub fn private_request(v:&Value)->bool{crate::account_data::is_private_request(v)}
pub fn send_private(client: &td::Client, mut query: Value) {
    client.send(&query);
    clear_value(&mut query);
}
pub fn init(
    client: &td::Client,
    dirs: (String, String),
    mut key: String,
    save: bool,
) -> Result<(), String> {
    let auth = credentials::read().map_err(|_| {
        wipe(&mut key);
        if credentials::BUNDLED {
            "Не удалось открыть встроенные параметры Hadal. Проверьте целостность установки."
        } else {
            "Нет параметров Telegram API в диспетчере учётных данных Windows."
        }
    })?;
    let mut parameters = json!({
        "@type":"setTdlibParameters","@extra":"init","use_test_dc":false,
        "database_directory":dirs.0,"files_directory":dirs.1,"use_file_database":save,
        "use_chat_info_database":save,"use_message_database":save,"use_secret_chats":save,
        "api_id":auth.api_id,"api_hash":auth.api_hash(),"system_language_code":"ru",
        "device_model":"Hadal Desktop","system_version":"Windows x64","application_version":env!("HADAL_BUILD")
    });
    parameters["database_encryption_key"] = Value::String(std::mem::take(&mut key));
    send_private(client, parameters);
    Ok(())
}
