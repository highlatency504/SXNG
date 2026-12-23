use std::{
    collections::BTreeMap,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr,
    sync::Arc,
};

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_ADDRESS, GetLastError, INVALID_HANDLE_VALUE},
    System::{
        Memory::{
            MEM_COMMIT, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER,
            MEM_RESERVE, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3,
            PAGE_READWRITE, UnmapViewOfFile2, VirtualAlloc, VirtualFree, VirtualQuery,
        },
        SystemServices::MEM_COALESCE_PLACEHOLDERS,
    },
};

use super::XBOX_PHYSICAL_PAGE_BYTES as PAGE;

const MAX_VIEW_PAGES: usize = 64;

#[derive(Clone)]
pub(super) struct SectionPage {
    pub section: Arc<OwnedHandle>,
    pub index: usize,
}

impl SectionPage {
    fn following(&self, pages: usize) -> Self {
        Self {
            section: Arc::clone(&self.section),
            index: self.index + pages,
        }
    }

    fn matches(&self, next: &Self, distance: usize) -> bool {
        Arc::ptr_eq(&self.section, &next.section) && self.index + distance == next.index
    }
}

#[derive(Clone)]
struct View {
    first: SectionPage,
    pages: usize,
}

pub(super) struct Mappings {
    reservations: BTreeMap<usize, usize>,
    views: BTreeMap<usize, View>,
}

impl Mappings {
    pub(super) const fn new() -> Self {
        Self {
            reservations: BTreeMap::new(),
            views: BTreeMap::new(),
        }
    }

    pub(super) fn reserve(&mut self, base: usize, bytes: usize) {
        let end = base + bytes;
        self.reservations
            .retain(|start, stop| *stop <= base || *start >= end);
        self.reservations.insert(base, end);
    }

    pub(super) fn contains(&self, base: usize, bytes: usize) -> bool {
        base.checked_add(bytes).is_some_and(|end| {
            self.reservations
                .range(..=base)
                .next_back()
                .is_some_and(|(_, reserved_end)| end <= *reserved_end)
        })
    }

    pub(super) fn mapped(&self, base: usize, bytes: usize) -> bool {
        let Some(end) = base.checked_add(bytes) else {
            return false;
        };
        let mut next = base;
        while next < end {
            let Some((start, view)) = self.view_at(next) else {
                return false;
            };
            next = start + view.pages * PAGE;
        }
        true
    }

    fn view_at(&self, address: usize) -> Option<(usize, &View)> {
        self.views
            .range(..=address)
            .next_back()
            .filter(|&(&base, view)| address - base < view.pages * PAGE)
            .map(|(&base, view)| (base, view))
    }

    pub(super) fn update(
        &mut self,
        mut changes: BTreeMap<usize, Option<SectionPage>>,
    ) -> Result<(), u32> {
        if changes
            .keys()
            .any(|&address| !address.is_multiple_of(PAGE) || !self.contains(address, PAGE))
        {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let mut previous = BTreeMap::new();
        changes.retain(
            |&address, desired| match (self.view_at(address), desired.as_ref()) {
                (None, None) => false,
                (None, Some(_)) => true,
                (Some((base, view)), page) => {
                    if page.is_some_and(|page| view.first.matches(page, (address - base) / PAGE)) {
                        return false;
                    }
                    previous.entry(base).or_insert_with(|| view.clone());
                    true
                }
            },
        );
        for (&base, view) in &previous {
            for index in 0..view.pages {
                changes
                    .entry(base + index * PAGE)
                    .or_insert_with(|| Some(view.first.following(index)));
            }
        }

        for (lifted, &base) in previous.keys().enumerate() {
            if let Err(error) = self.unmap(base) {
                self.restore(previous.into_iter().take(lifted));
                return Err(error);
            }
        }

        let mut installed = Vec::new();
        for (base, view) in self.grouped(changes) {
            if let Err(error) = self.map(base, &view) {
                for base in installed.into_iter().rev() {
                    let _ = self.unmap(base);
                }
                self.restore(previous);
                return Err(error);
            }
            installed.push(base);
        }
        Ok(())
    }

    fn restore(&mut self, previous: impl IntoIterator<Item = (usize, View)>) {
        for (base, view) in previous {
            let _ = self.map(base, &view);
        }
    }

    fn unmap(&mut self, base: usize) -> Result<(), u32> {
        restore_placeholder(base)?;
        self.views.remove(&base);
        Ok(())
    }

    fn map(&mut self, base: usize, view: &View) -> Result<(), u32> {
        let bytes = view.pages * PAGE;
        if !self.contains(base, bytes) || !is_reserved(base, bytes) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let replace = || {
            unsafe {
                MapViewOfFile3(
                    view.first.section.as_raw_handle(),
                    INVALID_HANDLE_VALUE,
                    ptr::with_exposed_provenance(base),
                    (view.first.index * PAGE) as u64,
                    bytes,
                    MEM_REPLACE_PLACEHOLDER,
                    PAGE_READWRITE,
                    ptr::null_mut(),
                    0,
                )
            }
            .Value
        };
        let mut address = replace();
        if address.is_null() {
            if split_placeholder(base, bytes) {
                address = replace();
            } else if view.pages > 1 {
                split_placeholder(base, PAGE);
                split_placeholder(base + bytes - PAGE, PAGE);
                if unsafe {
                    VirtualFree(
                        ptr::with_exposed_provenance_mut(base),
                        bytes,
                        MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS,
                    )
                } != 0
                {
                    address = replace();
                }
            }
        }
        if address.is_null() {
            return Err(unsafe { GetLastError() });
        }
        if unsafe { VirtualAlloc(address, bytes, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
            let error = unsafe { GetLastError() };
            if restore_placeholder(base).is_err() {
                self.views.insert(base, view.clone());
            }
            return Err(error);
        }

        self.views.insert(base, view.clone());
        Ok(())
    }

    fn grouped(&self, changes: BTreeMap<usize, Option<SectionPage>>) -> Vec<(usize, View)> {
        let mut runs: Vec<(usize, View)> = Vec::new();
        for (address, page) in changes {
            let Some(page) = page else { continue };
            if let Some((base, view)) = runs.last_mut()
                && view.pages < MAX_VIEW_PAGES
                && *base + view.pages * PAGE == address
                && view.first.matches(&page, view.pages)
                && self.contains(*base, (view.pages + 1) * PAGE)
            {
                view.pages += 1;
            } else {
                runs.push((
                    address,
                    View {
                        first: page,
                        pages: 1,
                    },
                ));
            }
        }
        runs
    }
}

fn split_placeholder(base: usize, bytes: usize) -> bool {
    (unsafe {
        VirtualFree(
            ptr::with_exposed_provenance_mut(base),
            bytes,
            MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
        )
    }) != 0
}

fn is_reserved(base: usize, bytes: usize) -> bool {
    let mut address = base;
    while address < base + bytes {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if unsafe {
            VirtualQuery(
                ptr::with_exposed_provenance(address),
                &mut info,
                size_of_val(&info),
            )
        } == 0
            || info.State != MEM_RESERVE
        {
            return false;
        }
        address = info.BaseAddress.addr() + info.RegionSize;
    }
    true
}

fn restore_placeholder(base: usize) -> Result<(), u32> {
    if unsafe {
        UnmapViewOfFile2(
            INVALID_HANDLE_VALUE,
            MEMORY_MAPPED_VIEW_ADDRESS {
                Value: ptr::with_exposed_provenance_mut(base),
            },
            MEM_PRESERVE_PLACEHOLDER,
        )
    } == 0
    {
        return Err(unsafe { GetLastError() });
    }
    Ok(())
}
