#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Matrix {
    fn weights(self) -> [f32; 2] {
        match self {
            Self::Bt601 => [0.299, 0.114],
            Self::Bt709 => [0.2126, 0.0722],
            Self::Bt2020 => [0.2627, 0.0593],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Coding {
    pub(crate) matrix: Matrix,
    pub(crate) full_range: bool,
}

impl Coding {
    pub(crate) fn assumed(height: u32) -> Self {
        Self {
            matrix: if height < SMALLEST_HD {
                Matrix::Bt601
            } else {
                Matrix::Bt709
            },
            full_range: false,
        }
    }
}

const SMALLEST_HD: u32 = 720;
const LIMITED_BLACK: f32 = 16.0 / 255.0;
const BESIDE: [f32; 2] = [0.0, 0.5];

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Video {
    pub(crate) coding: Coding,
    pub(crate) chroma_offset: [f32; 2],
}

impl Video {
    pub(crate) fn new(height: u32, coding: Option<Coding>, chroma: Option<[f32; 2]>) -> Self {
        Self {
            coding: coding.unwrap_or_else(|| Coding::assumed(height)),
            chroma_offset: chroma.unwrap_or(BESIDE),
        }
    }

    pub(crate) fn black(&self) -> f32 {
        if self.coding.full_range {
            0.0
        } else {
            LIMITED_BLACK
        }
    }

    pub(crate) fn sample(&self, size: (u32, u32)) -> [f32; 4] {
        let [red, blue] = self.coding.matrix.weights();
        let [x, y] = self.chroma_offset;
        [
            red,
            blue,
            (0.5 - x) / size.0 as f32,
            (0.5 - y) / size.1 as f32,
        ]
    }
}
