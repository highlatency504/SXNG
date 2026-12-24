use std::{
    ffi::c_void,
    os::windows::io::AsRawHandle,
    ptr, slice,
    sync::{Arc, Mutex, PoisonError},
};

use windows_sys::Win32::{
    Foundation::{
        E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, ERROR_COMMITMENT_LIMIT, ERROR_NOT_ENOUGH_MEMORY,
        GetLastError, INVALID_HANDLE_VALUE, S_OK,
    },
    System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEMORY_MAPPED_VIEW_ADDRESS,
        MapViewOfFile3, PAGE_NOACCESS, PAGE_READWRITE, UnmapViewOfFile2, VirtualAlloc,
        VirtualAlloc2, VirtualFree,
    },
};

use super::{
    XBOX_PHYSICAL_PAGE_BYTES as PAGE,
    graphics::PLACEHOLDER_RESERVATION,
    mapping::{Section, SectionPage, split_placeholder},
    physical,
};

pub(super) struct Run {
    pub first: SectionPage,
    pub pages: usize,
}

pub(super) struct RetainedPages {
    pub runs: Vec<Run>,
    view: Mutex<Option<HostView>>,
}

#[derive(Default)]
pub(super) struct SectionView(Mutex<Option<InstalledView>>);

struct InstalledView {
    base: usize,
    committed: Vec<bool>,
}

struct HostView {
    base: usize,
    mapped: Vec<usize>,
    unmapped: usize,
    end: usize,
}

impl RetainedPages {
    pub(super) fn new(pages: impl Iterator<Item = Result<SectionPage, u32>>) -> Result<Self, u32> {
        let mut runs: Vec<Run> = Vec::new();
        for page in pages {
            let page = page?;
            if let Some(run) = runs.last_mut()
                && run.first.matches(&page, run.pages)
            {
                run.pages += 1;
                continue;
            }
            runs.try_reserve(1).map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
            runs.push(Run {
                first: page,
                pages: 1,
            });
        }
        Ok(Self {
            runs,
            view: Mutex::new(None),
        })
    }

    fn address(&self) -> Result<usize, u32> {
        if let [run] = self.runs.as_slice() {
            return run.first.section.host_view.commit(run);
        }
        let mut view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(view) = &*view {
            return Ok(view.base);
        }
        let installed = HostView::install(&self.runs)?;
        Ok(view.insert(installed).base)
    }
}

impl SectionView {
    fn commit(&self, run: &Run) -> Result<usize, u32> {
        let section = &run.first.section;
        let mut view = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let view = match &mut *view {
            Some(view) => view,
            empty => empty.insert(InstalledView::new(section)?),
        };
        let pages = run.first.index..run.first.index + run.pages;
        let address = view.base + pages.start * PAGE;
        if !view.committed[pages.clone()].iter().all(|&ready| ready) {
            commit(address, run.pages * PAGE)?;
            view.committed[pages].fill(true);
        }
        Ok(address)
    }
}

impl InstalledView {
    fn new(section: &Section) -> Result<Self, u32> {
        let mut committed = Vec::new();
        committed
            .try_reserve_exact(section.pages)
            .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
        committed.resize(section.pages, false);
        let base = map_section(section, 0, 0, section.pages * PAGE, 0)?;
        Ok(Self { base, committed })
    }
}

impl Drop for InstalledView {
    fn drop(&mut self) {
        unmap(self.base);
    }
}

impl HostView {
    fn install(runs: &[Run]) -> Result<Self, u32> {
        let bytes = runs.iter().map(|run| run.pages).sum::<usize>() * PAGE;
        let mut mapped = Vec::new();
        mapped
            .try_reserve_exact(runs.len())
            .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
        let base = unsafe {
            VirtualAlloc2(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                bytes,
                PLACEHOLDER_RESERVATION,
                PAGE_NOACCESS,
                ptr::null_mut(),
                0,
            )
        }
        .expose_provenance();
        if base == 0 {
            return Err(unsafe { GetLastError() });
        }
        let mut view = Self {
            base,
            mapped,
            unmapped: base,
            end: base + bytes,
        };
        for run in runs {
            view.append(run)?;
        }
        Ok(view)
    }

