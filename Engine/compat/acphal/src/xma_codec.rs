use std::{
    ffi::{CStr, OsString, c_void},
    mem::transmute_copy,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, Weak},
};

use super::xma::{DecoderError, PcmDecoder, StreamFormat};

const ABI_VERSION: u32 = 1;
const FROM_ADDRESS: u32 = 0x4;
const UNCHANGED_REFCOUNT: u32 = 0x2;
const DLL_LOAD_DIR: u32 = 0x100;
const SEARCH_SYSTEM32: u32 = 0x800;

type Module = *mut c_void;
type ProcAddress = Option<unsafe extern "system" fn() -> isize>;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut Module) -> i32;
    fn GetModuleFileNameW(module: Module, filename: *mut u16, size: u32) -> u32;
    fn LoadLibraryExW(filename: *const u16, file: *mut c_void, flags: u32) -> Module;
    fn GetProcAddress(module: Module, name: *const u8) -> ProcAddress;
    fn FreeLibrary(module: Module) -> i32;
}

type Version = unsafe extern "C" fn() -> u32;
type Create = unsafe extern "C" fn(u32, u32, *mut *mut c_void) -> i32;
type Decode = unsafe extern "C" fn(*mut c_void, *const u8, u32, *mut i16, u32, *mut u32) -> i32;
type Drain = unsafe extern "C" fn(*mut c_void, *mut i16, u32, *mut u32) -> i32;
type Reset = unsafe extern "C" fn(*mut c_void) -> i32;
type Destroy = unsafe extern "C" fn(*mut c_void);

struct Library(usize);

impl Library {
    fn open(path: &Path) -> Result<Self, DecoderError> {
        if !path.is_absolute() {
            return Err(DecoderError::Unavailable);
        }
        let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(DecoderError::Unavailable);
        }
        name.push(0);
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                ptr::null_mut(),
                DLL_LOAD_DIR | SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(DecoderError::Unavailable);
        }
        Ok(Self(module as usize))
    }

    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Result<T, DecoderError> {
        let symbol = unsafe { GetProcAddress(self.0 as Module, name.as_ptr().cast()) }
            .ok_or(DecoderError::Unavailable)?;
        if size_of::<T>() != size_of_val(&symbol) {
            return Err(DecoderError::Unavailable);
        }
        Ok(unsafe { transmute_copy(&symbol) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0 as Module) };
    }
}

struct Api {
    _library: Library,
    create: Create,
    decode: Decode,
    receive: Drain,
    flush: Drain,
    reset: Reset,
    destroy: Destroy,
}

impl Api {
    fn load(path: &Path) -> Result<Self, DecoderError> {
        let library = Library::open(path)?;
        let version: Version = unsafe { library.symbol(c"sxng_xma_abi_version") }?;
        if unsafe { version() } != ABI_VERSION {
            return Err(DecoderError::Unavailable);
        }
        unsafe {
            Ok(Self {
                create: library.symbol(c"sxng_xma_create")?,
                decode: library.symbol(c"sxng_xma_decode_packet")?,
                receive: library.symbol(c"sxng_xma_receive")?,
                flush: library.symbol(c"sxng_xma_flush")?,
                reset: library.symbol(c"sxng_xma_reset")?,
                destroy: library.symbol(c"sxng_xma_destroy")?,
                _library: library,
            })
        }
    }
}

fn checked_status(status: i32) -> Result<(), DecoderError> {
    match status {
        0 => Ok(()),
        1 => Err(DecoderError::Unavailable),
        2 => Err(DecoderError::InvalidData),
        3 => Err(DecoderError::OutputLimit),
        _ => Err(DecoderError::Failure),
    }
}

struct Decoder {
    api: Arc<Api>,
    handle: usize,
    channels: usize,
}

impl Decoder {
    fn capacity(&self, output: &[i16]) -> Result<u32, DecoderError> {
        if output.len() < self.channels {
            return Err(DecoderError::OutputLimit);
        }
        u32::try_from(output.len()).map_err(|_| DecoderError::OutputLimit)
    }

