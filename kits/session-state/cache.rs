use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    process::{self, Child, Command, Stdio},
    sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

use sxng_engine::{
    cache::{Cache, CacheKey, Fetched, KeyError, Mode, Source, Store},
    digest::Digest,
};

const HEADER: usize = 84;
const SHARE_READ: u32 = 1;
const SHARE_DELETE: u32 = 4;
const PROCESSES: usize = 4;
const THREADS: usize = 6;
const SHARED_KEYS: u32 = 24;

type Conversion = Result<Vec<u8>, &'static str>;

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("race") => return race_child(Path::new(&args[2])),
        Some("hold") => return hold_child(Path::new(&args[2])),
        Some("flood") => return flood_child(Path::new(&args[2])),
        _ => {}
    }
    let filter = args.get(1).cloned().unwrap_or_default();
    let root = env::temp_dir().join(format!("sxng-cache-check-{}", process::id()));
    fs::create_dir_all(&root).unwrap();
    let cases: &[(&str, fn(&Path))] = &[
        ("key_is_canonical", key_is_canonical),
        ("key_rejects_bad_fields", key_rejects_bad_fields),
        ("layout_and_header", layout_and_header),
        ("payload_sizes", payload_sizes),
        ("same_key_converts_once", same_key_converts_once),
        (
            "different_keys_run_in_parallel",
            different_keys_run_in_parallel,
        ),
        ("failing_leader_hands_over", failing_leader_hands_over),
        ("panicking_leader_hands_over", panicking_leader_hands_over),
        ("every_leader_fails", every_leader_fails),
        ("damaged_entries_are_repaired", damaged_entries_are_repaired),
        ("damaged_entry_open_elsewhere", damaged_entry_open_elsewhere),
        ("symlink_entry_is_replaced", symlink_entry_is_replaced),
        (
            "reparse_tagged_entry_is_replaced",
            reparse_tagged_entry_is_replaced,
        ),
        ("junction_staging_is_refused", junction_staging_is_refused),
        (
            "junction_entry_directories_are_refused",
            junction_entry_directories_are_refused,
        ),
        (
            "staging_replacement_is_refused",
            staging_replacement_is_refused,
        ),
        (
            "staging_keeps_unrelated_files",
            staging_keeps_unrelated_files,
        ),
        ("huge_sparse_entry", huge_sparse_entry),
        ("directory_in_place_of_entry", directory_in_place_of_entry),
        ("locked_entry_is_a_miss", locked_entry_is_a_miss),
        ("lost_race_keeps_own_bytes", lost_race_keeps_own_bytes),
        ("lost_race_to_damaged_entry", lost_race_to_damaged_entry),
        ("staging_lost_after_open", staging_lost_after_open),
        ("staging_unavailable_at_open", staging_unavailable_at_open),
        ("denied_staging", denied_staging),
        ("abandoned_temporaries", abandoned_temporaries),
        (
            "killed_writers_leave_no_partial_entry",
            killed_writers_leave_no_partial_entry,
        ),
        ("read_only_writes_nothing", read_only_writes_nothing),
        ("off_never_touches_disk", off_never_touches_disk),
        ("discard_then_republish", discard_then_republish),
        ("discard_ignores_other_bytes", discard_ignores_other_bytes),
        ("discard_modes", discard_modes),
        (
            "concurrent_refusals_reconvert_once",
            concurrent_refusals_reconvert_once,
        ),
        ("long_and_relative_roots", long_and_relative_roots),
        (
            "processes_race_for_the_same_keys",
            processes_race_for_the_same_keys,
        ),
    ];
    let mut failed = 0;
    for (name, case) in cases.iter().filter(|(name, _)| name.contains(&filter)) {
        let directory = root.join(name);
        fs::create_dir_all(&directory).unwrap();
        let start = Instant::now();
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| case(&directory)));
        let verdict = if outcome.is_ok() { "ok" } else { "FAILED" };
        failed += usize::from(outcome.is_err());
        println!("{verdict:6} {name} ({} ms)", start.elapsed().as_millis());
    }
    let _ = fs::remove_dir_all(&root);
    println!("failed cases: {failed}");
    process::exit(i32::from(failed != 0));
}

fn key(id: u32) -> CacheKey {
    CacheKey::builder("synthetic", 1)
        .input(Digest::of(&id.to_le_bytes()).unwrap())
        .finish()
        .unwrap()
}

fn open(root: &Path) -> Cache {
    let cache = Cache::open(root, Mode::ReadWrite).unwrap();
    assert!(
        cache.staging_failure().is_none(),
        "{:?}",
        cache.staging_failure()
    );
    cache
}

fn entry_path(root: &Path, key: &CacheKey) -> PathBuf {
    let digest = key.digest().to_string();
    root.join("v1")
        .join(key.domain())
        .join(&digest[..2])
        .join(format!("{digest}.bin"))
}

fn staged(root: &Path) -> usize {
    fs::read_dir(root.join("v1/staging")).unwrap().count()
}

