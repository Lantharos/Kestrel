use drm::control::Device as _;

use crate::backend::native::drm::device::{Card, Props};

const HEADER_BYTES: usize = 24;
const MODIFIER_BYTES: usize = 24;

pub(crate) fn plane_formats(card: &Card, props: &Props, fourcc: u32) -> Vec<(u32, u64)> {
    let Some(blob) = props
        .value("IN_FORMATS")
        .filter(|&blob| blob != 0 && card.modifiers)
    else {
        return vec![(fourcc, LINEAR)];
    };
    let Ok(bytes) = card.get_property_blob(blob) else {
        return vec![(fourcc, LINEAR)];
    };
    parse(&bytes, fourcc)
}

const LINEAR: u64 = 0;

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn parse(bytes: &[u8], fourcc: u32) -> Vec<(u32, u64)> {
    if bytes.len() < HEADER_BYTES {
        return Vec::new();
    }
    let count_formats = word(bytes, 8) as usize;
    let formats_offset = word(bytes, 12) as usize;
    let count_modifiers = word(bytes, 16) as usize;
    let modifiers_offset = word(bytes, 20) as usize;
    let Some(index) =
        (0..count_formats).find(|&index| word(bytes, formats_offset + index * 4) == fourcc)
    else {
        return Vec::new();
    };
    (0..count_modifiers)
        .filter_map(|entry| {
            let at = modifiers_offset + entry * MODIFIER_BYTES;
            let mask = u64::from_ne_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
            let offset = word(bytes, at + 8) as usize;
            let modifier =
                u64::from_ne_bytes(bytes[at + 16..at + 24].try_into().expect("eight bytes"));
            let bit = index.checked_sub(offset).filter(|&bit| bit < 64)?;
            (mask & (1 << bit) != 0).then_some((fourcc, modifier))
        })
        .collect()
}
