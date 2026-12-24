use anyhow::Result;
use shader_ir::WaveSize;

use super::super::Expected::{self, Exact};
use super::{Case, Failures, execute};
use crate::Lab;
use crate::gpu::{
    CONSTANT_INPUT, RAW_INPUT, RAW_OUTPUT, STRUCTURED_INPUT, STRUCTURED_OUTPUT, TYPED_OUTPUT,
};

const THREADS: usize = 64;
const DESCRIPTOR_BYTES: u32 = 32;

fn values(count: usize) -> Vec<u32> {
    (0..count as u32)
        .map(|index| (index + 3).wrapping_mul(0x9e37_79b9) ^ index << 7)
        .collect()
}

fn view(register: u32, slot: u32) -> String {
    let offset = slot * DESCRIPTOR_BYTES;
    format!(
        "s_load_dwordx4 s[{register}:{}], s[4:5], {offset:#x}\n",
        register + 3
    )
}

fn case(
    name: &'static str,
    source: impl Into<String>,
    words: usize,
    want: impl Fn(&[u32], usize) -> Vec<u32>,
) -> Case {
    let input = values(THREADS * 8);
    let want: Vec<Expected> = (0..THREADS)
        .flat_map(|thread| {
            let mut row = want(&input, thread);
            row.resize(words, 0);
            row.into_iter().map(Exact)
        })
        .collect();
    Case::new(name, source, input, want)
}