fn get(cache: &Cache, key: &CacheKey, bytes: &[u8]) -> Fetched {
    cache
        .get_or_convert(key, || Conversion::Ok(bytes.to_vec()))
        .unwrap()
}

fn never(cache: &Cache, key: &CacheKey) -> Fetched {
    cache
        .get_or_convert(key, || -> Conversion { panic!("unexpected conversion") })
        .unwrap()
}

fn failure(store: &Store) -> &io::Error {
    match store {
        Store::Failed(error) => error,
        other => panic!("expected a failed store, got {other:?}"),
    }
}

fn key_is_canonical(_: &Path) {
    let input = Digest::of(b"input").unwrap();
    let base = || CacheKey::builder("shader", 1).input(input);
    let finish = |builder: sxng_engine::cache::KeyBuilder| *builder.finish().unwrap().digest();
    assert_eq!(
        finish(base().option("a", b"1").option("b", b"2")),
        finish(base().option("b", b"2").option("a", b"1"))
    );
    let distinct = [
        finish(base()),
        finish(base().build(input)),
        finish(base().option("ab", b"c")),
        finish(base().option("a", b"bc")),
        finish(base().option("a", b"").option("bc", b"")),
        finish(base().option("abc", b"")),
        finish(base().option("", b"abc")),
        finish(base().option("a", b"1").option("b", b"2")),
        finish(base().option("a", b"2").option("b", b"1")),
        finish(CacheKey::builder("shader", 2).input(input)),
        finish(CacheKey::builder("shaders", 1).input(input)),
        finish(CacheKey::builder("shader", 1).input(Digest::of(b"other").unwrap())),
    ];
    for (index, digest) in distinct.iter().enumerate() {
        assert!(!distinct[..index].contains(digest), "collision at {index}");
    }
}

fn key_rejects_bad_fields(_: &Path) {
    let input = Digest::of(b"input").unwrap();
    let long = "a".repeat(33);
    for domain in [
        "",
        "-a",
        "A",
        "a_b",
        "a.b",
        "a/b",
        "a\\b",
        "..",
        "con",
        "prn",
        "aux",
        "nul",
        "com1",
        "lpt9",
        "com0",
        "staging",
        "ñ",
        long.as_str(),
    ] {
        let outcome = CacheKey::builder(domain, 1).input(input).finish();
        assert!(matches!(outcome, Err(KeyError::InvalidDomain)), "{domain}");
    }
    for domain in [
        "a",
        "0",
        "shader-dxil",
        "com",
        "com10",
        "console",
        &long[..32],
    ] {
        assert_eq!(
            CacheKey::builder(domain, 1)
                .input(input)
                .finish()
                .unwrap()
                .domain(),
            domain
        );
    }
    let base = || CacheKey::builder("a", 1);
    assert!(matches!(base().finish(), Err(KeyError::MissingInput)));
    assert!(matches!(
        base().input(input).input(input).finish(),
        Err(KeyError::RepeatedInput)
    ));
    assert!(matches!(
        base().input(input).build(input).build(input).finish(),
        Err(KeyError::RepeatedBuild)
    ));
    assert!(matches!(
        base().input(input).option("x", b"1").option("y", b"").option("x", b"2").finish(),
        Err(KeyError::RepeatedOption(name)) if name == "x"
    ));
}

fn layout_and_header(root: &Path) {
    let cache = open(root);
    let key = key(1);
    let first = get(&cache, &key, b"payload");
    assert!(matches!(
        (first.source, &first.store),
        (Source::Converted, Store::Stored)
    ));
    let file = fs::read(entry_path(root, &key)).unwrap();
    assert_eq!(file.len(), HEADER + 7);
    assert_eq!(&file[..8], b"SXNGCONV");
    assert_eq!(file[8..12], 1_u32.to_le_bytes());
    assert_eq!(&file[12..44], key.digest().as_bytes());
    assert_eq!(file[44..52], 7_u64.to_le_bytes());
    assert_eq!(&file[52..84], Digest::of(b"payload").unwrap().as_bytes());
    assert_eq!(&file[84..], b"payload");
    assert_eq!(staged(root), 0);
    for cache in [
        cache,
        open(root),
        Cache::open(root, Mode::ReadOnly).unwrap(),
    ] {
        let hit = never(&cache, &key);
        assert_eq!(&*hit.bytes, b"payload");
        assert!(matches!(
            (hit.source, &hit.store),
            (Source::Hit, Store::Present)
        ));
    }
}

fn payload_sizes(root: &Path) {
    let cache = open(root);
    for (id, size) in [0_usize, 1, 83, 84, 85, 65_536, 1 << 20, 64 << 20]
        .into_iter()
        .enumerate()
    {
        let key = key(id as u32);
        let payload = body(id as u32, size);
        let start = Instant::now();
        assert!(matches!(get(&cache, &key, &payload).store, Store::Stored));
        let stored = start.elapsed();
        let start = Instant::now();
        assert!(*never(&cache, &key).bytes == *payload, "size {size}");
        if size == 64 << 20 {
            println!("       64 MiB store {stored:?}, hit {:?}", start.elapsed());
        }
    }
}

