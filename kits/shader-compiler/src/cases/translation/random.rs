use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_ir::{Program, WaveSize};
use shader_translator::environment::{ScalarInput, VectorInput};
use shader_translator::{ErrorKind, translate};

use super::super::Expected::Exact;
use super::{Case, Failures, execute};
use crate::Lab;
use crate::assembler::bytes;
use crate::guest::compute;

const PROGRAMS: u32 = 96;
const ATTEMPTS: u32 = 60_000;
const VALIDATED_PER_OPCODE: u32 = 2;
const VARIABLES: u32 = 6;
const COUNTERS: u32 = 4;
const S_ENDPGM: u32 = 0xbf81_0000;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }
}

enum Statement {
    Assign {
        operation: u32,
        target: u32,
        left: u32,
        right: u32,
    },
    Scalar {
        target: u32,
        factor: u32,
    },
    AddScalar {
        target: u32,
        source: u32,
    },
    If {
        style: u32,
        condition: Condition,
        then: Vec<Statement>,
        otherwise: Vec<Statement>,
    },
    Loop {
        style: u32,
        depth: u32,
        count: u32,
        body: Vec<Statement>,
        stop: Condition,
        tail: Vec<Statement>,
    },
    Repeat {
        depth: u32,
        count: u32,
        body: Vec<Statement>,
    },
    Choose {
        bit: u32,
        source: u32,
        then: Vec<Statement>,
        otherwise: Vec<Statement>,
    },
}

struct Condition {
    mask: u32,
    variable: u32,
    limit: u32,
}

struct State {
    variables: [u32; VARIABLES as usize],
    scalars: [u32; COUNTERS as usize],
}

impl Condition {
    fn holds(&self, state: &State) -> bool {
        state.variables[self.variable as usize] & self.mask < self.limit
    }
}

fn condition(random: &mut Random) -> Condition {
    let mask = [1, 3, 7, 0xff][random.below(4) as usize];
    Condition {
        mask,
        variable: random.below(VARIABLES),
        limit: random.below(mask + 2),
    }
}

fn statements(random: &mut Random, depth: u32, uniform: bool) -> Vec<Statement> {
    let count = 1 + random.below(4);
    (0..count)
        .map(|_| {
            let kind = random.below(12);
            let deeper = depth < 4;
            match kind {
                0..=1 if uniform => Statement::Scalar {
                    target: random.below(COUNTERS),
                    factor: random.below(100),
                },
                2..=3 => Statement::AddScalar {
                    target: random.below(VARIABLES),
                    source: random.below(COUNTERS),
                },
                4..=5 if deeper => Statement::If {
                    style: random.below(4),
                    condition: condition(random),
                    then: statements(random, depth + 1, false),
                    otherwise: statements(random, depth + 1, false),
                },
                6..=7 if deeper => Statement::Loop {
                    style: random.below(2),
                    depth,
                    count: 1 + random.below(3),
                    body: statements(random, depth + 1, false),
                    stop: condition(random),
                    tail: statements(random, depth + 1, false),
                },
                8 if deeper && uniform => Statement::Repeat {
                    depth,
                    count: 1 + random.below(3),
                    body: statements(random, depth + 1, true),
                },
                9 if deeper && uniform => Statement::Choose {
                    bit: random.below(8),
                    source: random.below(COUNTERS),
                    then: statements(random, depth + 1, true),
                    otherwise: statements(random, depth + 1, true),
                },
                _ => Statement::Assign {
                    operation: random.below(5),
                    target: random.below(VARIABLES),
                    left: random.below(VARIABLES),
                    right: random.below(VARIABLES),
                },
            }
        })
        .collect()
}

