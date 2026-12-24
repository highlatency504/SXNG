use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
    Module,
    Process,
}

#[derive(Serialize)]
pub struct Service {
    pub name: &'static str,
    pub bit: u8,
    pub version: u16,
    pub transports: &'static [Transport],
}

pub const CLOCK: Service = Service {
    name: "clock",
    bit: 0,
    version: 1,
    transports: &[Transport::Module, Transport::Process],
};
pub const THREADS: Service = Service {
    name: "threads",
    bit: 1,
    version: 1,
    transports: &[Transport::Module],
};
pub const FILES: Service = Service {
    name: "files",
    bit: 2,
    version: 1,
    transports: &[Transport::Module, Transport::Process],
};

pub const CATALOG: [Service; 3] = [CLOCK, THREADS, FILES];

pub const fn available(transport: Transport) -> u64 {
    let mut mask = 0;
    let mut service = 0;
    while service < CATALOG.len() {
        let transports = CATALOG[service].transports;
        let mut offered = 0;
        while offered < transports.len() {
            if transports[offered] as u8 == transport as u8 {
                mask |= 1 << CATALOG[service].bit;
            }
            offered += 1;
        }
        service += 1;
    }
    mask
}

pub fn names(mask: u64) -> impl Iterator<Item = &'static str> {
    CATALOG
        .iter()
        .filter(move |service| mask & (1 << service.bit) != 0)
        .map(|service| service.name)
}
