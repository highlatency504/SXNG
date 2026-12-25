use super::bits::BitWriter;
use super::module::{
    Body, ConstantRecord, Effects, Field, MetadataRecord, Module, Operand, TypeId, TypeRecord,
};

mod block {
    pub(super) const MODULE: u32 = 8;
    pub(super) const ATTRIBUTES: u32 = 9;
    pub(super) const ATTRIBUTE_GROUPS: u32 = 10;
    pub(super) const CONSTANTS: u32 = 11;
    pub(super) const FUNCTION: u32 = 12;
    pub(super) const SYMBOLS: u32 = 14;
    pub(super) const METADATA: u32 = 15;
    pub(super) const TYPES: u32 = 17;
}

const TRIPLE: &str = "dxil-ms-dx";
const LAYOUT: &str =
    "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64";
const NATIVE_HALF_LAYOUT: &str =
    "e-m:e-p:32:32-i1:32-i8:8-i16:16-i32:32-i64:64-f16:16-f32:32-f64:64-n8:16:32:64";
const SHARED_NAME: &str = "shared";
const SHARED_SPACE: u64 = 3;
const FUNCTION_PARAMETERS: u64 = 0xffff_ffff;

const NO_DUPLICATE: u64 = 12;
const NO_UNWIND: u64 = 18;
const READ_NONE: u64 = 20;
const READ_ONLY: u64 = 21;

const EFFECTS: [(Effects, &[u64]); 4] = [
    (Effects::Pure, &[NO_UNWIND, READ_NONE]),
    (Effects::Reads, &[NO_UNWIND, READ_ONLY]),
    (Effects::Writes, &[NO_UNWIND]),
    (Effects::Synchronizes, &[NO_DUPLICATE, NO_UNWIND]),
];

pub(super) fn write(module: &Module) -> Vec<u8> {
    let mut writer = Writer {
        bits: BitWriter::new(),
        module,
        globals: module.shared.is_some().into(),
        functions: module.functions.items().len() as u32,
    };
    writer.module();
    writer.bits.finish()
}

struct Writer<'a> {
    bits: BitWriter,
    module: &'a Module,
    globals: u32,
    functions: u32,
}

const fn signed(value: i64) -> u64 {
    if value >= 0 {
        (value as u64) << 1
    } else {
        value.unsigned_abs() << 1 | 1
    }
}