fn simulate(statements: &[Statement], state: &mut State) {
    for statement in statements {
        match statement {
            Statement::Assign {
                operation,
                target,
                left,
                right,
            } => {
                let (a, b) = (
                    state.variables[*left as usize],
                    state.variables[*right as usize],
                );
                state.variables[*target as usize] = match operation {
                    0 => a.wrapping_add(b),
                    1 => a ^ b,
                    2 => a.wrapping_mul(b),
                    3 => b >> (a & 31),
                    _ => {
                        if a < b {
                            a
                        } else {
                            b.wrapping_add(1)
                        }
                    }
                };
            }
            Statement::Scalar { target, factor } => {
                let value = &mut state.scalars[*target as usize];
                *value = value.wrapping_mul(5).wrapping_add(*factor);
            }
            Statement::AddScalar { target, source } => {
                let value = &mut state.variables[*target as usize];
                *value = value.wrapping_add(state.scalars[*source as usize]);
            }
            Statement::If {
                condition,
                then,
                otherwise,
                ..
            } => {
                let chosen = if condition.holds(state) {
                    then
                } else {
                    otherwise
                };
                simulate(chosen, state);
            }
            Statement::Loop {
                count,
                body,
                stop,
                tail,
                ..
            } => {
                for _ in 0..*count {
                    simulate(body, state);
                    if stop.holds(state) {
                        break;
                    }
                    simulate(tail, state);
                }
            }
            Statement::Repeat { count, body, .. } => {
                for _ in 0..*count {
                    simulate(body, state);
                }
            }
            Statement::Choose {
                bit,
                source,
                then,
                otherwise,
            } => {
                let set = state.scalars[*source as usize] >> bit & 1 != 0;
                simulate(if set { then } else { otherwise }, state);
            }
        }
    }
}

struct Writer {
    text: String,
    program: u32,
    labels: u32,
    masks: u32,
}

impl Writer {
    fn line(&mut self, line: impl AsRef<str>) {
        self.text.push_str(line.as_ref());
        self.text.push('\n');
    }

    fn label(&mut self) -> String {
        self.labels += 1;
        format!("L{}_{}", self.program, self.labels)
    }

    fn mask(&mut self) -> String {
        self.masks += 2;
        format!("$m{}", 38 + self.masks)
    }

    fn compare(&mut self, condition: &Condition, target: &str, inverted: bool) {
        let Condition {
            mask,
            variable,
            limit,
        } = condition;
        let relation = if inverted { "le" } else { "gt" };
        self.line(format!("v_and_b32 v12, {mask:#x}, v{}", 20 + variable));
        self.line(format!("v_mov_b32 v13, {limit}"));
        self.line(format!("v_cmp_{relation}_u32_e64 {target}, v13, v12"));
    }

    fn body(&mut self, statements: &[Statement]) {
        for statement in statements {
            let masks = self.masks;
            self.statement(statement);
            self.masks = masks;
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Assign {
                operation,
                target,
                left,
                right,
            } => {
                let (target, a, b) = (20 + target, 20 + left, 20 + right);
                match operation {
                    0 => self.line(format!("v_add_nc_u32 v{target}, v{a}, v{b}")),
                    1 => self.line(format!("v_xor_b32 v{target}, v{a}, v{b}")),
                    2 => self.line(format!("v_mul_lo_u32 v{target}, v{a}, v{b}")),
                    3 => self.line(format!("v_lshrrev_b32 v{target}, v{a}, v{b}")),
                    _ => {
                        self.line(format!("v_cmp_lt_u32_e32 $vcc, v{a}, v{b}"));
                        self.line(format!("v_add_nc_u32 v12, 1, v{b}"));
                        self.line(format!("v_cndmask_b32_e32 v{target}, v12, v{a}, $vcc"));
                    }
                }
            }
            Statement::Scalar { target, factor } => {
                let target = 20 + target;
                self.line(format!("s_mul_i32 s{target}, s{target}, 5"));
                self.line(format!("s_add_u32 s{target}, s{target}, {factor}"));
            }
            Statement::AddScalar { target, source } => {
                let (target, source) = (20 + target, 20 + source);
                self.line(format!("v_add_nc_u32 v{target}, s{source}, v{target}"));
            }
            Statement::If {
                style,
                condition,
                then,
                otherwise,
            } => self.branch(*style, condition, then, otherwise),
            Statement::Loop {
                style,
                depth,
                count,
                body,
                stop,
                tail,
            } => self.repeat(*style, [*depth, *count], body, stop, tail),
            Statement::Repeat { depth, count, body } => {
                let start = self.label();
                let counter = 24 + depth;
                self.line(format!("s_mov_b32 s{counter}, 0\n{start}:"));
                self.body(body);
                self.line(format!("s_add_u32 s{counter}, s{counter}, 1"));
                self.line(format!("s_cmp_lt_u32 s{counter}, {count}"));
                self.line(format!("s_cbranch_scc1 {start}"));
            }
            Statement::Choose {
                bit,
                source,
                then,
                otherwise,
            } => {
                let (other, end) = (self.label(), self.label());
                self.line(format!("s_bitcmp1_b32 s{}, {bit}", 20 + source));
                self.line(format!("s_cbranch_scc0 {other}"));
                self.body(then);
                self.line(format!("s_branch {end}\n{other}:"));
                self.body(otherwise);
                self.line(format!("{end}:"));
            }
        }
    }

