// Whole 丢在地上 label, excluding icon, focus border and button face.
// Lossless 2561 × 1439 quantity dialog, x=1419..1592, y=1086..1127 (exclusive).
// Each scale comes directly from the same crop by area sampling (green > 150).
// Bit zero is the leftmost pixel. No independent character offsets.
use super::Label;

#[rustfmt::skip]
pub(super) const DETAIL: &[Label] = &[
    Label { width: 68, rows: &[
        0x01c00303001806000, 0x01c00373003c07ffe, 0x01c023731fffc7ffe,
        0x01c03f731fffc0380, 0x01c03ff7800e07fc0, 0x7fc03bff818707ffe,
        0x7fc0337f018387ffe, 0x01c03b730ffbc0380, 0x01c03f730ffbeffff,
        0x01c03f7301c3cffff, 0x01c00373018381cf0, 0x01c0337f018301c78,
        0x01c0307f81c307c3c, 0xffff3fe39ffb0fffe, 0xffff3fe01ffb07ffc,
        0x00000000000300000,
    ] },
    Label { width: 71, rows: &[
        0x007000c0c007004000, 0x007000ccc00780fffe, 0x007000dcc3fffcfffe,
        0x00700fdcc3fffc0380, 0x00700ffdf001e00380, 0x3ff00ffff030e0fffe,
        0x3ff00cfff030f0fffe, 0x00f00cdec078780380, 0x00700edcc3ff7c0380,
        0x00700fdcc3ff7dffff, 0x00700edcc03079ffff, 0x007000dcc0307018f0,
        0x00701cdde030703878, 0x00f01c1df3ff707ffc, 0x7fffcffcf7ff70fffe,
        0x7fffcff807ff70fffc, 0x000000000000700000,
    ] },
];

#[rustfmt::skip]
pub(super) const QUANTITY: &[Label] = &[
    Label { width: 82, rows: &[
        0x001c000e0380070020000, 0x001c000e638007803fffe, 0x001c000e638ffffe3fffe,
        0x001c00ee638ffffe00ffc, 0x001c00ffe787fffe00700, 0x0ffc00ffffc001e03fffc,
        0x0ffc00efffc070f03fffc, 0x0ffc00eeffc070783fffc, 0x001c00ee7380f87c00f00,
        0x001c00ee6387ff7e00f00, 0x001c00fe6387ff7efffff, 0x001c00fe6380707efffff,
        0x001c000e638070700f3e0, 0x001c01ce6f8070700f0f0, 0x001c01c06fc070701e078,
        0x3ffff9ffefcffff03fffc, 0x3ffff9ffe1cffff07fffc, 0x3ffff8ffc00ffff031ffc,
        0x000000000000003000000,
    ] },
    Label { width: 87, rows: &[
        0x003c000701c000e0000000, 0x003c000731c000e007fffc, 0x003c000771c3ffff87fffc,
        0x003c00e771c3ffffc3fffc, 0x003c00ff71c3ffffc00e00, 0x003c00fff3e0007c000e00,
        0x1ffc00fffff01c3c07fffc, 0x1ffc00e7fff01c1e07fffc, 0x1ffc00e77dc01c1f07fffc,
        0x003c00e779c1ffcf000e00, 0x003c00f771c3ffef800e00, 0x003c00ff71c3ffefdfffff,
        0x003c00f771c01e0f9fffff, 0x003c006771c01c0e8fffff, 0x003c004773c01c0e01e1e0,
        0x003c01c277e01c0e03e0f0, 0x003c00e077f3be0e07e0fc, 0x7ffffcfff3f3ffee0ffffc,
        0x7ffffcfff023ffee0ffffc, 0x7ffffcffe003ffee0607fc, 0x000000000000000e000000,
    ] },
];
