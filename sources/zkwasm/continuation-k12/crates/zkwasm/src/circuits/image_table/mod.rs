use halo2_proofs::arithmetic::FieldExt;
#[cfg(feature = "uniform-circuit")]
use halo2_proofs::plonk::Advice;
use halo2_proofs::plonk::Column;
use halo2_proofs::plonk::Expression;
use halo2_proofs::plonk::Fixed;
use halo2_proofs::plonk::VirtualCells;
use std::marker::PhantomData;

use super::utils::image_table::image_table_init_offset;
use super::utils::image_table::GLOBAL_CAPABILITY;
use super::utils::image_table::STACK_CAPABILITY;
use super::zkwasm_circuit::RESERVE_ROWS;

mod assign;
mod configure;

pub const IMAGE_COL_NAME: &str = "img_col";

pub const PAGE_SIZE: u32 = 64 * 1024;
// A block is 8 bytes
pub const PAGE_ENTRIES: u32 = PAGE_SIZE / 8;

/// The compact checked profile proves heap bounds with a u16 remainder:
/// `block + width + remainder = pages * PAGE_ENTRIES`.
/// Eight pages are the largest value whose remainder always fits in u16.
#[cfg(feature = "low-k-checked")]
pub const LOW_K_MAX_MEMORY_PAGES: u32 = 8;

/// Compute maximal number of pages supported by the circuit.
/// circuit size - reserved rows for blind - init memory entries base offset
///   - stack entries - global entries
pub fn compute_maximal_pages(k: u32, instruction_number: usize, br_table_number: usize) -> u32 {
    #[cfg(feature = "experimental-banked-continuation")]
    { let _ = (k, instruction_number, br_table_number); LOW_K_MAX_MEMORY_PAGES }
    #[cfg(not(feature = "experimental-banked-continuation"))]
    {
    let init_memory_offset = image_table_init_offset(instruction_number, br_table_number);
    let reserved = RESERVE_ROWS
        + init_memory_offset
        + 1 // Default init-memory lookup entry.
        + STACK_CAPABILITY
        + GLOBAL_CAPABILITY;
    let rows = (1usize << k).saturating_sub(reserved);

    // A block is 8 bytes.
    let bytes = rows * 8;

    (bytes / PAGE_SIZE as usize).try_into().unwrap()
    }
}

#[allow(dead_code)]
#[derive(Clone)]
pub struct ImageTableConfig<F: FieldExt> {
    #[cfg(feature = "experimental-banked-continuation")]
    pub(crate) banked: super::utils::banked_memory::BankedMemoryConfig<F>,
    #[cfg(feature = "experimental-banked-continuation")]
    pub(crate) public_io: super::utils::banked_io::BankedIoConfig,
    memory_addr_sel: Option<Column<Fixed>>,
    #[cfg(feature = "uniform-circuit")]
    col: Column<Advice>,
    #[cfg(not(feature = "uniform-circuit"))]
    col: Column<Fixed>,
    _mark: PhantomData<F>,
}

impl<F: FieldExt> ImageTableConfig<F> {
    pub(crate) fn expr(&self, meta: &mut VirtualCells<F>) -> Expression<F> {
        cfg_if::cfg_if! {
            if #[cfg(feature="uniform-circuit")] {
                crate::curr!(meta, self.col)
            } else {
                crate::fixed_curr!(meta, self.col)
            }
        }
    }
}

#[derive(Clone)]
pub struct ImageTableChip<F: FieldExt> {
    config: ImageTableConfig<F>,
}

impl<F: FieldExt> ImageTableChip<F> {
    pub fn new(config: ImageTableConfig<F>) -> Self {
        ImageTableChip { config }
    }
}