    fn branch(
        &mut self,
        style: u32,
        condition: &Condition,
        then: &[Statement],
        otherwise: &[Statement],
    ) {
        let (other, end) = (self.label(), self.label());
        let saved = self.mask();
        if style == 0 {
            self.compare(condition, "$vcc", false);
            self.line(format!("s_and_saveexec_$b {saved}, $vcc"));
            self.line(format!("s_xor_$b {saved}, $exec, {saved}"));
            self.line(format!("s_cbranch_execz {other}"));
            self.body(then);
            self.line(format!("{other}:"));
            self.line(format!("s_or_saveexec_$b {saved}, {saved}"));
            self.line(format!("s_xor_$b $exec, $exec, {saved}"));
            self.line(format!("s_cbranch_execz {end}"));
            self.body(otherwise);
            self.line(format!("{end}:"));
            self.line(format!("s_or_$b $exec, $exec, {saved}"));
            return;
        }
        let chosen = self.mask();
        self.compare(condition, &chosen, false);
        self.line(format!("s_mov_$b {saved}, $exec"));
        if style == 1 {
            self.line(format!("s_and_$b $exec, {saved}, {chosen}"));
        } else {
            self.compare(condition, "$vcc", true);
            self.line("s_andn2_$b $exec, $exec, $vcc");
        }
        self.body(then);
        self.line(format!("s_andn2_$b $exec, {saved}, {chosen}"));
        if style == 3 {
            self.line(format!("s_cbranch_execz {end}"));
        }
        self.body(otherwise);
        self.line(format!("{end}:"));
        self.line(format!("s_mov_$b $exec, {saved}"));
    }

    fn repeat(
        &mut self,
        style: u32,
        [depth, count]: [u32; 2],
        body: &[Statement],
        stop: &Condition,
        tail: &[Statement],
    ) {
        let (start, end) = (self.label(), self.label());
        let (saved, done) = (self.mask(), self.mask());
        let counter = 28 + depth;
        self.line(format!("v_mov_b32 v{counter}, 0"));
        self.line(format!("s_mov_$b {saved}, $exec"));
        self.line(format!("s_mov_$b {done}, 0\n{start}:"));
        self.body(body);
        if style == 0 {
            self.compare(stop, "$vcc", false);
            self.line("s_and_$b $vcc, $exec, $vcc");
            self.line(format!("s_or_$b {done}, {done}, $vcc"));
            self.line(format!("s_andn2_$b $exec, $exec, {done}"));
        } else {
            self.compare(stop, "$vcc", true);
            self.line("s_and_$b $exec, $exec, $vcc");
        }
        self.line(format!("s_cbranch_execz {end}"));
        self.body(tail);
        self.line(format!("v_add_nc_u32 v{counter}, 1, v{counter}"));
        self.line(format!("v_cmp_gt_u32_e32 $vcc, {count}, v{counter}"));
        self.line("s_and_$b $exec, $exec, $vcc");
        self.line(format!("s_cbranch_execnz {start}\n{end}:"));
        self.line(format!("s_mov_$b $exec, {saved}"));
    }
}

