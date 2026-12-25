use anyhow::Result;
use shader_ir::WaveSize;

use super::super::Expected::Exact;
use super::{Case, Failures, execute};
use crate::Lab;

const THREADS: u32 = 64;

struct Lanes {
    values: Vec<u32>,
    thread: usize,
    size: usize,
}

impl Lanes {
    fn lane(&self) -> usize {
        self.thread % self.size
    }

    fn all(&self) -> &[u32] {
        let start = self.thread - self.lane();
        &self.values[start..start + self.size]
    }

    fn own(&self) -> u32 {
        self.values[self.thread]
    }

    fn mask(&self, test: impl Fn(u32) -> bool) -> u64 {
        self.all()
            .iter()
            .enumerate()
            .map(|(lane, &value)| u64::from(test(value)) << lane)
            .sum()
    }
}

fn case(name: &'static str, wave: WaveSize, body: &str, want: impl Fn(&Lanes) -> u32) -> Case {
    let input: Vec<u32> = (0..THREADS)
        .map(|index| index.wrapping_mul(0x9e37_79b9) >> 25)
        .collect();
    let mut lanes = Lanes {
        values: input.clone(),
        thread: 0,
        size: wave.lanes() as usize,
    };
    let want = (0..THREADS as usize)
        .map(|thread| {
            lanes.thread = thread;
            Exact(want(&lanes))
        })
        .collect();
    let source = format!(
        "v_lshlrev_b32 v3, 2, v0
         global_load_dword v4, v3, s[0:1]
         {body}
         global_store_dword v3, v5, s[2:3]"
    );
    Case {
        whole_waves: true,
        ..Case::new(name, source, input, want)
    }
}

fn cases(wave: WaveSize) -> Vec<Case> {
    let quad = |lanes: &Lanes, order: [usize; 4]| {
        let lane = lanes.lane();
        lanes.all()[lane / 4 * 4 + order[lane % 4]]
    };
    vec![
        case(
            "wave-index",
            wave,
            "v_mbcnt_lo_u32_b32 v5, -1, 0
             v_mbcnt_hi_u32_b32 v5, -1, v5",
            |lanes| lanes.lane() as u32,
        ),
        case(
            "wave-first",
            wave,
            "v_readfirstlane_b32 s20, v4
             v_mov_b32 v5, s20",
            |lanes| lanes.all()[0],
        ),
        case(
            "wave-first-active",
            wave,
            "v_mov_b32 v5, 0
             v_cmp_lt_u32_e32 $vcc, 60, v4
             s_and_saveexec_$b $m30, $vcc
             v_readfirstlane_b32 s20, v4
             s_mov_$b $exec, $m30
             v_mov_b32 v5, s20",
            |lanes| {
                let found = lanes.all().iter().find(|&&value| value > 60);
                found.copied().unwrap_or(lanes.all()[0])
            },
        ),
        case(
            "wave-lane",
            wave,
            "v_readlane_b32 s20, v4, 5
             s_and_b32 s21, s20, 15
             v_readlane_b32 s22, v4, s21
             v_mov_b32 v5, s22",
            |lanes| lanes.all()[(lanes.all()[5] & 15) as usize],
        ),
        case(
            "wave-write-lane",
            wave,
            "v_mov_b32 v5, v4
             s_movk_i32 s20, 0x777
             v_writelane_b32 v5, s20, 9",
            |lanes| {
                if lanes.lane() == 9 {
                    0x777
                } else {
                    lanes.own()
                }
            },
        ),
        case(
            "wave-ballot",
            wave,
            "v_cmp_lt_u32_e64 $m30, 40, v4
             s_bcnt1_i32_$b s20, $m30
             v_mbcnt_lo_u32_b32 v5, s30, 0
             v_mul_u32_u24 v5, 100, v5
             v_add_nc_u32 v5, s20, v5",
            |lanes| {
                let mask = lanes.mask(|value| value > 40);
                let below = mask as u32 & ((1_u64 << lanes.lane().min(32)) - 1) as u32;
                mask.count_ones() + below.count_ones() * 100
            },
        ),
        case(
            "wave-scalar-mask",
            wave,
            "s_mov_b32 s30, 0x0f0f1234
             s_mov_b32 s31, 0x5a5a0001
             v_cndmask_b32_e64 v5, 3, 4, $m30",
            |lanes| {
                let mask = 0x5a5a_0001_0f0f_1234_u64 >> lanes.lane() & 1;
                3 + mask as u32
            },
        ),
        case(
            "wave-first-bit",
            wave,
            "v_cmp_lt_u32_e64 $m30, 100, v4
             s_ff1_i32_$b s20, $m30
             v_mov_b32 v5, s20",
            |lanes| match lanes.mask(|value| value > 100) {
                0 => u32::MAX,
                mask => mask.trailing_zeros(),
            },
        ),
        case(
            "wave-quad",
            wave,
            "v_mov_b32_dpp v5, v4 quad_perm:[2,3,0,1] row_mask:0xf bank_mask:0xf",
            move |lanes| quad(lanes, [2, 3, 0, 1]),
        ),
        case(
            "wave-quad-splat",
            wave,
            "v_mov_b32 v5, 1000
             v_sub_nc_u32_dpp v5, v4, v5 quad_perm:[1,1,1,1] row_mask:0xf bank_mask:0xf",
            move |lanes| quad(lanes, [1; 4]).wrapping_sub(1000),
        ),
    ]
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let mut failures = Failures::default();
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        failures.record(execute(lab, wave, &cases(wave)));
    }
    failures.finish()
}
