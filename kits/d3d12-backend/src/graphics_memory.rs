use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr};

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE, INVALID_HANDLE_VALUE},
        System::{
            LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
                LoadLibraryExW,
            },
            Memory::{
                CreateFileMappingW, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER,
                MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3, PAGE_READWRITE, UnmapViewOfFile2,
                VirtualFree,
            },
        },
    },
    core::{Owned, PCSTR, PCWSTR},
};

use crate::{
    fill,
    host::{Adapter, Session},
    verify,
};

const PAGE: usize = 1 << 16;
const WORDS: usize = PAGE / size_of::<u32>();

#[derive(Default)]
#[repr(C)]
struct Config {
    flags: u32,
    table_pages: u32,
    preserved: u32,
    low: u64,
    high: u64,
}

type Export = unsafe extern "system" fn() -> isize;
type Configure = unsafe extern "system" fn(*mut Config) -> i32;
type Allocate = unsafe extern "system" fn(*mut c_void, usize, u32, u64, u32) -> *mut c_void;

struct Module(HMODULE);

impl Module {
    fn open(path: &Path) -> Result<Self> {
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        Ok(Self(
            unsafe { LoadLibraryExW(PCWSTR(name.as_ptr()), None, flags) }
                .with_context(|| format!("load {}", path.display()))?,
        ))
    }

    fn export(&self, name: &std::ffi::CStr) -> Result<Export> {
        unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) }
            .with_context(|| format!("find {}", name.to_string_lossy()))
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

struct Window {
    base: *mut c_void,
    mapped: bool,
}

impl Window {
    fn reserve(allocate: Allocate, config: &Config) -> Result<Self> {
        let base = unsafe { allocate(ptr::null_mut(), PAGE, 0x2040_2000, 0x23, PAGE_READWRITE.0) };
        ensure!(
            !base.is_null(),
            "XMem reservation: {}",
            std::io::Error::last_os_error()
        );
        let window = Self {
            base,
            mapped: false,
        };
        let address = base as u64;
        ensure!(
            address.is_multiple_of(PAGE as u64),
            "unaligned XMem reservation"
        );
        ensure!(
            address >= config.low && address + PAGE as u64 - 1 <= config.high,
            "reservation outside configured address space"
        );
        Ok(window)
    }

    fn map(&mut self, section: HANDLE, offset: u64) -> Result<()> {
        self.unmap()?;
        let mapped = unsafe {
            MapViewOfFile3(
                section,
                Some(INVALID_HANDLE_VALUE),
                Some(self.base),
                offset,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE.0,
                None,
            )
        };
        ensure!(
            mapped.Value == self.base,
            "replace XMem placeholder: {}",
            std::io::Error::last_os_error()
        );
        self.mapped = true;
        Ok(())
    }

    fn unmap(&mut self) -> Result<()> {
        if self.mapped {
            let view = MEMORY_MAPPED_VIEW_ADDRESS { Value: self.base };
            unsafe { UnmapViewOfFile2(INVALID_HANDLE_VALUE, view, MEM_PRESERVE_PLACEHOLDER) }
                .context("restore XMem placeholder")?;
            self.mapped = false;
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.unmap().is_ok() {
            let _ = unsafe { VirtualFree(self.base, 0, MEM_RELEASE) };
        }
    }
}

pub(super) fn validate(adapter: Adapter, directory: &Path) -> Result<()> {
    let directory = directory
        .canonicalize()
        .context("locate adapter directory")?;
    let xmem = Module::open(&directory.join("xmem.dll"))?;
    let d3d12 = Module::open(&directory.join("d3d12_xs.dll"))?;
    let configure = unsafe {
        std::mem::transmute::<Export, Configure>(d3d12.export(c"D3D12ConfigureVirtualMemoryX")?)
    };
    let allocate =
        unsafe { std::mem::transmute::<Export, Allocate>(xmem.export(c"XMemVirtualAlloc")?) };
    let mut config = Config {
        table_pages: 4,
        ..Config::default()
    };
    let result = unsafe { configure(&mut config) };
    ensure!(result == 0, "D3D12.X configuration {result:#010x}");

    let section = unsafe {
        Owned::new(CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            0,
            (2 * PAGE) as u32,
            PCWSTR::null(),
        )?)
    };
    let mut first = Window::reserve(allocate, &config)?;
    let mut alias = Window::reserve(allocate, &config)?;
    first.map(*section, 0)?;
    alias.map(*section, 0)?;
    let mut expected = vec![0; WORDS];
    let mut staged = vec![0; WORDS];
    let mut readback = vec![0; WORDS];
    fill(&mut expected, 17);
    unsafe {
        ptr::copy_nonoverlapping(expected.as_ptr(), first.base.cast(), WORDS);
        ptr::copy_nonoverlapping(alias.base.cast(), staged.as_mut_ptr(), WORDS);
    }
    verify(&expected, &staged).context("alias of XMem reservation")?;
    let mut gpu = Session::open(adapter, WORDS)?;
    let sample = gpu
        .copy(&staged, &mut readback)
        .context("upload alias and read back")?;
    ensure!(sample.completed == 1, "XMem copy fence");
    verify(&expected, &readback)?;

    alias.map(*section, PAGE as u64)?;
    unsafe { ptr::copy_nonoverlapping(alias.base.cast(), staged.as_mut_ptr(), WORDS) };
    ensure!(
        staged.iter().all(|word| *word == 0),
        "remap reused old contents"
    );
    fill(&mut staged, 31);
    unsafe {
        ptr::copy_nonoverlapping(staged.as_ptr(), alias.base.cast(), WORDS);
        ptr::copy_nonoverlapping(first.base.cast(), readback.as_mut_ptr(), WORDS);
    }
    verify(&expected, &readback).context("remap modified the original view")?;
    alias.unmap()?;
    first.unmap()?;
    println!(
        "GRAPHICS_MEMORY adapter={:?} alias=pass remap=pass readback=pass bytes={PAGE} fence=1",
        gpu.adapter_name()
    );
    Ok(())
}