fn structured(seed: u32) -> Case {
    let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ u64::from(seed) << 20);
    let program = statements(&mut random, 0, true);
    let input: Vec<u32> = (0..64 * 8).map(|_| random.next()).collect();
    let mut writer = Writer {
        text: String::new(),
        program: seed,
        labels: 0,
        masks: 0,
    };
    writer.line("v_lshlrev_b32 v3, 5, v0");
    writer.line("global_load_dwordx4 v[20:23], v3, s[0:1]");
    writer.line("global_load_dwordx2 v[24:25], v3, s[0:1] offset:16");
    for scalar in 0..COUNTERS {
        writer.line(format!("s_mov_b32 s{}, {}", 20 + scalar, scalar * 1000 + 7));
    }
    writer.body(&program);
    writer.line("v_lshlrev_b32 v3, 5, v0");
    writer.line("global_store_dwordx4 v3, v[20:23], s[2:3]");
    writer.line("global_store_dwordx2 v3, v[24:25], s[2:3] offset:16");
    let want = (0..64)
        .flat_map(|thread| {
            let mut state = State {
                variables: [0; VARIABLES as usize],
                scalars: std::array::from_fn(|index| index as u32 * 1000 + 7),
            };
            state
                .variables
                .copy_from_slice(&input[thread * 8..][..VARIABLES as usize]);
            simulate(&program, &mut state);
            let mut row = [0; 8];
            row[..VARIABLES as usize].copy_from_slice(&state.variables);
            row.map(Exact)
        })
        .collect();
    Case::new("random", writer.text, input, want)
}

const SETUP: &str = "
s_load_dwordx8 s[16:23], s[4:5], 0
s_load_dwordx4 s[24:27], s[6:7], 0
s_load_dwordx4 s[28:31], s[4:5], 0x200
s_load_dwordx4 s[32:35], s[4:5], 0xc0
s_load_dwordx8 s[40:47], s[4:5], 0x160
s_mov_b64 s[36:37], s[2:3]
s_mov_b32 s38, 0x1000
s_mov_b32 s39, 0x31016fac
";

const PREFIXES: [(u32, u32); 19] = [
    (0x8000_0000, 0x3fff_ffff),
    (0xb000_0000, 0x0fff_ffff),
    (0xbe80_0000, 0x007f_ffff),
    (0xbf00_0000, 0x007f_ffff),
    (0xbf80_0000, 0x007f_ffff),
    (0xf400_0000, 0x03ff_ffff),
    (0x0000_0000, 0x7fff_ffff),
    (0x7e00_0000, 0x01ff_ffff),
    (0x7c00_0000, 0x01ff_ffff),
    (0xd400_0000, 0x03ff_ffff),
    (0xd400_0000, 0x03ff_00ff),
    (0xd400_0000, 0x03ff_00ff),
    (0xcc00_0000, 0x00ff_ffff),
    (0xe000_0000, 0x03ff_ffff),
    (0xe800_0000, 0x03ff_ffff),
    (0xf000_0000, 0x03ff_ffff),
    (0xf800_0000, 0x03ff_ffff),
    (0xd800_0000, 0x03ff_ffff),
    (0xdc00_0000, 0x03ff_ffff),
];

