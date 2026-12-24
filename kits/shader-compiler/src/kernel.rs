use shader_compiler::shader::{
    Access, Axis, Binary, BufferLayout, Builtin, Conversion, Operation, Resource, ResourceAccess,
    ResourceId, ResourceKind, Stage, Terminator, Type, Value,
};
use shader_compiler::{Builder, Error, Options};

pub type Built<T = Value> = Result<T, Error>;

pub const COLUMNS: u32 = 64;
pub const CONSTANT_ROWS: u32 = 4;

pub const RAW: BufferLayout = BufferLayout::Raw;
pub const WRITE: Access = Access::Write { coherent: false };

pub struct Kernel {
    pub b: Builder,
    pub input: ResourceId,
    pub output: ResourceId,
    pub constants: ResourceId,
    pub thread: Value,
    column: u32,
}

pub fn bindings(b: &mut Builder) -> (ResourceId, ResourceId, ResourceId) {
    let mut bind = |kind| {
        b.resource(Resource {
            kind,
            space: 0,
            register: 0,
            count: Some(1),
        })
    };
    let input = bind(ResourceKind::Buffer {
        layout: RAW,
        access: Access::Read,
    });
    let output = bind(ResourceKind::Buffer {
        layout: RAW,
        access: WRITE,
    });
    let constants = bind(ResourceKind::ConstantBuffer {
        rows: CONSTANT_ROWS,
    });
    (input, output, constants)
}

impl Kernel {
    pub fn new(threads: u32) -> Built<Self> {
        let mut b = Builder::new(Stage::Compute {
            thread_group: [threads, 1, 1],
        });
        let (input, output, constants) = bindings(&mut b);
        let thread = b.value(Operation::Builtin(Builtin::ThreadId(Axis::X)))?;
        Ok(Self {
            b,
            input,
            output,
            constants,
            thread,
            column: 0,
        })
    }

    pub fn access(&mut self, resource: ResourceId) -> ResourceAccess {
        access(&mut self.b, resource)
    }

    pub fn number(&mut self, value: u32) -> Value {
        self.b.integer(value)
    }

    pub fn add(&mut self, left: Value, right: u32) -> Built {
        let right = self.b.integer(right);
        self.b.binary(Binary::Add, left, right)
    }

    pub fn scale(&mut self, value: Value, factor: u32) -> Built {
        let factor = self.b.integer(factor);
        self.b.binary(Binary::Multiply, value, factor)
    }

    pub fn load(&mut self, word: Value) -> Built {
        let address = self.scale(word, 4)?;
        let buffer = self.access(self.input);
        self.b.value(Operation::LoadBuffer {
            buffer,
            address: vec![address],
            ty: Type::I32,
            count: 1,
        })
    }

    pub fn operand(&mut self, index: u32, stride: u32) -> Built {
        let row = self.scale(self.thread, stride)?;
        let word = self.add(row, index)?;
        self.load(word)
    }

    pub fn store(&mut self, word: Value, value: Value) -> Built<()> {
        let value = word_of(&mut self.b, value)?;
        let address = self.scale(word, 4)?;
        let buffer = self.access(self.output);
        self.b
            .emit(Operation::StoreBuffer {
                buffer,
                address: vec![address],
                values: vec![value],
            })
            .map(|_| ())
    }

    pub fn write(&mut self, value: Value) -> Built<()> {
        let row = self.scale(self.thread, COLUMNS)?;
        let word = self.add(row, self.column)?;
        self.column += 1;
        self.store(word, value)
    }

    pub fn finish(mut self, options: &Options) -> Built<Vec<u8>> {
        self.b.terminate(Terminator::Return);
        shader_compiler::compile(&self.b.finish(), options)
    }
}

pub fn access(b: &mut Builder, resource: ResourceId) -> ResourceAccess {
    ResourceAccess {
        resource,
        index: b.integer(0),
        non_uniform: false,
    }
}

pub fn word_of(b: &mut Builder, value: Value) -> Built {
    match b.ty(value)? {
        Type::I32 => Ok(value),
        Type::F32 => b.convert(Conversion::Bitcast, value, Type::I32),
        Type::Bool | Type::I16 => b.convert(Conversion::ZeroExtend, value, Type::I32),
        Type::I64 => b.convert(Conversion::Truncate, value, Type::I32),
        Type::F16 => {
            let bits = b.convert(Conversion::Bitcast, value, Type::I16)?;
            b.convert(Conversion::ZeroExtend, bits, Type::I32)
        }
        Type::F64 => {
            let narrow = b.convert(Conversion::FloatTruncate, value, Type::F32)?;
            b.convert(Conversion::Bitcast, narrow, Type::I32)
        }
    }
}

pub fn float(b: &mut Builder, value: Value) -> Built {
    b.convert(Conversion::Bitcast, value, Type::F32)
}
