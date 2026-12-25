use std::{
    collections::BTreeMap,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr,
    sync::Arc,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_INVALID_ADDRESS, ERROR_NOT_ENOUGH_MEMORY, GetLastError, INVALID_HANDLE_VALUE,
    },
    System::{
        Memory::{
            MEM_COMMIT, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER,
            MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3, PAGE_READWRITE, UnmapViewOfFile2,
            VirtualAlloc, VirtualFree,
        },
        SystemServices::MEM_COALESCE_PLACEHOLDERS,
    },
};

use super::{
    XBOX_PHYSICAL_PAGE_BYTES as PAGE,
    host::{self, Region, RegionSignature},
};

const MAX_VIEW_PAGES: usize = 64;

#[derive(Clone)]
pub(super) struct SectionPage {
    pub section: Arc<Section>,
    pub index: usize,
}

#[repr(C)]
pub(super) struct AliasRange {
    pub destination: usize,
    pub source: usize,
    pub pages: usize,
}

pub(super) struct PageUpdate {
    pub destination: usize,
    pub pages: usize,
    pub source: PageSource,
}

pub(super) enum PageSource {
    Consecutive(usize),
    Repeated(usize),
    Unmapped,
}

pub(super) struct Section {
    pub handle: OwnedHandle,
    pub pages: usize,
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
    ready: bool,
    generation: u64,
}

#[derive(Clone, Copy)]
struct Reservation {
    end: usize,
    signature: RegionSignature,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Requirement {
    Owned,
    Mapped,
    Placeholder,
}

enum SpanState {
    Placeholder,
    Mapped { base: usize },
    Lost,
}

struct ObservedSpan {
    end: usize,
    state: SpanState,
}

pub(super) struct Usage {
    pub reservations: usize,
    pub reserved_bytes: usize,
    pub views: usize,
    pub mapped_bytes: usize,
    pub ready_bytes: usize,
}

pub(super) struct SectionUsage {
    pub pages: usize,
    pub mapped: Vec<(usize, usize)>,
}

impl SectionUsage {
    pub fn new(pages: usize) -> Self {
        Self {
            pages,
            mapped: Vec::new(),
        }
    }
}

pub(super) struct CapturedView {
    base: usize,
    generation: u64,
    pub section: usize,
    pub first_page: usize,
    pub end_page: usize,
}

pub(super) struct CapturedRange {
    pub address: usize,
    pub bytes: usize,
    pub views: Vec<CapturedView>,
}

pub(super) struct Mappings {
    reservations: BTreeMap<usize, Reservation>,
    views: BTreeMap<usize, View>,
    next_generation: u64,
}

impl Mappings {
    pub(super) const fn new() -> Self {
        Self {
            reservations: BTreeMap::new(),
            views: BTreeMap::new(),
            next_generation: 1,
        }
    }

    pub(super) fn reserve(&mut self, base: usize, bytes: usize) -> Result<(), u32> {
        let end = base.checked_add(bytes).ok_or(ERROR_INVALID_ADDRESS)?;
        let signature = Region::placeholder_signature(base, bytes)?;
        self.retire_range(base, end);
        self.reservations
            .insert(base, Reservation { end, signature });
        Ok(())
    }

    fn reservation_at(&self, address: usize) -> Option<(usize, Reservation)> {
        self.reservations
            .range(..=address)
            .next_back()
            .filter(|&(_, reservation)| address < reservation.end)
            .map(|(&base, &reservation)| (base, reservation))
    }

    fn recorded_contains(&self, base: usize, bytes: usize) -> bool {
        base.checked_add(bytes).is_some_and(|end| {
            self.reservation_at(base)
                .is_some_and(|(_, reservation)| end <= reservation.end)
        })
    }

    fn retire_views(&mut self, start: usize, end: usize) {
        loop {
            let next = self
                .view_at(start)
                .map(|(base, _)| base)
                .or_else(|| self.views.range(start..end).next().map(|(&base, _)| base));
            let Some(base) = next else { break };
            self.views.remove(&base);
        }
    }

