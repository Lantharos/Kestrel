const LONGEST_EVENT: usize = 4096;
const HEADROOM: usize = 32;
const CUT: char = '…';

pub(crate) const MOST_MIME_TYPES: usize = 128;
pub(crate) const LONGEST_NAME: usize = 512;
pub(crate) const LONGEST_TEXT: usize = LONGEST_EVENT - LONGEST_NAME - HEADROOM;

pub(crate) fn shortened(mut text: String, most: usize) -> String {
    if text.len() > most {
        text.truncate(text.floor_char_boundary(most - CUT.len_utf8()));
        text.push(CUT);
    }
    text
}

pub(crate) fn add_mime_type(mime_types: &mut Vec<String>, mime_type: String) {
    if mime_types.len() < MOST_MIME_TYPES && mime_type.len() <= LONGEST_NAME {
        mime_types.push(mime_type);
    }
}
