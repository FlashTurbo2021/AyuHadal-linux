//! Manual smoke test. Never sends a number, token, code or message.
#![allow(dead_code)]
#[path = "../account_data.rs"]
mod account_data;
#[path = "../config.rs"]
mod config;
#[path = "../credentials.rs"]
mod credentials;
#[path = "../td.rs"]
mod td;
use serde_json::json;
use std::time::{Duration, Instant};
fn run() -> Result<bool, String> {
    let path = std::env::current_exe()
        .unwrap()
        .with_file_name("tdjson.dll");
    let client = td::Client::open(&path)?;
    let dir = std::env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|_| "probe dir")?;
    let root = dir.to_string_lossy().to_string();
    let mut initialized = false;
    let mut waiting = false;
    let mut got_config = false;
    let start = Instant::now();
    client.send(&json!({"@type":"getAuthorizationState"}));
    while start.elapsed() < Duration::from_secs(22) {
        let Some(v) = client.receive(0.25) else {
            continue;
        };
        let ty = v["@type"].as_str().unwrap_or("");
        let state = if ty == "updateAuthorizationState" {
            v["authorization_state"]["@type"].as_str().unwrap_or("")
        } else {
            ty
        };
        if state == "authorizationStateWaitTdlibParameters" && !initialized {
            config::init(&client, (root.clone(), root.clone()), String::new(), false)?;
            initialized = true;
            println!("TDLib loaded. Credentials available. Parameters submitted.");
        }
        if state == "authorizationStateWaitPhoneNumber" && !waiting {
            waiting = true;
            println!("Authorization state: waiting for phone number or bot token.");
            client.send(&json!({"@type":"getApplicationConfig","@extra":"server"}));
        }
        if v["@extra"] == "server" && ty == "jsonValueObject" {
            println!("Telegram application configuration received.");
            got_config = true;
            break;
        }
        if ty == "error" && (v["@extra"] == "server" || v["@extra"] == "init") {
            println!("Request rejected: code {:?}", v["code"].as_i64());
            break;
        }
    }
    client.send(&json!({"@type":"close"}));
    let end = Instant::now();
    while end.elapsed() < Duration::from_secs(5) {
        if let Some(v) = client.receive(0.2) {
            if v["authorization_state"]["@type"] == "authorizationStateClosed" {
                println!("Closed normally.");
                break;
            }
        }
    }
    Ok(waiting && got_config)
}
fn main() {
    match run() {
        Ok(true) => {}
        Ok(false) => std::process::exit(2),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}
