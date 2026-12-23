use std::{
    env,
    io::{self, BufRead, Write},
    path::Path,
    thread,
};

use serde_json::{Value, json};
use sxng_saves::{ContainerName, SaveError, SaveStore, Update};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn failure(error: &SaveError) -> Value {
    let kind = match error {
        SaveError::Busy => "busy",
        SaveError::Name => "name",
        SaveError::Limit(_) => "limit",
        SaveError::Damaged { .. } => "damaged",
        SaveError::Unsupported { .. } => "unsupported",
        SaveError::Io { .. } => "io",
    };
    json!({"error": kind, "message": error.to_string()})
}

fn update(request: &Value) -> Result<Update, SaveError> {
    let mut update = Update::new();
    for (name, bytes) in request["put"].as_object().into_iter().flatten() {
        update.put(name, unhex(bytes.as_str().unwrap()))?;
    }
    for (name, length) in request["fill"].as_object().into_iter().flatten() {
        update.put(name, vec![0; length.as_u64().unwrap() as usize])?;
    }
    for name in request["delete"].as_array().into_iter().flatten() {
        update.delete(name.as_str().unwrap())?;
    }
    Ok(update)
}

fn perform(
    store: &SaveStore,
    kept: &mut Option<Update>,
    request: &Value,
) -> Result<Value, SaveError> {
    if request["op"] == "list" {
        let names: Vec<_> = store
            .containers()?
            .iter()
            .map(ToString::to_string)
            .collect();
        return Ok(json!({"containers": names}));
    }
    let container = ContainerName::new(request["container"].as_str().unwrap())?;
    match request["op"].as_str().unwrap() {
        "load" => Ok(store.load(&container)?.map_or(Value::Null, |snapshot| {
            let blobs: serde_json::Map<_, _> = snapshot
                .blobs
                .iter()
                .map(|(name, bytes)| (name.clone(), hex(bytes).into()))
                .collect();
            json!({"revision": snapshot.revision, "damaged": snapshot.damaged, "blobs": blobs})
        })),
        "commit" => {
            let update = kept.insert(update(request)?);
            let commit = store.commit(&container, update)?;
            Ok(json!({"revision": commit.revision, "damaged": commit.damaged}))
        }
        "retry" => {
            let commit = store.commit(&container, kept.as_ref().unwrap())?;
            Ok(json!({"revision": commit.revision, "damaged": commit.damaged}))
        }
        "remove" => Ok(json!({"removed": store.remove(&container)?})),
        "race" => {
            thread::scope(|scope| {
                for worker in 0..8_u8 {
                    let container = &container;
                    scope.spawn(move || {
                        for round in 0..10_u8 {
                            let mut update = Update::new();
                            update
                                .put(&format!("{worker}-{round}"), vec![worker, round])
                                .unwrap();
                            store.commit(container, &update).unwrap();
                        }
                    });
                }
            });
            Ok(json!({}))
        }
        other => panic!("unknown operation {other}"),
    }
}

fn churn(store: &SaveStore) {
    let container = ContainerName::new("slot").unwrap();
    let start = store
        .load(&container)
        .unwrap()
        .map_or(0, |snapshot| snapshot.revision);
    for round in start + 1.. {
        let mut update = Update::new();
        for blob in ["first", "second"] {
            update
                .put(blob, round.to_le_bytes().repeat(16 * 1024))
                .unwrap();
        }
        let commit = store.commit(&container, &update).unwrap();
        println!("{}", commit.revision);
    }
}

fn main() {
    let arguments: Vec<String> = env::args().collect();
    let store = match SaveStore::open(Path::new(&arguments[1])) {
        Ok(store) => store,
        Err(error) => {
            println!("{}", failure(&error));
            return;
        }
    };
    println!("{}", json!({"open": true}));
    if arguments.get(2).is_some_and(|mode| mode == "churn") {
        return churn(&store);
    }
    let mut kept = None;
    for line in io::stdin().lock().lines() {
        let request = serde_json::from_str(&line.unwrap()).unwrap();
        let response = perform(&store, &mut kept, &request).unwrap_or_else(|error| failure(&error));
        println!("{response}");
        io::stdout().flush().unwrap();
    }
}