fn same_key_converts_once(root: &Path) {
    let cache = open(root);
    for round in 0..200 {
        let (conversions, barrier) = (AtomicUsize::new(0), Barrier::new(8));
        let results: Vec<Fetched> = thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        cache
                            .get_or_convert(&key(round), || {
                                conversions.fetch_add(1, SeqCst);
                                if round % 10 == 0 {
                                    thread::sleep(Duration::from_millis(20));
                                }
                                Conversion::Ok(body(round, 4096))
                            })
                            .unwrap()
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect()
        });
        assert_eq!(conversions.load(SeqCst), 1);
        let count = |source| {
            results
                .iter()
                .filter(|fetched| fetched.source == source)
                .count()
        };
        assert_eq!(count(Source::Converted), 1);
        if round % 10 == 0 {
            assert_eq!(count(Source::Shared), 7);
        }
        if round % 10 == 0 {
            assert_eq!(Arc::strong_count(&results[0].bytes), results.len());
        }
        let converted = results
            .iter()
            .find(|f| f.source == Source::Converted)
            .unwrap();
        for fetched in &results {
            assert_eq!(*fetched.bytes, *body(round, 4096));
            if fetched.source == Source::Shared && round % 10 == 0 {
                assert!(Arc::ptr_eq(&fetched.bytes, &converted.bytes));
                assert!(matches!(fetched.store, Store::Stored));
            }
        }
    }
}

fn different_keys_run_in_parallel(root: &Path) {
    let cache = open(root);
    let barrier = Barrier::new(8);
    thread::scope(|scope| {
        for id in 0..8 {
            let (cache, barrier) = (&cache, &barrier);
            scope.spawn(move || {
                cache
                    .get_or_convert(&key(id), || {
                        barrier.wait();
                        Conversion::Ok(vec![id as u8])
                    })
                    .unwrap()
            });
        }
    });
    assert_eq!(staged(root), 0);
}

fn handover(root: &Path, first: fn() -> Conversion) -> (usize, usize) {
    let cache = open(root);
    let conversions = AtomicUsize::new(0);
    let barrier = Barrier::new(8);
    let failures: usize = thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                        cache.get_or_convert(&key(7), || {
                            thread::sleep(Duration::from_millis(50));
                            match conversions.fetch_add(1, SeqCst) {
                                0 => first(),
                                _ => Ok(b"good".to_vec()),
                            }
                        })
                    }));
                    match outcome {
                        Ok(Ok(fetched)) => {
                            assert_eq!(&*fetched.bytes, b"good");
                            0
                        }
                        Ok(Err(_)) | Err(_) => 1,
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .sum()
    });
    assert_eq!(&*never(&cache, &key(7)).bytes, b"good");
    assert_eq!(staged(root), 0);
    (conversions.load(SeqCst), failures)
}

fn failing_leader_hands_over(root: &Path) {
    assert_eq!(handover(root, || Err("refused")), (2, 1));
}

fn panicking_leader_hands_over(root: &Path) {
    assert_eq!(
        handover(root, || panic!("expected synthetic panic")),
        (2, 1)
    );
}

fn every_leader_fails(root: &Path) {
    let cache = open(root);
    let conversions = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let outcome = cache.get_or_convert(&key(1), || {
                    conversions.fetch_add(1, SeqCst);
                    thread::sleep(Duration::from_millis(5));
                    Conversion::Err("always")
                });
                assert_eq!(outcome.err(), Some("always"));
            });
        }
    });
    assert_eq!(conversions.load(SeqCst), 8);
    assert!(!entry_path(root, &key(1)).exists());
}

fn damaged_entries_are_repaired(root: &Path) {
    let cache = open(root);
    let (key, other) = (key(1), key(2));
    let payload = body(1, 500);
    get(&cache, &key, &payload);
    get(&cache, &other, b"other entry");
    let path = entry_path(root, &key);
    let intact = fs::read(&path).unwrap();
    let mut damaged: Vec<(String, Vec<u8>)> = vec![
        (
            "wrong key".into(),
            fs::read(entry_path(root, &other)).unwrap(),
        ),
        ("trailing byte".into(), [&intact[..], &[0]].concat()),
        ("oversize length".into(), {
            let mut bytes = intact.clone();
            bytes[44..52].copy_from_slice(&u64::MAX.to_le_bytes());
            bytes
        }),
        ("huge length".into(), {
            let mut bytes = intact.clone();
            bytes[44..52].copy_from_slice(&(1_u64 << 46).to_le_bytes());
            bytes
        }),
        ("short length".into(), {
            let mut bytes = intact.clone();
            bytes[44..52].copy_from_slice(&499_u64.to_le_bytes());
            bytes
        }),
    ];
    for length in [0, 1, 51, 83, 84, 85, intact.len() - 1] {
        damaged.push((format!("truncated to {length}"), intact[..length].to_vec()));
    }
    for position in (0..intact.len()).step_by(3).chain(0..HEADER) {
        let mut bytes = intact.clone();
        bytes[position] ^= 1 << (position % 8);
        damaged.push((format!("bit flipped at {position}"), bytes));
    }
    let count = damaged.len();
    for (name, bytes) in damaged {
        fs::write(&path, &bytes).unwrap();
        let fetched = get(&cache, &key, &payload);
        assert!(
            matches!(
                (fetched.source, &fetched.store),
                (Source::Converted, Store::Stored)
            ),
            "{name}: {:?} {:?}",
            fetched.source,
            fetched.store
        );
        assert!(fs::read(&path).unwrap() == intact, "{name}");
        assert_eq!(never(&cache, &key).source, Source::Hit);
    }
    println!("       {count} damaged variants repaired");
    assert_eq!(staged(root), 0);
}

