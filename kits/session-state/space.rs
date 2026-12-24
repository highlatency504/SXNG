use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Seek},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use sxng_engine::{digest::Digest, session::*};

const A: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn id(text: &str) -> InstallationId {
    InstallationId::parse(text).unwrap()
}

fn build(seed: &str) -> Build {
    Build {
        sha256: Digest::of(seed.as_bytes()).unwrap(),
        size: seed.len() as u64,
    }
}

fn mklink(kind: &str, link: &Path, target: &Path) -> bool {
    let mut command = Command::new("cmd");
    command.args(["/c", "mklink"]);
    if !kind.is_empty() {
        command.arg(kind);
    }
    command
        .arg(link)
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().unwrap().success()
}

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(path: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let name = entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .display()
                .to_string();
            if entry.file_type().unwrap().is_dir() {
                out.insert(name, Vec::new());
                walk(&entry.path(), root, out);
            } else {
                out.insert(name, fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

struct Suite {
    base: PathBuf,
    count: u32,
    failed: u32,
}

impl Suite {
    fn case(&mut self, name: &str, body: impl FnOnce(&Path)) {
        self.count += 1;
        let root = self.base.join(format!("case-{}", self.count));
        fs::create_dir_all(&root).unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&root)));
        println!("{} {name}", if outcome.is_ok() { "ok  " } else { "FAIL" });
        self.failed += u32::from(outcome.is_err());
    }
}