    fn append(&mut self, run: &Run) -> Result<(), u32> {
        let base = self.unmapped;
        let bytes = run.pages * PAGE;
        if base + bytes < self.end && !split_placeholder(base, bytes) {
            return Err(unsafe { GetLastError() });
        }
        self.unmapped = base + bytes;
        let section = &run.first.section;
        map_section(
            section,
            base,
            run.first.index,
            bytes,
            MEM_REPLACE_PLACEHOLDER,
        )
        .inspect_err(|_| release_placeholder(base))?;
        self.mapped.push(base);
        commit(base, bytes)
    }
}

impl Drop for HostView {
    fn drop(&mut self) {
        for &base in &self.mapped {
            unmap(base);
        }
        if self.unmapped < self.end {
            release_placeholder(self.unmapped);
        }
    }
}

fn map_section(
    section: &Section,
    base: usize,
    first_page: usize,
    bytes: usize,
    kind: u32,
) -> Result<usize, u32> {
    let address = unsafe {
        MapViewOfFile3(
            section.handle.as_raw_handle(),
            INVALID_HANDLE_VALUE,
            ptr::with_exposed_provenance(base),
            (first_page * PAGE) as u64,
            bytes,
            kind,
            PAGE_READWRITE,
            ptr::null_mut(),
            0,
        )
    }
    .Value;
    if address.is_null() {
        return Err(unsafe { GetLastError() });
    }
    Ok(address.expose_provenance())
}

fn unmap(base: usize) {
    let view = MEMORY_MAPPED_VIEW_ADDRESS {
        Value: ptr::with_exposed_provenance_mut(base),
    };
    unsafe { UnmapViewOfFile2(INVALID_HANDLE_VALUE, view, 0) };
}

fn commit(base: usize, bytes: usize) -> Result<(), u32> {
    let address = ptr::with_exposed_provenance(base);
    if unsafe { VirtualAlloc(address, bytes, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
        return Err(unsafe { GetLastError() });
    }
    Ok(())
}

fn release_placeholder(base: usize) {
    unsafe { VirtualFree(ptr::with_exposed_provenance_mut(base), 0, MEM_RELEASE) };
}

fn status(error: u32) -> i32 {
    match error {
        ERROR_NOT_ENOUGH_MEMORY | ERROR_COMMITMENT_LIMIT => E_OUTOFMEMORY,
        _ => E_FAIL,
    }
}

#[unsafe(export_name = "SxngRetainPhysicalPages")]
unsafe extern "system" fn retain(pages: *const usize, count: usize, token: *mut u64) -> i32 {
    if pages.is_null()
        || !pages.is_aligned()
        || !(1..=physical::MAX_PAGES).contains(&count)
        || token.is_null()
        || !token.is_aligned()
    {
        return E_INVALIDARG;
    }
    match physical::retain(unsafe { slice::from_raw_parts(pages, count) }) {
        Ok(retained) => {
            unsafe { token.write(retained) };
            S_OK
        }
        Err(ERROR_NOT_ENOUGH_MEMORY) => E_OUTOFMEMORY,
        Err(_) => E_INVALIDARG,
    }
}

#[unsafe(export_name = "SxngMapRetainedPhysicalPages")]
unsafe extern "system" fn map(token: u64, address: *mut *mut c_void) -> i32 {
    if address.is_null() || !address.is_aligned() {
        return E_INVALIDARG;
    }
    let Some(retained) = physical::retained(token) else {
        return E_INVALIDARG;
    };
    match retained.address() {
        Ok(base) => {
            unsafe { address.write(ptr::with_exposed_provenance_mut(base)) };
            S_OK
        }
        Err(error) => status(error),
    }
}

#[unsafe(export_name = "SxngReleasePhysicalPages")]
extern "system" fn release(token: u64) -> i32 {
    match physical::release_retained(token) {
        Some(retained) => {
            drop::<Arc<RetainedPages>>(retained);
            S_OK
        }
        None => E_INVALIDARG,
    }
}