fn damaged_entry_open_elsewhere(root: &Path) {
    let cache = open(root);
    let key = key(1);
    let path = entry_path(root, &key);
    get(&cache, &key, b"payload");
    let intact = fs::read(&path).unwrap();
    fs::write(&path, b"garbage").unwrap();
    let mut reader = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ | SHARE_DELETE)
        .open(&path)
        .unwrap();
    assert!(matches!(get(&cache, &key, b"payload").store, Store::Stored));
    assert_eq!(fs::read(&path).unwrap(), intact);
    let mut seen = Vec::new();
    reader.read_to_end(&mut seen).unwrap();
    assert_eq!(seen, b"garbage");

    let blocker = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(&path)
        .unwrap();
    let fetched = get(&cache, &key, b"payload");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Present)
    ));
    drop(blocker);

    fs::write(&path, b"garbage").unwrap();
    let blocker = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(&path)
        .unwrap();
    let fetched = get(&cache, &key, b"payload");
    assert_eq!(&*fetched.bytes, b"payload");
    assert_eq!(failure(&fetched.store).kind(), io::ErrorKind::InvalidData);
    drop(blocker);
    assert!(matches!(get(&cache, &key, b"payload").store, Store::Stored));
}

fn symlink_entry_is_replaced(root: &Path) {
    let cache = open(root);
    let key = key(1);
    let path = entry_path(root, &key);
    get(&cache, &key, b"payload");
    let target = root.join("target.bin");
    fs::rename(&path, &target).unwrap();
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &path) {
        println!("       skipped, symlinks unavailable: {error}");
        return;
    }
    let read_only = Cache::open(root, Mode::ReadOnly).unwrap();
    assert_eq!(get(&read_only, &key, b"payload").source, Source::Converted);
    let fetched = get(&cache, &key, b"payload");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Stored)
    ));
    assert!(!fs::symlink_metadata(&path).unwrap().is_symlink());
    assert!(target.exists());
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn DeviceIoControl(
        file: *mut std::ffi::c_void,
        code: u32,
        input: *const std::ffi::c_void,
        input_length: u32,
        output: *mut std::ffi::c_void,
        output_length: u32,
        returned: *mut u32,
        overlapped: *mut std::ffi::c_void,
    ) -> i32;
}

fn reparse_tagged_entry_is_replaced(root: &Path) {
    const FSCTL_SET_REPARSE_POINT: u32 = 0x000900A4;
    const IO_REPARSE_TAG_LX_SYMLINK: u32 = 0xA000_001D;
    let cache = open(root);
    let key = key(1);
    let path = entry_path(root, &key);
    get(&cache, &key, b"payload");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut buffer = IO_REPARSE_TAG_LX_SYMLINK.to_le_bytes().to_vec();
    buffer.extend(8_u32.to_le_bytes());
    buffer.extend(2_u32.to_le_bytes());
    buffer.extend(b"/tmp");
    let mut returned = 0;
    let tagged = unsafe {
        DeviceIoControl(
            file.as_raw_handle().cast(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(tagged, 0, "{}", io::Error::last_os_error());
    drop(file);
    assert_ne!(
        fs::symlink_metadata(&path).unwrap().file_attributes() & 0x400,
        0
    );
    let read_only = Cache::open(root, Mode::ReadOnly).unwrap();
    assert_eq!(get(&read_only, &key, b"payload").source, Source::Converted);
    let fetched = get(&cache, &key, b"payload");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Stored)
    ));
    assert_eq!(
        fs::symlink_metadata(&path).unwrap().file_attributes() & 0x400,
        0
    );
    assert_eq!(never(&cache, &key).source, Source::Hit);
}

fn junction_staging_is_refused(root: &Path) {
    let victim = root.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("document.txt"), b"keep").unwrap();
    let before = snapshot(&victim);
    for (name, relative) in [("root", ""), ("version", "v1"), ("staging", "v1/staging")] {
        let root = root.join(name);
        let link = if relative.is_empty() {
            root.clone()
        } else {
            root.join(relative)
        };
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        let linked = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link.components().collect::<PathBuf>())
            .arg(&victim)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(linked.success());
        let cache = Cache::open(&root, Mode::ReadWrite).unwrap();
        assert!(cache.staging_failure().is_some(), "{name}");
        failure(&get(&cache, &key(1), b"payload").store);
        fs::remove_dir(&link).unwrap();
    }
    assert_eq!(snapshot(&victim), before);
}

