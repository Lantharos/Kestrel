const HEADER: usize = 128;
const TAG: usize = 12;
const VCGT: &[u8; 4] = b"vcgt";
const TABLE: u32 = 0;
const FORMULA: u32 = 1;
const SAMPLES: usize = 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct Calibration {
    curves: [Vec<f32>; 3],
}

impl Calibration {
    pub(crate) fn at(&self, channel: usize, x: f32) -> f32 {
        let curve = &self.curves[channel];
        let position = x.clamp(0.0, 1.0) * (curve.len() - 1) as f32;
        let below = position.floor() as usize;
        let above = (below + 1).min(curve.len() - 1);
        let share = position - below as f32;
        curve[below] + (curve[above] - curve[below]) * share
    }
}

pub(crate) fn calibration(profile: &[u8]) -> Option<Calibration> {
    let count = be32(profile, HEADER)? as usize;
    let tag = (0..count).find_map(|index| {
        let entry = HEADER + 4 + index * TAG;
        (profile.get(entry..entry + 4)? == VCGT).then_some(())?;
        let offset = be32(profile, entry + 4)? as usize;
        let size = be32(profile, entry + 8)? as usize;
        profile.get(offset..offset.checked_add(size)?)
    })?;
    if tag.get(..4)? != VCGT {
        return None;
    }
    let curves = match be32(tag, 8)? {
        TABLE => table(tag)?,
        FORMULA => formula(tag)?,
        _ => return None,
    };
    Some(Calibration { curves })
}

fn table(tag: &[u8]) -> Option<[Vec<f32>; 3]> {
    let channels = usize::from(be16(tag, 12)?);
    let entries = usize::from(be16(tag, 14)?);
    let width = usize::from(be16(tag, 16)?);
    if !matches!(channels, 1 | 3) || entries < 2 || !matches!(width, 1 | 2) {
        return None;
    }
    let most = if width == 1 { 255.0 } else { 65535.0 };
    let channel = |index: usize| -> Option<Vec<f32>> {
        (0..entries)
            .map(|entry| {
                let at = 18 + (index * entries + entry) * width;
                let value = if width == 1 {
                    f32::from(*tag.get(at)?)
                } else {
                    f32::from(be16(tag, at)?)
                };
                Some(value / most)
            })
            .collect()
    };
    let red = channel(0)?;
    if channels == 1 {
        return Some([red.clone(), red.clone(), red]);
    }
    Some([red, channel(1)?, channel(2)?])
}

fn formula(tag: &[u8]) -> Option<[Vec<f32>; 3]> {
    let fixed = |at: usize| Some(be32(tag, at)? as i32 as f32 / 65536.0);
    let channel = |index: usize| -> Option<Vec<f32>> {
        let at = 12 + index * 12;
        let (gamma, least, most) = (fixed(at)?, fixed(at + 4)?, fixed(at + 8)?);
        Some(
            (0..SAMPLES)
                .map(|sample| {
                    let x = sample as f32 / (SAMPLES - 1) as f32;
                    least + (most - least) * x.powf(gamma)
                })
                .collect(),
        )
    };
    Some([channel(0)?, channel(1)?, channel(2)?])
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::calibration;

    fn profile(vcgt: &[u8]) -> Vec<u8> {
        let offset = 128 + 4 + 12;
        let mut bytes = vec![0u8; 128];
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"vcgt");
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((vcgt.len() as u32).to_be_bytes());
        bytes.extend(vcgt);
        bytes
    }

    #[test]
    fn reads_a_table_per_channel() {
        let mut vcgt = b"vcgt\0\0\0\0".to_vec();
        vcgt.extend(0u32.to_be_bytes());
        vcgt.extend([0, 3, 0, 2, 0, 2]);
        for [low, high] in [[0u16, 65535], [0, 32768], [16384, 65535]] {
            vcgt.extend(low.to_be_bytes());
            vcgt.extend(high.to_be_bytes());
        }
        let found = calibration(&profile(&vcgt)).expect("the profile calibrates");
        assert_eq!(found.at(0, 0.5), 0.5);
        assert!((found.at(1, 1.0) - 0.5).abs() < 0.001);
        assert!((found.at(2, 0.0) - 0.25).abs() < 0.001);
    }

    #[test]
    fn evaluates_a_formula() {
        let mut vcgt = b"vcgt\0\0\0\0".to_vec();
        vcgt.extend(1u32.to_be_bytes());
        for _ in 0..3 {
            for value in [2 << 16, 0, 1 << 16] {
                vcgt.extend((value as u32).to_be_bytes());
            }
        }
        let found = calibration(&profile(&vcgt)).expect("the profile calibrates");
        assert!((found.at(0, 0.5) - 0.25).abs() < 0.001);
    }
}
