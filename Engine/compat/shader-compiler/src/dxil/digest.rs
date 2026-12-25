const SHIFTS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];
const INITIAL: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
const BLOCK: usize = 64;
const LENGTH: usize = 4;

const SINES: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

fn mix(state: &mut [u32; 4], block: &[u8; BLOCK]) {
    let word = |index: usize| {
        u32::from_le_bytes([
            block[index * 4],
            block[index * 4 + 1],
            block[index * 4 + 2],
            block[index * 4 + 3],
        ])
    };
    let [mut a, mut b, mut c, mut d] = *state;
    for step in 0..64 {
        let (value, index) = match step / 16 {
            0 => (b & c | !b & d, step),
            1 => (d & b | !d & c, (5 * step + 1) % 16),
            2 => (b ^ c ^ d, (3 * step + 5) % 16),
            _ => (c ^ (b | !d), 7 * step % 16),
        };
        let sum = value
            .wrapping_add(a)
            .wrapping_add(SINES[step])
            .wrapping_add(word(index));
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(sum.rotate_left(SHIFTS[step / 16][step % 4]));
    }
    for (total, value) in state.iter_mut().zip([a, b, c, d]) {
        *total = total.wrapping_add(value);
    }
}

pub(super) fn container(data: &[u8]) -> [u8; 16] {
    let bits = (data.len() as u32).wrapping_mul(8);
    let head = bits.to_le_bytes();
    let tail = (bits >> 2 | 1).to_le_bytes();
    let mut state = INITIAL;
    let (blocks, rest) = data.as_chunks::<BLOCK>();
    for block in blocks {
        mix(&mut state, block);
    }
    let mut block = [0; BLOCK];
    if rest.len() < BLOCK - 2 * LENGTH {
        block[..LENGTH].copy_from_slice(&head);
        block[LENGTH..LENGTH + rest.len()].copy_from_slice(rest);
        block[LENGTH + rest.len()] = 0x80;
    } else {
        block[..rest.len()].copy_from_slice(rest);
        block[rest.len()] = 0x80;
        mix(&mut state, &block);
        block = [0; BLOCK];
        block[..LENGTH].copy_from_slice(&head);
    }
    block[BLOCK - LENGTH..].copy_from_slice(&tail);
    mix(&mut state, &block);

    let mut digest = [0; 16];
    for (bytes, value) in digest.as_chunks_mut().0.iter_mut().zip(state) {
        *bytes = value.to_le_bytes();
    }
    digest
}
