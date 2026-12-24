use shader_ir::FourCc;

pub const NONE: u32 = u32::MAX;

pub struct Element {
    pub name: &'static str,
    pub index: u32,
    pub stream: u32,
    pub system: u32,
    pub component: u32,
    pub register: u32,
    pub mask: u8,
    pub usage: u8,
}

pub struct Interface {
    pub name: &'static str,
    pub indices: &'static [u32],
    pub row: u8,
    pub columns: u8,
    pub semantic: u8,
    pub component: u8,
    pub interpolation: u8,
    pub dynamic: u8,
}

pub fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn container(parts: &[(FourCc, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"DXBC".to_vec();
    out.extend(0x10..0x20_u8);
    out.extend(1_u16.to_le_bytes());
    out.extend(0_u16.to_le_bytes());
    let table = 32 + parts.len() * 4;
    let size = table + parts.iter().map(|(_, data)| 8 + data.len()).sum::<usize>();
    out.extend(words(&[size as u32, parts.len() as u32]));
    let mut at = table;
    for (_, data) in parts {
        out.extend((at as u32).to_le_bytes());
        at += 8 + data.len();
    }
    for (name, data) in parts {
        out.extend(name.0);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
    }
    out
}

pub fn signature(elements: &[Element]) -> Vec<u8> {
    let mut strings: Vec<u8> = Vec::new();
    let base = 8 + elements.len() * 32;
    let mut out = words(&[elements.len() as u32, 8]);
    for element in elements {
        let name = base + strings.len();
        strings.extend(element.name.as_bytes());
        strings.push(0);
        out.extend(words(&[
            element.stream,
            name as u32,
            element.index,
            element.system,
            element.component,
            element.register,
            u32::from(element.mask) | u32::from(element.usage) << 8,
            0,
        ]));
    }
    out.extend(&strings);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

pub struct Pipeline {
    pub version: usize,
    pub stage: u8,
    pub state: [u8; 16],
    pub limits: (u32, u32),
    pub view: bool,
    pub vertices: u16,
    pub topology: u8,
    pub group: [u32; 3],
    pub entry: &'static str,
    pub bindings: Vec<[u32; 6]>,
    pub wide_bindings: bool,
    pub interfaces: [Vec<Interface>; 3],
}

impl Pipeline {
    pub fn new(version: usize, stage: u8) -> Self {
        Self {
            version,
            stage,
            state: [0; 16],
            limits: (0, NONE),
            view: false,
            vertices: 0,
            topology: 0,
            group: [0; 3],
            entry: "main",
            bindings: Vec::new(),
            wide_bindings: true,
            interfaces: [Vec::new(), Vec::new(), Vec::new()],
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut strings = vec![0_u8];
        let mut indices: Vec<u32> = Vec::new();
        let mut elements: Vec<u8> = Vec::new();
        let text = |strings: &mut Vec<u8>, value: &str| {
            let at = strings.len() as u32;
            strings.extend(value.as_bytes());
            strings.push(0);
            at
        };
        let entry = text(&mut strings, self.entry);
        for element in self.interfaces.iter().flatten() {
            let name = text(&mut strings, element.name);
            elements.extend(words(&[name, indices.len() as u32]));
            indices.extend(element.indices);
            elements.extend([
                element.indices.len() as u8,
                element.row,
                element.columns,
                element.semantic,
                element.component,
                element.interpolation,
                element.dynamic,
                0,
            ]);
        }
        strings.resize(strings.len().next_multiple_of(4), 0);

        let mut runtime = self.state.to_vec();
        runtime.extend(words(&[self.limits.0, self.limits.1]));
        runtime.extend([self.stage, u8::from(self.view)]);
        runtime.extend(self.vertices.to_le_bytes());
        if matches!(self.stage, 13) {
            runtime[27] = self.topology;
        }
        runtime.extend(self.interfaces.iter().map(|group| group.len() as u8));
        runtime.resize(36, 0);
        runtime.extend(words(&self.group));
        runtime.extend(entry.to_le_bytes());
        let size = [24, 36, 48, 52][self.version];
        let mut out = words(&[size as u32]);
        out.extend(&runtime[..size]);

        out.extend((self.bindings.len() as u32).to_le_bytes());
        if !self.bindings.is_empty() {
            let fields = if self.wide_bindings { 6 } else { 4 };
            out.extend((fields as u32 * 4).to_le_bytes());
            for binding in &self.bindings {
                out.extend(words(&binding[..fields]));
            }
        }
        if self.version > 0 {
            out.extend((strings.len() as u32).to_le_bytes());
            out.extend(&strings);
            out.extend((indices.len() as u32).to_le_bytes());
            out.extend(words(&indices));
            if !elements.is_empty() {
                out.extend(16_u32.to_le_bytes());
                out.extend(&elements);
            }
        }
        out
    }
}
