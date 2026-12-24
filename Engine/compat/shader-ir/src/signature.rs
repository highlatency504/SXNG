use crate::container::Part;
use crate::enumeration::enumeration;
use crate::error::{Error, ErrorKind};

const HEADER_SIZE: usize = 8;
const ELEMENT_SIZE: usize = 32;
const UNALLOCATED: u32 = u32::MAX;

enumeration!(SystemValue {
    None = 0,
    Position = 1,
    ClipDistance = 2,
    CullDistance = 3,
    RenderTargetArrayIndex = 4,
    ViewportArrayIndex = 5,
    VertexId = 6,
    PrimitiveId = 7,
    InstanceId = 8,
    IsFrontFace = 9,
    SampleIndex = 10,
    QuadEdgeTessellation = 11,
    QuadInsideTessellation = 12,
    TriangleEdgeTessellation = 13,
    TriangleInsideTessellation = 14,
    LineDetailTessellation = 15,
    LineDensityTessellation = 16,
    Barycentrics = 23,
    ShadingRate = 24,
    CullPrimitive = 25,
    Target = 64,
    Depth = 65,
    Coverage = 66,
    DepthGreaterEqual = 67,
    DepthLessEqual = 68,
    StencilReference = 69,
    InnerCoverage = 70,
});

enumeration!(ComponentType {
    Unknown = 0,
    Uint32 = 1,
    Sint32 = 2,
    Float32 = 3,
    Uint16 = 4,
    Sint16 = 5,
    Float16 = 6,
    Uint64 = 7,
    Sint64 = 8,
    Float64 = 9,
});

enumeration!(MinimumPrecision {
    Default = 0,
    Float16 = 1,
    Float10 = 2,
    Sint16 = 4,
    Uint16 = 5,
    Any16 = 0xf0,
    Any10 = 0xf1,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element<'a> {
    pub name: &'a str,
    pub index: u32,
    pub stream: u8,
    pub system_value: SystemValue,
    pub component_type: ComponentType,
    pub precision: MinimumPrecision,
    pub register: Option<u32>,
    pub mask: u8,
    pub usage_mask: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signature<'a> {
    elements: Vec<Element<'a>>,
}

impl<'a> Signature<'a> {
    pub fn parse(part: &Part<'a>) -> Result<Self, Error> {
        let reader = part.reader();
        let count = reader.u32(0)? as usize;
        let start = reader.u32(4)? as usize;
        if start < HEADER_SIZE {
            return Err(reader.error(4, ErrorKind::InvalidSize(start)));
        }
        reader.records(start, count, ELEMENT_SIZE)?;
        let strings = start + count * ELEMENT_SIZE;
        let mut elements = Vec::with_capacity(count);
        let mut previous = 0;
        for index in 0..count {
            let at = start + index * ELEMENT_SIZE;
            let field = |offset: usize| reader.u32(at + offset);
            let invalid = |offset: usize, code: u32| {
                reader.error(at + offset, ErrorKind::InvalidEnumeration(code))
            };
            let stream = field(0)?;
            if stream > 3 || stream < previous {
                return Err(reader.error(at, ErrorKind::InvalidIndex(stream)));
            }
            previous = stream;
            let name_at = field(4)? as usize;
            if name_at < HEADER_SIZE || (start..strings).contains(&name_at) {
                return Err(reader.error(at + 4, ErrorKind::InvalidString));
            }
            let name = reader.string(part.data, name_at, at + 4)?;
            let (system, component, precision) = (field(12)?, field(16)?, field(28)?);
            let register = field(20)?;
            let masks: [u8; 2] = reader.array(at + 24)?;
            if masks[0] > 0xf || masks[1] > 0xf {
                return Err(reader.error(at + 24, ErrorKind::ReservedBits));
            }
            elements.push(Element {
                name,
                index: field(8)?,
                stream: stream as u8,
                system_value: SystemValue::from_code(system).ok_or_else(|| invalid(12, system))?,
                component_type: ComponentType::from_code(component)
                    .ok_or_else(|| invalid(16, component))?,
                precision: MinimumPrecision::from_code(precision)
                    .ok_or_else(|| invalid(28, precision))?,
                register: (register != UNALLOCATED).then_some(register),
                mask: masks[0],
                usage_mask: masks[1],
            });
        }
        Ok(Self { elements })
    }

    pub fn elements(&self) -> &[Element<'a>] {
        &self.elements
    }

    pub fn find(&self, name: &str, index: u32) -> Option<&Element<'a>> {
        self.elements
            .iter()
            .find(|element| element.index == index && element.name.eq_ignore_ascii_case(name))
    }
}
