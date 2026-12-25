use crate::shader::{Analysis, Element, Operation, Shader};

#[derive(Debug, Default)]
pub(super) struct Usage {
    pub(super) inputs: Vec<u8>,
    pub(super) outputs: Vec<u8>,
}

impl Usage {
    pub(super) fn new(shader: &Shader, analysis: &Analysis) -> Self {
        let mut usage = Self {
            inputs: vec![0; shader.inputs.len()],
            outputs: vec![0; shader.outputs.len()],
        };
        for operation in analysis.operations(shader) {
            match operation {
                Operation::LoadInput { element, column } => {
                    usage.inputs[*element as usize] |= 1 << column;
                }
                Operation::StoreOutput {
                    element, column, ..
                } => usage.outputs[*element as usize] |= 1 << column,
                _ => {}
            }
        }
        usage
    }
}

pub(super) fn scalars(elements: &[Element]) -> u32 {
    elements
        .iter()
        .filter_map(|element| {
            element.register.map(|register| {
                u32::from(register.row) * 4 + u32::from(register.column + element.columns)
            })
        })
        .max()
        .unwrap_or(0)
}

pub(super) fn vectors(elements: &[Element]) -> u32 {
    scalars(elements).div_ceil(4)
}

pub(super) fn mask(elements: &[Element]) -> Vec<u32> {
    let mut mask = vec![0; scalars(elements).div_ceil(32) as usize];
    for element in elements {
        if let Some(register) = element.register {
            let first = u32::from(register.row) * 4 + u32::from(register.column);
            for scalar in first..first + u32::from(element.columns) {
                mask[scalar as usize / 32] |= 1 << (scalar % 32);
            }
        }
    }
    mask
}
