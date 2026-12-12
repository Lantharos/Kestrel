const TARGET_DPI: f64 = 110.0;
const STEPS_PER_INTEGER: u32 = 12;
const QUARTER: u32 = 3;
const STEP_TOLERANCE: f64 = 0.1;
const MAX_SCALE: u32 = 4;
const ASPECT_SIZES_CM: [(i32, i32); 2] = [(16, 9), (16, 10)];

pub(crate) fn default_scale(mode: (u32, u32), physical_mm: (i32, i32)) -> u32 {
    let (width_mm, height_mm) = physical_mm;
    let aspect_ratio_instead_of_size = width_mm % 10 == 0
        && height_mm % 10 == 0
        && ASPECT_SIZES_CM.contains(&(width_mm / 10, height_mm / 10));
    if width_mm <= 0 || height_mm <= 0 || aspect_ratio_instead_of_size {
        return 120;
    }
    let diagonal_inches = f64::from(width_mm).hypot(f64::from(height_mm)) / 25.4;
    let diagonal_pixels = f64::from(mode.0).hypot(f64::from(mode.1));
    let perfect = diagonal_pixels / diagonal_inches / TARGET_DPI;
    let steps = STEPS_PER_INTEGER..=MAX_SCALE * STEPS_PER_INTEGER;
    let error = |step: u32| (f64::from(step) / f64::from(STEPS_PER_INTEGER) - perfect).abs();
    let closest = |steps: &mut dyn Iterator<Item = u32>| {
        steps
            .min_by(|&a, &b| error(a).total_cmp(&error(b)))
            .expect("there are steps")
    };
    let best = closest(&mut steps.clone());
    let quarter = closest(&mut steps.filter(|step| step % QUARTER == 0));
    let chosen = if error(quarter) <= error(best) + STEP_TOLERANCE {
        quarter
    } else {
        best
    };
    chosen * 120 / STEPS_PER_INTEGER
}

#[cfg(test)]
mod tests {
    use super::default_scale;

    #[test]
    fn laptop_panels_and_monitors_get_their_usual_scales() {
        assert_eq!(default_scale((1920, 1080), (309, 174)), 180);
        assert_eq!(default_scale((1920, 1200), (302, 189)), 180);
        assert_eq!(default_scale((1920, 1080), (344, 194)), 150);
        assert_eq!(default_scale((2560, 1440), (597, 336)), 120);
        assert_eq!(default_scale((2880, 1800), (302, 189)), 270);
        assert_eq!(default_scale((1920, 1080), (160, 90)), 120);
    }
}