fn junction(link: &Path, target: &Path) {
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link.components().collect::<PathBuf>())
        .arg(target.components().collect::<PathBuf>())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

fn junction_entry_directories_are_refused(root: &Path) {
    let external = root.join("external");
    let key = key(1);
    get(&open(&external), &key, b"external entry");
    let external_entry = entry_path(&external, &key);
    let external_shard = external_entry.parent().unwrap();
    let before = snapshot(&external);
    for (name, target) in [
        ("domain", external_shard.parent().unwrap()),
        ("shard", external_shard),
    ] {
        let owned = root.join(name);
        let cache = open(&owned);
        let owned_entry = entry_path(&owned, &key);
        let owned_shard = owned_entry.parent().unwrap();
        let link = if name == "domain" {
            owned_shard.parent().unwrap()
        } else {
            owned_shard
        };
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        junction(link, target);
        let readonly = Cache::open(&owned, Mode::ReadOnly).unwrap();
        let read = get(&readonly, &key, b"local entry");
        assert_eq!(&*read.bytes, b"local entry");
        assert!(matches!(
            (read.source, read.store),
            (Source::Converted, Store::Skipped)
        ));
        let written = get(&cache, &key, b"local entry");
        assert_eq!(&*written.bytes, b"local entry");
        assert_eq!(failure(&written.store).kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            cache.discard(&key, b"external entry").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        fs::remove_dir(link).unwrap();
        assert_eq!(snapshot(&external), before);
    }
}

fn staging_replacement_is_refused(root: &Path) {
    let external = root.join("external");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("keep.tmp"), b"unrelated").unwrap();
    let before = snapshot(&external);
    let owned = root.join("owned");
    let cache = open(&owned);
    let staging = owned.join("v1/staging");
    fs::remove_dir(&staging).unwrap();
    junction(&staging, &external);
    let key = key(1);
    let fetched = get(&cache, &key, b"local entry");
    assert_eq!(&*fetched.bytes, b"local entry");
    assert_eq!(failure(&fetched.store).kind(), io::ErrorKind::InvalidInput);
    assert!(!entry_path(&owned, &key).exists());
    fs::remove_dir(&staging).unwrap();
    assert_eq!(snapshot(&external), before);
    fs::create_dir(&staging).unwrap();
    assert!(matches!(
        get(&cache, &key, b"local entry").store,
        Store::Stored
    ));
}

fn staging_keeps_unrelated_files(root: &Path) {
    drop(open(root));
    let staging = root.join("v1/staging");
    let unrelated = staging.join("notes.txt");
    fs::write(&unrelated, b"unrelated").unwrap();
    fs::write(staging.join("abandoned.tmp"), b"abandoned").unwrap();
    drop(open(root));
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
    assert_eq!(staged(root), 1);
}

fn huge_sparse_entry(root: &Path) {
    let cache = open(root);
    let key = key(1);
    let path = entry_path(root, &key);
    get(&cache, &key, b"payload");
    let sparse = Command::new("fsutil")
        .args(["sparse", "setflag"])
        .arg(&path)
        .stdout(Stdio::null())
        .status();
    let length = 4_u64 << 40;
    let mut file = OpenOptions::new().write(true).open(&path).unwrap();
    if !sparse.is_ok_and(|status| status.success()) || file.set_len(length).is_err() {
        println!("       skipped, sparse files unavailable");
        return;
    }
    assert_eq!(
        get(&Cache::open(root, Mode::ReadOnly).unwrap(), &key, b"x").source,
        Source::Converted
    );
    file.seek(SeekFrom::Start(44)).unwrap();
    file.write_all(&(length - HEADER as u64).to_le_bytes())
        .unwrap();
    drop(file);
    let fetched = get(&cache, &key, b"payload");
    assert_eq!(&*fetched.bytes, b"payload");
    println!(
        "       4 TiB entry with a coherent header: {:?}",
        fetched.store
    );
}

fn directory_in_place_of_entry(root: &Path) {
    let cache = open(root);
    let path = entry_path(root, &key(1));
    fs::create_dir_all(&path).unwrap();
    let fetched = get(&cache, &key(1), b"payload");
    assert_eq!(&*fetched.bytes, b"payload");
    failure(&fetched.store);
    let path = entry_path(root, &key(2));
    fs::create_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    fs::write(path.parent().unwrap(), b"file").unwrap();
    failure(&get(&cache, &key(2), b"payload").store);
    assert_eq!(staged(root), 0);
}

fn locked_entry_is_a_miss(root: &Path) {
    let cache = open(root);
    let key = key(1);
    get(&cache, &key, b"payload");
    let path = entry_path(root, &key);
    let holder = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let fetched = get(&cache, &key, b"payload");
    assert_eq!(fetched.source, Source::Converted);
    assert_eq!(failure(&fetched.store).raw_os_error(), Some(32));
    assert_eq!(
        cache.discard(&key, b"payload").unwrap_err().raw_os_error(),
        Some(32)
    );
    drop(holder);
    assert_eq!(never(&cache, &key).source, Source::Hit);
    assert_eq!(staged(root), 0);
}

