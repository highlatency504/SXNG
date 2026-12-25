use crate::{Error, build::INSTANCE_SIZE};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Instance {
    pub transform: [f32; 12],
    pub id_and_mask: u32,
    pub contribution_and_flags: u32,
    pub structure: u64,
}

const _: () = assert!(size_of::<Instance>() as u64 == INSTANCE_SIZE);

const LOW_24: u32 = 0x00ff_ffff;

impl Instance {
    pub fn new(
        transform: [f32; 12],
        id: u32,
        mask: u8,
        contribution: u32,
        flags: u8,
        structure: u64,
    ) -> Self {
        Self {
            transform,
            id_and_mask: (id & LOW_24) | (mask as u32) << 24,
            contribution_and_flags: (contribution & LOW_24) | (flags as u32) << 24,
            structure,
        }
    }

    pub fn id(&self) -> u32 {
        self.id_and_mask & LOW_24
    }

    pub fn mask(&self) -> u8 {
        (self.id_and_mask >> 24) as u8
    }

    pub fn set_mask(&mut self, mask: u8) {
        self.id_and_mask = self.id() | (mask as u32) << 24;
    }

    pub fn contribution(&self) -> u32 {
        self.contribution_and_flags & LOW_24
    }

    pub fn flags(&self) -> u8 {
        (self.contribution_and_flags >> 24) as u8
    }

    pub fn read(bytes: &[u8]) -> Result<Vec<Self>, Error> {
        if !(bytes.len() as u64).is_multiple_of(INSTANCE_SIZE) {
            return Err(Error::Invalid("instance description length"));
        }
        Ok(bytes
            .as_chunks::<{ INSTANCE_SIZE as usize }>()
            .0
            .iter()
            .map(|chunk| {
                let word = |index: usize| {
                    u32::from_le_bytes(chunk[index * 4..index * 4 + 4].try_into().unwrap())
                };
                let mut transform = [0.0; 12];
                for (index, value) in transform.iter_mut().enumerate() {
                    *value = f32::from_bits(word(index));
                }
                Self {
                    transform,
                    id_and_mask: word(12),
                    contribution_and_flags: word(13),
                    structure: u64::from_le_bytes(chunk[56..64].try_into().unwrap()),
                }
            })
            .collect())
    }

    pub fn write(instances: &[Self]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(instances.len() * INSTANCE_SIZE as usize);
        for instance in instances {
            for value in instance.transform {
                bytes.extend_from_slice(&value.to_bits().to_le_bytes());
            }
            bytes.extend_from_slice(&instance.id_and_mask.to_le_bytes());
            bytes.extend_from_slice(&instance.contribution_and_flags.to_le_bytes());
            bytes.extend_from_slice(&instance.structure.to_le_bytes());
        }
        bytes
    }
}
