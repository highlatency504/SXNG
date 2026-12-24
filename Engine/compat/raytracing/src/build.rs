use crate::{
    Error,
    capability::{Feature, Support},
};

pub const STRUCTURE_ALIGNMENT: u64 = 256;
pub const SCRATCH_ALIGNMENT: u64 = 256;
pub const INSTANCE_ALIGNMENT: u64 = 16;
pub const INSTANCE_SIZE: u64 = 64;
pub const TRANSFORM_ALIGNMENT: u64 = 16;
pub const TRANSFORM_SIZE: u64 = 48;
pub const BOX_SIZE: u64 = 24;
pub const BOX_ALIGNMENT: u64 = 8;
pub const PLACEHOLDER: u64 = 0x1_0000;
pub const MAX_INSTANCES: u64 = 1 << 24;
pub const MAX_GEOMETRIES: u64 = 1 << 24;
pub const MAX_PRIMITIVES: u64 = 1 << 29;

pub mod flags {
    pub const ALLOW_UPDATE: u32 = 0x1;
    pub const ALLOW_COMPACTION: u32 = 0x2;
    pub const PREFER_FAST_TRACE: u32 = 0x4;
    pub const PREFER_FAST_BUILD: u32 = 0x8;
    pub const MINIMIZE_MEMORY: u32 = 0x10;
    pub const PERFORM_UPDATE: u32 = 0x20;
    pub const BUILD: u32 = 0x3f;
    pub const OPAQUE: u32 = 0x1;
    pub const NO_DUPLICATE_ANY_HIT: u32 = 0x2;
    pub const GEOMETRY: u32 = 0x3;
}

pub mod format {
    pub const UNKNOWN: u32 = 0;
    pub const R32G32B32_FLOAT: u32 = 6;
    pub const R16G16B16A16_FLOAT: u32 = 10;
    pub const R16G16B16A16_UNORM: u32 = 11;
    pub const R16G16B16A16_SNORM: u32 = 13;
    pub const R32G32_FLOAT: u32 = 16;
    pub const R10G10B10A2_UNORM: u32 = 24;
    pub const R8G8B8A8_UNORM: u32 = 28;
    pub const R8G8B8A8_SNORM: u32 = 31;
    pub const R16G16_FLOAT: u32 = 34;
    pub const R16G16_UNORM: u32 = 35;
    pub const R16G16_SNORM: u32 = 37;
    pub const R32_UINT: u32 = 42;
    pub const R8G8_UNORM: u32 = 49;
    pub const R8G8_SNORM: u32 = 51;
    pub const R16_UINT: u32 = 57;
}

