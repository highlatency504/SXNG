mod dxc;

use std::{
    collections::HashMap,
    ffi::CStr,
    fmt::Write,
    ptr, slice,
    sync::{Arc, Mutex, OnceLock},
};

use shader_ir::{
    container::{Container, FourCc},
    signature::{ComponentType, Signature, SystemValue},
};
use sxng_pipeline::Stage;
use windows::{
    Win32::Graphics::{
        Direct3D::{
            D3D_NAME_POSITION, D3D_REGISTER_COMPONENT_FLOAT32, D3D_REGISTER_COMPONENT_SINT32,
            D3D_REGISTER_COMPONENT_UINT32,
            Fxc::{D3DCompile, D3DReflect},
            ID3DBlob,
        },
        Direct3D12::{D3D12_SHADER_DESC, D3D12_SIGNATURE_PARAMETER_DESC, ID3D12ShaderReflection},
    },
    core::{Interface, s},
};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Component {
    Float,
    Int,
    Uint,
}

struct Field {
    semantic: String,
    semantic_index: u32,
    component: Component,
    width: u32,
    position: bool,
}

impl Field {
    fn new(
        name: &str,
        semantic_index: u32,
        component: Component,
        mask: u8,
        position: bool,
    ) -> Result<Self, i32> {
        let width = mask.count_ones();
        if !(1..=4).contains(&width)
            || name.is_empty()
            || name.len() > 64
            || !name.as_bytes()[0].is_ascii_alphabetic()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || name.eq_ignore_ascii_case("SV_PrimitiveID")
            || position && (component != Component::Float || width != 4)
        {
            return Err(E_NOTIMPL);
        }
        Ok(Self {
            semantic: name.to_owned(),
            semantic_index,
            component,
            width,
            position,
        })
    }

    fn kind(&self) -> &'static str {
        match self.component {
            Component::Float => "float",
            Component::Int => "int",
            Component::Uint => "uint",
        }
    }
}

fn fields_dxil(part: &shader_ir::container::Part<'_>) -> Result<Vec<Field>, i32> {
    let signature = Signature::parse(part).map_err(|_| E_INVALIDARG)?;
    if signature.elements().len() > 32 {
        return Err(E_NOTIMPL);
    }
    signature
        .elements()
        .iter()
        .map(|element| {
            if element.stream != 0 || element.register.is_none() {
                return Err(E_NOTIMPL);
            }
            let component = match element.component_type {
                ComponentType::Float32 => Component::Float,
                ComponentType::Sint32 => Component::Int,
                ComponentType::Uint32 => Component::Uint,
                _ => return Err(E_NOTIMPL),
            };
            Field::new(
                element.name,
                element.index,
                component,
                element.mask,
                element.system_value == SystemValue::Position,
            )
        })
        .collect()
}

fn fields_legacy(vertex: &[u8]) -> Result<Vec<Field>, i32> {
    let mut reflection = ptr::null_mut();
    unsafe {
        D3DReflect(
            vertex.as_ptr().cast(),
            vertex.len(),
            &ID3D12ShaderReflection::IID,
            &mut reflection,
        )
    }
    .map_err(|error| error.code().0)?;
    if reflection.is_null() {
        return Err(E_FAIL);
    }
    let reflection = unsafe { ID3D12ShaderReflection::from_raw(reflection) };
    let mut description = D3D12_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut description) }.map_err(|error| error.code().0)?;
    if description.OutputParameters > 32 {
        return Err(E_NOTIMPL);
    }
    (0..description.OutputParameters)
        .map(|index| {
            let mut parameter = D3D12_SIGNATURE_PARAMETER_DESC::default();
            unsafe { reflection.GetOutputParameterDesc(index, &mut parameter) }
                .map_err(|error| error.code().0)?;
            if parameter.Stream != 0 || parameter.SemanticName.is_null() {
                return Err(E_NOTIMPL);
            }
            let name = unsafe { CStr::from_ptr(parameter.SemanticName.as_ptr().cast()) }
                .to_str()
                .map_err(|_| E_INVALIDARG)?;
            let component = match parameter.ComponentType {
                D3D_REGISTER_COMPONENT_FLOAT32 => Component::Float,
                D3D_REGISTER_COMPONENT_SINT32 => Component::Int,
                D3D_REGISTER_COMPONENT_UINT32 => Component::Uint,
                _ => return Err(E_NOTIMPL),
            };
            Field::new(
                name,
                parameter.SemanticIndex,
                component,
                parameter.Mask,
                parameter.SystemValueType == D3D_NAME_POSITION,
            )
        })
        .collect()
}

