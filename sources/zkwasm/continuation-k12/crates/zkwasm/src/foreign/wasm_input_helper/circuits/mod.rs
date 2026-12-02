use std::marker::PhantomData;

use halo2_proofs::arithmetic::FieldExt;
use halo2_proofs::plonk::Column;
use halo2_proofs::plonk::Fixed;
use halo2_proofs::plonk::Instance;

pub mod config;

pub const WASM_INPUT_FOREIGN_TABLE_KEY: &str = "wasm-input-helper-table";

#[derive(Clone)]
pub struct WasmInputHelperTableConfig<F: FieldExt> {
    #[cfg(not(feature = "experimental-banked-continuation"))]
    from_zero_index: Column<Fixed>,
    #[cfg(not(feature = "experimental-banked-continuation"))]
    input: Column<Instance>,
    #[cfg(feature = "experimental-banked-continuation")]
    banked: crate::circuits::utils::banked_io::BankedIoConfig,
    _mark: PhantomData<F>,
}
