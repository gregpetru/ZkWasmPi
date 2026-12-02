use crate::circuits::utils::Context;
use crate::error::BuildingCircuitError;

use halo2_proofs::arithmetic::FieldExt;
use halo2_proofs::dev::MockProver;
use halo2_proofs::plonk::ConstraintSystem;
use halo2_proofs::plonk::Expression;
use halo2_proofs::plonk::VirtualCells;
use num_bigint::BigUint;
use specs::slice::Slice;
use std::marker::PhantomData;

use self::etable::EVENT_TABLE_ENTRY_ROWS;
#[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
use self::image_table::compute_maximal_pages;
#[cfg(feature = "low-k-checked")]
use self::image_table::LOW_K_MAX_MEMORY_PAGES;
use self::zkwasm_circuit::RESERVE_ROWS;

pub(crate) mod cell;
pub(crate) mod etable;

mod bit_table;
mod external_host_call_table;
mod mtable;
mod traits;

#[cfg(all(feature = "continuation", not(feature = "experimental-banked-continuation")))]
#[path = "./post_image_table/continuation.rs"]
pub mod post_image_table;

#[cfg(feature = "experimental-banked-continuation")]
#[path = "./post_image_table/banked.rs"]
pub mod post_image_table;

#[cfg(not(feature = "continuation"))]
#[path = "./post_image_table/trivial.rs"]
pub mod post_image_table;

pub mod image_table;
#[cfg(feature = "experimental-banked-continuation")]
pub mod banked_chain;
pub mod jtable;
pub mod rtable;
pub mod utils;
pub mod zkwasm_circuit;

#[cfg(feature = "low-k-capacity")]
pub const MIN_K: u32 = 12;
#[cfg(all(not(feature = "compact-circuit"), not(feature = "low-k-capacity")))]
pub const MIN_K: u32 = 18;
#[cfg(all(feature = "compact-circuit", not(feature = "low-k-capacity")))]
pub const MIN_K: u32 = 16;

pub type CompilationTable = specs::CompilationTable;
pub type ExecutionTable<B> = specs::ExecutionTable<B>;

pub(crate) fn compute_slice_capability(k: u32) -> u32 {
    ((1 << k) - RESERVE_ROWS as u32 - 1024) / EVENT_TABLE_ENTRY_ROWS as u32
}

#[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
fn compute_maximal_pages_for_slice(k: u32, slice: &Slice) -> u32 {
    compute_maximal_pages(
        k,
        slice.itable.len() + 1,
        slice.br_table.entries().len() + slice.elem_table.entries().len() + 1,
    )
}

#[cfg(feature = "low-k-checked")]
pub(crate) fn validate_low_k_checked_compilation(
    k: u32,
    configure_table: &specs::configure_table::ConfigureTable,
    imtable: &specs::imtable::InitMemoryTable,
) -> Result<(), BuildingCircuitError> {
    let maximal_pages = configure_table
        .init_memory_pages
        .max(configure_table.maximal_memory_pages);

    if maximal_pages > LOW_K_MAX_MEMORY_PAGES {
        return Err(BuildingCircuitError::PagesExceedLimit(
            maximal_pages,
            LOW_K_MAX_MEMORY_PAGES,
            k,
        ));
    }

    if let Some(entry) = imtable
        .0
        .values()
        .find(|entry| entry.ltype == specs::mtable::LocationType::Heap && entry.value != 0)
    {
        return Err(BuildingCircuitError::LowKCheckedNonZeroHeap(entry.offset));
    }

    Ok(())
}

#[cfg(feature = "low-k-checked")]
fn validate_low_k_checked_slice(k: u32, slice: &Slice) -> Result<(), BuildingCircuitError> {
    #[cfg(not(feature = "experimental-banked-continuation"))]
    validate_low_k_checked_compilation(k, &slice.configure_table, &slice.imtable)?;

    #[cfg(feature = "experimental-banked-continuation")]
    validate_banked_instructions(&slice.itable)?;

    let maximal_pages = [
        slice.initialization_state.initial_memory_pages,
        slice.initialization_state.maximal_memory_pages,
        slice.post_initialization_state.initial_memory_pages,
        slice.post_initialization_state.maximal_memory_pages,
    ]
    .into_iter()
    .chain(
        slice
            .etable
            .entries()
            .iter()
            .map(|entry| entry.allocated_memory_pages),
    )
    .max()
    .unwrap_or(0);

    if maximal_pages > LOW_K_MAX_MEMORY_PAGES {
        return Err(BuildingCircuitError::PagesExceedLimit(
            maximal_pages,
            LOW_K_MAX_MEMORY_PAGES,
            k,
        ));
    }

    Ok(())
}

#[cfg(feature = "experimental-banked-continuation")]
pub(crate) fn validate_banked_instructions(itable: &specs::itable::InstructionTable) -> Result<(), BuildingCircuitError> {
    for entry in itable.iter() {
        match &entry.opcode {
            specs::itable::Opcode::ExternalHostCall { .. } =>
                return Err(BuildingCircuitError::BankedUnsupported("external host calls (cursor/state not carried)")),
            specs::itable::Opcode::InternalHostCall { plugin: specs::host_function::HostPlugin::Context, .. } =>
                return Err(BuildingCircuitError::BankedUnsupported("context IO (stream anchors not implemented)")),
            _ => {}
        }
    }
    Ok(())
}

