use shader_ir::instruction::{
    Coherence, Dimension, ExportTarget, Half, Image, InlineFloat, InterpolationParameter,
    LaneShuffle, Lanes, OutputScale, Role, Select, ShareOffset, UnusedBits,
};
use shader_ir::isa::{Kind, Traits};
use shader_ir::{Attributes, Encoding, Instruction, Operand, Type, Value};

pub const WITHOUT_IMMEDIATE: [&str; 8] = [
    "S_ENDPGM",
    "S_BARRIER",
    "S_WAKEUP",
    "S_ICACHE_INV",
    "S_TTRACEDATA",
    "S_ENDPGM_SAVED",
    "S_ENDPGM_ORDERED_PS_DONE",
    "S_CODE_END",
];

fn span(prefix: &str, first: u8, ty: Type) -> String {
    match ty.registers() {
        0 | 1 => format!("{prefix}{first}"),
        count => format!(
            "{prefix}[{first}:{}]",
            u16::from(first) + u16::from(count) - 1
        ),
    }
}

fn paired(low: &str, pair: &str, ty: Type) -> String {
    if ty.registers() == 2 { pair } else { low }.to_owned()
}

fn plain(operand: &Operand) -> String {
    let ty = operand.ty;
    match operand.value {
        Value::Undefined => "off".into(),
        Value::Scalar(first) => span("s", first, ty),
        Value::Vector(first) => span("v", first, ty),
        Value::Trap(first) => span("ttmp", first, ty),
        Value::Vcc => paired("vcc_lo", "vcc", ty),
        Value::VccHigh => "vcc_hi".into(),
        Value::Exec => paired("exec_lo", "exec", ty),
        Value::ExecHigh => "exec_hi".into(),
        Value::M0 => "m0".into(),
        Value::Null => "null".into(),
        Value::Scc => "src_scc".into(),
        Value::VccZero => "src_vccz".into(),
        Value::ExecZero => "src_execz".into(),
        Value::SharedBase => "src_shared_base".into(),
        Value::SharedLimit => "src_shared_limit".into(),
        Value::PrivateBase => "src_private_base".into(),
        Value::PrivateLimit => "src_private_limit".into(),
        Value::OrderedWaveId => "src_pops_exiting_wave_id".into(),
        Value::LocalDataShare => "src_lds_direct".into(),
        Value::Integer(value) => value.to_string(),
        Value::Literal(value) if ty == Type::F64 => {
            format!("{:e}", f64::from_bits(u64::from(value) << 32))
        }
        Value::Literal(value) => format!("{value:#x}"),
        Value::Float(value) => match value {
            InlineFloat::Half => "0.5",
            InlineFloat::MinusHalf => "-0.5",
            InlineFloat::One => "1.0",
            InlineFloat::MinusOne => "-1.0",
            InlineFloat::Two => "2.0",
            InlineFloat::MinusTwo => "-2.0",
            InlineFloat::Four => "4.0",
            InlineFloat::MinusFour => "-4.0",
            InlineFloat::ReciprocalTwoPi => "0.15915494309189532",
        }
        .into(),
        Value::Parameter(value) => match value {
            InterpolationParameter::P10 => "p10",
            InterpolationParameter::P20 => "p20",
            InterpolationParameter::P0 => "p0",
        }
        .into(),
        Value::Attribute { index, channel } => {
            format!("attr{index}.{}", ["x", "y", "z", "w"][usize::from(channel)])
        }
        Value::HardwareRegister { id, offset, bits } => format!("hwreg({id}, {offset}, {bits})"),
    }
}

fn signed(operand: &Operand) -> String {
    let mut text = plain(operand);
    if operand.modifiers.sign_extend {
        text = format!("sext({text})");
    }
    if operand.modifiers.absolute {
        text = format!("abs({text})");
    }
    if operand.modifiers.negate {
        text = format!("neg({text})");
    }
    text
}

fn select(select: Select) -> String {
    match select {
        Select::Full => "DWORD".into(),
        Select::Byte(index) => format!("BYTE_{index}"),
        Select::Half(Half::Low) => "WORD_0".into(),
        Select::Half(Half::High) => "WORD_1".into(),
        Select::Packed { .. } => unreachable!(),
    }
}

