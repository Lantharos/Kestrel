use crate::rect::Rect;
use crate::render::texture::DmabufParams;

pub(crate) struct Placement<'a> {
    pub(crate) key: u64,
    pub(crate) params: &'a DmabufParams,
    pub(crate) source: [f64; 4],
    pub(crate) destination: Rect,
}

pub(crate) struct Placed {
    pub(crate) accepted: Vec<bool>,
    pub(crate) dropped: Vec<u64>,
}

impl Placed {
    pub(crate) fn none(count: usize) -> Self {
        Self {
            accepted: vec![false; count],
            dropped: Vec::new(),
        }
    }
}
