use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const TRUSTED: &[&str] = &["/usr/libexec/kestrel-screencast"];
const EXTRA: &str = "KESTREL_CAPTURE_PROGRAMS";

pub(crate) fn allowed(stream: impl AsFd) -> bool {
    let Ok(credentials) = rustix::net::sockopt::socket_peercred(stream) else {
        return false;
    };
    let Ok(program) = std::fs::read_link(format!("/proc/{}/exe", credentials.pid.as_raw_nonzero()))
    else {
        return false;
    };
    trusted().contains(&program)
}

fn trusted() -> &'static [PathBuf] {
    static TRUSTED_PROGRAMS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    TRUSTED_PROGRAMS.get_or_init(|| {
        let extra = std::env::var(EXTRA).unwrap_or_default();
        TRUSTED
            .iter()
            .map(Path::new)
            .chain(
                extra
                    .split(':')
                    .filter(|path| !path.is_empty())
                    .map(Path::new),
            )
            .map(Path::to_path_buf)
            .collect()
    })
}
