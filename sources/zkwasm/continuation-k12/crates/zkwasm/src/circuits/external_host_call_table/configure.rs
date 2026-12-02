use halo2_proofs::arithmetic::FieldExt;
use halo2_proofs::plonk::ConstraintSystem;
use halo2_proofs::plonk::Expression;
use halo2_proofs::plonk::VirtualCells;
use specs::external_host_call_table::encode::encode_host_call_entry;
use std::marker::PhantomData;

use crate::circuits::traits::ConfigureLookupTable;
use crate::curr;
use crate::fixed_curr;

use super::ExternalHostCallTableConfig;

impl<F: FieldExt> ExternalHostCallTableConfig<F> {
    pub(in crate::circuits) fn configure(meta: &mut ConstraintSystem<F>) -> Self {
        #[cfg(not(feature = "experimental-banked-continuation"))]
        let (opcode, operand) = (meta.named_advice_column("shared_opcodes".to_string()),
            meta.named_advice_column("shared_operands".to_string()));
        // External host calls are rejected by the experimental subset; these
        // unused helper columns require ordinary blinding for Blake2b.
        #[cfg(feature = "experimental-banked-continuation")]
        let (opcode, operand) = (meta.advice_column(), meta.advice_column());
        Self {
            idx: meta.fixed_column(),
            opcode,
            operand,
            _phantom: PhantomData,
        }
    }
}

impl<F: FieldExt> ConfigureLookupTable<F> for ExternalHostCallTableConfig<F> {
    fn configure_in_table(
        &self,
        meta: &mut ConstraintSystem<F>,
        key: &'static str,
        expr: impl FnOnce(&mut VirtualCells<'_, F>) -> Vec<Expression<F>>,
    ) {
        meta.lookup_any(key, |meta| {
            vec![(
                expr(meta).pop().unwrap(),
                encode_host_call_entry(
                    fixed_curr!(meta, self.idx),
                    curr!(meta, self.opcode),
                    curr!(meta, self.operand),
                ),
            )]
        });
    }
}
