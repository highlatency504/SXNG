use std::{env, fs, path::Path, process, thread, time::Duration};

fn main() {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let command = arguments.first().map(String::as_str);
    let image = arguments
        .get(1)
        .map(|name| Path::new(name).file_name().unwrap().to_string_lossy());
    match command {
        Some("inspect") => println!(
            r#"{{"schemaVersion":1,"architecture":"amd64","entryPointRva":4096,"sections":[],"imports":[],"hasTls":false}}"#
        ),
        Some("run") => {
            assert_eq!(arguments[2], "--data-dir");
            assert!(Path::new(&arguments[3]).is_absolute());
            assert_eq!(arguments[4], "--installation");
            assert_eq!(arguments[5].len(), 36);
            let option = arguments.len() - 2;
            assert_eq!(arguments[option], "--input-profile");
            let controls = fs::read(&arguments[option + 1]).unwrap();
            fs::write(Path::new(&arguments[3]).join("received-profile.json"), controls).unwrap();
            match image.as_deref() {
                Some("failure.exe") => {
                    eprintln!(
                        r#"{{"schemaVersion":1,"phase":"state","message":"synthetic failure"}}"#
                    );
                    process::exit(6);
                }
                Some("hold.exe") => thread::sleep(Duration::from_secs(30)),
                Some("nonzero.exe") => {
                    println!(r#"{{"schemaVersion":1,"guestExitCode":7}}"#);
                    return;
                }
                Some("bad-report.exe") => {
                    println!(r#"{{"schemaVersion":2,"guestExitCode":0}}"#);
                    return;
                }
                _ => {}
            }
            println!(r#"{{"schemaVersion":1,"guestExitCode":0}}"#);
        }
        _ => process::exit(2),
    }
}