fn list(values: impl Iterator<Item = bool>) -> String {
    let values: Vec<_> = values.map(|value| u8::from(value).to_string()).collect();
    format!("[{}]", values.join(","))
}

fn high(operand: &Operand) -> bool {
    operand.modifiers.select == Select::Half(Half::High)
}

fn coherence(value: Coherence, out: &mut Vec<String>) {
    for (set, name) in [
        (value.global, "glc"),
        (value.system, "slc"),
        (value.device, "dlc"),
    ] {
        if set {
            out.push(name.into());
        }
    }
}

fn with_role(operands: &[Operand], role: Role) -> Option<&Operand> {
    operands.iter().find(|operand| operand.role == role)
}

fn data(operands: &[Operand], status: bool) -> String {
    let data = with_role(operands, Role::Data).expect("data operand");
    let mut ty = data.ty;
    if status {
        ty = Type::new(Kind::Bits, 32, ty.registers() + 1);
    }
    plain(&Operand { ty, ..*data })
}

pub fn text(instruction: &Instruction) -> String {
    let name = instruction.opcode.name().to_ascii_lowercase();
    let mut operands: Vec<String> = Vec::new();
    let mut suffixes: Vec<String> = Vec::new();
    let mut mnemonic = name.clone();
    let destinations = &instruction.destinations[..];
    let sources = &instruction.sources[..];
    match instruction.encoding {
        Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopc | Encoding::Sopk => {
            operands.extend(destinations.iter().map(plain));
            let tied = instruction.encoding == Encoding::Sopk && !destinations.is_empty();
            for source in sources.iter().skip(usize::from(tied && sources.len() > 1)) {
                operands.push(match source.value {
                    Value::Integer(value) if instruction.encoding == Encoding::Sopk => {
                        format!("{:#x}", value as u16)
                    }
                    _ => plain(source),
                });
            }
        }
        Encoding::Sopp => {
            if let Attributes::Immediate(value) = instruction.attributes
                && !WITHOUT_IMMEDIATE.contains(&instruction.opcode.name())
            {
                operands.push(format!("{value:#x}"));
            }
        }
        Encoding::Smem => {
            operands.extend(destinations.iter().map(plain));
            if let Attributes::ScalarMemory {
                offset,
                coherence: flags,
            } = instruction.attributes
            {
                operands.push(plain(&sources[0]));
                match sources.get(1) {
                    Some(register) => {
                        operands.push(plain(register));
                        if offset != 0 {
                            suffixes.push(format!("offset:{offset}"));
                        }
                    }
                    None => operands.push(offset.to_string()),
                }
                coherence(flags, &mut suffixes);
            }
        }
        Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc => {
            mnemonic += match instruction.lanes {
                Lanes::Row { .. } | Lanes::Group { .. } => "_dpp",
                Lanes::Own if instruction.size == 8 && sub_word(instruction) => "_sdwa",
                Lanes::Own if name.contains("fmamk") || name.contains("fmaak") => "",
                Lanes::Own if name.contains("swap") => "",
                Lanes::Own => "_e32",
            };
            vector(instruction, &mut operands);
            if mnemonic.ends_with("_sdwa") {
                output(instruction, &mut suffixes);
                if instruction.encoding != Encoding::Vopc {
                    suffixes.push(format!(
                        "dst_sel:{}",
                        select(destinations[0].modifiers.select)
                    ));
                    suffixes.push(format!(
                        "dst_unused:{}",
                        match instruction.output.unused {
                            UnusedBits::Unspecified | UnusedBits::Zero => "UNUSED_PAD",
                            UnusedBits::SignExtend => "UNUSED_SEXT",
                            UnusedBits::Preserve => "UNUSED_PRESERVE",
                        }
                    ));
                }
                for (index, source) in sources
                    .iter()
                    .filter(|source| source.ty.kind != Kind::Mask)
                    .enumerate()
                {
                    suffixes.push(format!(
                        "src{index}_sel:{}",
                        select(source.modifiers.select)
                    ));
                }
            }
            lanes(instruction.lanes, &mut suffixes);
        }
        Encoding::Vop3 => {
            if instruction.opcode.encoding != Encoding::Vop3 {
                mnemonic += "_e64";
            }
            if let Value::Attribute { .. } = sources.first().map_or(Value::Undefined, |s| s.value) {
                operands.push(plain(&destinations[0]));
                operands.push(signed(&sources[1]));
                operands.push(plain(&sources[0]));
                operands.extend(sources[2..].iter().map(signed));
                if high(&sources[0]) {
                    suffixes.push("high".into());
                }
            } else {
                vector(instruction, &mut operands);
                if let Attributes::Permute {
                    fetch_inactive,
                    bound_control,
                } = instruction.attributes
                {
                    suffixes.push(format!(
                        "op_sel:{}",
                        list([fetch_inactive, bound_control].into_iter())
                    ));
                } else if sources.iter().chain(destinations).any(high) {
                    suffixes.push(format!(
                        "op_sel:{}",
                        list(sources.iter().chain(&destinations[..1]).map(high))
                    ));
                }
            }
            output(instruction, &mut suffixes);
        }
        Encoding::Vop3p => {
            operands.push(plain(&destinations[0]));
            let mixed = name.contains("fma_mix");
            for source in sources {
                operands.push(if mixed { signed(source) } else { plain(source) });
            }
            let halves = |want_high: bool| {
                list(
                    sources
                        .iter()
                        .map(move |source| match source.modifiers.select {
                            Select::Packed { low, high } => {
                                (if want_high { high } else { low }) == Half::High
                            }
                            Select::Half(half) => want_high || half == Half::High,
                            _ => want_high && !mixed,
                        }),
                )
            };
            if mixed || name.starts_with("v_pk") || name.starts_with("v_dot2") {
                suffixes.push(format!("op_sel:{}", halves(false)));
                suffixes.push(format!("op_sel_hi:{}", halves(true)));
            }
            if !mixed && sources.iter().any(|source| source.modifiers.negate) {
                let values = sources.iter().map(|source| source.modifiers.negate);
                suffixes.push(format!("neg_lo:{}", list(values)));
            }
            if sources.iter().any(|source| source.modifiers.negate_high) {
                let values = sources.iter().map(|source| source.modifiers.negate_high);
                suffixes.push(format!("neg_hi:{}", list(values)));
            }
            output(instruction, &mut suffixes);
        }
        Encoding::Vintrp => {
            operands.push(plain(&destinations[0]));
            operands.push(plain(&sources[1]));
            operands.push(plain(&sources[0]));
        }
        Encoding::Ds => {
            operands.extend(destinations.iter().map(plain));
            operands.extend(sources.iter().map(plain));
            if let Attributes::Share { offset, global } = instruction.attributes {
                match offset {
                    ShareOffset::Single(offset) => suffixes.push(format!("offset:{offset}")),
                    ShareOffset::Pair(offsets) => {
                        let wide = if name.contains("64_") && !name.contains("st64") {
                            8
                        } else {
                            4
                        };
                        let wide = if name.ends_with("b64") { 8 } else { wide };
                        let scale = wide * if name.contains("st64") { 64 } else { 1 };
                        for (index, offset) in offsets.iter().enumerate() {
                            suffixes.push(format!("offset{index}:{}", offset / scale));
                        }
                    }
                }
                if global {
                    suffixes.push("gds".into());
                }
            }
        }
        Encoding::Mubuf | Encoding::Mtbuf => {
            if let Attributes::Buffer {
                offset,
                indexed,
                offset_register,
                format,
                residency_status,
                coherence: flags,
            } = instruction.attributes
            {
                let payload = if instruction.traits.has(Traits::LOAD) {
                    destinations
                } else {
                    sources
                };
                let status = residency_status && format.is_none();
                operands.push(data(payload, status));
                operands.push(with_role(sources, Role::Address).map_or("off".into(), plain));
                operands.push(plain(with_role(sources, Role::Resource).expect("resource")));
                operands.push(plain(with_role(sources, Role::Offset).expect("offset")));
                if let Some(format) = format {
                    suffixes.push(format!("format:{format}"));
                }
                if indexed {
                    suffixes.push("idxen".into());
                }
                if offset_register {
                    suffixes.push("offen".into());
                }
                suffixes.push(format!("offset:{offset}"));
                coherence(flags, &mut suffixes);
                if status {
                    suffixes.push("tfe".into());
                }
            }
        }
        Encoding::Flat | Encoding::Global | Encoding::Scratch => {
            if let Attributes::Memory {
                offset,
                coherence: flags,
            } = instruction.attributes
            {
                operands.extend(destinations.iter().map(plain));
                let address = with_role(sources, Role::Address);
                let vector = |operand: &&Operand| matches!(operand.value, Value::Vector(_));
                let relative = with_role(sources, Role::Offset);
                let data = with_role(sources, Role::Data);
                let addtid = name.ends_with("addtid");
                if let Some(vector) = relative.or(address.filter(vector)) {
                    operands.push(plain(vector));
                } else if !addtid {
                    operands.push("off".into());
                }
                operands.extend(data.map(plain));
                if instruction.encoding != Encoding::Flat {
                    operands.push(
                        address
                            .filter(|operand| !vector(operand))
                            .map_or("off".into(), plain),
                    );
                }
                suffixes.push(format!("offset:{offset}"));
                coherence(flags, &mut suffixes);
            }
        }
        Encoding::Mimg => {
            if let Attributes::Image(image) = instruction.attributes {
                image_text(instruction, &image, &mut operands, &mut suffixes);
            }
        }
        Encoding::Exp => {
            if let Attributes::Export {
                target,
                compressed,
                done,
                valid_mask,
                ..
            } = instruction.attributes
            {
                mnemonic = format!(
                    "exp {}",
                    match target {
                        ExportTarget::Color(index) => format!("mrt{index}"),
                        ExportTarget::Depth => "mrtz".into(),
                        ExportTarget::Null => "null".into(),
                        ExportTarget::Position(index) => format!("pos{index}"),
                        ExportTarget::Primitive => "prim".into(),
                        ExportTarget::Parameter(index) => format!("param{index}"),
                    }
                );
                let whole = |source: &Operand| {
                    plain(&Operand {
                        ty: Type::B32,
                        ..*source
                    })
                };
                if done {
                    suffixes.push("done".into());
                }
                if compressed {
                    let pair = [whole(&sources[0]), whole(&sources[1])];
                    operands.extend([
                        pair[0].clone(),
                        pair[0].clone(),
                        pair[1].clone(),
                        pair[1].clone(),
                    ]);
                    suffixes.push("compr".into());
                } else {
                    operands.extend(sources.iter().map(whole));
                }
                if valid_mask {
                    suffixes.push("vm".into());
                }
            }
        }
    }
    format!("{mnemonic} {} {}", operands.join(", "), suffixes.join(" "))
        .trim_end()
        .to_owned()
}

