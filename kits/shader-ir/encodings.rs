use crate::random::Random;
use shader_ir::instruction::{Role, Select};
use shader_ir::isa::{Traits, op, opcodes};
use shader_ir::{Attributes, Encoding, Instruction, Opcode, Value};

impl Random {
    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }

    fn flag(&mut self, at: u32, percent: u32) -> u32 {
        u32::from(self.chance(percent)) << at
    }

    fn scalar(&mut self) -> u32 {
        match self.below(10) {
            0 => 106,
            1 => 126,
            2 => 124,
            3 => 108 + self.below(4) * 4,
            _ => self.below(24) * 4,
        }
    }

    fn vector(&mut self) -> u32 {
        self.below(240)
    }

    fn scalar_source(&mut self) -> u32 {
        match self.below(10) {
            0..=4 => self.scalar(),
            5 => 128 + self.below(81),
            6 => 240 + self.below(9),
            7 => [235, 236, 237, 238, 239, 251, 252, 253][self.below(8) as usize],
            8 => 255,
            _ => 128,
        }
    }

    fn source(&mut self) -> u32 {
        if self.chance(65) {
            256 + self.vector()
        } else {
            self.scalar_source()
        }
    }
}

pub const FORMATS: [Encoding; 20] = [
    Encoding::Sop1,
    Encoding::Sop2,
    Encoding::Sopk,
    Encoding::Sopc,
    Encoding::Sopp,
    Encoding::Smem,
    Encoding::Vop1,
    Encoding::Vop2,
    Encoding::Vopc,
    Encoding::Vop3,
    Encoding::Vop3p,
    Encoding::Vintrp,
    Encoding::Ds,
    Encoding::Mubuf,
    Encoding::Mtbuf,
    Encoding::Mimg,
    Encoding::Flat,
    Encoding::Global,
    Encoding::Scratch,
    Encoding::Exp,
];

pub fn long_codes() -> impl Iterator<Item = (Opcode, u32)> {
    [
        (Encoding::Vopc, 0),
        (Encoding::Vop2, 256),
        (Encoding::Vop1, 384),
        (Encoding::Vintrp, 512),
        (Encoding::Vop3, 0),
    ]
    .into_iter()
    .flat_map(|(encoding, base)| {
        opcodes(encoding).map(move |opcode| (opcode, base + u32::from(opcode.code)))
    })
}

