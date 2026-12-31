//! Длина инструкций DEX. Единица — 16-битное слово. Таблица — по спецификации «Dalvik bytecode».

/// Длина по опкоду; 0 — опкод не определён.
const WIDTH: [u8; 256] = widths();

const fn fill(mut t: [u8; 256], from: usize, to: usize, w: u8) -> [u8; 256] {
    let mut i = from;
    while i <= to {
        t[i] = w;
        i += 1;
    }
    t
}

const fn widths() -> [u8; 256] {
    let mut t = [0u8; 256];
    t = fill(t, 0x00, 0x12, 1); // nop, move*, return*, const/4
    t[0x02] = 2; t[0x05] = 2; t[0x08] = 2; // move*/from16
    t[0x03] = 3; t[0x06] = 3; t[0x09] = 3; // move*/16
    t = fill(t, 0x13, 0x1c, 2); // const*, const-string, const-class
    t[0x14] = 3; t[0x17] = 3; t[0x18] = 5; t[0x1b] = 3;
    t[0x1d] = 1; t[0x1e] = 1; // monitor-*
    t[0x1f] = 2; t[0x20] = 2; t[0x21] = 1; t[0x22] = 2; t[0x23] = 2;
    t = fill(t, 0x24, 0x26, 3); // filled-new-array*, fill-array-data
    t[0x27] = 1; t[0x28] = 1; t[0x29] = 2; // throw, goto, goto/16
    t = fill(t, 0x2a, 0x2c, 3); // goto/32, *-switch
    t = fill(t, 0x2d, 0x3d, 2); // cmp*, if-*
    t = fill(t, 0x44, 0x6d, 2); // aget..sput
    t = fill(t, 0x6e, 0x72, 3); // invoke-*
    t = fill(t, 0x74, 0x78, 3); // invoke-*/range
    t = fill(t, 0x7b, 0x8f, 1); // унарные
    t = fill(t, 0x90, 0xaf, 2); // бинарные
    t = fill(t, 0xb0, 0xcf, 1); // бинарные /2addr
    t = fill(t, 0xd0, 0xe2, 2); // с литералом
    t[0xfa] = 4; t[0xfb] = 4; // invoke-polymorphic
    t[0xfc] = 3; t[0xfd] = 3; // invoke-custom
    t[0xfe] = 2; t[0xff] = 2; // const-method-handle, const-method-type
    t
}

/// Длина инструкции или таблицы данных, начинающейся в `at`. `None` — опкод неизвестен или она выходит за конец.
pub fn width(code: &[u16], at: usize) -> Option<usize> {
    let w = *code.get(at)?;
    let get = |i: usize| code.get(at + i).map(|&x| x as usize);
    let n = match w {
        0x0100 => get(1)? * 2 + 4,
        0x0200 => get(1)? * 4 + 2,
        0x0300 => {
            let count = get(2)? | get(3)? << 16;
            count.checked_mul(get(1)?)?.checked_add(1)? / 2 + 4
        }
        _ => WIDTH[(w & 0xff) as usize] as usize,
    };
    (n != 0 && n <= code.len() - at).then_some(n)
}
