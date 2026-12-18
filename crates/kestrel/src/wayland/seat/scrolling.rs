use std::fs;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

const UNITS_PER_PIXEL: f64 = 12.;
const FEATURE: &str = "WaylandUnscaledTouchpadScrolling";

pub(super) fn factor(pid: i32) -> f64 {
    let process = std::path::PathBuf::from(format!("/proc/{pid}"));
    let Ok(exe) = fs::read_link(process.join("exe")) else {
        return 1.;
    };
    let Some(path) = exe.parent().and_then(|dir| dir.strip_prefix("/").ok()) else {
        return 1.;
    };
    let folder = process.join("root").join(path);
    if !folder.join("chrome_100_percent.pak").is_file() {
        return 1.;
    }
    let release = ["v8_context_snapshot.bin", "snapshot_blob.bin"]
        .iter()
        .find_map(|name| release(&folder.join(name)));
    match release {
        None | Some(0 | 143) => 1.,
        Some(..154) => 1. / UNITS_PER_PIXEL,
        Some(_) => {
            let electron = [
                "resources/app.asar",
                "resources/app",
                "resources/default_app.asar",
            ]
            .iter()
            .any(|app| folder.join(app).exists());
            if electron && !opted_in(&process) {
                1. / UNITS_PER_PIXEL
            } else {
                1.
            }
        }
    }
}

fn release(snapshot: &Path) -> Option<u32> {
    use rustix::fs::OFlags;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NONBLOCK | OFlags::NOFOLLOW).bits() as i32)
        .open(snapshot)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut header = [0; 64];
    let length = file.read_at(&mut header, 16).ok()?;
    let mut parts = header[..length].split(|c| *c == b'.');
    let mut next = || std::str::from_utf8(parts.next()?).ok()?.parse::<u32>().ok();
    next()?.checked_mul(10)?.checked_add(next()?)
}

fn opted_in(process: &Path) -> bool {
    let Ok(bytes) = fs::read(process.join("cmdline")) else {
        return false;
    };
    String::from_utf8_lossy(&bytes)
        .rsplit(['\0', ' '])
        .find_map(|arg| arg.strip_prefix("--enable-features="))
        .is_some_and(|features| {
            features
                .split(',')
                .any(|feature| feature.split([':', '<']).next() == Some(FEATURE))
        })
}