pub fn encode(format: Encoding, code: u32, variant: u32, random: &mut Random) -> [u32; 6] {
    let r = random;
    let mut tail = [0x3456, r.next() & 0x7f7f_7f7f, r.next() & 0x7f7f_7f7f, 0];
    let (first, second) = match format {
        Encoding::Sop1 => (
            0xbe80_0000 | r.scalar() << 16 | code << 8 | r.scalar_source(),
            None,
        ),
        Encoding::Sop2 => (
            0x8000_0000
                | code << 23
                | r.scalar() << 16
                | r.scalar_source() << 8
                | r.scalar_source(),
            None,
        ),
        Encoding::Sopc => (
            0xbf00_0000 | code << 16 | r.scalar_source() << 8 | r.scalar_source(),
            None,
        ),
        Encoding::Sopk => (
            0xb000_0000 | code << 23 | r.scalar() << 16 | r.next() & 0xffff,
            None,
        ),
        Encoding::Sopp => (0xbf80_0000 | code << 16 | r.below(8), None),
        Encoding::Smem => {
            let base = r.below(24) * 2;
            let first =
                0xf400_0000 | code << 18 | r.flag(14, 30) | r.flag(16, 30) | r.scalar() << 6 | base;
            let offset = if r.chance(50) { r.below(0x1000) } else { 0 };
            let register = if r.chance(50) { 125 } else { r.below(100) };
            (first, Some(register << 25 | offset))
        }
        Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc => {
            let source = match variant % 4 {
                1 => 249,
                2 => 250,
                3 => 233 + r.below(2),
                _ => r.source(),
            };
            let first = match format {
                Encoding::Vop1 => 0x7e00_0000 | r.vector() << 17 | code << 9,
                Encoding::Vop2 => code << 25 | r.vector() << 17 | r.vector() << 9,
                _ => 0x7c00_0000 | code << 17 | r.vector() << 9,
            };
            if source == 249 {
                let compare = format == Encoding::Vopc;
                let destination = if compare {
                    if r.chance(50) {
                        0x8000 | r.below(24) << 10
                    } else {
                        0
                    }
                } else {
                    r.below(7) << 8 | r.below(3) << 11 | r.flag(13, 30)
                };
                let signs = r.next() & 0x3838_0000;
                tail[0] = r.vector() | destination | r.below(7) << 16 | r.below(7) << 24 | signs;
            } else if source == 250 {
                let controls = [
                    r.below(256),
                    0x101 + r.below(15),
                    0x111 + r.below(15),
                    0x121 + r.below(15),
                    0x140 + r.below(2),
                    0x150 + r.below(16),
                    0x160 + r.below(16),
                ];
                let control = controls[r.below(7) as usize];
                let signs = if r.chance(40) {
                    r.next() & 0x00f0_0000
                } else {
                    0
                };
                let limits = r.next() & 0xff00_0000 | r.flag(18, 30) | r.flag(19, 30);
                tail[0] = r.vector() | control << 8 | signs | limits;
            } else if source < 249 && source > 232 && source < 235 {
                tail[0] = r.vector() | r.next() & 0xffff_ff00;
            }
            (first | source, None)
        }
        Encoding::Vop3 => {
            let destination = if r.chance(50) {
                r.vector()
            } else {
                r.below(24) * 4
            };
            let modifiers = if r.chance(40) { r.next() & 0x700 } else { 0 };
            let halves = if r.chance(30) { r.next() & 0x7800 } else { 0 };
            let carry = if r.chance(50) {
                r.below(24) << 9
            } else {
                modifiers | halves
            };
            let first = 0xd400_0000 | code << 16 | destination | carry | r.flag(15, 20);
            let signs = if r.chance(40) { r.below(8) << 29 } else { 0 };
            let scale = if r.chance(20) { r.below(4) << 27 } else { 0 };
            let sources = [r.source(), 256 + r.vector(), 256 + r.vector()];
            let sources = if r.chance(30) {
                [sources[1], sources[0], sources[2]]
            } else {
                sources
            };
            let third = if r.chance(30) && code != 373 {
                r.below(24) * 4
            } else {
                sources[2]
            };
            let sources = match code {
                865 => [r.scalar(), 128 + r.below(65), 0],
                864 | 887 | 888 => [sources[1], r.below(100), r.below(100)],
                _ => sources,
            };
            let sources = if (512..=514).contains(&code) || matches!(code, 834 | 835 | 858) {
                [
                    r.below(512) & 0x1df,
                    if code == 514 { r.below(3) } else { sources[1] },
                    third,
                ]
            } else {
                [
                    sources[0],
                    sources[1],
                    if matches!(code, 864 | 865 | 887 | 888) {
                        sources[2]
                    } else {
                        third
                    },
                ]
            };
            (
                first,
                Some(sources[0] | sources[1] << 9 | sources[2] << 18 | signs | scale),
            )
        }
        Encoding::Vop3p => {
            let halves = r.next() & 0x7800;
            let negate = if r.chance(40) { r.next() & 0x700 } else { 0 };
            let first = 0xcc00_0000 | code << 16 | r.vector() | halves | negate | r.flag(15, 20);
            let signs = if r.chance(40) { r.below(8) << 29 } else { 0 };
            let second = r.source() | (256 + r.vector()) << 9 | (256 + r.vector()) << 18;
            (first, Some(second | r.below(4) << 27 | signs))
        }
        Encoding::Vintrp => {
            let source = if code == 2 { r.below(3) } else { r.vector() };
            (
                0xc800_0000
                    | r.vector() << 18
                    | code << 16
                    | r.below(33) << 10
                    | r.below(4) << 8
                    | source,
                None,
            )
        }
        Encoding::Ds => (
            0xd800_0000 | code << 18 | r.flag(17, 30) | r.next() & 0xffff,
            Some(r.vector() | r.vector() << 8 | r.vector() << 16 | r.vector() << 24),
        ),
        Encoding::Mubuf | Encoding::Mtbuf => {
            let offset = match r.below(4) {
                0 => 124,
                1 => 128 + r.below(65),
                _ => r.below(100),
            };
            let flags = r.flag(12, 40) | r.flag(13, 40) | r.flag(14, 30) | r.flag(15, 30);
            let second = r.vector()
                | r.vector() << 8
                | r.below(24) << 16
                | r.flag(22, 30)
                | r.flag(23, 20)
                | offset << 24;
            if format == Encoding::Mubuf {
                (
                    0xe000_0000 | code << 18 | flags | r.below(4096),
                    Some(second),
                )
            } else {
                let kind = 1 + r.below(77);
                (
                    0xe800_0000 | kind << 19 | (code & 7) << 16 | flags | r.below(4096),
                    Some(second | code >> 3 << 21),
                )
            }
        }
        Encoding::Mimg => {
            let masks = [1, 1, 3, 15, 1 + r.below(15)];
            let mask = masks[r.below(5) as usize];
            let first = 0xf000_0000
                | (code & 0x7f) << 18
                | code >> 7
                | r.below(4) << 1
                | r.below(8) << 3
                | mask << 8
                | r.flag(7, 20)
                | r.flag(12, 50)
                | r.flag(13, 20)
                | r.flag(15, 15)
                | r.flag(16, 15)
                | r.flag(17, 15)
                | r.flag(25, 20);
            let second = r.vector()
                | r.vector() << 8
                | r.below(24) << 16
                | r.below(24) << 21
                | r.flag(30, 30)
                | r.flag(31, 20);
            tail[0] = r.next() & 0x7f7f_7f7f;
            if matches!(code, 230 | 231) {
                let first = first & 0x01fc_0007 | 0xf000_9f00;
                (first, Some(second & 0x401f_ffff))
            } else {
                (first, Some(second))
            }
        }
        Encoding::Flat | Encoding::Global | Encoding::Scratch => {
            let segment = match format {
                Encoding::Flat => 0,
                Encoding::Scratch => 1,
                _ => 2,
            };
            let offset = if segment == 0 {
                r.below(2048)
            } else {
                r.below(4096)
            };
            let first = 0xdc00_0000
                | code << 18
                | segment << 14
                | offset
                | r.flag(12, 30)
                | r.flag(16, 30)
                | r.flag(17, 30);
            let scalar = if segment == 0 || r.chance(50) {
                125
            } else {
                r.below(50) * 2
            };
            (
                first,
                Some(r.vector() | r.vector() << 8 | scalar << 16 | r.vector() << 24),
            )
        }
        Encoding::Exp => {
            let targets = [r.below(10), 12 + r.below(4), 20, 32 + r.below(32)];
            let compressed = r.chance(30);
            let mask = if compressed {
                [3, 12, 15][r.below(3) as usize]
            } else {
                r.below(16)
            };
            let first = 0xf800_0000
                | mask
                | targets[r.below(4) as usize] << 4
                | u32::from(compressed) << 10
                | r.flag(11, 30)
                | r.flag(12, 30);
            (
                first,
                Some(r.vector() | r.vector() << 8 | r.vector() << 16 | r.vector() << 24),
            )
        }
    };
    match second {
        Some(second) => [first, second, tail[0], tail[1], tail[2], tail[3]],
        None => [first, tail[0], tail[1], tail[2], tail[3], 0],
    }
}