    fn count(&self, status: i32, written: u32, capacity: u32) -> Result<usize, DecoderError> {
        checked_status(status)?;
        if written > capacity || !(written as usize).is_multiple_of(self.channels) {
            return Err(DecoderError::Failure);
        }
        Ok(written as usize)
    }

    fn drain(&mut self, call: Drain, output: &mut [i16]) -> Result<usize, DecoderError> {
        let capacity = self.capacity(output)?;
        let mut written = 0;
        let status = unsafe {
            call(
                self.handle as *mut c_void,
                output.as_mut_ptr(),
                capacity,
                &mut written,
            )
        };
        self.count(status, written, capacity)
    }
}

impl PcmDecoder for Decoder {
    fn decode_packet(
        &mut self,
        packet: &[u8; 2048],
        output: &mut [i16],
    ) -> Result<usize, DecoderError> {
        let capacity = self.capacity(output)?;
        let mut written = 0;
        let status = unsafe {
            (self.api.decode)(
                self.handle as *mut c_void,
                packet.as_ptr(),
                packet.len() as u32,
                output.as_mut_ptr(),
                capacity,
                &mut written,
            )
        };
        self.count(status, written, capacity)
    }

    fn receive(&mut self, output: &mut [i16]) -> Result<usize, DecoderError> {
        self.drain(self.api.receive, output)
    }

    fn flush(&mut self, output: &mut [i16]) -> Result<usize, DecoderError> {
        self.drain(self.api.flush, output)
    }

    fn reset(&mut self) -> Result<(), DecoderError> {
        checked_status(unsafe { (self.api.reset)(self.handle as *mut c_void) })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.handle as *mut c_void) };
    }
}

fn plugin_path() -> Result<PathBuf, DecoderError> {
    let mut module = ptr::null_mut();
    let address = CodecProvider::load as *const () as *const u16;
    if unsafe { GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, address, &mut module) } == 0 {
        return Err(DecoderError::Unavailable);
    }
    let mut name = vec![0u16; 260];
    loop {
        let length =
            unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
        if length == 0 {
            return Err(DecoderError::Unavailable);
        }
        if length < name.len() {
            let path = PathBuf::from(OsString::from_wide(&name[..length]));
            return Ok(path.with_file_name("sxng-xma-codec.dll"));
        }
        if name.len() >= 32_768 {
            return Err(DecoderError::Unavailable);
        }
        name.resize((name.len() * 2).min(32_768), 0);
    }
}

fn provider() -> Result<Arc<Api>, DecoderError> {
    static PROVIDER: Mutex<Weak<Api>> = Mutex::new(Weak::new());
    let mut cached = PROVIDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(api) = cached.upgrade() {
        return Ok(api);
    }
    let api = Arc::new(Api::load(&plugin_path()?)?);
    *cached = Arc::downgrade(&api);
    Ok(api)
}

#[derive(Clone)]
pub(crate) struct CodecProvider {
    api: Arc<Api>,
}

impl CodecProvider {
    pub(crate) fn load() -> Result<Self, DecoderError> {
        Ok(Self { api: provider()? })
    }

    pub(crate) fn create_decoder(
        &self,
        format: StreamFormat,
    ) -> Result<Box<dyn PcmDecoder>, DecoderError> {
        if !matches!(format.sample_rate, 24_000 | 32_000 | 44_100 | 48_000)
            || !(1..=2).contains(&format.channels)
        {
            return Err(DecoderError::InvalidData);
        }
        let api = Arc::clone(&self.api);
        let mut handle = ptr::null_mut();
        let status =
            unsafe { (api.create)(format.sample_rate, u32::from(format.channels), &mut handle) };
        if let Err(error) = checked_status(status) {
            if !handle.is_null() {
                unsafe { (api.destroy)(handle) };
            }
            return Err(error);
        }
        if handle.is_null() {
            return Err(DecoderError::Failure);
        }
        Ok(Box::new(Decoder {
            api,
            handle: handle as usize,
            channels: usize::from(format.channels),
        }))
    }
}
