use crate::{
    Error,
    build::{Kind, STRUCTURE_ALIGNMENT, flags},
    instance::Instance,
};
use std::{collections::BTreeMap, sync::Arc};

pub struct Allocation<B> {
    pub guest: u64,
    pub size: u64,
    pub host: u64,
    pub buffer: B,
}

impl<B> Allocation<B> {
    fn end(&self) -> u64 {
        self.guest + self.size
    }

    fn contains(&self, address: u64) -> bool {
        (self.guest..self.end()).contains(&address)
    }
}

pub type Holds<B> = Vec<Arc<Allocation<B>>>;

pub struct Structure<B> {
    pub kind: Kind,
    pub flags: u32,
    pub size: u64,
    pub host: u64,
    block: Arc<Allocation<B>>,
    holds: Arc<[Arc<Allocation<B>>]>,
}

impl<B> Clone for Structure<B> {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind,
            flags: self.flags,
            size: self.size,
            host: self.host,
            block: self.block.clone(),
            holds: self.holds.clone(),
        }
    }
}

pub struct Rewrite<B> {
    pub holds: Holds<B>,
    pub cleared: u32,
}

pub struct Registry<B> {
    blocks: BTreeMap<u64, Arc<Allocation<B>>>,
    structures: BTreeMap<u64, Structure<B>>,
    in_flight: Vec<(u64, Holds<B>)>,
}

impl<B> Default for Registry<B> {
    fn default() -> Self {
        Self {
            blocks: BTreeMap::new(),
            structures: BTreeMap::new(),
            in_flight: Vec::new(),
        }
    }
}

fn push_unique<B>(holds: &mut Holds<B>, allocation: &Arc<Allocation<B>>) {
    if !holds.iter().any(|held| Arc::ptr_eq(held, allocation)) {
        holds.push(allocation.clone());
    }
}

fn overlaps(first: u64, first_size: u64, second: u64, second_size: u64) -> bool {
    first < second.saturating_add(second_size) && second < first.saturating_add(first_size)
}

impl<B> Registry<B> {
    pub fn add_block(
        &mut self,
        guest: u64,
        size: u64,
        host: u64,
        buffer: B,
    ) -> Result<Arc<Allocation<B>>, Error> {
        if !guest.is_multiple_of(STRUCTURE_ALIGNMENT) || !host.is_multiple_of(STRUCTURE_ALIGNMENT) {
            return Err(Error::Misaligned {
                field: "structure block",
                alignment: STRUCTURE_ALIGNMENT,
            });
        }
        let end = guest
            .checked_add(size)
            .filter(|_| size > 0)
            .ok_or(Error::Invalid("structure block size"))?;
        if self
            .blocks
            .range(..end)
            .next_back()
            .is_some_and(|(_, block)| block.end() > guest)
        {
            return Err(Error::Overlap { address: guest });
        }
        let block = Arc::new(Allocation {
            guest,
            size,
            host,
            buffer,
        });
        self.blocks.insert(guest, block.clone());
        Ok(block)
    }

    fn block_at(&self, address: u64) -> Option<&Arc<Allocation<B>>> {
        self.blocks
            .range(..=address)
            .next_back()
            .map(|(_, block)| block)
            .filter(|block| block.contains(address))
    }

    pub fn place(&self, address: u64, required: u64) -> Result<(Arc<Allocation<B>>, u64), Error> {
        if !address.is_multiple_of(STRUCTURE_ALIGNMENT) {
            return Err(Error::Misaligned {
                field: "structure",
                alignment: STRUCTURE_ALIGNMENT,
            });
        }
        let block = self.block_at(address).ok_or(Error::Unmapped {
            field: "structure",
            address,
        })?;
        let available = block.end() - address;
        if required > available {
            return Err(Error::TooSmall {
                address,
                required,
                available,
            });
        }
        Ok((block.clone(), block.host + (address - block.guest)))
    }

    pub fn structure(&self, address: u64) -> Option<&Structure<B>> {
        self.structures.get(&address)
    }

    fn insert(&mut self, address: u64, structure: Structure<B>) {
        let end = address + structure.size;
        self.structures
            .retain(|start, existing| *start >= end || start + existing.size <= address);
        self.structures.insert(address, structure);
    }

