//! App volume belongs to a single COM apartment. The UI only posts the latest value.
use super::*;
use std::sync::OnceLock;
#[derive(Default)]
struct Target {
    pid: u32,
    gain: Option<f32>,
    desired: Option<f32>,
}
static TARGET: Mutex<Target> = Mutex::new(Target {
    pid: 0,
    gain: None,
    desired: None,
});
static SIGNAL: OnceLock<SyncSender<()>> = OnceLock::new();
fn wake() {
    if let Some(tx) = SIGNAL.get() {
        let _ = tx.try_send(());
    }
}
pub fn start() {
    let (tx, rx) = sync_channel(1);
    if SIGNAL.set(tx).is_ok() {
        thread::spawn(move || worker(rx));
    }
}
pub fn follow() {
    let mut pid = 0;
    // SAFETY: the OS writes a single process id into a valid stack slot.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        if pid == GetCurrentProcessId() {
            return;
        }
    }
    let mut t = TARGET.lock().unwrap_or_else(|e| e.into_inner());
    if t.pid != pid {
        *t = Target {
            pid,
            ..Default::default()
        };
    }
    drop(t);
    wake();
}
pub fn value() -> Option<f32> {
    TARGET.lock().ok()?.gain
}
pub fn set(v: f32) {
    let mut t = TARGET.lock().unwrap_or_else(|e| e.into_inner());
    if t.gain.is_none() {
        return;
    }
    t.desired = Some(v.clamp(0., 1.));
    t.gain = t.desired;
    drop(t);
    wake()
}
fn worker(rx: Receiver<()>) {
    // SAFETY: all audio interfaces are created and released inside this worker's apartment.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let mut sessions = Vec::new();
    let mut current = 0;
    let mut refreshed = Instant::now();
    loop {
        let active = OPEN.load(Relaxed) || layout::menu_active();
        if active {
            if let Err(RecvTimeoutError::Disconnected) = rx.recv_timeout(Duration::from_secs(2)) {
                break;
            }
        } else {
            sessions.clear();
            current = 0;
            if rx.recv().is_err() {
                break;
            }
        }
        let (pid, gain) = {
            let mut t = TARGET.lock().unwrap_or_else(|e| e.into_inner());
            (t.pid, t.desired.take())
        };
        if pid == 0 {
            continue;
        }
        if current != pid || refreshed.elapsed() >= Duration::from_secs(2) {
            current = pid;
            refreshed = Instant::now();
            sessions = enumerate(pid).unwrap_or_default();
        }
        // SAFETY: references are local to this apartment, no cross-thread COM calls.
        let value = unsafe {
            if let Some(v) = gain {
                for s in &sessions {
                    let _ = s.SetMasterVolume(v, null());
                }
            }
            sessions.first().and_then(|s| s.GetMasterVolume().ok())
        };
        let mut t = TARGET.lock().unwrap_or_else(|e| e.into_inner());
        if t.pid == pid && t.desired.is_none() {
            t.gain = value
        }
    }
    drop(sessions);
    unsafe { CoUninitialize() }
}
fn enumerate(pid: u32) -> windows::core::Result<Vec<ISimpleAudioVolume>> {
    // SAFETY: called after CoInitializeEx on the dedicated audio thread.
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
        let list = mgr.GetSessionEnumerator()?;
        let mut found = Vec::new();
        for i in 0..list.GetCount()? {
            let Ok(s) = list.GetSession(i) else { continue };
            if s.cast::<IAudioSessionControl2>()
                .and_then(|s| s.GetProcessId())
                .ok()
                == Some(pid)
            {
                if let Ok(v) = s.cast() {
                    found.push(v)
                }
            }
        }
        Ok(found)
    }
}