pub trait AddressSpace {
    fn translate(&self, address: u64, length: u64) -> Option<u64>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strided {
    pub address: u64,
    pub stride: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Triangles {
    pub transform: u64,
    pub index_format: u32,
    pub index_count: u32,
    pub indices: u64,
    pub vertex_format: u32,
    pub vertex_count: u32,
    pub vertices: Strided,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boxes {
    pub count: u64,
    pub boxes: Strided,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Triangles(Triangles),
    Boxes(Boxes),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub flags: u32,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Bottom(Vec<Geometry>),
    Top { count: u32, instances: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bottom,
    Top,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    pub flags: u32,
    pub level: Level,
}

struct VertexFormat {
    component: u64,
    element: u64,
    feature: Feature,
}

fn vertex_format(format: u32) -> Option<VertexFormat> {
    let (component, element, feature) = match format {
        format::R32G32_FLOAT => (4, 8, Feature::Structures),
        format::R32G32B32_FLOAT => (4, 12, Feature::Structures),
        format::R16G16_FLOAT | format::R16G16_SNORM => (2, 4, Feature::Structures),
        format::R16G16B16A16_FLOAT | format::R16G16B16A16_SNORM => (2, 6, Feature::Structures),
        format::R16G16B16A16_UNORM => (2, 6, Feature::ExtendedVertexFormats),
        format::R16G16_UNORM => (2, 4, Feature::ExtendedVertexFormats),
        format::R10G10B10A2_UNORM => (4, 4, Feature::ExtendedVertexFormats),
        format::R8G8B8A8_UNORM | format::R8G8B8A8_SNORM => (1, 3, Feature::ExtendedVertexFormats),
        format::R8G8_UNORM | format::R8G8_SNORM => (1, 2, Feature::ExtendedVertexFormats),
        _ => return None,
    };
    Some(VertexFormat {
        component,
        element,
        feature,
    })
}

fn index_size(format: u32) -> Result<Option<u64>, Error> {
    match format {
        format::UNKNOWN => Ok(None),
        format::R16_UINT => Ok(Some(2)),
        format::R32_UINT => Ok(Some(4)),
        _ => Err(Error::Invalid("index format")),
    }
}

fn aligned(field: &'static str, address: u64, alignment: u64) -> Result<(), Error> {
    if address.is_multiple_of(alignment) {
        Ok(())
    } else {
        Err(Error::Misaligned { field, alignment })
    }
}

fn span(count: u64, stride: u64, element: u64) -> Result<u64, Error> {
    count
        .checked_sub(1)
        .and_then(|last| last.checked_mul(stride))
        .and_then(|offset| offset.checked_add(element))
        .ok_or(Error::Invalid("geometry extent"))
}

fn placeholder(present: bool) -> u64 {
    if present { PLACEHOLDER } else { 0 }
}

impl Triangles {
    fn primitives(&self) -> u64 {
        if self.index_format == format::UNKNOWN {
            self.vertex_count as u64 / 3
        } else {
            self.index_count as u64 / 3
        }
    }

    fn validate_layout(&self, support: &Support) -> Result<(), Error> {
        let vertex = vertex_format(self.vertex_format).ok_or(Error::Invalid("vertex format"))?;
        support.require(vertex.feature)?;
        match index_size(self.index_format)? {
            None => {
                if self.index_count != 0 || self.indices != 0 {
                    return Err(Error::Invalid("index data without an index format"));
                }
                if !self.vertex_count.is_multiple_of(3) {
                    return Err(Error::Invalid("vertex count that is not a multiple of 3"));
                }
            }
            Some(_) => {
                if !self.index_count.is_multiple_of(3) {
                    return Err(Error::Invalid("index count that is not a multiple of 3"));
                }
                if self.index_count > 0 && self.vertex_count == 0 {
                    return Err(Error::Invalid(
                        "indexed geometry without index or vertex data",
                    ));
                }
            }
        }
        aligned("vertex stride", self.vertices.stride, vertex.component)
    }

    fn validate_addresses(&self) -> Result<(), Error> {
        let vertex = vertex_format(self.vertex_format).ok_or(Error::Invalid("vertex format"))?;
        if let Some(size) = index_size(self.index_format)? {
            if self.index_count > 0 && self.indices == 0 {
                return Err(Error::Invalid(
                    "indexed geometry without index or vertex data",
                ));
            }
            aligned("index buffer", self.indices, size)?;
        }
        if self.vertex_count > 0 && self.vertices.address == 0 {
            return Err(Error::Invalid("vertex buffer address"));
        }
        aligned("vertex buffer", self.vertices.address, vertex.component)?;
        aligned("transform", self.transform, TRANSFORM_ALIGNMENT)
    }

    fn with_placeholders(&self) -> Self {
        let mut sized = *self;
        sized.transform = placeholder(self.transform != 0);
        sized.indices = placeholder(self.index_format != format::UNKNOWN);
        sized.vertices.address = placeholder(self.vertex_count > 0);
        sized
    }

    fn resolve(&self, space: &dyn AddressSpace) -> Result<Self, Error> {
        let mut resolved = *self;
        if self.transform != 0 {
            resolved.transform = translate(space, "transform", self.transform, TRANSFORM_SIZE)?;
        }
        if let Some(size) = index_size(self.index_format)?
            && self.index_count > 0
        {
            resolved.indices = translate(
                space,
                "index buffer",
                self.indices,
                self.index_count as u64 * size,
            )?;
        }
        if self.vertex_count > 0 {
            let element = vertex_format(self.vertex_format)
                .ok_or(Error::Invalid("vertex format"))?
                .element;
            let length = span(self.vertex_count as u64, self.vertices.stride, element)?;
            resolved.vertices.address =
                translate(space, "vertex buffer", self.vertices.address, length)?;
        }
        Ok(resolved)
    }
}

impl Boxes {
    fn validate_layout(&self) -> Result<(), Error> {
        if self.count > MAX_PRIMITIVES {
            return Err(Error::Limit {
                field: "box count",
                maximum: MAX_PRIMITIVES,
            });
        }
        aligned("box stride", self.boxes.stride, BOX_ALIGNMENT)
    }

    fn validate_addresses(&self) -> Result<(), Error> {
        if self.count > 0 && self.boxes.address == 0 {
            return Err(Error::Invalid("box buffer address"));
        }
        aligned("box buffer", self.boxes.address, BOX_ALIGNMENT)
    }

    fn with_placeholders(&self) -> Self {
        let mut sized = *self;
        sized.boxes.address = placeholder(self.count > 0);
        sized
    }

    fn resolve(&self, space: &dyn AddressSpace) -> Result<Self, Error> {
        let mut resolved = *self;
        if self.count > 0 {
            let length = span(self.count, self.boxes.stride, BOX_SIZE)?;
            resolved.boxes.address = translate(space, "box buffer", self.boxes.address, length)?;
        }
        Ok(resolved)
    }
}

fn translate(
    space: &dyn AddressSpace,
    field: &'static str,
    address: u64,
    length: u64,
) -> Result<u64, Error> {
    space
        .translate(address, length)
        .ok_or(Error::Unmapped { field, address })
}

impl Build {
    pub fn kind(&self) -> Kind {
        match self.level {
            Level::Bottom(_) => Kind::Bottom,
            Level::Top { .. } => Kind::Top,
        }
    }

    pub fn is_update(&self) -> bool {
        self.flags & flags::PERFORM_UPDATE != 0
    }

    pub fn primitives(&self) -> u64 {
        match &self.level {
            Level::Bottom(geometries) => geometries
                .iter()
                .map(|geometry| match &geometry.shape {
                    Shape::Triangles(triangles) => triangles.primitives(),
                    Shape::Boxes(boxes) => boxes.count,
                })
                .sum(),
            Level::Top { count, .. } => *count as u64,
        }
    }

    pub fn validate(&self, support: &Support) -> Result<(), Error> {
        self.validate_layout(support)?;
        match &self.level {
            Level::Top { count, instances } => {
                if *count > 0 && *instances == 0 {
                    return Err(Error::Invalid("instance description address"));
                }
                aligned("instance descriptions", *instances, INSTANCE_ALIGNMENT)
            }
            Level::Bottom(geometries) => geometries.iter().try_for_each(|geometry| match &geometry
                .shape
            {
                Shape::Triangles(triangles) => triangles.validate_addresses(),
                Shape::Boxes(boxes) => boxes.validate_addresses(),
            }),
        }
    }

    pub fn validate_layout(&self, support: &Support) -> Result<(), Error> {
        support.require(Feature::Structures)?;
        if self.flags & !flags::BUILD != 0 {
            return Err(Error::Unsupported("build flags"));
        }
        let fast = flags::PREFER_FAST_TRACE | flags::PREFER_FAST_BUILD;
        if self.flags & fast == fast {
            return Err(Error::Invalid(
                "build flags preferring both fast trace and fast build",
            ));
        }
        match &self.level {
            Level::Top { count, .. } => {
                if *count as u64 > MAX_INSTANCES {
                    return Err(Error::Limit {
                        field: "instance count",
                        maximum: MAX_INSTANCES,
                    });
                }
                Ok(())
            }
            Level::Bottom(geometries) => {
                if geometries.len() as u64 > MAX_GEOMETRIES {
                    return Err(Error::Limit {
                        field: "geometry count",
                        maximum: MAX_GEOMETRIES,
                    });
                }
                let triangles = geometries
                    .iter()
                    .filter(|geometry| matches!(geometry.shape, Shape::Triangles(_)))
                    .count();
                if triangles != 0 && triangles != geometries.len() {
                    return Err(Error::Invalid("bottom level mixing triangles and boxes"));
                }
                for geometry in geometries {
                    if geometry.flags & !flags::GEOMETRY != 0 {
                        return Err(Error::Unsupported("geometry flags"));
                    }
                    match &geometry.shape {
                        Shape::Triangles(triangles) => triangles.validate_layout(support)?,
                        Shape::Boxes(boxes) => boxes.validate_layout()?,
                    }
                }
                if self.primitives() > MAX_PRIMITIVES {
                    return Err(Error::Limit {
                        field: "primitive count",
                        maximum: MAX_PRIMITIVES,
                    });
                }
                Ok(())
            }
        }
    }

    pub fn resolve(&self, space: &dyn AddressSpace) -> Result<Self, Error> {
        let Level::Bottom(geometries) = &self.level else {
            return Ok(self.clone());
        };
        let geometries = geometries
            .iter()
            .map(|geometry| {
                let shape = match &geometry.shape {
                    Shape::Triangles(triangles) => Shape::Triangles(triangles.resolve(space)?),
                    Shape::Boxes(boxes) => Shape::Boxes(boxes.resolve(space)?),
                };
                Ok(Geometry {
                    flags: geometry.flags,
                    shape,
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            flags: self.flags,
            level: Level::Bottom(geometries),
        })
    }

    pub fn with_placeholders(&self) -> Self {
        let level = match &self.level {
            Level::Top { count, .. } => Level::Top {
                count: *count,
                instances: placeholder(*count > 0),
            },
            Level::Bottom(geometries) => Level::Bottom(
                geometries
                    .iter()
                    .map(|geometry| Geometry {
                        flags: geometry.flags,
                        shape: match &geometry.shape {
                            Shape::Triangles(triangles) => {
                                Shape::Triangles(triangles.with_placeholders())
                            }
                            Shape::Boxes(boxes) => Shape::Boxes(boxes.with_placeholders()),
                        },
                    })
                    .collect(),
            ),
        };
        Self {
            flags: self.flags,
            level,
        }
    }

    pub fn with_instances(&self, instances: u64) -> Self {
        match self.level {
            Level::Top { count, .. } => Self {
                flags: self.flags,
                level: Level::Top { count, instances },
            },
            Level::Bottom(_) => self.clone(),
        }
    }
}