    pub fn record(
        &mut self,
        address: u64,
        kind: Kind,
        build_flags: u32,
        size: u64,
        source: Option<u64>,
        holds: Holds<B>,
    ) -> Result<u64, Error> {
        let size = if build_flags & flags::PERFORM_UPDATE != 0 {
            let source = source.ok_or(Error::Invalid("update without a source structure"))?;
            let previous = self
                .structures
                .get(&source)
                .ok_or(Error::NoStructure { address: source })?;
            let unchanged = flags::BUILD & !(flags::PERFORM_UPDATE | flags::ALLOW_UPDATE);
            if previous.kind != kind
                || previous.flags & flags::ALLOW_UPDATE == 0
                || previous.flags & unchanged != build_flags & unchanged
            {
                return Err(Error::Invalid(
                    "update that does not match its source structure",
                ));
            }
            if address != source && overlaps(source, previous.size, address, previous.size) {
                return Err(Error::Overlap { address });
            }
            previous.size
        } else {
            size
        };
        let (block, host) = self.place(address, size)?;
        let structure = Structure {
            kind,
            flags: build_flags & !flags::PERFORM_UPDATE,
            size,
            host,
            block,
            holds: holds.into(),
        };
        self.insert(address, structure);
        Ok(host)
    }

    pub fn compactable(&self, address: u64) -> Result<u64, Error> {
        let structure = self
            .structures
            .get(&address)
            .ok_or(Error::NoStructure { address })?;
        if structure.flags & flags::ALLOW_COMPACTION == 0 {
            return Err(Error::Invalid(
                "compaction of a structure built without ALLOW_COMPACTION",
            ));
        }
        Ok(structure.host)
    }

    pub fn compact(
        &mut self,
        source: u64,
        destination: u64,
        size: u64,
    ) -> Result<(u64, u64), Error> {
        self.compactable(source)?;
        if size == 0 {
            return Err(Error::Invalid("compacted size"));
        }
        self.copy(source, destination, size)
    }

    pub fn copy(&mut self, source: u64, destination: u64, size: u64) -> Result<(u64, u64), Error> {
        let previous = self
            .structures
            .get(&source)
            .cloned()
            .ok_or(Error::NoStructure { address: source })?;
        if overlaps(source, previous.size, destination, size) {
            return Err(Error::Overlap {
                address: destination,
            });
        }
        let (block, host) = self.place(destination, size)?;
        let source_host = previous.host;
        self.insert(
            destination,
            Structure {
                size,
                host,
                block,
                ..previous
            },
        );
        Ok((source_host, host))
    }

    pub fn rewrite(&self, instances: &mut [Instance], inactive: u64) -> Rewrite<B> {
        let mut rewrite = Rewrite {
            holds: Vec::new(),
            cleared: 0,
        };
        for instance in instances
            .iter_mut()
            .filter(|instance| instance.structure != 0)
        {
            match self.structures.get(&instance.structure) {
                Some(bottom) if bottom.kind == Kind::Bottom => {
                    push_unique(&mut rewrite.holds, &bottom.block);
                    instance.structure = bottom.host;
                }
                _ => {
                    instance.structure = inactive;
                    instance.set_mask(0);
                    rewrite.cleared += 1;
                }
            }
        }
        rewrite
    }

    pub fn bottom_table(&self) -> (Vec<[u64; 2]>, Holds<B>) {
        let mut holds = Vec::new();
        let table = self
            .structures
            .iter()
            .filter(|(_, structure)| structure.kind == Kind::Bottom)
            .map(|(guest, structure)| {
                push_unique(&mut holds, &structure.block);
                [*guest, structure.host]
            })
            .collect();
        (table, holds)
    }

    pub fn holds_of(&self, address: u64) -> Result<Holds<B>, Error> {
        let structure = self
            .structures
            .get(&address)
            .ok_or(Error::NoStructure { address })?;
        let mut holds = vec![structure.block.clone()];
        for held in structure.holds.iter() {
            push_unique(&mut holds, held);
        }
        Ok(holds)
    }

    pub fn retain(&mut self, fence: u64, holds: Holds<B>) {
        self.in_flight.push((fence, holds));
    }

    pub fn complete(&mut self, fence: u64) {
        self.in_flight.retain(|(value, _)| *value > fence);
    }

    pub fn release(&mut self, guest: u64) -> Result<(), Error> {
        let block = self.blocks.remove(&guest).ok_or(Error::Unmapped {
            field: "structure block",
            address: guest,
        })?;
        self.structures
            .retain(|_, structure| !Arc::ptr_eq(&structure.block, &block));
        Ok(())
    }

    pub fn release_range(&mut self, start: u64, length: u64) {
        let Some(end) = start.checked_add(length) else {
            return;
        };
        while let Some((&guest, block)) = self.blocks.range(start..end).next() {
            if block.end() > end {
                break;
            }
            if self.release(guest).is_err() {
                break;
            }
        }
    }

    pub fn structures(&self) -> usize {
        self.structures.len()
    }

    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }

    pub fn pending(&self) -> usize {
        self.in_flight.len()
    }
}