fn lost_race_keeps_own_bytes(root: &Path) {
    let (loser, winner) = (open(root), open(root));
    let key = key(1);
    let fetched = loser
        .get_or_convert(&key, || {
            assert!(matches!(get(&winner, &key, b"winner").store, Store::Stored));
            Conversion::Ok(b"loser".to_vec())
        })
        .unwrap();
    assert_eq!(&*fetched.bytes, b"loser");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Present)
    ));
    assert_eq!(&*never(&loser, &key).bytes, b"winner");
    assert_eq!(staged(root), 0);
}

fn lost_race_to_damaged_entry(root: &Path) {
    let cache = open(root);
    let key = key(1);
    let path = entry_path(root, &key);
    let fetched = cache
        .get_or_convert(&key, || {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"garbage").unwrap();
            Conversion::Ok(b"payload".to_vec())
        })
        .unwrap();
    assert_eq!(&*fetched.bytes, b"payload");
    assert_eq!(failure(&fetched.store).kind(), io::ErrorKind::InvalidData);
    assert!(matches!(get(&cache, &key, b"payload").store, Store::Stored));
}

fn staging_lost_after_open(root: &Path) {
    let cache = open(root);
    let staging = root.join("v1/staging");
    fs::remove_dir(&staging).unwrap();
    let fetched = get(&cache, &key(1), b"payload");
    assert_eq!(&*fetched.bytes, b"payload");
    assert_eq!(failure(&fetched.store).kind(), io::ErrorKind::NotFound);
    fs::write(&staging, b"file").unwrap();
    let fetched = get(&cache, &key(1), b"payload");
    assert_eq!(&*fetched.bytes, b"payload");
    failure(&fetched.store);
}

fn staging_unavailable_at_open(root: &Path) {
    for (name, blocked) in [("a", "v1/staging"), ("b", "v1"), ("c", "")] {
        let root = root.join(name);
        let blocked = root.join(blocked);
        fs::create_dir_all(blocked.parent().unwrap()).unwrap();
        fs::write(
            root.join(blocked.strip_prefix(&root).unwrap())
                .components()
                .collect::<PathBuf>(),
            b"file",
        )
        .unwrap();
        let cache = Cache::open(&root, Mode::ReadWrite).unwrap();
        assert!(cache.staging_failure().is_some(), "{name}");
        let fetched = get(&cache, &key(1), b"payload");
        assert_eq!(&*fetched.bytes, b"payload");
        failure(&fetched.store);
        assert!(!cache.discard(&key(1), b"payload").unwrap());
    }
    assert!(Cache::open(Path::new(""), Mode::ReadWrite).is_err());
}

fn denied_staging(root: &Path) {
    let cache = open(root);
    let staging = root.join("v1/staging");
    let icacls = |arguments: &[&str]| {
        Command::new("icacls")
            .arg(&staging)
            .args(arguments)
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    assert!(icacls(&["/deny", "*S-1-1-0:(WD)"]));
    let fetched = get(&cache, &key(1), b"payload");
    let restored = icacls(&["/remove:d", "*S-1-1-0"]);
    assert_eq!(&*fetched.bytes, b"payload");
    assert_eq!(
        failure(&fetched.store).kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(restored);
}

fn spawn(role: &str, path: &Path) -> Child {
    Command::new(env::current_exe().unwrap())
        .arg(role)
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn hold_child(path: &Path) {
    let _file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
        .unwrap();
    println!("held");
    let _ = io::stdin().read(&mut [0]);
}

fn abandoned_temporaries(root: &Path) {
    drop(open(root));
    let staging = root.join("v1/staging");
    let live = staging.join("live.tmp");
    for name in ["one.tmp", "two.tmp"] {
        fs::write(staging.join(name), b"abandoned").unwrap();
    }
    let mut child = spawn("hold", &live);
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut [0; 4])
        .unwrap();
    let cache = open(root);
    assert!(live.exists());
    assert_eq!(staged(root), 1);
    assert!(matches!(
        get(&cache, &key(1), b"payload").store,
        Store::Stored
    ));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(live.exists());
    open(root);
    assert_eq!(staged(root), 0);
}

fn flood_child(root: &Path) {
    let cache = open(root);
    println!("open");
    for id in 0.. {
        get(&cache, &key(id), &body(id, 3 << 20));
    }
}

fn killed_writers_leave_no_partial_entry(root: &Path) {
    let mut abandoned = 0;
    for round in 0..15 {
        let mut child = spawn("flood", root);
        child
            .stdout
            .as_mut()
            .unwrap()
            .read_exact(&mut [0; 4])
            .unwrap();
        thread::sleep(Duration::from_millis(20 + 7 * round));
        child.kill().unwrap();
        child.wait().unwrap();
        abandoned += staged(root);
        for id in 0.. {
            let path = entry_path(root, &key(id));
            if !path.exists() {
                break;
            }
            assert_eq!(
                never(&Cache::open(root, Mode::ReadOnly).unwrap(), &key(id)).source,
                Source::Hit
            );
        }
        open(root);
        assert_eq!(staged(root), 0);
        fs::remove_dir_all(root.join("v1/harness")).unwrap_or_default();
    }
    println!("       {abandoned} temporaries abandoned by 15 kills, all retired");
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.insert(path.clone(), Vec::new());
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

fn read_only_writes_nothing(root: &Path) {
    let missing = root.join("missing");
    let cache = Cache::open(&missing, Mode::ReadOnly).unwrap();
    let fetched = get(&cache, &key(1), b"payload");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Skipped)
    ));
    assert!(!missing.exists());

    let root = root.join("used");
    let writer = open(&root);
    get(&writer, &key(1), b"payload");
    get(&writer, &key(2), b"payload");
    fs::write(entry_path(&root, &key(2)), b"garbage").unwrap();
    fs::write(root.join("v1/staging/old.tmp"), b"abandoned").unwrap();
    let before = snapshot(&root);
    let cache = Cache::open(&root, Mode::ReadOnly).unwrap();
    assert_eq!(never(&cache, &key(1)).source, Source::Hit);
    for id in [2, 3] {
        let fetched = get(&cache, &key(id), b"payload");
        assert!(matches!(
            (fetched.source, &fetched.store),
            (Source::Converted, Store::Skipped)
        ));
    }
    assert!(snapshot(&root) == before);
}