    fn retire_range(&mut self, start: usize, end: usize) {
        self.retire_views(start, end);
        loop {
            let next = self.reservation_at(start).or_else(|| {
                self.reservations
                    .range(start..end)
                    .next()
                    .map(|(&base, &reservation)| (base, reservation))
            });
            let Some((base, reservation)) = next else {
                break;
            };
            self.reservations.remove(&base);
            if base < start {
                self.reservations.insert(
                    base,
                    Reservation {
                        end: start,
                        ..reservation
                    },
                );
            }
            if reservation.end > end {
                self.reservations.insert(end, reservation);
                break;
            }
        }
    }

    pub(super) fn validate(&mut self, base: usize, bytes: usize, mapped_only: bool) -> bool {
        self.validate_requirement(
            base,
            bytes,
            if mapped_only {
                Requirement::Mapped
            } else {
                Requirement::Owned
            },
        )
    }

    pub(super) fn capture(&mut self, address: usize, bytes: usize) -> Result<CapturedRange, u32> {
        if !self.validate(address, bytes, true) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let mut views = Vec::new();
        let end = address + bytes;
        let mut cursor = address;
        while cursor < end {
            let (base, view) = self.view_at(cursor).ok_or(ERROR_INVALID_ADDRESS)?;
            let stop = end.min(base + view.pages * PAGE);
            views.try_reserve(1).map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
            views.push(CapturedView {
                base,
                generation: view.generation,
                section: Arc::as_ptr(&view.first.section).addr(),
                first_page: view.first.index + (cursor - base) / PAGE,
                end_page: view.first.index + (stop - base).div_ceil(PAGE),
            });
            cursor = stop;
        }
        Ok(CapturedRange {
            address,
            bytes,
            views,
        })
    }

    pub(super) fn matches_capture(&mut self, capture: &CapturedRange) -> bool {
        self.validate(capture.address, capture.bytes, true)
            && capture.views.iter().all(|captured| {
                self.views
                    .get(&captured.base)
                    .is_some_and(|view| view.generation == captured.generation)
            })
    }

    fn validate_requirement(
        &mut self,
        base: usize,
        bytes: usize,
        requirement: Requirement,
    ) -> bool {
        let Some(end) = base.checked_add(bytes).filter(|&end| end > base) else {
            return false;
        };
        let Some((_, reservation)) = self.reservation_at(base) else {
            return false;
        };
        if end > reservation.end {
            return false;
        }
        let mut next = base;
        while next < end {
            let Some(span) = self.observe(next, reservation.signature) else {
                return false;
            };
            let stop = span.end.min(end);
            match (requirement, span.state) {
                (Requirement::Owned, SpanState::Placeholder | SpanState::Mapped { .. })
                | (Requirement::Placeholder, SpanState::Placeholder) => {}
                (Requirement::Mapped, SpanState::Mapped { base }) => {
                    if !self.check_ready(base, next, stop, span.end) {
                        return false;
                    }
                }
                _ => return false,
            }
            next = stop;
        }
        true
    }

    fn observe(&mut self, address: usize, signature: RegionSignature) -> Option<ObservedSpan> {
        let region = match Region::query(address) {
            Ok(region) => region,
            Err(_) => {
                if let Some((start, end)) = host::free_span(address) {
                    self.retire_range(start, end);
                    return Some(ObservedSpan {
                        end,
                        state: SpanState::Lost,
                    });
                }
                if let Some((base, _)) = self.view_at(address)
                    && let Some(view) = self.views.get_mut(&base)
                {
                    view.ready = false;
                }
                return None;
            }
        };
        let state = if let Some((base, view)) = self.view_at(address)
            && region.is_pagefile_view(base, base + view.pages * PAGE)
        {
            SpanState::Mapped { base }
        } else if region.is_placeholder(signature) {
            self.retire_views(region.base, region.end);
            SpanState::Placeholder
        } else {
            self.retire_range(region.base, region.end);
            SpanState::Lost
        };
        Some(ObservedSpan {
            end: region.end,
            state,
        })
    }

    fn check_ready(&mut self, base: usize, start: usize, end: usize, view_end: usize) -> bool {
        let ready = host::is_committed_view(start, end, base);
        if (!ready || (start == base && end == view_end))
            && let Some(view) = self.views.get_mut(&base)
        {
            view.ready = ready;
        }
        ready
    }

