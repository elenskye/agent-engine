//! 条码、二维码样本。图案是现成的编码结果，不用编码库：一维码写成黑白相间的宽窄，二维码一行一个数、高位在左。

use std::fmt::Write;

/// 一维码：码制、内容、从黑条起的各段宽。
pub const BARS: [(&str, &str, &str); 7] = [
    (
        "EAN-13",
        "5901234123457",
        "11131121123122221221411231111111222121221411113212311312111",
    ),
    (
        "EAN-8",
        "96385074",
        "1113112111414111213111111231321113121132111",
    ),
    (
        "Code 39",
        "ABC-39",
        "1311313111311113113111311311313131131111131111313131331111111133113111131131311",
    ),
    (
        "Codabar",
        "A40156B",
        "1133131111311311111113311111331131111311131111311313113",
    ),
    (
        "ITF",
        "12345670",
        "11113113111133313113111331133311111111133331311",
    ),
    (
        "Code 93",
        "TEST93",
        "1111412112212212112111222112211411111114111131211213111111411",
    ),
    (
        "Code 128",
        "CODE-128",
        "2112141313211331211123131321131221321232212232113112221331212331112",
    ),
];

pub(super) struct Matrix {
    width: u32,
    rows: &'static [u128],
}

/// `https://example.com/a?b=1`
pub(super) const QR_LINK: Matrix = Matrix {
    width: 25,
    rows: &[
        0x1fdd47f, 0x104cd41, 0x175a95d, 0x174dc5d, 0x174545d, 0x1058441, 0x1fd557f, 0x2700,
        0x1469525, 0x121baeb, 0x1d4a29d, 0xb0c528, 0x6c9361, 0xfa5363, 0x1f65fcd, 0x43b5b8,
        0x18495f2, 0x1cd11, 0x1fde151, 0x1044712, 0x174e3f2, 0x174e096, 0x17527bb, 0x10493f0,
        0x1fdc549,
    ],
};
/// `你好，世界`
pub(super) const QR_CHINESE: Matrix = Matrix {
    width: 25,
    rows: &[
        0x1fd237f, 0x1041d41, 0x175a75d, 0x174945d, 0x1745e5d, 0x1056241, 0x1fd557f, 0x1700,
        0x146ad25, 0x11b6c71, 0xf5f37e, 0x1293e, 0x114f9b8, 0x3b50db, 0x1fd9cb6, 0x9f534,
        0x1a6cff9, 0x14f19, 0x1fda354, 0x1044917, 0x17479f0, 0x174137c, 0x1759d67, 0x104b5bc,
        0x1fd8c89,
    ],
};
/// 十个不是文字的字节：00 01 02 ff fe 80 81 9f 00 c3
pub(super) const QR_BINARY: Matrix = Matrix {
    width: 21,
    rows: &[
        0x1fdb7f, 0x105641, 0x17425d, 0x17515d, 0x17445d, 0x104841, 0x1fd57f, 0x1800, 0x16e04b,
        0x18b1c4, 0x156d91, 0x1101b2, 0x65a24, 0x1049, 0x1fd886, 0x1057e9, 0x174244, 0x17549e,
        0x175ef8, 0x104f55, 0x1fdbac,
    ],
};
/// `AZTEC 42`
pub(super) const AZTEC: Matrix = Matrix {
    width: 15,
    rows: &[
        0x1d6c, 0xea9, 0x3836, 0x3ffd, 0x4809, 0x7bee, 0x5a2c, 0x4aac, 0x4a2f, 0x2bed, 0x5808,
        0xffe, 0x47b1, 0x66bd, 0x3136,
    ],
};
/// `123456`
pub(super) const DATA_MATRIX: Matrix = Matrix {
    width: 10,
    rows: &[
        0x2aa, 0x32d, 0x304, 0x31d, 0x308, 0x20f, 0x3b0, 0x3d9, 0x274, 0x3ff,
    ],
};
/// `PDF417 test`，每行画三格高
pub(super) const PDF417: Matrix = Matrix {
    width: 103,
    rows: &[
        0x7faa3eaf9a860eecc7abc3fa29,
        0x7faa3f51da1c4f4507a903fa29,
        0x7faa3abf166f0dfb2751fbfa29,
        0x7faa35e7d40a0c286579e3fa29,
        0x7faa3ae19393ee0997ae73fa29,
        0x7faa3d7a1ef5edd3875f43fa29,
        0x7faa3a77dae78e6b069de3fa29,
        0x7faa3e9616fccd0e257ee3fa29,
    ],
};

impl Matrix {
    /// 左上角在 (x, y)，每格宽 `size`、高 `size × tall`。
    pub(super) fn draw(&self, x: u32, y: u32, size: u32, tall: u32) -> String {
        let mut out = String::new();
        let mut top = y;
        for row in self.rows {
            for column in (0..self.width).filter(|c| row >> (self.width - 1 - c) & 1 == 1) {
                rect(&mut out, x + column * size, top, size, size * tall);
            }
            top += size * tall;
        }
        out
    }
}

pub(super) fn bars(runs: &str, x: u32, y: u32, size: u32, height: u32) -> String {
    let mut out = String::new();
    let mut left = x;
    for (index, run) in runs.bytes().enumerate() {
        let width = u32::from(run - b'0') * size;
        if index % 2 == 0 {
            rect(&mut out, left, y, width, height);
        }
        left += width;
    }
    out
}

fn rect(out: &mut String, x: u32, y: u32, w: u32, h: u32) {
    let _ = write!(
        out,
        r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" shape-rendering="crispEdges"/>"#
    );
}
