//! The preview has its own OBS connection and one replaceable frame. A slow
//! JPEG response never blocks a volume change or a transport command.
use super::*;
use std::sync::Arc;
struct Picture {
    scene: String,
    pixels: Arc<[u8]>,
    at: Instant,
}
static LATEST: Mutex<Option<Picture>> = Mutex::new(None);
fn active() -> bool {
    layout::menu_active()
        && PREVIEW_FPS_SHARED.load(Relaxed) > 0
        && snapshot().is_some_and(|s| !s.cur.is_empty())
}
pub fn latest(scene: &str) -> Option<Arc<[u8]>> {
    let guard = LATEST.lock().ok()?;
    let pic = guard.as_ref()?;
    (pic.scene == scene && pic.at.elapsed() < Duration::from_secs(2)).then(|| pic.pixels.clone())
}
fn pixels(data: &str) -> Option<Arc<[u8]>> {
    let encoded = data.split_once(',')?.1;
    if encoded.len() > 4_000_000 {
        return None;
    }
    let jpeg = B.decode(encoded).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(jpeg))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let img = reader
        .decode()
        .ok()?
        .resize(336, 189, image::imageops::FilterType::Triangle);
    let mut bgra = vec![0; 336 * 189 * 4];
    let dx = (336 - img.width()) as usize / 2;
    let dy = (189 - img.height()) as usize / 2;
    for (x, y, p) in img.to_rgb8().enumerate_pixels() {
        let i = ((dy + y as usize) * 336 + dx + x as usize) * 4;
        bgra[i..i + 4].copy_from_slice(&[p[2], p[1], p[0], 255]);
    }
    Some(bgra.into())
}
pub fn worker() {
    loop {
        wait_until(active);
        let Ok(mut ws) = obs::connect(0) else {
            sleep_wake(1000);
            continue;
        };
        let mut id = 0;
        while active() {
            let Some(f) = snapshot() else { break };
            let rate = PREVIEW_FPS_SHARED.load(Relaxed).max(1);
            let start = Instant::now();
            let data = obs::call(
                &mut ws,
                &mut id,
                "GetSourceScreenshot",
                json!({
                  "sourceName": f.cur,"imageFormat":"jpg","imageWidth":336,"imageCompressionQuality":82
                }),
            );
            let picture = match data {
                Ok(reply) => reply["imageData"].as_str().and_then(pixels),
                Err(obs::CallErr::Rejected) => None,
                Err(obs::CallErr::Closed) => break,
            };
            if !active() {
                break;
            }
            if snapshot().is_some_and(|now| now.cur == f.cur) {
                *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = picture.map(|pixels| Picture {
                    scene: f.cur.clone(),
                    pixels,
                    at: Instant::now(),
                });
            }
            let panel = NOTIFY_WINDOW.load(Relaxed);
            if !panel.is_null() {
                // SAFETY: post a value-only notification, no borrowed image data.
                unsafe {
                    PostMessageW(panel, WM_PREVIEW, 0, 0);
                }
            }
            let delay = (1000 / rate as u64).saturating_sub(start.elapsed().as_millis() as u64);
            thread::sleep(Duration::from_millis(delay.max(5)));
        }
        *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if active() {
            sleep_wake(700)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portrait_keeps_aspect_ratio() {
        let img = image::RgbImage::from_pixel(32, 64, image::Rgb([253, 2, 6]));
        let mut jpeg = std::io::Cursor::new(Vec::new());
        img.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let result = pixels(&format!(
            "data:image/jpeg;base64,{}",
            B.encode(jpeg.into_inner())
        ))
        .unwrap();
        assert_eq!(result.len(), 336 * 189 * 4);
        assert_eq!(&result[..4], &[0; 4]);
        assert!(result[168 * 4 + 2] > 240);
        assert!(pixels("data:,bad jpeg").is_none());
    }
}
