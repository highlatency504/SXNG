use anyhow::{Context, Result, ensure};
use sxng_raytracing::{
    Error,
    build::{Kind, flags},
    instance::Instance,
    registry::Registry,
};

const GUEST: u64 = 0x5000_0000;
const HOST: u64 = 0x9000_0000;
const BLOCK: u64 = 0x1_0000;
const FULL: u64 = 0x1000;
const COMPACTED: u64 = 0x300;
const REUSABLE: u32 = flags::ALLOW_UPDATE | flags::ALLOW_COMPACTION;

fn registry() -> Result<Registry<()>> {
    let mut registry = Registry::default();
    registry.add_block(GUEST, BLOCK, HOST, ())?;
    Ok(registry)
}

fn instance(structure: u64) -> Instance {
    let transform = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    Instance::new(transform, 0, 0xff, 0, 0, structure)
}

pub fn run() -> Result<String> {
    let mut batch = registry()?;
    let bottoms = [GUEST, GUEST + FULL];
    for (index, address) in bottoms.iter().enumerate() {
        let host = batch.record(*address, Kind::Bottom, REUSABLE, FULL, None, vec![])?;
        ensure!(host == HOST + index as u64 * FULL, "bottom level {index}");
    }
    let mut instances = bottoms.map(instance);
    let rewrite = batch.rewrite(&mut instances, 0);
    ensure!(
        rewrite.cleared == 0 && instances.map(|instance| instance.structure) == [HOST, HOST + FULL],
        "a top level names bottom levels recorded earlier in its batch"
    );
    batch.record(GUEST + 2 * FULL, Kind::Top, 0, FULL, None, rewrite.holds)?;
    ensure!(batch.structures() == 3, "batch structures");

    let last = GUEST + BLOCK - 0x100;
    ensure!(
        batch
            .record(last, Kind::Bottom, 0, 0x100, None, vec![])
            .is_ok(),
        "a structure at the exact end of its block"
    );
    let long = batch.record(last, Kind::Bottom, 0, 0x101, None, vec![]);
    ensure!(
        long.err()
            == Some(Error::TooSmall {
                address: last,
                required: 0x101,
                available: 0x100,
            }),
        "a structure one byte past its block"
    );

    let mut copies = registry()?;
    copies.record(GUEST, Kind::Bottom, REUSABLE, FULL, None, vec![])?;
    for destination in [GUEST, GUEST + 0x100, GUEST + FULL - 0x100] {
        ensure!(
            copies.copy(GUEST, destination, FULL).err()
                == Some(Error::Overlap {
                    address: destination
                }),
            "clone over its own source at {destination:#x}"
        );
        ensure!(
            copies.compact(GUEST, destination, COMPACTED).err()
                == Some(Error::Overlap {
                    address: destination
                }),
            "compaction over its own source at {destination:#x}"
        );
    }
    copies.record(GUEST + 2 * FULL, Kind::Bottom, 0, FULL, None, vec![])?;
    ensure!(
        copies.copy(GUEST + 2 * FULL, GUEST + FULL, FULL).is_ok()
            && copies.structure(GUEST).is_some(),
        "adjacent structures do not overlap"
    );

    let mut packed = registry()?;
    let source = GUEST + 4 * FULL;
    let neighbour = GUEST + COMPACTED;
    packed.record(source, Kind::Bottom, REUSABLE, FULL, None, vec![])?;
    packed.compact(source, GUEST, COMPACTED)?;
    packed.compact(source, neighbour, COMPACTED)?;
    let update = REUSABLE | flags::PERFORM_UPDATE;
    packed.record(GUEST, Kind::Bottom, update, FULL, Some(GUEST), vec![])?;
    let updated = packed.structure(GUEST).context("updated structure")?;
    ensure!(
        updated.size == COMPACTED && packed.structure(neighbour).is_some(),
        "an update keeps the size of its source and the structure packed after it"
    );
    ensure!(
        packed
            .record(
                GUEST + 0x100,
                Kind::Bottom,
                update,
                FULL,
                Some(GUEST),
                vec![]
            )
            .err()
            == Some(Error::Overlap {
                address: GUEST + 0x100
            }),
        "an update that partly overlaps its source"
    );
    let end = GUEST + BLOCK - COMPACTED;
    ensure!(
        packed
            .record(end, Kind::Bottom, update, FULL, Some(GUEST), vec![])
            .is_ok(),
        "an update into a range of its source's size"
    );

    let finished = flags::ALLOW_COMPACTION | flags::PERFORM_UPDATE;
    ensure!(
        packed
            .record(GUEST, Kind::Bottom, finished, FULL, Some(GUEST), vec![])
            .is_ok(),
        "a last update without ALLOW_UPDATE"
    );
    let mismatch = Some(Error::Invalid(
        "update that does not match its source structure",
    ));
    for flags in [finished, update] {
        ensure!(
            packed
                .record(GUEST, Kind::Bottom, flags, FULL, Some(GUEST), vec![])
                .err()
                == mismatch,
            "an update after the last one, flags {flags:#x}"
        );
    }
    Ok("a batch resolves its own bottom levels; overlapping copies and updates are refused; updates keep their source size".into())
}
