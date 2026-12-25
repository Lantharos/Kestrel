use drm::control::Mode;
use drm_ffi::drm_mode_modeinfo;

const DEFAULT_REFRESH_MILLIHERTZ: u32 = 60_000;
const BLANK_PIXELS: u32 = 160;
const SYNC_PIXELS: u32 = 32;
const FRONT_PORCH_PIXELS: u32 = 48;
const MIN_VBLANK_MICROSECONDS: f64 = 460.0;
const FRONT_PORCH_LINES: u32 = 3;
const MIN_BACK_PORCH_LINES: u32 = 6;
const CLOCK_STEP_KHZ: u32 = 250;
const POSITIVE_HSYNC: u32 = 1 << 0;
const NEGATIVE_VSYNC: u32 = 1 << 3;
const USER_DEFINED: u32 = 1 << 5;

pub(crate) fn reduced_blanking(width: u32, height: u32, refresh_millihertz: u32) -> Mode {
    let refresh = if refresh_millihertz == 0 {
        DEFAULT_REFRESH_MILLIHERTZ
    } else {
        refresh_millihertz
    };
    let hertz = f64::from(refresh) / 1000.0;
    let sync_lines = sync_lines(width, height);
    let line_period = (1_000_000.0 / hertz - MIN_VBLANK_MICROSECONDS) / f64::from(height);
    let blank_lines = ((MIN_VBLANK_MICROSECONDS / line_period) as u32 + 1)
        .max(FRONT_PORCH_LINES + sync_lines + MIN_BACK_PORCH_LINES);
    let total_lines = height + blank_lines;
    let total_pixels = width + BLANK_PIXELS;
    let clock = (hertz * f64::from(total_lines) * f64::from(total_pixels) / 1000.0) as u32
        / CLOCK_STEP_KHZ
        * CLOCK_STEP_KHZ;
    let mut name = [0; 32];
    for (slot, byte) in name.iter_mut().zip(format!("{width}x{height}").bytes()) {
        *slot = byte as core::ffi::c_char;
    }
    Mode::from(drm_mode_modeinfo {
        clock,
        hdisplay: width as u16,
        hsync_start: (width + FRONT_PORCH_PIXELS) as u16,
        hsync_end: (width + FRONT_PORCH_PIXELS + SYNC_PIXELS) as u16,
        htotal: total_pixels as u16,
        hskew: 0,
        vdisplay: height as u16,
        vsync_start: (height + FRONT_PORCH_LINES) as u16,
        vsync_end: (height + FRONT_PORCH_LINES + sync_lines) as u16,
        vtotal: total_lines as u16,
        vscan: 0,
        vrefresh: refresh.div_ceil(1000),
        flags: POSITIVE_HSYNC | NEGATIVE_VSYNC,
        type_: USER_DEFINED,
        name,
    })
}

fn sync_lines(width: u32, height: u32) -> u32 {
    let ratio = |w: u32, h: u32| width * h == height * w;
    if ratio(4, 3) {
        4
    } else if ratio(16, 9) {
        5
    } else if ratio(16, 10) {
        6
    } else if ratio(5, 4) || ratio(15, 9) {
        7
    } else {
        10
    }
}
