//! Clearing owned strings in authentication requests and local previews.
use serde_json::Value;

pub fn wipe(s: &mut str) {
    unsafe {
        for byte in s.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
}
pub fn clear_value(v: &mut Value) {
    match v {
        Value::String(s) => wipe(s),
        Value::Object(m) => m.values_mut().for_each(clear_value),
        Value::Array(a) => a.iter_mut().for_each(clear_value),
        _ => {}
    }
}