pub fn canonical(format: Encoding, words: &mut Vec<u32>, instruction: &Instruction) {
    if format == Encoding::Vop3
        && matches!(
            instruction.opcode,
            op::V_NOP | op::V_PIPEFLUSH | op::V_CLREXCP
        )
    {
        return;
    }
    let sources = &instruction.sources[..];
    let has = |role| sources.iter().any(|operand| operand.role == role);
    let absent = instruction.destinations.is_empty();
    let addressed = has(Role::Address);
    let mut clear = |word: usize, first: u32, count: u32, unused: bool| {
        if unused {
            words[word] &= !((((1_u64 << count) - 1) as u32) << first);
        }
    };
    match format {
        Encoding::Sop1 => clear(0, 0, 8, sources.is_empty()),
        Encoding::Sopk => clear(
            0,
            16,
            7,
            absent
                && !sources.iter().any(|operand| {
                    !matches!(
                        operand.value,
                        Value::Integer(_) | Value::Literal(_) | Value::HardwareRegister { .. }
                    )
                }),
        ),
        Encoding::Sopp => clear(
            0,
            0,
            16,
            crate::assembly::WITHOUT_IMMEDIATE.contains(&instruction.opcode.name()),
        ),
        Encoding::Smem => {
            clear(0, 0, 6, sources.is_empty());
            clear(0, 14, 1, sources.is_empty());
            clear(0, 16, 1, sources.is_empty());
            clear(0, 6, 7, absent);
            clear(1, 0, 32, sources.is_empty());
        }
        Encoding::Vop1 => {
            clear(0, 0, 9, sources.is_empty());
            clear(0, 17, 8, absent);
            if words.len() == 2 && words[0] & 0x1ff == 249 {
                words[1] &= 0x00ff_ffff;
            }
        }
        Encoding::Vop3 => {
            clear(0, 0, 8, absent || instruction.traits.has(Traits::EXEC_OUT));
            for index in sources.len()..3 {
                clear(1, index as u32 * 9, 9, true);
            }
            clear(0, 14, 1, instruction.opcode == op::V_INTERP_P2_F16);
            if instruction.traits.has(Traits::EXEC_OUT) {
                words[0] |= 0x7e;
            }
        }
        Encoding::Vop3p if sources.len() == 2 => {
            clear(1, 18, 9, true);
            clear(1, 31, 1, true);
            clear(0, 10, 1, true);
            clear(0, 13, 1, true);
            words[0] |= 1 << 14;
        }
        Encoding::Vop3p if !instruction.opcode.name().contains("MIX") => {
            for (index, operand) in sources.iter().enumerate() {
                if operand.modifiers.select == Select::Full {
                    match index {
                        2 => words[0] |= 1 << 14,
                        _ => words[1] |= 1 << (27 + index),
                    }
                }
            }
        }
        Encoding::Ds => {
            let data = sources
                .iter()
                .filter(|operand| operand.role == Role::Data)
                .count();
            clear(1, 0, 8, !addressed);
            clear(1, 8, 8, data < 1);
            clear(1, 16, 8, data < 2);
            clear(1, 24, 8, absent);
        }
        Encoding::Mubuf | Encoding::Mtbuf => {
            let idle = sources.is_empty();
            clear(1, 0, 32, idle);
            clear(0, 0, 16, idle);
            clear(1, 0, 8, !addressed);
            clear(0, 15, 1, instruction.traits.has(Traits::ATOMIC));
            clear(1, 23, 1, format == Encoding::Mtbuf);
        }
        Encoding::Flat | Encoding::Global | Encoding::Scratch => {
            let vector = sources.iter().any(|operand| {
                matches!(operand.role, Role::Address | Role::Offset)
                    && matches!(operand.value, Value::Vector(_))
            });
            clear(1, 0, 8, !vector);
            clear(1, 8, 8, !has(Role::Data));
            clear(1, 24, 8, absent);
        }
        Encoding::Mimg => {
            clear(1, 21, 5, !has(Role::Sampler));
            let Attributes::Image(image) = instruction.attributes else {
                return;
            };
            if words.len() > 2 {
                let last = image
                    .addresses
                    .iter()
                    .filter(|address| address.half == shader_ir::instruction::Half::Low)
                    .count();
                let extra = last.saturating_sub(1);
                for slot in extra..(words.len() - 2) * 4 {
                    words[2 + slot / 4] &= !(0xff << (slot % 4 * 8));
                }
                words.truncate(2 + extra.div_ceil(4));
                words[0] = words[0] & !6 | (extra.div_ceil(4) as u32) << 1;
            }
        }
        Encoding::Exp => {
            for index in 0..4 {
                let used = sources
                    .get(index)
                    .is_some_and(|operand| operand.value != Value::Undefined);
                clear(1, index as u32 * 8, 8, !used);
            }
        }
        _ => {}
    }
}

pub fn scalar_reads(instruction: &Instruction) -> usize {
    let mut values: Vec<Value> = instruction
        .sources
        .iter()
        .map(|operand| operand.value)
        .filter(|value| {
            !matches!(
                value,
                Value::Vector(_) | Value::Integer(_) | Value::Float(_)
            )
        })
        .collect();
    if instruction.traits.has(Traits::VCC_IN) {
        values.push(Value::Vcc);
    }
    let mut unique: Vec<Value> = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique.len()
}

pub fn assembles(instruction: &Instruction) -> bool {
    let Attributes::Image(image) = instruction.attributes else {
        return true;
    };
    !(instruction.traits.has(Traits::GATHER) && image.half_data && image.residency_status)
}