fn off_never_touches_disk(root: &Path) {
    let used = root.join("used");
    get(&open(&used), &key(1), b"stored");
    let before = snapshot(root);
    let conversions = AtomicUsize::new(0);
    for name in ["used", "missing"] {
        let cache = Cache::open(&root.join(name), Mode::Off).unwrap();
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let fetched = cache
                        .get_or_convert(&key(1), || {
                            conversions.fetch_add(1, SeqCst);
                            thread::sleep(Duration::from_millis(5));
                            Conversion::Ok(b"fresh".to_vec())
                        })
                        .unwrap();
                    assert_eq!(&*fetched.bytes, b"fresh");
                    assert!(matches!(
                        (fetched.source, &fetched.store),
                        (Source::Converted, Store::Skipped)
                    ));
                });
            }
        });
    }
    assert_eq!(conversions.load(SeqCst), 8);
    assert!(snapshot(root) == before);
}

fn discard_then_republish(root: &Path) {
    let cache = open(root);
    let key = key(1);
    assert!(!cache.discard(&key, b"refused").unwrap());
    get(&cache, &key, b"refused");
    assert!(cache.discard(&key, b"refused").unwrap());
    assert!(!entry_path(root, &key).exists());
    assert!(!cache.discard(&key, b"refused").unwrap());
    let fetched = get(&cache, &key, b"accepted");
    assert!(matches!(
        (fetched.source, &fetched.store),
        (Source::Converted, Store::Stored)
    ));
    assert_eq!(&*never(&open(root), &key).bytes, b"accepted");
}

fn discard_ignores_other_bytes(root: &Path) {
    let (cache, elsewhere) = (open(root), open(root));
    let key = key(1);
    let refused = get(&cache, &key, b"refused").bytes;
    assert!(elsewhere.discard(&key, &refused).unwrap());
    get(&elsewhere, &key, b"newer");
    let before = snapshot(root);
    for stale in [&*refused, b"", b"newe", b"newer ", b"newes"] {
        assert!(!cache.discard(&key, stale).unwrap());
    }
    assert!(snapshot(root) == before);
    assert_eq!(&*never(&cache, &key).bytes, b"newer");
    fs::write(entry_path(root, &key), b"newer").unwrap();
    assert!(!cache.discard(&key, b"newer").unwrap());
    assert!(entry_path(root, &key).exists());
}

fn discard_modes(root: &Path) {
    get(&open(root), &key(1), b"payload");
    let before = snapshot(root);
    for mode in [Mode::ReadOnly, Mode::Off] {
        assert!(
            !Cache::open(root, mode)
                .unwrap()
                .discard(&key(1), b"payload")
                .unwrap()
        );
    }
    assert!(snapshot(root) == before);
}

fn concurrent_refusals_reconvert_once(root: &Path) {
    let cache = open(root);
    for id in 0..50 {
        let key = key(id);
        get(&cache, &key, b"refused");
        let (removed, conversions, barrier) =
            (AtomicUsize::new(0), AtomicUsize::new(0), Barrier::new(8));
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    let convert = || {
                        conversions.fetch_add(1, SeqCst);
                        thread::sleep(Duration::from_millis(1));
                        Conversion::Ok(b"accepted".to_vec())
                    };
                    let first = cache.get_or_convert(&key, convert).unwrap();
                    if *first.bytes == *b"refused" {
                        removed.fetch_add(
                            usize::from(cache.discard(&key, &first.bytes).unwrap()),
                            SeqCst,
                        );
                        let second = cache.get_or_convert(&key, convert).unwrap();
                        assert_eq!(&*second.bytes, b"accepted");
                    }
                });
            }
        });
        assert_eq!((removed.load(SeqCst), conversions.load(SeqCst)), (1, 1));
    }
}