fn sub_word(instruction: &Instruction) -> bool {
    !instruction
        .sources
        .iter()
        .any(|source| matches!(source.value, Value::Literal(_)))
}

fn vector(instruction: &Instruction, operands: &mut Vec<String>) {
    let hidden =
        instruction.traits.has(Traits::EXEC_OUT) || instruction.opcode.name().contains("SWAP");
    for (index, destination) in instruction.destinations.iter().enumerate() {
        if !hidden || index == 0 && instruction.opcode.encoding != Encoding::Vopc {
            operands.push(plain(destination));
        }
    }
    let shown = if instruction.traits.has(Traits::SWAP) {
        1
    } else {
        instruction.sources.len()
    };
    operands.extend(instruction.sources[..shown].iter().map(signed));
}

fn output(instruction: &Instruction, suffixes: &mut Vec<String>) {
    if instruction.output.clamp {
        suffixes.push("clamp".into());
    }
    match instruction.output.scale {
        OutputScale::One => {}
        OutputScale::Two => suffixes.push("mul:2".into()),
        OutputScale::Four => suffixes.push("mul:4".into()),
        OutputScale::Half => suffixes.push("div:2".into()),
    }
}

fn lanes(lanes: Lanes, suffixes: &mut Vec<String>) {
    match lanes {
        Lanes::Own => {}
        Lanes::Group {
            lanes,
            fetch_inactive,
        } => {
            let lanes = lanes.map(|lane| lane.to_string()).join(",");
            suffixes.push(format!("dpp8:[{lanes}]"));
            if fetch_inactive {
                suffixes.push("fi:1".into());
            }
        }
        Lanes::Row {
            shuffle,
            fetch_inactive,
            bound_control,
            bank_mask,
            row_mask,
        } => {
            suffixes.push(match shuffle {
                LaneShuffle::Quad(lanes) => {
                    format!(
                        "quad_perm:[{}]",
                        lanes.map(|lane| lane.to_string()).join(",")
                    )
                }
                LaneShuffle::ShiftLeft(count) => format!("row_shl:{count}"),
                LaneShuffle::ShiftRight(count) => format!("row_shr:{count}"),
                LaneShuffle::RotateRight(count) => format!("row_ror:{count}"),
                LaneShuffle::MirrorRow => "row_mirror".into(),
                LaneShuffle::MirrorHalfRow => "row_half_mirror".into(),
                LaneShuffle::Share(lane) => format!("row_share:{lane}"),
                LaneShuffle::Exchange(mask) => format!("row_xmask:{mask}"),
            });
            suffixes.push(format!("row_mask:{row_mask:#x} bank_mask:{bank_mask:#x}"));
            if bound_control {
                suffixes.push("bound_ctrl:1".into());
            }
            if fetch_inactive {
                suffixes.push("fi:1".into());
            }
        }
    }
}