fn main() {
    let arguments: Vec<String> = env::args().collect();
    if arguments.get(1).is_some_and(|mode| mode == "churn") {
        for round in 0_u64.. {
            let build = build(&format!("{}-{round}", std::process::id()));
            drop(InstallationSpace::open(Path::new(&arguments[2]), id(A), build).unwrap());
        }
    }
    let base = env::temp_dir().join(format!("sxng-space-check-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    let mut suite = Suite {
        base: base.clone(),
        count: 0,
        failed: 0,
    };
    run(&mut suite);
    println!("{} cases, {} failed", suite.count, suite.failed);
    fs::remove_dir_all(&base).unwrap();
    std::process::exit(i32::from(suite.failed != 0));
}

fn run(suite: &mut Suite) {
    suite.case("installation id parsing", |_| {
        assert_eq!(id(&A.to_uppercase()).to_string(), A);
        assert_eq!(id(&A.to_uppercase()), id(A));
        for bad in [
            "",
            "00000000-0000-0000-0000-000000000000",
            "{0f8fad5b-d9cb-469f-a165-70867728950e}",
            "0f8fad5bd9cb469fa16570867728950e",
            "0f8fad5b-d9cb-469f-a165-70867728950",
            "0f8fad5b-d9cb-469f-a165-70867728950g",
            "0f8fad5bd-9cb-469f-a165-70867728950e",
            "+f8fad5b-d9cb-469f-a165-70867728950e",
            "0f8fad5b-d9cb-469f-a165-7086772895é",
            " f8fad5b-d9cb-469f-a165-70867728950e",
        ] {
            assert!(InstallationId::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(serde_json::to_value(id(A)).unwrap(), json!(A));
        let parsed: InstallationId = serde_json::from_value(json!(A.to_uppercase())).unwrap();
        assert_eq!(parsed, id(A));
        assert!(serde_json::from_value::<InstallationId>(json!(5)).is_err());
    });

    suite.case("build of a file from any position", |root| {
        let path = root.join("image");
        fs::write(&path, b"abc").unwrap();
        let mut file = File::open(&path).unwrap();
        file.seek(std::io::SeekFrom::End(0)).unwrap();
        let build = Build::of(&mut file).unwrap();
        assert_eq!(build.size, 3);
        assert_eq!(
            build.sha256.to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "abc");
    });

    suite.case("simultaneous first opens give one owner", |root| {
        for round in 0..50 {
            let root = root.join(round.to_string());
            fs::create_dir(&root).unwrap();
            let barrier = std::sync::Barrier::new(8);
            let results: Vec<_> = thread::scope(|scope| {
                let workers: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            let result = InstallationSpace::open(&root, id(A), build("v1"));
                            barrier.wait();
                            result
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .collect()
            });
            assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
            for error in results.iter().filter_map(|result| result.as_ref().err()) {
                assert!(matches!(error, SpaceError::Busy), "{error:?}");
            }
        }
    });

    suite.case(
        "pending space owns the lock without publishing the record",
        |root| {
            let pending = InstallationSpace::prepare(root, id(A), build("v1")).unwrap();
            let record = pending.settings().with_file_name("installation.json");
            assert!(!record.exists());
            assert!(matches!(
                InstallationSpace::open(root, id(A), build("v1")),
                Err(SpaceError::Busy)
            ));
            drop(pending);
            assert!(!record.exists());
            let space = InstallationSpace::open(root, id(A), build("v1")).unwrap();
            assert_eq!(space.change(), BuildChange::First);
            let previous = fs::read(&record).unwrap();
            drop(space);
            let pending = InstallationSpace::prepare(root, id(A), build("v2")).unwrap();
            assert_eq!(fs::read(&record).unwrap(), previous);
            let space = pending.commit().unwrap();
            assert_eq!(
                space.change(),
                BuildChange::Updated {
                    previous: build("v1")
                }
            );
            assert_ne!(fs::read(&record).unwrap(), previous);
        },
    );

    suite.case("lock errors other than sharing are not busy", |root| {
        let folder = root.join("installations").join(A);
        fs::create_dir_all(folder.join("session.lock")).unwrap();
        let error = InstallationSpace::open(root, id(A), build("v1")).unwrap_err();
        println!("       {error}");
        assert!(matches!(error, SpaceError::Io { .. }));
    });

    suite.case("a held record file is not busy", |root| {
        drop(InstallationSpace::open(root, id(A), build("v1")).unwrap());
        let path = root.join("installations").join(A).join("installation.json");
        let _holder = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let error = InstallationSpace::open(root, id(A), build("v1")).unwrap_err();
        println!("       {error}");
        assert!(matches!(error, SpaceError::Record(_)));
    });

    suite.case("a junction as the data root is accepted", |root| {
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let link = root.join("link");
        assert!(mklink("/J", &link, &real));
        let space = InstallationSpace::open(&link, id(A), build("v1")).unwrap();
        assert!(space.root().starts_with(fs::canonicalize(&real).unwrap()));
        assert!(
            real.join("installations")
                .join(A)
                .join("installation.json")
                .is_file()
        );
        drop(space);
        fs::remove_dir(&link).unwrap();
    });

    suite.case("leftover temporary, plain and read-only", |root| {
        drop(InstallationSpace::open(root, id(A), build("v1")).unwrap());
        let folder = root.join("installations").join(A);
        let staging = folder.join("installation.json.tmp");
        fs::write(&staging, b"{\"schemaVersion\":1,\"inst").unwrap();
        let space = InstallationSpace::open(root, id(A), build("v1")).unwrap();
        assert_eq!(space.change(), BuildChange::Unchanged);
        drop(space);
        let space = InstallationSpace::open(root, id(A), build("v2")).unwrap();
        assert_eq!(
            space.change(),
            BuildChange::Updated {
                previous: build("v1")
            }
        );
        assert!(!staging.exists());
        drop(space);
        fs::write(&staging, b"stale").unwrap();
        let mut permissions = fs::metadata(&staging).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&staging, permissions).unwrap();
        let result = InstallationSpace::open(root, id(A), build("v3"));
        println!(
            "       read-only temporary: {:?}",
            result.as_ref().map(|space| space.change())
        );
        assert!(result.is_ok());
        assert!(!staging.exists());
    });

    suite.case("read-only record", |root| {
        let space = InstallationSpace::open(root, id(A), build("v1")).unwrap();
        fs::write(space.saves().join("slot"), b"save").unwrap();
        let folder = space.root().to_owned();
        drop(space);
        let path = folder.join("installation.json");
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let before = tree(&folder);
        let space = InstallationSpace::open(root, id(A), build("v1")).unwrap();
        assert_eq!(space.change(), BuildChange::Unchanged);
        drop(space);
        let result = InstallationSpace::open(root, id(A), build("v2"));
        println!(
            "       update: {:?}",
            result.as_ref().map(|space| space.change())
        );
        assert!(matches!(result, Err(SpaceError::Io { .. })));
        assert_eq!(tree(&folder), before);
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        let space = InstallationSpace::open(root, id(A), build("v2")).unwrap();
        assert_eq!(
            space.change(),
            BuildChange::Updated {
                previous: build("v1")
            }
        );
    });

    suite.case(
        "held directories resist swaps and allow normal use",
        |root| {
            let space = InstallationSpace::open(root, id(A), build("v1")).unwrap();
            let installations = root.join("installations");
            for path in [
                root,
                &installations,
                space.root(),
                space.saves(),
                space.cache(),
                space.logs(),
            ] {
                let moved = path.with_extension("moved");
                let renamed = fs::rename(path, &moved);
                assert!(renamed.is_err(), "{} was renamed", path.display());
            }
            for path in [space.saves(), space.cache(), space.logs()] {
                assert!(fs::remove_dir(path).is_err());
                assert!(path.is_dir());
                fs::create_dir(path.join("staging")).unwrap();
                fs::write(path.join("staging/new"), b"1").unwrap();
                fs::rename(path.join("staging/new"), path.join("entry")).unwrap();
                fs::write(path.join("staging/new"), b"2").unwrap();
                fs::rename(path.join("staging/new"), path.join("entry")).unwrap();
                assert_eq!(fs::read(path.join("entry")).unwrap(), b"2");
                fs::rename(path.join("staging"), path.join("renamed")).unwrap();
                fs::remove_dir(path.join("renamed")).unwrap();
                fs::remove_file(path.join("entry")).unwrap();
            }
            let guest = OpenOptions::new()
                .read(true)
                .share_mode(3)
                .custom_flags(0x0200_0000 | 0x0020_0000)
                .open(space.saves())
                .unwrap();
            drop(guest);
            fs::write(space.settings(), b"{}").unwrap();
            fs::remove_file(space.settings()).unwrap();
            drop(space);
            fs::remove_dir_all(&installations).unwrap();
        },
    );

    suite.case("killed writers always leave a valid record", |root| {
        let path = root.join("installations").join(A).join("installation.json");
        let mut leftovers = 0;
        for round in 0..60_u64 {
            let mut child = Command::new(env::current_exe().unwrap())
                .args(["churn", root.to_str().unwrap()])
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            thread::sleep(Duration::from_millis(40 + round % 17));
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            leftovers += u32::from(path.with_extension("json.tmp").exists());
            if path.exists() {
                serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
            }
            InstallationSpace::open(root, id(A), build(&format!("parent-{round}"))).unwrap();
            assert!(!path.with_extension("json.tmp").exists());
        }
        println!("       60 kills, {leftovers} left a temporary behind");
    });

    suite.case("long data root", |root| {
        let deep = root.join("d".repeat(120)).join("e".repeat(120));
        fs::create_dir_all(&deep).unwrap();
        drop(InstallationSpace::open(&deep, id(A), build("v1")).unwrap());
        let space = InstallationSpace::open(&deep, id(A), build("v2")).unwrap();
        assert_eq!(
            space.change(),
            BuildChange::Updated {
                previous: build("v1")
            }
        );
    });
}
