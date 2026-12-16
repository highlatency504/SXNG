use larp_pipeline::{Cache, Converter};
use std::sync::{Barrier, atomic::{AtomicUsize, Ordering}};

struct Counted {
    gate: Barrier,
    calls: AtomicUsize,
}
impl Converter for Counted {
    fn id(&self) -> &'static str { "sxng-audit-synthetic" }
    fn version(&self) -> u32 { 1 }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.gate.wait();
        Ok(input.to_vec())
    }
}
#[test]
fn shared_cold_cache_runs_eight_equivalent_conversions() {
    let path = std::env::temp_dir().join(format!("sxng-audit-pipeline-{}", std::process::id()));
    let cache = Cache::open(&path).unwrap();
    let counted = Counted { gate: Barrier::new(8), calls: AtomicUsize::new(0) };
    std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| cache.get_or_convert(&counted, b"synthetic data")))
            .collect();
        let results: Vec<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
        for path in results {
            assert_eq!(std::fs::read(path.unwrap()).unwrap(), b"synthetic data");
        }
    });
    let count = counted.calls.load(Ordering::Relaxed);
    println!("Actual VODKA Cache::get_or_convert: {count} conversions for 8 callers");
    assert_eq!(count, 8);
}
