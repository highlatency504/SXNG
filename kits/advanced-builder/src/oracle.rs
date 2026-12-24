use sxng_raytracing::{
    Error,
    build::{Boxes, Build, Geometry, Level, Shape, Strided, Triangles},
};

pub struct Format {
    pub code: u32,
    pub component: u64,
    pub read: u64,
    pub extended: bool,
}

const fn format(code: u32, component: u64, read: u64, extended: bool) -> Format {
    Format {
        code,
        component,
        read,
        extended,
    }
}

pub const FORMATS: [Format; 13] = [
    format(6, 4, 12, false),
    format(10, 2, 6, false),
    format(11, 2, 6, true),
    format(13, 2, 6, false),
    format(16, 4, 8, false),
    format(24, 4, 4, true),
    format(28, 1, 3, true),
    format(31, 1, 3, true),
    format(34, 2, 4, false),
    format(35, 2, 4, true),
    format(37, 2, 4, false),
    format(49, 1, 2, true),
    format(51, 1, 2, true),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Unsupported,
    Invalid,
    Misaligned,
    Limit,
}

pub fn class(error: &Error) -> Option<Class> {
    match error {
        Error::Unsupported(_) => Some(Class::Unsupported),
        Error::Invalid(_) => Some(Class::Invalid),
        Error::Misaligned { .. } => Some(Class::Misaligned),
        Error::Limit { .. } => Some(Class::Limit),
        _ => None,
    }
}

#[derive(Default)]
struct Rules {
    broken: Vec<Class>,
}

impl Rules {
    fn when(&mut self, broken: bool, class: Class) {
        if broken && !self.broken.contains(&class) {
            self.broken.push(class);
        }
    }
}

pub fn broken_rules(build: &Build, extended: bool, addresses: bool) -> Vec<Class> {
    let mut rules = Rules::default();
    rules.when(build.flags >> 6 != 0, Class::Unsupported);
    rules.when(build.flags & 0xc == 0xc, Class::Invalid);
    match &build.level {
        Level::Top { count, instances } => {
            rules.when(*count > 1 << 24, Class::Limit);
            rules.when(addresses && *count > 0 && *instances == 0, Class::Invalid);
            rules.when(
                addresses && !instances.is_multiple_of(16),
                Class::Misaligned,
            );
        }
        Level::Bottom(geometries) => {
            let boxes = geometries
                .iter()
                .filter(|geometry| matches!(geometry.shape, Shape::Boxes(_)))
                .count();
            rules.when(boxes != 0 && boxes != geometries.len(), Class::Invalid);
            let mut primitives = 0_u128;
            for geometry in geometries {
                rules.when(geometry.flags >> 2 != 0, Class::Unsupported);
                primitives += match &geometry.shape {
                    Shape::Triangles(triangles) => {
                        triangle_rules(&mut rules, triangles, extended, addresses)
                    }
                    Shape::Boxes(boxes) => box_rules(&mut rules, boxes, addresses),
                };
            }
            rules.when(primitives > 1 << 29, Class::Limit);
        }
    }
    rules.broken
}

fn triangle_rules(
    rules: &mut Rules,
    triangles: &Triangles,
    extended: bool,
    addresses: bool,
) -> u128 {
    let format = FORMATS
        .iter()
        .find(|format| format.code == triangles.vertex_format);
    let index = match triangles.index_format {
        0 => None,
        57 => Some(2),
        42 => Some(4),
        _ => {
            rules.when(true, Class::Invalid);
            None
        }
    };
    let counted = if triangles.index_format == 0 {
        rules.when(
            triangles.index_count != 0 || triangles.indices != 0,
            Class::Invalid,
        );
        triangles.vertex_count
    } else {
        rules.when(
            triangles.index_count > 0 && triangles.vertex_count == 0,
            Class::Invalid,
        );
        triangles.index_count
    };
    rules.when(!counted.is_multiple_of(3), Class::Invalid);
    if addresses {
        rules.when(
            index.is_some() && triangles.index_count > 0 && triangles.indices == 0,
            Class::Invalid,
        );
        rules.when(
            index.is_some_and(|size| !triangles.indices.is_multiple_of(size)),
            Class::Misaligned,
        );
        rules.when(
            triangles.vertex_count > 0 && triangles.vertices.address == 0,
            Class::Invalid,
        );
        rules.when(!triangles.transform.is_multiple_of(16), Class::Misaligned);
    }
    match format {
        None => rules.when(true, Class::Invalid),
        Some(format) => {
            rules.when(format.extended && !extended, Class::Unsupported);
            rules.when(
                !triangles.vertices.stride.is_multiple_of(format.component),
                Class::Misaligned,
            );
            rules.when(
                addresses && !triangles.vertices.address.is_multiple_of(format.component),
                Class::Misaligned,
            );
        }
    }
    counted as u128 / 3
}

fn box_rules(rules: &mut Rules, boxes: &Boxes, addresses: bool) -> u128 {
    rules.when(boxes.count > 1 << 29, Class::Limit);
    rules.when(!boxes.boxes.stride.is_multiple_of(8), Class::Misaligned);
    if addresses {
        rules.when(boxes.count > 0 && boxes.boxes.address == 0, Class::Invalid);
        rules.when(!boxes.boxes.address.is_multiple_of(8), Class::Misaligned);
    }
    boxes.count as u128
}

pub fn reads(build: &Build) -> Vec<(u64, u128)> {
    let Level::Bottom(geometries) = &build.level else {
        return Vec::new();
    };
    let mut reads = Vec::new();
    let extent =
        |count: u64, stride: u64, read: u64| (count as u128 - 1) * stride as u128 + read as u128;
    for Geometry { shape, .. } in geometries {
        match shape {
            Shape::Triangles(triangles) => {
                if triangles.transform != 0 {
                    reads.push((triangles.transform, 48));
                }
                if triangles.index_count > 0 {
                    let size = if triangles.index_format == 57 { 2 } else { 4 };
                    reads.push((triangles.indices, triangles.index_count as u128 * size));
                }
                if triangles.vertex_count > 0 {
                    let read = FORMATS
                        .iter()
                        .find(|format| format.code == triangles.vertex_format)
                        .map_or(0, |format| format.read);
                    let Strided { address, stride } = triangles.vertices;
                    reads.push((address, extent(triangles.vertex_count as u64, stride, read)));
                }
            }
            Shape::Boxes(boxes) => {
                if boxes.count > 0 {
                    let Strided { address, stride } = boxes.boxes;
                    reads.push((address, extent(boxes.count, stride, 24)));
                }
            }
        }
    }
    reads
}
