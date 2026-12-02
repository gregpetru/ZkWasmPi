//! Public, bounded IO statement shared by every slice. Logical indices start at
//! one; the terminal VM cursor is copy-constrained to the public length + one.
use halo2_proofs::{arithmetic::FieldExt, circuit::Region,
    plonk::{Column, ConstraintSystem, Error, Expression, Fixed, Instance, VirtualCells}, poly::Rotation};
pub const IO_BANK_ROWS: usize = 2048;
pub const IO_BANKS: usize = 3;
pub const IO_CAPACITY: usize = IO_BANK_ROWS * IO_BANKS;

/// Canonical verifier/prover encoding. No private or sentinel IO is introduced.
pub fn encode_public_io<F: FieldExt>(values: &[F]) -> Result<Vec<Vec<F>>, String> {
    if values.len() > IO_CAPACITY { return Err(format!("public IO length {} exceeds {IO_CAPACITY}",values.len())); }
    let mut columns = vec![vec![F::from(values.len() as u64 + 1)]];
    for bank in 0..IO_BANKS {
        let start = (bank * IO_BANK_ROWS).min(values.len());
        let end = (start + IO_BANK_ROWS).min(values.len());
        columns.push(values[start..end].to_vec());
    }
    Ok(columns)
}
#[derive(Clone)]
pub struct BankedIoConfig {
    pub header: Column<Instance>,
    pub banks: [Column<Instance>; IO_BANKS],
    active: Column<Fixed>, table: Column<Fixed>, index: Column<Fixed>,
}
impl BankedIoConfig {
    pub fn configure<F: FieldExt>(meta: &mut ConstraintSystem<F>) -> Self {
        let header = meta.instance_column();
        meta.enable_equality(header);
        let banks = std::array::from_fn(|_| meta.instance_column());
        Self { header, banks, active:meta.fixed_column(), table:meta.fixed_column(), index:meta.fixed_column() }
    }
    /// Query order: enabled, logical index, value, three one-hot bank selectors.
    /// The VM connects these fields to its constrained IO opcode and cursor.
    pub fn bind<F: FieldExt>(&self, meta: &mut ConstraintSystem<F>,
        query: &dyn Fn(&mut VirtualCells<'_,F>) -> Vec<Expression<F>>) {
        meta.create_gate("public IO enabled and one-hot routing",|meta| {
            let q=query(meta); assert_eq!(q.len(),3+IO_BANKS);
            let active=meta.query_fixed(self.active,Rotation::cur());
            let one=Expression::Constant(F::one());
            let mut constraints=vec![q[0].clone()*(q[0].clone()-one.clone()),
                (one.clone()-q[0].clone())*q[1].clone(),
                (one.clone()-q[0].clone())*q[2].clone()];
            let mut sum=Expression::Constant(F::zero());
            for sel in &q[3..] { constraints.push(sel.clone()*(sel.clone()-one.clone())); sum=sum+sel.clone(); }
            constraints.push(sum-q[0].clone());
            constraints.into_iter().map(|v|active.clone()*v).collect::<Vec<_>>()
        });
        for bank in 0..IO_BANKS {
            meta.lookup_any("public IO exact membership/index/value",|meta| {
                let q=query(meta);
                let selected=meta.query_fixed(self.active,Rotation::cur())*q[3+bank].clone();
                let table=meta.query_fixed(self.table,Rotation::cur());
                let logical=meta.query_fixed(self.index,Rotation::cur())
                    +Expression::Constant(F::from((bank*IO_BANK_ROWS) as u64));
                vec![(selected.clone(),table.clone()),
                    (selected.clone()*q[1].clone(),table.clone()*logical),
                    (selected*q[2].clone(),table*meta.query_instance(self.banks[bank],Rotation::prev()))]
            });
        }
    }
    pub fn assign<F: FieldExt>(&self, region:&Region<'_,F>, usable:usize) -> Result<(),Error> {
        if usable<=IO_BANK_ROWS { return Err(Error::Synthesis); }
        for row in 0..usable {
            region.assign_fixed(||"public IO active",self.active,row,||Ok(F::one()))?;
            region.assign_fixed(||"public IO table member",self.table,row,||Ok(F::from((row>0 && row<=IO_BANK_ROWS) as u64)))?;
            region.assign_fixed(||"public IO logical row",self.index,row,||Ok(F::from(row as u64)))?;
        }
        Ok(())
    }
}
