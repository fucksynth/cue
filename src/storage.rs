//! Portable settings. Never overwrite an unreadable or newer configuration.
use serde_json::Value;
use std::{fs, io, path::Path};

pub const SCHEMA: u64 = 1;
pub fn load(path: &Path, object: bool) -> io::Result<Value> {
    let source = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(if object {
                serde_json::json!({})
            } else {
                serde_json::json!([])
            })
        }
        Err(e) => return Err(e),
    };
    let data: Value = serde_json::from_str(source.trim_start_matches('\u{feff}'))
        .map_err(|_| io::ErrorKind::InvalidData)?;
    let valid = if object {
        data.is_object()
            && data
                .get("schema")
                .is_none_or(|x| x.as_u64().is_some_and(|v| v <= SCHEMA))
    } else {
        data.is_array()
            && data
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_object))
    };
    if !valid {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}
pub fn store(path: &Path, data: &Value) -> io::Result<()> {
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn report(err: &io::Error) {
    // SAFETY: the UTF-16 message lives through the call and contains no settings or file paths.
    let msg = super::wide(&format!("cue. settings: {:?}\n", err.kind()));
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(msg.as_ptr()) }
    super::toast_warn("не удалось сохранить настройки", "couldn't save settings");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_upgrade() {
        let path = std::env::temp_dir().join(format!("cue-config-{}.json", std::process::id()));
        assert!(load(&path, true).unwrap().is_object());
        fs::write(&path, "\u{feff}{\"en\":true}").unwrap();
        let mut v = load(&path, true).unwrap();
        v["schema"] = SCHEMA.into();
        store(&path, &v).unwrap();
        assert_eq!(load(&path, true).unwrap(), v);
        for bad in ["{", "[]", r#"{"schema":999}"#] {
            fs::write(&path, bad).unwrap();
            assert!(load(&path, true).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
        fs::remove_file(path).unwrap()
    }
}
