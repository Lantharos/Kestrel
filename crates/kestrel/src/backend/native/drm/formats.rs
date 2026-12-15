use drm::control::{Device as _, plane};

use crate::backend::native::drm::device::{Card, Props};

const HEADER_BYTES: usize = 24;
const MODIFIER_BYTES: usize = 24;
const LINEAR: u64 = 0;

pub(crate) fn plane_formats(card: &Card, props: &Props, info: &plane::Info) -> Vec<(u32, u64)> {
    let blob = props
        .value("IN_FORMATS")
        .filter(|&blob| blob != 0 && card.modifiers)
        .and_then(|blob| card.get_property_blob(blob).ok());
    match blob {
        Some(bytes) => parse(&bytes),
        None => info
            .formats()
            .iter()
            .map(|&fourcc| (fourcc, LINEAR))
            .collect(),
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn parse(bytes: &[u8]) -> Vec<(u32, u64)> {
    if bytes.len() < HEADER_BYTES {
        return Vec::new();
    }
    let count_formats = word(bytes, 8) as usize;
    let formats_offset = word(bytes, 12) as usize;
    let count_modifiers = word(bytes, 16) as usize;
    let modifiers_offset = word(bytes, 20) as usize;
    let mut pairs = Vec::new();
    for entry in 0..count_modifiers {
        let at = modifiers_offset + entry * MODIFIER_BYTES;
        let mask = u64::from_ne_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
        let offset = word(bytes, at + 8) as usize;
        let modifier = u64::from_ne_bytes(bytes[at + 16..at + 24].try_into().expect("eight bytes"));
        for bit in (0..64).filter(|&bit| mask & (1 << bit) != 0) {
            let index = offset + bit;
            if index < count_formats {
                pairs.push((word(bytes, formats_offset + index * 4), modifier));
            }
        }
    }
    pairs
}