fn instruction(random: &mut Random, prologue: &[u32], wave: WaveSize) -> Option<(Program, u32)> {
    let (prefix, free) = PREFIXES[random.below(PREFIXES.len() as u32) as usize];
    let mut words = [
        prefix | random.next() & free,
        random.next(),
        random.next(),
        random.next(),
        random.next(),
    ];
    let pick =
        |random: &mut Random, choices: &[u32]| choices[random.below(choices.len() as u32) as usize];
    match prefix {
        0xf400_0000 => {
            words[0] = words[0] & !0x3f | pick(random, &[0, 1, 2, 4, 18]);
            words[1] = words[1] & 0x000f_fffc | 0xfa00_0000;
        }
        0xe000_0000 | 0xe800_0000 => {
            words[1] = words[1] & !0x001f_0000 | pick(random, &[7, 8, 9]) << 16 | 0x80 << 24;
        }
        0xf000_0000 => {
            let resource = pick(random, &[4, 10]);
            words[0] &= !0x0000_9000;
            words[1] = words[1] & !0x03ff_0000 | resource << 16 | 6 << 21;
        }
        0xdc00_0000 => {
            words[0] = words[0] & !0xc000 | 0x8000;
            words[1] = words[1] & !0x007f_0000 | pick(random, &[0, 2, 125]) << 16;
        }
        _ => {}
    }
    (1..=words.len()).find_map(|count| {
        let mut code = prologue.to_vec();
        let offset = code.len() as u32 * 4;
        code.extend(&words[..count]);
        code.push(S_ENDPGM);
        let program = Program::decode(&bytes(&code), wave).ok()?;
        let found = program
            .instructions()
            .iter()
            .find(|instruction| instruction.offset == offset)?;
        (usize::from(found.size) == count * 4).then_some((program, offset))
    })
}

fn opcodes(lab: &mut Lab, wave: WaveSize) -> Result<()> {
    let prologue: Vec<u32> = lab.assembler.encode(&[SETUP], wave)?[0]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&word| u32::from_le_bytes(word))
        .collect();
    let prologue = &prologue[..prologue.len() - 1];
    let mut environment = compute(64);
    environment.shared_bytes = 4096;
    for index in environment.scalars.len()..106 {
        let word = index as u32 % 8;
        environment.scalars.push(Some(ScalarInput::UserData(word)));
    }
    let vectors = [environment.vectors[0], Some(VectorInput::Constant(0x40))];
    environment.vectors = (0..256).map(|index| vectors[index % 2]).collect();
    let mut random = Random(0x1234_5678_9abc_def1 ^ u64::from(wave.lanes()));
    let mut translated: BTreeMap<&str, u32> = BTreeMap::new();
    let mut rejected = BTreeSet::new();
    let mut failures = Failures::default();
    for _ in 0..ATTEMPTS {
        let Some((program, offset)) = instruction(&mut random, prologue, wave) else {
            continue;
        };
        let instruction = program
            .instructions()
            .iter()
            .find(|instruction| instruction.offset == offset)
            .context("instruction")?;
        let name = instruction.opcode.name();
        let shader = match translate(&program, &environment) {
            Ok(translation) => translation.shader,
            Err(error) => {
                if let ErrorKind::Host(kind) = error.kind {
                    failures.record(Err(anyhow::anyhow!("{name}: {kind:?} in {instruction:?}")));
                }
                rejected.insert(name);
                continue;
            }
        };
        let count = translated.entry(name).or_default();
        *count += 1;
        let compiled = shader_compiler::compile(&shader, &Options::default())
            .with_context(|| format!("{name}: {instruction:?}"));
        match compiled {
            Ok(code) if *count <= VALIDATED_PER_OPCODE => {
                failures.record(
                    lab.check("random-opcode", &code)
                        .with_context(|| format!("{name}: {instruction:?}")),
                );
            }
            Ok(_) => {}
            Err(error) => failures.record(Err(error)),
        }
    }
    let never = rejected
        .iter()
        .filter(|name| !translated.contains_key(*name))
        .count();
    println!(
        "wave{}: {} operations translated, {never} rejected",
        wave.lanes(),
        translated.len()
    );
    failures.finish()?;
    ensure!(translated.len() > 400, "too few translated operations");
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let cases: Vec<Case> = (0..PROGRAMS).map(structured).collect();
    let mut failures = Failures::default();
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        failures.record(execute(lab, wave, &cases));
        failures.record(opcodes(lab, wave));
    }
    failures.finish()
}