fn long_and_relative_roots(root: &Path) {
    let long = root
        .join("d".repeat(120))
        .join("e".repeat(120))
        .join("f".repeat(60));
    let cache = open(&long);
    assert!(matches!(
        get(&cache, &key(1), b"payload").store,
        Store::Stored
    ));
    assert_eq!(&*never(&open(&long), &key(1)).bytes, b"payload");
    let path = entry_path(&long, &key(1));
    assert!(path.as_os_str().len() > 260 && path.exists());
    fs::write(&path, b"garbage").unwrap();
    assert!(matches!(
        get(&cache, &key(1), b"payload").store,
        Store::Stored
    ));

    let previous = env::current_dir().unwrap();
    env::set_current_dir(root).unwrap();
    let relative = open(Path::new("relative/./x/../cache"));
    env::set_current_dir(previous).unwrap();
    assert!(matches!(
        get(&relative, &key(1), b"payload").store,
        Store::Stored
    ));
    assert!(entry_path(&root.join("relative/cache"), &key(1)).exists());
}

fn body(seed: u32, length: usize) -> Vec<u8> {
    let mut state = u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut bytes = Vec::with_capacity(length + 8);
    while bytes.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

fn tagged(author: u32, id: u32) -> Vec<u8> {
    let mut bytes = author.to_le_bytes().to_vec();
    bytes.extend(body(
        author ^ id.rotate_left(16),
        10_000 + 5_000 * id as usize,
    ));
    bytes
}

fn coherent(id: u32, bytes: &[u8]) -> bool {
    bytes
        .first_chunk::<4>()
        .is_some_and(|author| tagged(u32::from_le_bytes(*author), id) == bytes)
}

fn race_child(root: &Path) {
    let cache = open(root);
    println!("open");
    let _ = io::stdin().read(&mut [0]);
    let counts: [AtomicUsize; 6] = Default::default();
    let author = process::id();
    thread::scope(|scope| {
        for thread in 0..THREADS as u32 {
            let (cache, counts) = (&cache, &counts);
            scope.spawn(move || {
                for step in 0..SHARED_KEYS {
                    let id = (step + thread * (author % 3)) % SHARED_KEYS;
                    let fetched = cache
                        .get_or_convert(&key(id), || Conversion::Ok(tagged(author, id)))
                        .unwrap();
                    let slot = match (fetched.source, &fetched.store) {
                        (Source::Shared, _) => 0,
                        (Source::Hit, _) => 1,
                        (_, Store::Stored) => 2,
                        (_, Store::Present) => 3,
                        (_, store) => {
                            eprintln!("unexpected store {store:?}");
                            4
                        }
                    };
                    counts[slot].fetch_add(1, SeqCst);
                    if !coherent(id, &fetched.bytes) {
                        counts[5].fetch_add(1, SeqCst);
                    }
                }
            });
        }
    });
    let counts: Vec<String> = counts
        .iter()
        .map(|count| count.load(SeqCst).to_string())
        .collect();
    println!("{}", counts.join(" "));
}

fn processes_race_for_the_same_keys(root: &Path) {
    let mut total = [0_usize; 6];
    let mut damaged = 0;
    let rounds = 25;
    for round in 0..rounds {
        let root = root.join(round.to_string());
        if round % 2 == 1 {
            let cache = open(&root);
            for id in 0..SHARED_KEYS {
                get(&cache, &key(id), &tagged(0, id));
                let path = entry_path(&root, &key(id));
                let length = fs::metadata(&path).unwrap().len();
                File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_len(length - 1 - u64::from(id))
                    .unwrap();
                damaged += 1;
            }
        }
        let mut children: Vec<Child> = (0..PROCESSES).map(|_| spawn("race", &root)).collect();
        for child in &mut children {
            child
                .stdout
                .as_mut()
                .unwrap()
                .read_exact(&mut [0; 5])
                .unwrap();
        }
        for child in &mut children {
            drop(child.stdin.take());
        }
        let mut stored = 0;
        for child in children {
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            let text = String::from_utf8(output.stdout).unwrap();
            for (slot, count) in text.split_whitespace().enumerate() {
                let count: usize = count.parse().unwrap();
                total[slot] += count;
                stored += if slot == 2 { count } else { 0 };
            }
        }
        assert_eq!(stored, SHARED_KEYS as usize, "round {round}");
        assert_eq!(staged(&root), 0);
        for id in 0..SHARED_KEYS {
            assert!(coherent(id, &never(&open(&root), &key(id)).bytes));
        }
    }
    println!(
        "       {rounds} rounds, {damaged} damaged entries; shared {} hit {} stored {} present {} failed {} incoherent {}",
        total[0], total[1], total[2], total[3], total[4], total[5]
    );
    assert_eq!((total[4], total[5]), (0, 0));
}
