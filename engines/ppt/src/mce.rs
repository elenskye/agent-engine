//! `mc:AlternateContent`：PowerPoint 认得哪些扩展。读取和独立核对各有各的遍历，共用这一份实测过的清单。

/// `Requires` 里的前缀指到这些命名空间，PowerPoint 就走那一支 `mc:Choice`。
const UNDERSTOOD: &[&str] = &[
    "http://schemas.microsoft.com/office/powerpoint/2010/main", // p14
    "http://schemas.microsoft.com/office/powerpoint/2012/main", // p15
    "http://schemas.microsoft.com/office/powerpoint/2015/main", // p16
    "http://schemas.microsoft.com/office/powerpoint/2015/12/main", // p16r2
    "http://schemas.microsoft.com/office/powerpoint/2016/4/main", // p16r3
    "http://schemas.microsoft.com/office/powerpoint/2016/8/main", // p16r4
    "http://schemas.microsoft.com/office/powerpoint/2017/3/main", // p16r5
    "http://schemas.microsoft.com/office/powerpoint/2017/9/main", // p16r6
    "http://schemas.microsoft.com/office/powerpoint/2017/12/main", // p16r7
    "http://schemas.microsoft.com/office/powerpoint/2015/09/main", // p159
    "http://schemas.microsoft.com/office/drawing/2016/ink",     // aink
    "http://schemas.microsoft.com/office/drawing/2016/compatibility", // a16c
    "http://schemas.microsoft.com/office/drawing/2016/3/main",  // a16r3
    "http://schemas.microsoft.com/office/drawing/2016/4/main",  // a16r4
    "http://schemas.microsoft.com/office/drawing/2016/5/main",  // a16r5
    "http://schemas.microsoft.com/office/powerpoint/2018/8/main", // p188
    "http://schemas.microsoft.com/office/drawing/2010/main",    // a14
    "http://schemas.microsoft.com/office/drawing/2014/main",    // a16
    "http://schemas.microsoft.com/office/drawing/2015/06/main", // a16r2
    "http://schemas.microsoft.com/office/drawing/2016/SVG/main", // asvg
    "http://schemas.microsoft.com/office/drawing/2017/model3d", // am3d
    "http://schemas.microsoft.com/office/drawing/2014/chartex", // cx
    "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex", // cx1
    "http://schemas.microsoft.com/office/drawing/2015/10/21/chartex", // cx2
    "http://schemas.microsoft.com/office/drawing/2016/5/9/chartex", // cx3
    "http://schemas.microsoft.com/office/drawing/2016/5/10/chartex", // cx4
    "http://schemas.microsoft.com/office/drawing/2016/5/11/chartex", // cx5
    "http://schemas.microsoft.com/office/drawing/2016/5/12/chartex", // cx6
    "http://schemas.microsoft.com/office/drawing/2016/5/13/chartex", // cx7
    "http://schemas.microsoft.com/office/drawing/2016/5/14/chartex", // cx8
];

pub(crate) fn understood(uri: &str) -> bool {
    UNDERSTOOD.contains(&uri)
}