fn image_text(
    instruction: &Instruction,
    image: &Image,
    operands: &mut Vec<String>,
    suffixes: &mut Vec<String>,
) {
    let traits = instruction.traits;
    let payload = if instruction.destinations.is_empty() || traits.has(Traits::ATOMIC) {
        &instruction.sources[..]
    } else {
        &instruction.destinations[..]
    };
    operands.push(data(payload, image.residency_status));
    let mut registers: Vec<u8> = Vec::new();
    for address in image.addresses.iter() {
        if address.half == Half::Low {
            registers.push(address.register);
        }
    }
    operands.push(if instruction.size > 8 {
        let names: Vec<_> = registers.iter().map(|index| format!("v{index}")).collect();
        format!("[{}]", names.join(", "))
    } else {
        span(
            "v",
            registers[0],
            Type::new(Kind::Bits, 32, registers.len() as u8),
        )
    });
    let rays = traits.has(Traits::BVH);
    for role in [Role::Resource, Role::Sampler] {
        operands.extend(with_role(&instruction.sources, role).map(|operand| {
            let ty = match role {
                Role::Resource if !rays => Type::B256,
                _ => operand.ty,
            };
            plain(&Operand { ty, ..*operand })
        }));
    }
    if !rays {
        suffixes.push(format!("dmask:{:#x}", image.mask));
        suffixes.push(format!(
            "dim:SQ_RSRC_IMG_{}",
            match image.dimension {
                Dimension::D1 => "1D",
                Dimension::D2 => "2D",
                Dimension::D3 => "3D",
                Dimension::Cube => "CUBE",
                Dimension::D1Array => "1D_ARRAY",
                Dimension::D2Array => "2D_ARRAY",
                Dimension::D2Multisample => "2D_MSAA",
                Dimension::D2MultisampleArray => "2D_MSAA_ARRAY",
            }
        ));
        if image.unnormalized {
            suffixes.push("unorm".into());
        }
        coherence(image.coherence, suffixes);
        if image.short_resource {
            suffixes.push("r128".into());
        }
    }
    if image.half_address {
        suffixes.push("a16".into());
    }
    if image.residency_status {
        suffixes.push("tfe".into());
    }
    if image.level_warning {
        suffixes.push("lwe".into());
    }
    if image.half_data {
        suffixes.push("d16".into());
    }
}
