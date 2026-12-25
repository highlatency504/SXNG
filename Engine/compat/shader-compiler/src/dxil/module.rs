use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct TypeId(pub(super) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ConstantId(pub(super) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct FunctionId(pub(super) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct MetadataId(pub(super) u32);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum TypeRecord {
    Void,
    Half,
    Float,
    Double,
    Integer(u32),
    Pointer {
        target: TypeId,
        space: u32,
    },
    Array {
        length: u64,
        element: TypeId,
    },
    Vector {
        length: u64,
        element: TypeId,
    },
    Struct {
        name: String,
        fields: Vec<TypeId>,
    },
    Function {
        result: TypeId,
        parameters: Vec<TypeId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ConstantRecord {
    Null,
    Undefined,
    Integer(i64),
    Float(u64),
    Aggregate(Vec<ConstantId>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Operand {
    Shared,
    Function(FunctionId),
    Constant(ConstantId),
    Local(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum MetadataRecord {
    String(String),
    Value(TypeId, Operand),
    Node(Vec<Option<MetadataId>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Effects {
    Pure,
    Reads,
    Writes,
    Synchronizes,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Declaration {
    pub(super) name: String,
    pub(super) ty: TypeId,
    pub(super) effects: Effects,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Literal(u64),
    Relative(Operand),
    Signed(Operand),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub(super) code: u32,
    pub(super) fields: std::ops::Range<usize>,
    pub(super) defines: bool,
}

#[derive(Debug, Default)]
pub(super) struct Body {
    pub(super) blocks: u32,
    pub(super) records: Vec<Record>,
    pub(super) fields: Vec<Field>,
    pub(super) locals: u32,
}

impl Body {
    pub(super) fn push(&mut self, code: u32, fields: impl IntoIterator<Item = Field>) {
        self.append(code, fields, false);
    }

    pub(super) fn define(&mut self, code: u32, fields: impl IntoIterator<Item = Field>) -> Operand {
        self.append(code, fields, true);
        self.locals += 1;
        Operand::Local(self.locals - 1)
    }

    fn append(&mut self, code: u32, fields: impl IntoIterator<Item = Field>, defines: bool) {
        let start = self.fields.len();
        self.fields.extend(fields);
        self.records.push(Record {
            code,
            fields: start..self.fields.len(),
            defines,
        });
    }
}

#[derive(Debug)]
pub(super) struct Interner<T> {
    items: Vec<T>,
    index: HashMap<T, u32>,
}

impl<T> Default for Interner<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<T: Clone + Eq + Hash> Interner<T> {
    fn intern(&mut self, item: T) -> u32 {
        if let Some(&id) = self.index.get(&item) {
            return id;
        }
        let id = self.items.len() as u32;
        self.items.push(item.clone());
        self.index.insert(item, id);
        id
    }

    pub(super) fn items(&self) -> &[T] {
        &self.items
    }
}

#[derive(Debug)]
pub(super) struct SharedMemory {
    pub(super) ty: TypeId,
    pub(super) initial: ConstantId,
}

#[derive(Debug, Default)]
pub(super) struct Module {
    pub(super) types: Interner<TypeRecord>,
    pub(super) constants: Interner<(TypeId, ConstantRecord)>,
    pub(super) functions: Interner<Declaration>,
    pub(super) metadata: Interner<MetadataRecord>,
    pub(super) named: Vec<(&'static str, Vec<MetadataId>)>,
    pub(super) shared: Option<SharedMemory>,
    pub(super) entry_attributes: Vec<(&'static str, &'static str)>,
    pub(super) native_half: bool,
    pub(super) body: Body,
}

impl Module {
    pub(super) fn ty(&mut self, record: TypeRecord) -> TypeId {
        TypeId(self.types.intern(record))
    }

    pub(super) fn integer_type(&mut self, bits: u32) -> TypeId {
        self.ty(TypeRecord::Integer(bits))
    }

    pub(super) fn structure(&mut self, name: impl Into<String>, fields: Vec<TypeId>) -> TypeId {
        self.ty(TypeRecord::Struct {
            name: name.into(),
            fields,
        })
    }

    pub(super) fn pointer(&mut self, target: TypeId, space: u32) -> TypeId {
        self.ty(TypeRecord::Pointer { target, space })
    }

    pub(super) fn constant(&mut self, ty: TypeId, record: ConstantRecord) -> ConstantId {
        ConstantId(self.constants.intern((ty, record)))
    }

    pub(super) fn integer(&mut self, bits: u32, value: i64) -> ConstantId {
        let ty = self.integer_type(bits);
        let shift = 64 - bits;
        self.constant(ty, ConstantRecord::Integer(value << shift >> shift))
    }

    pub(super) fn undefined(&mut self, ty: TypeId) -> ConstantId {
        self.constant(ty, ConstantRecord::Undefined)
    }

    pub(super) fn function(
        &mut self,
        name: String,
        result: TypeId,
        parameters: Vec<TypeId>,
        effects: Effects,
    ) -> (FunctionId, TypeId) {
        let ty = self.ty(TypeRecord::Function { result, parameters });
        let id = FunctionId(self.functions.intern(Declaration { name, ty, effects }));
        (id, ty)
    }

    pub(super) fn text(&mut self, value: &str) -> MetadataId {
        self.describe(MetadataRecord::String(value.to_owned()))
    }

    pub(super) fn number(&mut self, bits: u32, value: i64) -> MetadataId {
        let ty = self.integer_type(bits);
        let constant = self.integer(bits, value);
        self.describe(MetadataRecord::Value(ty, Operand::Constant(constant)))
    }

    pub(super) fn node(
        &mut self,
        items: impl IntoIterator<Item = Option<MetadataId>>,
    ) -> MetadataId {
        self.describe(MetadataRecord::Node(items.into_iter().collect()))
    }

    pub(super) fn numbers(&mut self, values: &[i64]) -> MetadataId {
        let items: Vec<_> = values
            .iter()
            .map(|&value| Some(self.number(32, value)))
            .collect();
        self.node(items)
    }

    pub(super) fn describe(&mut self, record: MetadataRecord) -> MetadataId {
        MetadataId(self.metadata.intern(record))
    }
}