    fn reconcile(&mut self) {
        let mut address = 0;
        loop {
            let next = self.reservation_at(address).or_else(|| {
                self.reservations
                    .range(address..)
                    .next()
                    .map(|(&base, &reservation)| (base, reservation))
            });
            let Some((base, reservation)) = next else {
                break;
            };
            let start = address.max(base);
            address = self
                .observe(start, reservation.signature)
                .map_or(reservation.end, |span| span.end.min(reservation.end));
        }
    }

    pub(super) fn retire_stale_section(&mut self, section: &Arc<Section>) {
        let affected: Vec<_> = self
            .views
            .iter()
            .filter(|(_, view)| Arc::ptr_eq(&view.first.section, section))
            .map(|(&base, view)| (base, view.pages * PAGE))
            .collect();
        for (base, bytes) in affected {
            self.validate(base, bytes, false);
        }
    }

    pub(super) fn usage(
        &mut self,
        sections: &mut BTreeMap<usize, SectionUsage>,
        check_readiness: bool,
    ) -> Usage {
        self.reconcile();
        for (&base, view) in &mut self.views {
            let section = &view.first.section;
            sections
                .entry(Arc::as_ptr(section).addr())
                .or_insert_with(|| SectionUsage::new(section.pages))
                .mapped
                .push((view.first.index, view.first.index + view.pages));
            if check_readiness {
                view.ready = host::is_committed_view(base, base + view.pages * PAGE, base);
            }
        }
        Usage {
            reservations: self.reservations.len(),
            reserved_bytes: self
                .reservations
                .iter()
                .map(|(&base, reservation)| reservation.end - base)
                .sum(),
            views: self.views.len(),
            mapped_bytes: self.views.values().map(|view| view.pages * PAGE).sum(),
            ready_bytes: self
                .views
                .values()
                .filter(|view| view.ready)
                .map(|view| view.pages * PAGE)
                .sum(),
        }
    }

    pub(super) fn validate_span(&mut self, mut start: usize, end: usize) -> bool {
        while start < end {
            let Some((_, reservation)) = self.reservation_at(start) else {
                return false;
            };
            let stop = end.min(reservation.end);
            if !self.validate(start, stop - start, false) {
                return false;
            }
            start = stop;
        }
        true
    }

    fn validate_changes(&mut self, changes: &BTreeMap<usize, Option<SectionPage>>) -> bool {
        let mut pending = None;
        for &address in changes.keys() {
            let Some(end) = address.checked_add(PAGE) else {
                return false;
            };
            if !address.is_multiple_of(PAGE) {
                return false;
            }
            if let Some((start, stop)) = pending {
                if address == stop {
                    pending = Some((start, end));
                    continue;
                }
                if !self.validate_span(start, stop) {
                    return false;
                }
            }
            pending = Some((address, end));
        }
        pending.is_none_or(|(start, stop)| self.validate_span(start, stop))
    }

    fn view_at(&self, address: usize) -> Option<(usize, &View)> {
        self.views
            .range(..=address)
            .next_back()
            .filter(|&(&base, view)| address - base < view.pages * PAGE)
            .map(|(&base, view)| (base, view))
    }

    pub(super) fn equivalent(
        &self,
        address: usize,
        desired: Option<(&Arc<Section>, usize)>,
    ) -> bool {
        match (self.view_at(address), desired) {
            (None, None) => true,
            (Some((base, view)), Some((section, index))) => {
                view.ready
                    && Arc::ptr_eq(&view.first.section, section)
                    && view.first.index + (address - base) / PAGE == index
            }
            _ => false,
        }
    }