fn source(fields: &[Field]) -> Result<String, i32> {
    let mut positions = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| field.position);
    let position = positions.next().ok_or(E_NOTIMPL)?.0;
    if positions.next().is_some() {
        return Err(E_NOTIMPL);
    }
    let mut source = String::from("struct Vertex {\n");
    for (index, field) in fields.iter().enumerate() {
        let qualifier = if field.component == Component::Float {
            ""
        } else {
            "nointerpolation "
        };
        let width = if field.width == 1 {
            String::new()
        } else {
            field.width.to_string()
        };
        writeln!(
            source,
            "{qualifier}{}{width} value{index} : {}{};",
            field.kind(),
            field.semantic,
            field.semantic_index
        )
        .map_err(|_| E_FAIL)?;
    }
    source.push_str(
        "} ;\nstruct Output { Vertex vertex; uint primitive : SV_PrimitiveID; };\n\
         [maxvertexcount(6)]\n\
         void main(triangle Vertex input[3], uint id : SV_PrimitiveID, inout TriangleStream<Output> stream) {\n",
    );
    writeln!(
        source,
        "float2 a = input[0].value{position}.xy / input[0].value{position}.w;\n\
         float2 b = input[1].value{position}.xy / input[1].value{position}.w;\n\
         float2 c = input[2].value{position}.xy / input[2].value{position}.w;\n\
         float ab = dot(a - b, a - b);\nfloat bc = dot(b - c, b - c);\nfloat ca = dot(c - a, c - a);\n\
         uint corner = ca >= ab && ca >= bc ? 1 : (ab >= bc ? 2 : 0);\n\
         uint first = (corner + 1) % 3;\nuint second = (corner + 2) % 3;\n\
         Vertex fourth = input[0];"
    ).map_err(|_| E_FAIL)?;
    for (index, field) in fields.iter().enumerate() {
        if field.component == Component::Float {
            writeln!(
                source,
                "fourth.value{index} = input[first].value{index} + input[second].value{index} - input[corner].value{index};"
            ).map_err(|_| E_FAIL)?;
        } else {
            writeln!(
                source, "input[1].value{index} = input[0].value{index};\ninput[2].value{index} = input[0].value{index};"
            ).map_err(|_| E_FAIL)?;
        }
    }
    source.push_str(
        "Output output;\noutput.primitive = id;\n\
         [unroll] for (uint vertex = 0; vertex < 3; ++vertex) { output.vertex = input[vertex]; stream.Append(output); }\n\
         stream.RestartStrip();\n\
         output.vertex = input[first]; stream.Append(output);\n\
         output.vertex = fourth; stream.Append(output);\n\
         output.vertex = input[second]; stream.Append(output);\n\
         stream.RestartStrip();\n}\n",
    );
    Ok(source)
}

const MAX_CACHED_LAYOUTS: usize = 64;
type GeometryCache = Mutex<HashMap<String, Arc<[u8]>>>;
static GEOMETRY_CACHE: [OnceLock<GeometryCache>; 2] = [const { OnceLock::new() }; 2];

pub(super) fn compile(stages: &[Stage<'_>]) -> Result<Arc<[u8]>, i32> {
    if stages.iter().any(|stage| !matches!(stage.kind, 1 | 2)) {
        return Err(E_NOTIMPL);
    }
    let vertex = stages
        .iter()
        .find(|stage| stage.kind == 1)
        .ok_or(E_INVALIDARG)?;
    let container = Container::parse(vertex.code).map_err(|_| E_INVALIDARG)?;
    let dxil = container
        .find(FourCc::BYTECODE)
        .map_err(|_| E_INVALIDARG)?
        .is_some();
    let source = if dxil {
        let signature = container
            .find(FourCc::OUTPUT_SIGNATURE)
            .map_err(|_| E_INVALIDARG)?
            .ok_or(E_INVALIDARG)?;
        source(&fields_dxil(&signature)?)?
    } else {
        source(&fields_legacy(vertex.code)?)?
    };
    let cache = GEOMETRY_CACHE[usize::from(dxil)].get_or_init(Default::default);
    if let Some(binary) = cache.lock().map_err(|_| E_FAIL)?.get(&source) {
        return Ok(binary.clone());
    }
    let binary = Arc::from(if dxil {
        dxc::compile(&source)?
    } else {
        compile_legacy(&source)?
    });
    let mut entries = cache.lock().map_err(|_| E_FAIL)?;
    if entries.len() < MAX_CACHED_LAYOUTS {
        entries.insert(source, Arc::clone(&binary));
    }
    Ok(binary)
}

fn compile_legacy(source: &str) -> Result<Vec<u8>, i32> {
    let mut shader: Option<ID3DBlob> = None;
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("sxng-rectangles.hlsl"),
            None,
            None,
            s!("main"),
            s!("gs_5_1"),
            0,
            0,
            &mut shader,
            None,
        )
    }
    .map_err(|error| error.code().0)?;
    let shader = shader.ok_or(E_FAIL)?;
    Ok(
        unsafe { slice::from_raw_parts(shader.GetBufferPointer().cast(), shader.GetBufferSize()) }
            .to_vec(),
    )
}
