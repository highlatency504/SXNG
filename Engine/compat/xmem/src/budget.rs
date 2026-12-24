use std::sync::Mutex;

use windows_sys::Win32::Foundation::{
    E_INVALIDARG, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, ERROR_NOT_SUPPORTED, S_OK,
};

use super::{XBOX_PHYSICAL_PAGE_BYTES, error, statistics};

const TRANSFER_QUANTUM: usize = 2 * 1024 * 1024;
const TITLE_TO_SYSTEM: u32 = 0;

#[derive(Clone, Copy)]
struct Budget {
    standard: usize,
    graphics: usize,
    transferred: usize,
}

static BUDGET: Mutex<Option<Budget>> = Mutex::new(None);

#[repr(C)]
#[derive(Default)]
struct WorkingSet {
    title_limit: usize,
    title_used: usize,
    tools_limit: usize,
    tools_used: usize,
    stack_used: u32,
    physical_pages: u32,
    gpu_optimal_limit: usize,
    gpu_optimal_used: usize,
    tools_gpu_optimal_limit: usize,
    tools_gpu_optimal_used: usize,
    kernel_pool_used: u32,
    kernel_pool_limit: u32,
}

const _: () = assert!(size_of::<WorkingSet>() == 80);

#[unsafe(export_name = "SxngConfigureXMemBudget")]
extern "system" fn configure(standard: usize, graphics: usize) -> i32 {
    if standard
        .checked_add(graphics)
        .is_none_or(|total| total == 0)
    {
        return E_INVALIDARG;
    }
    let mut budget = BUDGET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match *budget {
        None => {
            *budget = Some(Budget {
                standard,
                graphics,
                transferred: 0,
            });
            S_OK
        }
        Some(current) if current.standard == standard && current.graphics == graphics => S_OK,
        Some(_) => E_INVALIDARG,
    }
}

#[unsafe(export_name = "XMemGetWorkingSetStatistics")]
unsafe extern "system" fn working_set(_: u32, out: *mut WorkingSet) -> i32 {
    let budget = *BUDGET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(budget) = budget else {
        return error(ERROR_NOT_SUPPORTED);
    };
    if out.is_null() || !out.is_aligned() {
        return error(ERROR_INVALID_PARAMETER);
    }
    let usage = match statistics::allocation_usage(false) {
        Ok(usage) => usage,
        Err(code) => return error(code),
    };
    let Some(title_used) = usage
        .physical
        .held_pages
        .checked_mul(XBOX_PHYSICAL_PAGE_BYTES)
        .and_then(|bytes| bytes.checked_add(usage.virtual_memory.committed_bytes))
        .and_then(|bytes| bytes.checked_add(usage.cpu_bytes))
    else {
        return error(ERROR_NOT_ENOUGH_MEMORY);
    };
    unsafe {
        out.write(WorkingSet {
            title_limit: budget.standard - budget.transferred + budget.graphics,
            title_used,
            gpu_optimal_limit: budget.graphics,
            ..Default::default()
        });
    }
    1
}

#[unsafe(export_name = "XMemTransferMemory")]
extern "system" fn transfer(kind: u32, bytes: usize) -> i32 {
    let mut current = BUDGET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(budget) = current.as_mut() else {
        return error(ERROR_NOT_SUPPORTED);
    };
    if bytes == 0 {
        return 1;
    }
    if kind != TITLE_TO_SYSTEM {
        return error(ERROR_NOT_SUPPORTED);
    }
    let Some(bytes) = bytes.checked_next_multiple_of(TRANSFER_QUANTUM) else {
        return error(ERROR_INVALID_PARAMETER);
    };
    if bytes > budget.standard - budget.transferred {
        return error(ERROR_NOT_ENOUGH_MEMORY);
    }
    budget.transferred += bytes;
    1
}