    pub(super) fn update(
        &mut self,
        mut changes: BTreeMap<usize, Option<SectionPage>>,
    ) -> Result<(), u32> {
        if !self.validate_changes(&changes) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let mut previous = BTreeMap::new();
        changes.retain(
            |&address, desired| match (self.view_at(address), desired.as_ref()) {
                (None, None) => false,
                (None, Some(_)) => true,
                (Some((base, view)), page) => {
                    if view.ready
                        && page
                            .is_some_and(|page| view.first.matches(page, (address - base) / PAGE))
                    {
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

    pub(super) fn update_page_ranges(
        &mut self,
        ranges: impl Iterator<Item = Result<PageUpdate, u32>>,
    ) -> Result<(), u32> {
        let mut changes = BTreeMap::new();
        for range in ranges {
            let PageUpdate {
                destination,
                pages,
                source,
            } = range?;
            let bytes = pages.checked_mul(PAGE).ok_or(ERROR_INVALID_ADDRESS)?;
            let end = destination
                .checked_add(bytes)
                .ok_or(ERROR_INVALID_ADDRESS)?;
            if pages == 0 || !destination.is_multiple_of(PAGE) {
                return Err(ERROR_INVALID_ADDRESS);
            }
            match source {
                PageSource::Consecutive(source) => {
                    self.stage_consecutive(&mut changes, source, destination, bytes)?;
                }
                PageSource::Repeated(source) => {
                    if !source.is_multiple_of(PAGE) || !self.validate(source, PAGE, true) {
                        return Err(ERROR_INVALID_ADDRESS);
                    }
                    let (base, view) = self.view_at(source).ok_or(ERROR_INVALID_ADDRESS)?;
                    let first = view.first.following((source - base) / PAGE);
                    for address in (destination..end).step_by(PAGE) {
                        changes.insert(address, Some(first.clone()));
                    }
                }
                PageSource::Unmapped => {
                    for address in (destination..end).step_by(PAGE) {
                        changes.insert(address, None);
                    }
                }
            }
        }
        self.update(changes)
    }

    fn stage_consecutive(
        &mut self,
        changes: &mut BTreeMap<usize, Option<SectionPage>>,
        mut source: usize,
        mut destination: usize,
        bytes: usize,
    ) -> Result<(), u32> {
        let end = source.checked_add(bytes).ok_or(ERROR_INVALID_ADDRESS)?;
        if !source.is_multiple_of(PAGE) || !self.validate(source, bytes, true) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        while source < end {
            let (base, view) = self.view_at(source).ok_or(ERROR_INVALID_ADDRESS)?;
            let index = (source - base) / PAGE;
            let count = (view.pages - index).min((end - source) / PAGE);
            for page in 0..count {
                changes.insert(
                    destination + page * PAGE,
                    Some(view.first.following(index + page)),
                );
            }
            source += count * PAGE;
            destination += count * PAGE;
        }
        Ok(())
    }

    fn restore(&mut self, previous: impl IntoIterator<Item = (usize, View)>) {
        for (base, view) in previous {
            let _ = self.map(base, &view);
        }
    }

    fn unmap(&mut self, base: usize) -> Result<(), u32> {
        let bytes = self.views.get(&base).ok_or(ERROR_INVALID_ADDRESS)?.pages * PAGE;
        if !Region::query(base).is_ok_and(|region| region.is_pagefile_view(base, base + bytes)) {
            self.validate(base, bytes, false);
            return Err(ERROR_INVALID_ADDRESS);
        }
        restore_placeholder(base)?;
        self.views.remove(&base);
        Ok(())
    }

    fn map(&mut self, base: usize, view: &View) -> Result<(), u32> {
        let bytes = view.pages * PAGE;
        if !self.validate_requirement(base, bytes, Requirement::Placeholder) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let generation = self.next_generation;
        self.next_generation = generation.checked_add(1).ok_or(ERROR_NOT_ENOUGH_MEMORY)?;
        let replace = || {
            unsafe {
                MapViewOfFile3(
                    view.first.section.handle.as_raw_handle(),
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
                self.views.insert(
                    base,
                    View {
                        ready: false,
                        generation,
                        ..view.clone()
                    },
                );
            }
            return Err(error);
        }

        self.views.insert(
            base,
            View {
                ready: true,
                generation,
                ..view.clone()
            },
        );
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
                && self.recorded_contains(*base, (view.pages + 1) * PAGE)
            {
                view.pages += 1;
            } else {
                runs.push((
                    address,
                    View {
                        first: page,
                        pages: 1,
                        ready: false,
                        generation: 0,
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
