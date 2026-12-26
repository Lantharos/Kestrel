use serde::{Deserialize, Deserializer};

const LONGEST_KEY: usize = 64;

pub(super) const LONGEST_ENTRY: usize = LONGEST_KEY + 1;

pub(crate) fn window_key(tag: String) -> Option<String> {
    let kept = !tag.is_empty()
        && tag.len() <= LONGEST_KEY
        && tag.bytes().all(|byte| byte.is_ascii_graphic());
    kept.then_some(tag)
}

pub(super) fn read_key<'de, D: Deserializer<'de>>(noted: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(noted)?.and_then(window_key))
}
