use windows::{
    Win32::{
        Foundation::{E_FAIL, LUID},
        Graphics::{
            Direct3D12::ID3D12Device,
            Dxgi::{
                CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIDevice,
                IDXGIFactory4,
            },
        },
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
    },
    core::{HRESULT, Interface},
};

pub const DIGEST: usize = 32;
const PREFIX: &[u8; 8] = b"SXNGPSO\0";
const IDENTITY_VERSION: u32 = 1;

pub type Digest = [u8; DIGEST];

pub fn sha256(data: &[u8]) -> Result<Digest, HRESULT> {
    let mut digest = [0; DIGEST];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) };
    if status.is_ok() {
        Ok(digest)
    } else {
        Err(HRESULT::from_nt(status.0))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AdapterIdentity {
    pub vendor: u32,
    pub device: u32,
    pub subsystem: u32,
    pub revision: u32,
    pub driver: u64,
    pub luid: u64,
}

const _: () = assert!(size_of::<AdapterIdentity>() == 32);

impl AdapterIdentity {
    pub fn query(device: &ID3D12Device) -> Result<Self, HRESULT> {
        let luid: LUID = unsafe { device.GetAdapterLuid() };
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(|error| error.code())?;
        let adapter: IDXGIAdapter1 =
            unsafe { factory.EnumAdapterByLuid(luid) }.map_err(|error| error.code())?;
        let desc = unsafe { adapter.GetDesc1() }.map_err(|error| error.code())?;
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .map_err(|error| error.code())?;
        Ok(Self {
            vendor: desc.VendorId,
            device: desc.DeviceId,
            subsystem: desc.SubSysId,
            revision: desc.Revision,
            driver: driver as u64,
            luid: (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
        })
    }

    pub fn identity(&self, content: &Digest) -> Result<Digest, HRESULT> {
        let mut input = Vec::with_capacity(68);
        input.extend_from_slice(PREFIX);
        for value in [
            IDENTITY_VERSION,
            self.vendor,
            self.device,
            self.subsystem,
            self.revision,
        ] {
            input.extend_from_slice(&value.to_le_bytes());
        }
        input.extend_from_slice(&self.driver.to_le_bytes());
        input.extend_from_slice(content);
        if input.len() != 68 {
            return Err(E_FAIL);
        }
        sha256(&input)
    }
}

pub struct Content(Vec<u8>);

impl Content {
    pub fn new(kind: u32) -> Self {
        let mut bytes = b"SXNGPSO-CONTENT\0".to_vec();
        bytes.extend_from_slice(&IDENTITY_VERSION.to_le_bytes());
        bytes.extend_from_slice(&kind.to_le_bytes());
        Self(bytes)
    }

    pub fn part(&mut self, tag: u32, data: &[u8]) {
        self.0.extend_from_slice(&tag.to_le_bytes());
        self.0.extend_from_slice(&(data.len() as u64).to_le_bytes());
        self.0.extend_from_slice(data);
    }

    pub fn digest(&self) -> Result<Digest, HRESULT> {
        sha256(&self.0)
    }
}