impl Writer<'_> {
    fn record(&mut self, code: u32, operands: &[u64]) {
        self.bits.record(code, operands.iter().copied());
    }

    fn text(&mut self, code: u32, text: &str) {
        self.bits.record(code, text.bytes().map(u64::from));
    }

    fn operand(&self, operand: Operand) -> u32 {
        match operand {
            Operand::Shared => 0,
            Operand::Function(id) => self.globals + id.0,
            Operand::Constant(id) => self.globals + self.functions + id.0,
            Operand::Local(index) => {
                self.globals + self.functions + self.module.constants.items().len() as u32 + index
            }
        }
    }

    fn module(&mut self) {
        self.bits.enter(block::MODULE, 3);
        self.record(1, &[1]);
        self.attributes();
        self.types();
        self.text(2, TRIPLE);
        self.text(
            3,
            if self.module.native_half {
                NATIVE_HALF_LAYOUT
            } else {
                LAYOUT
            },
        );
        self.declarations();
        self.constants();
        self.metadata();
        self.symbols();
        self.body(&self.module.body);
        self.bits.leave();
    }

    fn entry_attribute_set(&self) -> u64 {
        if self.module.entry_attributes.is_empty() {
            0
        } else {
            EFFECTS.len() as u64 + 1
        }
    }

    fn attributes(&mut self) {
        self.bits.enter(block::ATTRIBUTE_GROUPS, 3);
        for (index, (_, kinds)) in EFFECTS.iter().enumerate() {
            let mut group = vec![index as u64 + 1, FUNCTION_PARAMETERS];
            group.extend(kinds.iter().flat_map(|&kind| [0, kind]));
            self.record(3, &group);
        }
        let entry = self.entry_attribute_set();
        if entry != 0 {
            let mut group = vec![entry, FUNCTION_PARAMETERS];
            for (key, value) in &self.module.entry_attributes {
                group.push(4);
                group.extend(key.bytes().chain([0]).chain(value.bytes()).map(u64::from));
                group.push(0);
            }
            self.record(3, &group);
        }
        self.bits.leave();
        self.bits.enter(block::ATTRIBUTES, 3);
        for set in 1..=entry.max(EFFECTS.len() as u64) {
            self.record(2, &[set]);
        }
        self.bits.leave();
    }

    fn types(&mut self) {
        let id = |ty: &TypeId| u64::from(ty.0);
        self.bits.enter(block::TYPES, 4);
        self.record(1, &[self.module.types.items().len() as u64]);
        for record in self.module.types.items() {
            match record {
                TypeRecord::Void => self.record(2, &[]),
                TypeRecord::Float => self.record(3, &[]),
                TypeRecord::Double => self.record(4, &[]),
                TypeRecord::Half => self.record(10, &[]),
                TypeRecord::Integer(bits) => self.record(7, &[u64::from(*bits)]),
                TypeRecord::Pointer { target, space } => {
                    self.record(8, &[id(target), u64::from(*space)]);
                }
                TypeRecord::Array { length, element } => self.record(11, &[*length, id(element)]),
                TypeRecord::Vector { length, element } => self.record(12, &[*length, id(element)]),
                TypeRecord::Struct { name, fields } => {
                    self.text(19, name);
                    let fields: Vec<u64> =
                        std::iter::once(0).chain(fields.iter().map(id)).collect();
                    self.record(20, &fields);
                }
                TypeRecord::Function { result, parameters } => {
                    let fields: Vec<u64> = [0, id(result)]
                        .into_iter()
                        .chain(parameters.iter().map(id))
                        .collect();
                    self.record(21, &fields);
                }
            }
        }
        self.bits.leave();
    }

    fn declarations(&mut self) {
        if let Some(shared) = &self.module.shared {
            let initial = u64::from(self.operand(Operand::Constant(shared.initial))) + 1;
            self.record(
                7,
                &[
                    shared.ty.0.into(),
                    SHARED_SPACE << 2 | 2,
                    initial,
                    3,
                    3,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        let entry = self.entry_attribute_set();
        for (index, function) in self.module.functions.items().iter().enumerate() {
            let external = index != 0;
            let attributes = if external {
                EFFECTS
                    .iter()
                    .position(|(effects, _)| *effects == function.effects)
                    .map_or(0, |position| position as u64 + 1)
            } else {
                entry
            };
            self.record(
                8,
                &[
                    function.ty.0.into(),
                    0,
                    external.into(),
                    0,
                    attributes,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
    }

    fn constants(&mut self) {
        self.bits.enter(block::CONSTANTS, 4);
        let mut current = None;
        for (ty, record) in self.module.constants.items() {
            if current != Some(*ty) {
                self.record(1, &[ty.0.into()]);
                current = Some(*ty);
            }
            match record {
                ConstantRecord::Null => self.record(2, &[]),
                ConstantRecord::Undefined => self.record(3, &[]),
                ConstantRecord::Integer(value) => self.record(4, &[signed(*value)]),
                ConstantRecord::Float(bits) => self.record(6, &[*bits]),
                ConstantRecord::Aggregate(items) => {
                    let items: Vec<u64> = items
                        .iter()
                        .map(|&item| self.operand(Operand::Constant(item)).into())
                        .collect();
                    self.record(7, &items);
                }
            }
        }
        self.bits.leave();
    }

    fn metadata(&mut self) {
        self.bits.enter(block::METADATA, 3);
        for record in self.module.metadata.items() {
            match record {
                MetadataRecord::String(text) => self.text(1, text),
                MetadataRecord::Value(ty, value) => {
                    self.record(2, &[ty.0.into(), self.operand(*value).into()]);
                }
                MetadataRecord::Node(items) => {
                    let items: Vec<u64> = items
                        .iter()
                        .map(|item| item.map_or(0, |id| u64::from(id.0) + 1))
                        .collect();
                    self.record(3, &items);
                }
            }
        }
        for (name, nodes) in &self.module.named {
            self.text(4, name);
            let nodes: Vec<u64> = nodes.iter().map(|id| id.0.into()).collect();
            self.record(10, &nodes);
        }
        self.bits.leave();
    }

    fn symbols(&mut self) {
        self.bits.enter(block::SYMBOLS, 4);
        let shared = self
            .module
            .shared
            .iter()
            .map(|_| (Operand::Shared, SHARED_NAME));
        let functions =
            self.module
                .functions
                .items()
                .iter()
                .enumerate()
                .map(|(index, function)| {
                    let id = super::module::FunctionId(index as u32);
                    (Operand::Function(id), function.name.as_str())
                });
        for (operand, name) in shared.chain(functions).collect::<Vec<_>>() {
            let entry: Vec<u64> = std::iter::once(self.operand(operand).into())
                .chain(name.bytes().map(u64::from))
                .collect();
            self.record(1, &entry);
        }
        self.bits.leave();
    }

    fn body(&mut self, body: &Body) {
        self.bits.enter(block::FUNCTION, 4);
        self.record(1, &[body.blocks.into()]);
        let mut next = self.operand(Operand::Local(0));
        for record in &body.records {
            let fields: Vec<u64> = body.fields[record.fields.clone()]
                .iter()
                .map(|field| match *field {
                    Field::Literal(value) => value,
                    Field::Relative(operand) => (next - self.operand(operand)).into(),
                    Field::Signed(operand) => {
                        signed(i64::from(next) - i64::from(self.operand(operand)))
                    }
                })
                .collect();
            self.record(record.code, &fields);
            next += u32::from(record.defines);
        }
        self.bits.leave();
    }
}