pub struct OngoingCircuit<F: FieldExt> {
    pub k: u32,
    pub slice: Slice,
    _data: PhantomData<F>,
}

impl<F: FieldExt> OngoingCircuit<F> {
    pub fn new(k: u32, slice: Slice) -> Result<Self, BuildingCircuitError> {
        #[cfg(feature = "low-k-checked")]
        validate_low_k_checked_slice(k, &slice)?;

        #[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
        {
            // entries is empty when called by without_witness
            let allocated_memory_pages = slice
                .etable
                .entries()
                .last()
                .map(|entry| entry.allocated_memory_pages);
            let maximal_pages = compute_maximal_pages_for_slice(k, &slice);
            if let Some(allocated_memory_pages) = allocated_memory_pages {
                if allocated_memory_pages > maximal_pages {
                    return Err(BuildingCircuitError::PagesExceedLimit(
                        allocated_memory_pages,
                        maximal_pages,
                        k,
                    ));
                }
            }
        }

        {
            let etable_entires = slice.etable.entries().len() as u32;
            let etable_capacity = compute_slice_capability(k);

            if etable_entires > etable_capacity {
                return Err(BuildingCircuitError::EtableEntriesExceedLimit(
                    etable_entires,
                    etable_capacity,
                    k,
                ));
            }
        }

        Ok(OngoingCircuit {
            k,
            slice,
            _data: PhantomData,
        })
    }
}

pub struct LastSliceCircuit<F: FieldExt> {
    pub k: u32,
    pub slice: Slice,
    _data: PhantomData<F>,
}

impl<F: FieldExt> LastSliceCircuit<F> {
    pub fn new(k: u32, slice: Slice) -> Result<Self, BuildingCircuitError> {
        #[cfg(feature = "low-k-checked")]
        validate_low_k_checked_slice(k, &slice)?;

        #[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
        {
            // entries is empty when called by without_witness
            let allocated_memory_pages = slice
                .etable
                .entries()
                .last()
                .map(|entry| entry.allocated_memory_pages);
            let maximal_pages = compute_maximal_pages_for_slice(k, &slice);
            if let Some(allocated_memory_pages) = allocated_memory_pages {
                if allocated_memory_pages > maximal_pages {
                    return Err(BuildingCircuitError::PagesExceedLimit(
                        allocated_memory_pages,
                        maximal_pages,
                        k,
                    ));
                }
            }
        }

        {
            let etable_entires = slice.etable.entries().len() as u32;
            let etable_capacity = compute_slice_capability(k);

            if etable_entires > etable_capacity {
                return Err(BuildingCircuitError::EtableEntriesExceedLimit(
                    etable_entires,
                    etable_capacity,
                    k,
                ));
            }
        }

        Ok(LastSliceCircuit {
            k,
            slice,
            _data: PhantomData,
        })
    }
}
pub enum ZkWasmCircuit<F: FieldExt> {
    Ongoing(OngoingCircuit<F>),
    LastSliceCircuit(LastSliceCircuit<F>),
}

impl<F: FieldExt> ZkWasmCircuit<F> {
    pub fn new(k: u32, slice: Slice) -> Result<Self, BuildingCircuitError> {
        if slice.is_last_slice {
            Ok(ZkWasmCircuit::LastSliceCircuit(LastSliceCircuit::new(
                k, slice,
            )?))
        } else {
            Ok(ZkWasmCircuit::Ongoing(OngoingCircuit::new(k, slice)?))
        }
    }

    pub fn mock_test(&self, instances: Vec<F>) -> anyhow::Result<()> {
        #[cfg(feature = "experimental-banked-continuation")]
        let columns = utils::banked_io::encode_public_io(&instances).map_err(anyhow::Error::msg)?;
        #[cfg(not(feature = "experimental-banked-continuation"))]
        let columns = vec![instances];
        match self {
            ZkWasmCircuit::Ongoing(circuit) => {
                let prover = MockProver::run(circuit.k, circuit, columns.clone())?;
                assert_eq!(prover.verify(), Ok(()));
            }
            ZkWasmCircuit::LastSliceCircuit(circuit) => {
                let prover = MockProver::run(circuit.k, circuit, columns.clone())?;
                assert_eq!(prover.verify(), Ok(()));
            }
        }

        Ok(())
    }
}

trait Encode {
    fn encode(&self) -> BigUint;
}

trait Lookup<F: FieldExt> {
    fn encode(&self, meta: &mut VirtualCells<'_, F>) -> Expression<F>;

    fn configure_in_table(
        &self,
        meta: &mut ConstraintSystem<F>,
        key: &'static str,
        expr: impl FnOnce(&mut VirtualCells<'_, F>) -> Expression<F>,
    ) {
        meta.lookup_any(key, |meta| vec![(expr(meta), self.encode(meta))]);
    }
}