fn bytes(input: &[u32]) -> Vec<u8> {
    input.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn loads() -> Vec<Case> {
    const ROW: &str = "v_lshlrev_b32 v3, 4, v0\n";
    let root = "s_mov_b64 s[20:21], s[0:1]\ns_mov_b32 s22, 0x10000\ns_mov_b32 s23, 0x31016fac\n";
    let mut cases = vec![
        case(
            "load-scalar",
            format!(
                "s_mov_b32 s13, 0x30
                 s_load_dword s20, s[0:1], 0x4
                 s_load_dwordx2 s[22:23], s[0:1], s13
                 s_load_dwordx8 s[24:31], s[8:9], 0x24
                 v_mov_b32 v4, s20
                 v_mov_b32 v5, s23
                 v_mov_b32 v6, s24
                 v_mov_b32 v7, s31
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, _| vec![input[1], input[13], input[9], input[16]],
        ),
        case(
            "load-scalar-buffer",
            format!(
                "s_mov_b64 s[36:37], s[8:9]
                 s_mov_b32 s38, 0x1000
                 s_mov_b32 s39, 0x31016fac
                 s_mov_b32 s13, 0x20
                 s_buffer_load_dwordx2 s[20:21], s[36:39], 0x8
                 s_buffer_load_dwordx4 s[24:27], s[36:39], s13
                 {}
                 s_buffer_load_dwordx4 s[28:31], s[40:43], 0x40
                 v_mov_b32 v4, s20
                 v_mov_b32 v5, s25
                 v_mov_b32 v6, s28
                 v_mov_b32 v7, s31
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]",
                view(40, CONSTANT_INPUT)
            ),
            4,
            |input, _| vec![input[2], input[9], input[16], input[19]],
        ),
        case(
            "load-program",
            format!(
                "s_getpc_b64 s[14:15]
                 s_add_u32 s14, s14, 60
                 s_addc_u32 s15, s15, 0
                 s_load_dwordx4 s[20:23], s[14:15], 0x8
                 v_mov_b32 v4, s20
                 v_mov_b32 v5, s21
                 v_mov_b32 v6, s22
                 v_mov_b32 v7, s23
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, _| input[18..22].to_vec(),
        ),
        case(
            "load-root-structured",
            format!(
                "s_mov_b32 s20, s0
                 s_and_b32 s21, s1, 0xffff
                 s_or_b32 s21, s21, 0x100000
                 s_mov_b64 s[22:23], -1
                 s_mov_b32 s24, s0
                 s_pack_ll_b32_b16 s25, s1, 16
                 s_mov_b64 s[26:27], -1
                 s_mov_b64 s[28:29], s[0:1]
                 s_bitset1_b32 s29, 20
                 s_mov_b64 s[30:31], -1
                 buffer_load_dwordx2 v[4:5], v0, s[20:23], 0 idxen
                 buffer_load_dword v6, v0, s[24:27], 0 idxen offset:8
                 buffer_load_dword v7, v0, s[28:31], 0 idxen offset:12
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, thread| input[thread * 4..][..4].to_vec(),
        ),
        case(
            "load-short-table-pointer",
            format!(
                "s_mov_b32 s20, s4
                 s_mov_b32 s21, 0
                 s_load_dwordx4 s[24:27], s[20:21], {:#x}
                 buffer_load_dwordx4 v[4:7], v0, s[24:27], 0 idxen
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]",
                STRUCTURED_INPUT * DESCRIPTOR_BYTES
            ),
            4,
            |input, thread| input[thread * 4..][..4].to_vec(),
        ),
        case(
            "load-user-data",
            format!(
                "v_mov_b32 v4, s10
                 v_mov_b32 v5, s11
                 v_mov_b32 v6, s12
                 v_mov_b32 v7, v1
                 {ROW}
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |_, _| vec![0x1234, 0x5678, 0, 0],
        ),
        case(
            "load-global",
            format!(
                "{ROW}
                 s_add_u32 s14, s0, 16
                 s_addc_u32 s15, s1, 0
                 global_load_dwordx3 v[4:6], v3, s[14:15] offset:-12
                 global_load_dword v7, v3, s[14:15]
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, thread| {
                let at = thread * 4;
                vec![input[at + 1], input[at + 2], input[at + 3], input[at + 4]]
            },
        ),
        case(
            "load-buffer-root",
            format!(
                "{ROW}{root}
                 s_mov_b32 s13, 8
                 buffer_load_dwordx2 v[4:5], v3, s[20:23], s13 offen offset:4
                 buffer_load_dwordx4 v[6:9], v3, s[20:23], 0 offen
                 v_mov_b32 v6, v8
                 buffer_load_dword v7, off, s[20:23], 0 offset:20
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, thread| {
                let at = thread * 4;
                vec![input[at + 3], input[at + 4], input[at + 2], input[5]]
            },
        ),
        case(
            "load-buffer-views",
            format!(
                "{}{}{}{ROW}
                 buffer_load_dword v4, v3, s[20:23], 0 offen offset:4
                 v_mov_b32 v10, v0
                 v_mov_b32 v11, 4
                 buffer_load_dwordx2 v[5:6], v[10:11], s[24:27], 0 idxen offen offset:4
                 buffer_load_format_xyzw v[7:10], v0, s[28:31], 0 idxen
                 global_store_dwordx4 v3, v[4:7], s[2:3]",
                view(20, RAW_INPUT),
                view(24, STRUCTURED_INPUT),
                view(28, 6),
            ),
            4,
            |input, thread| {
                let at = thread * 4;
                vec![input[at + 1], input[at + 2], input[at + 3], input[at]]
            },
        ),
        case(
            "load-buffer-typed-format",
            format!(
                "{ROW}{root}
                 tbuffer_load_format_xyz v[4:6], v3, s[20:23], 0 format:[BUF_FMT_32_32_32_FLOAT] offen
                 tbuffer_load_format_xyzw v[7:10], v3, s[20:23], 0 format:[BUF_FMT_32_32_FLOAT] offen
                 v_add_f32 v7, v10, v9
                 global_store_dwordx4 v3, v[4:7], s[2:3]"
            ),
            4,
            |input, thread| {
                let at = thread * 4;
                vec![
                    input[at],
                    input[at + 1],
                    input[at + 2],
                    1.0_f32.to_bits(),
                ]
            },
        ),
    ];
    cases[5].constants = vec![0x1234, 0x5678];
    type Extract = fn(&[u8], usize) -> u32;
    let narrow: [(&'static str, &str, Extract); 4] = [
        ("load-u8", "ubyte", |bytes, at| bytes[at].into()),
        ("load-i8", "sbyte", |bytes, at| bytes[at] as i8 as u32),
        ("load-u16", "ushort", |bytes, at| {
            u16::from_le_bytes([bytes[at & !1], bytes[at | 1]]).into()
        }),
        ("load-i16", "sshort", |bytes, at| {
            i16::from_le_bytes([bytes[at & !1], bytes[at | 1]]) as u32
        }),
    ];
    for (name, operation, read) in narrow {
        let scale = if name.ends_with('8') { 3 } else { 6 };
        cases.push(case(
            name,
            format!(
                "{ROW}{root}{}
                 v_mul_u32_u24 v2, {scale}, v0
                 buffer_load_{operation} v4, v2, s[20:23], 0 offen
                 buffer_load_{operation} v5, v2, s[24:27], 0 offen offset:2
                 global_load_{operation} v6, v2, s[0:1]
                 v_mov_b32 v7, 0
                 global_store_dwordx4 v3, v[4:7], s[2:3]",
                view(24, RAW_INPUT)
            ),
            4,
            move |input, thread| {
                let bytes = bytes(input);
                let at = thread * scale;
                vec![read(&bytes, at), read(&bytes, at + 2), read(&bytes, at)]
            },
        ));
    }
    cases.push(case(
        "load-half-registers",
        format!(
            "{ROW}{root}
             v_lshlrev_b32 v2, 2, v0
             v_mov_b32 v4, 0x11112222
             v_mov_b32 v5, 0x33334444
             v_mov_b32 v6, 0x55556666
             buffer_load_short_d16 v4, v2, s[20:23], 0 offen
             buffer_load_short_d16_hi v5, v2, s[20:23], 0 offen
             buffer_load_sbyte_d16 v6, v2, s[20:23], 0 offen
             v_mov_b32 v7, 0
             global_store_dwordx4 v3, v[4:7], s[2:3]"
        ),
        4,
        |input, thread| {
            let word = input[thread];
            vec![
                0x1111_0000 | word & 0xffff,
                word << 16 | 0x4444,
                0x5555_0000 | u32::from(word as u8 as i8 as u16),
            ]
        },
    ));
    cases
}

fn stores() -> Vec<Case> {
    let root = "s_mov_b64 s[20:21], s[2:3]\ns_mov_b32 s22, 0x10000\ns_mov_b32 s23, 0x31016fac\n";
    vec![
        case(
            "store-buffer",
            format!(
                "{root}{}{}{}
                 v_lshlrev_b32 v3, 5, v0
                 v_lshlrev_b32 v2, 1, v0
                 global_load_dwordx4 v[4:7], v3, s[0:1]
                 buffer_store_dwordx2 v[4:5], v3, s[20:23], 0 offen
                 buffer_store_dword v6, v3, s[24:27], 0 offen offset:8
                 v_mov_b32 v8, v2
                 v_mov_b32 v9, 12
                 buffer_store_dword v7, v[8:9], s[28:31], 0 idxen offen
                 v_lshlrev_b32 v8, 3, v0
                 v_add_nc_u32 v8, 5, v8
                 buffer_store_format_x v4, v8, s[32:35], 0 idxen",
                view(24, RAW_OUTPUT),
                view(28, STRUCTURED_OUTPUT),
                view(32, TYPED_OUTPUT),
            ),
            8,
            |input, thread| {
                let row = &input[thread * 8..];
                vec![row[0], row[1], row[2], row[3], 0, row[0]]
            },
        ),
        case(
            "store-narrow",
            format!(
                "{root}
                 v_lshlrev_b32 v3, 5, v0
                 global_load_dwordx4 v[4:7], v3, s[0:1]
                 v_mov_b32 v8, -1
                 global_store_dword v3, v8, s[2:3] offset:4
                 v_add_nc_u32 v9, 1, v3
                 buffer_store_byte v4, v9, s[20:23], 0 offen
                 buffer_store_short v5, v3, s[20:23], 0 offen offset:2
                 global_store_byte v3, v6, s[2:3] offset:7
                 buffer_store_short_d16_hi v7, v3, s[20:23], 0 offen offset:4
                 buffer_store_byte_d16_hi v7, v3, s[20:23], 0 offen offset:8"
            ),
            8,
            |input, thread| {
                let row = &input[thread * 8..];
                vec![
                    (row[0] & 0xff) << 8 | row[1] << 16,
                    row[3] >> 16 | 0x00ff_0000 | row[2] << 24,
                    row[3] >> 16 & 0xff,
                ]
            },
        ),
        case(
            "store-masked",
            "v_lshlrev_b32 v3, 2, v0
             v_and_b32 v4, 3, v0
             v_cmp_eq_u32_e32 $vcc, 1, v4
             s_and_saveexec_$b $m30, $vcc
             global_store_dword v3, v0, s[2:3]
             s_mov_$b $exec, $m30",
            1,
            |_, thread| vec![if thread & 3 == 1 { thread as u32 } else { 0 }],
        ),
    ]
}

type Update = fn(u32, u32, u32) -> u32;

const UPDATES: [(&str, &str, Update); 14] = [
    ("add", "add_rtn_u32", |old, a, _| old.wrapping_add(a)),
    ("sub", "sub_rtn_u32", |old, a, _| old.wrapping_sub(a)),
    ("smin", "min_rtn_i32", |old, a, _| {
        (old as i32).min(a as i32) as u32
    }),
    ("umin", "min_rtn_u32", |old, a, _| old.min(a)),
    ("smax", "max_rtn_i32", |old, a, _| {
        (old as i32).max(a as i32) as u32
    }),
    ("umax", "max_rtn_u32", |old, a, _| old.max(a)),
    ("and", "and_rtn_b32", |old, a, _| old & a),
    ("or", "or_rtn_b32", |old, a, _| old | a),
    ("xor", "xor_rtn_b32", |old, a, _| old ^ a),
    ("swap", "wrxchg_rtn_b32", |_, a, _| a),
    (
        "inc",
        "inc_rtn_u32",
        |old, a, _| {
            if old >= a { 0 } else { old + 1 }
        },
    ),
    ("dec", "dec_rtn_u32", |old, a, _| {
        if old == 0 || old > a { a } else { old - 1 }
    }),
    ("", "rsub_rtn_u32", |old, a, _| a.wrapping_sub(old)),
    ("", "mskor_rtn_b32", |old, a, b| old & !a | b),
];

fn atomic_input() -> Vec<u32> {
    let edges = [0, 1, 5, 0x7fff_ffff, 0x8000_0000, u32::MAX, 0x55aa_33cc, 9];
    (0..THREADS)
        .flat_map(|thread| {
            let old = edges[thread % 8];
            [
                old,
                edges[thread / 8],
                if thread & 1 == 0 { old } else { 7 },
                0,
            ]
        })
        .collect()
}

fn atomic_case(name: &'static str, body: &str, want: impl Fn(u32, u32, u32) -> u32) -> Case {
    let input = atomic_input();
    let want = input
        .chunks(4)
        .flat_map(|row| [Exact(row[0]), Exact(want(row[0], row[1], row[2]))])
        .collect();
    let source = format!(
        "v_lshlrev_b32 v3, 4, v0
         global_load_dwordx3 v[4:6], v3, s[0:1]
         v_lshlrev_b32 v3, 3, v0
         {body}
         global_store_dword v3, v7, s[2:3]"
    );
    Case::new(name, source, input, want)
}

fn atomics() -> Vec<Case> {
    let mut cases = Vec::new();
    let typed = view(24, TYPED_OUTPUT);
    for (buffer, share, want) in UPDATES {
        if !buffer.is_empty() {
            cases.push(atomic_case(
                "atomic-global",
                &format!(
                    "global_store_dword v3, v4, s[2:3] offset:4
                     global_atomic_{buffer} v7, v3, v5, s[2:3] offset:4 glc"
                ),
                want,
            ));
            cases.push(atomic_case(
                "atomic-typed",
                &format!(
                    "{typed}
                     global_store_dword v3, v4, s[2:3] offset:4
                     v_lshlrev_b32 v8, 1, v0
                     v_add_nc_u32 v8, 1, v8
                     v_mov_b32 v7, v5
                     buffer_atomic_{buffer} v7, v8, s[24:27], 0 idxen glc"
                ),
                want,
            ));
        }
        let second = if share.starts_with("mskor") {
            ", v6"
        } else {
            ""
        };
        let mut shared = atomic_case(
            "atomic-shared",
            &format!(
                "ds_write_b32 v3, v4 offset:16
                 ds_{share} v7, v3, v5{second} offset:16
                 ds_read_b32 v8, v3 offset:16
                 global_store_dword v3, v8, s[2:3] offset:4"
            ),
            want,
        );
        shared.shared_bytes = 1024;
        cases.push(shared);
    }
    cases.push(atomic_case(
        "atomic-compare",
        "global_store_dword v3, v4, s[2:3] offset:4
         global_atomic_cmpswap v7, v3, v[5:6], s[2:3] offset:4 glc",
        |old, value, expected| if old == expected { value } else { old },
    ));
    let mut shared = atomic_case(
        "atomic-compare-shared",
        "ds_write_b32 v3, v4
         ds_cmpst_rtn_b32 v7, v3, v6, v5
         ds_read_b32 v8, v3
         global_store_dword v3, v8, s[2:3] offset:4",
        |old, value, expected| if old == expected { value } else { old },
    );
    shared.shared_bytes = 1024;
    cases.push(shared);
    let mut sum = Case::new(
        "atomic-contended",
        "v_mov_b32 v3, 0
         v_add_nc_u32 v4, 1, v0
         global_atomic_add v3, v4, s[2:3]
         v_mov_b32 v5, 9
         global_atomic_inc v3, v5, s[2:3] offset:4
         v_cvt_f32_u32 v6, v0
         v_mov_b32 v7, 0
         ds_write2_b32 v3, v7, v7 offset0:2 offset1:3
         s_barrier
         ds_add_f32 v3, v6 offset:8
         ds_max_rtn_f32 v7, v3, v6 offset:12
         s_barrier
         ds_read2_b32 v[8:9], v3 offset0:2 offset1:3
         v_cmp_eq_u32_e32 $vcc, 0, v0
         s_and_$b $exec, $exec, $vcc
         global_store_dwordx2 v3, v[8:9], s[2:3] offset:8",
        Vec::new(),
        vec![
            Exact(64 * 65 / 2),
            Exact(64 % 10),
            Exact(2016.0_f32.to_bits()),
            Exact(63.0_f32.to_bits()),
        ],
    );
    sum.shared_bytes = 16;
    cases.push(sum);
    cases
}

fn shared() -> Vec<Case> {
    let mut cases = vec![
        case(
            "share-exchange",
            "v_lshlrev_b32 v3, 5, v0
             global_load_dwordx4 v[4:7], v3, s[0:1]
             v_lshlrev_b32 v2, 4, v0
             ds_write_b64 v2, v[4:5]
             ds_write2_b32 v2, v6, v7 offset0:2 offset1:3
             s_waitcnt_vscnt null, 0
             s_barrier
             v_xor_b32 v2, 0x3f0, v2
             ds_read_b32 v8, v2
             ds_read_b64 v[9:10], v2 offset:4
             ds_read2_b32 v[11:12], v2 offset0:3 offset1:0
             v_lshlrev_b32 v3, 5, v0
             global_store_dwordx4 v3, v[8:11], s[2:3]
             global_store_dword v3, v12, s[2:3] offset:16",
            8,
            |input, thread| {
                let row = &input[(thread ^ 63) * 8..];
                vec![row[0], row[1], row[2], row[3], row[0]]
            },
        ),
        case(
            "share-narrow",
            "v_lshlrev_b32 v3, 5, v0
             global_load_dwordx4 v[4:7], v3, s[0:1]
             v_lshlrev_b32 v2, 4, v0
             ds_write_b32 v2, v4
             ds_write_b8 v2, v5 offset:1
             ds_write_b16 v2, v6 offset:2
             ds_read_b32 v8, v2
             ds_read_u8 v9, v2 offset:3
             ds_read_i8 v10, v2 offset:1
             ds_read_i16 v11, v2 offset:2
             global_store_dwordx4 v3, v[8:11], s[2:3]",
            8,
            |input, thread| {
                let row = &input[thread * 8..];
                let word = row[0] & 0xff | (row[1] & 0xff) << 8 | row[2] << 16;
                vec![
                    word,
                    word >> 24,
                    (word >> 8) as u8 as i8 as u32,
                    (word >> 16) as i16 as u32,
                ]
            },
        ),
        case(
            "share-bounds",
            "v_lshlrev_b32 v3, 5, v0
             v_mov_b32 v4, 7
             v_mov_b32 v5, 0x10000
             ds_write_b32 v5, v4
             ds_read_b32 v6, v5
             ds_read_b32 v7, v5 offset:4
             global_store_dwordx2 v3, v[6:7], s[2:3]",
            8,
            |_, _| vec![0, 0],
        ),
    ];
    for case in &mut cases {
        case.shared_bytes = 1024;
    }
    cases
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let mut failures = Failures::default();
    for cases in [loads(), stores(), atomics(), shared()] {
        failures.record(execute(lab, WaveSize::Wave32, &cases));
    }
    failures.record(execute(lab, WaveSize::Wave64, &stores()));
    failures.finish()
}
