//! Signed portable updates. No installer, elevation or forced restart.
use super::{http_bytes, toast, UPDATES};
use ring::{digest, signature};
use semver::Version;
use std::{fs, io::Write, path::Path, sync::atomic::Ordering::Relaxed, thread, time::Duration};
const URL: &str = "https://github.com/fucksynth/cue/releases";
const KEY: &[u8] = include_bytes!("release.pub");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX: usize = 32 * 1024 * 1024;

fn newer(tag: &str, current: &str) -> bool {
    match (Version::parse(tag), Version::parse(current)) {
        (Ok(a), Ok(b)) => a.pre.is_empty() && a.build.is_empty() && a > b,
        _ => false,
    }
}
fn verified(data: &[u8], sig: &[u8], version: &str) -> bool {
    if !data.starts_with(b"MZ") || data.len() > MAX {
        return false;
    }
    let hash = digest::digest(&digest::SHA256, data);
    let mut msg = format!("cue/windows-x64/v{version}\n").into_bytes();
    msg.extend_from_slice(hash.as_ref());
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, KEY)
        .verify(&msg, sig)
        .is_ok()
}
fn install(exe: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let stage = exe.with_extension(format!("{}.part", std::process::id()));
    let old = exe.with_extension(format!("{CURRENT}.previous"));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage)?;
    let write = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let result = (|| {
        write?;
        if old.exists() {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(exe, &old)?;
        if let Err(e) = fs::rename(&stage, exe) {
            fs::rename(&old, exe)?;
            return Err(e);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}
fn check() -> Option<()> {
    let exe = std::env::current_exe().ok()?;
    if exe.file_name()?.to_str()? != "cue.exe" {
        return None;
    }
    let release: serde_json::Value = serde_json::from_slice(&unsafe {
        http_bytes(
            "https://api.github.com/repos/fucksynth/cue/releases/latest",
            256 * 1024,
        )?
    })
    .ok()?;
    let version = release.get("tag_name")?.as_str()?.strip_prefix('v')?;
    if !newer(version, CURRENT) {
        return None;
    }
    let url = format!("{URL}/download/v{version}/cue.exe");
    let sig = unsafe { http_bytes(&format!("{url}.sig"), 64)? };
    if sig.len() != 64 || !UPDATES.load(Relaxed) {
        return None;
    }
    let data = unsafe { http_bytes(&url, MAX)? };
    if !verified(&data, &sig, version) || !UPDATES.load(Relaxed) {
        return None;
    }
    install(&exe, &data).ok()?;
    toast(
        "обновление готово · перезапусти cue.",
        "update ready · restart cue.",
    );
    Some(())
}
pub fn worker() {
    thread::sleep(Duration::from_secs(15));
    loop {
        if UPDATES.load(Relaxed) && check().is_some() {
            return;
        }
        thread::sleep(Duration::from_secs(6 * 3600));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_only() {
        assert!(newer("0.10.0", "0.9.1"));
        for v in ["0.2.0", "0.1.9", "2.0.0-rc.1", "../bad", "1.2.3+meta"] {
            assert!(!newer(v, "0.2.0"))
        }
    }
    #[test]
    fn bad_signature() {
        assert!(!verified(b"MZfake", &[0; 64], "0.3.0"));
    }
    #[test]
    fn replacement() {
        let dir = std::env::temp_dir().join(format!("cue-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let exe = dir.join("cue.exe");
        fs::write(&exe, b"old").unwrap();
        install(&exe, b"new").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        let old = exe.with_extension(format!("{CURRENT}.previous"));
        assert_eq!(fs::read(&old).unwrap(), b"old");
        fs::remove_file(old).unwrap();
        fs::remove_file(exe).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a signed release pair"]
fn signed_release() {
    let data = fs::read(std::env::var_os("CUE_ARTIFACT").unwrap()).unwrap();
    let sig = fs::read(std::env::var_os("CUE_SIGNATURE").unwrap()).unwrap();
    assert!(verified(&data, &sig, CURRENT));
    assert!(!verified(&data, &sig, "0.0.0"));
    assert!(!verified(&data[..data.len() - 1], &sig, CURRENT));
}
