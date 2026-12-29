//! Native Linux probe for Hadal's shared TDLib transport.
#[cfg(target_os = "linux")]
#[path = "../td.rs"]
mod td;

#[cfg(target_os = "linux")]
fn run() -> Result<(), String> {
    use serde_json::json;
    use std::{path::PathBuf, time::{Duration, Instant}};

    let mut args = std::env::args_os().skip(1);
    let path = args.next().map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/lib/libtdjson.so"));
    if args.next().is_some() {
        return Err("Использование: ayuhadal-linux-check [/путь/к/libtdjson.so]".into());
    }

    let client = td::Client::open(&path)?;
    client.send(&json!({"@type": "getOption", "name": "version", "@extra": "version"}));
    client.send(&json!({"@type": "close"}));

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut version = None;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let Some(event) = client.receive(remaining.as_secs_f64().min(0.25)) else {
            continue;
        };
        if event["@extra"] == "version" {
            version = event["value"].as_str().map(str::to_owned);
        }
        if event["authorization_state"]["@type"] == "authorizationStateClosed" {
            let version = version.ok_or("TDLib не вернула номер версии.")?;
            println!("TDLib {version}. Нативный клиент открыт и закрыт.");
            return Ok(());
        }
    }
    Err("TDLib не завершила работу за отведённое время.".into())
}

#[cfg(not(target_os = "linux"))]
fn run() -> Result<(), String> {
    Err("Эта проверка предназначена для Linux.".into())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
