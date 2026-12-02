//! BN256 VM metadata bounds, including the terminal/permutation row where the
//! event-table entry selector is off. Every metadata scalar must fit in u32.
use halo2_proofs::{arithmetic::FieldExt, circuit::Region,
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed}, poly::Rotation};

#[derive(Clone)]
pub struct MetadataRangeConfig<F: FieldExt> {
    bytes: [Column<Advice>; 4], selected: Column<Fixed>, byte_table: Column<Fixed>,
    count: usize, _field: std::marker::PhantomData<F>,
}
impl<F: FieldExt> MetadataRangeConfig<F> {
    pub fn configure(meta: &mut ConstraintSystem<F>, value: Column<Advice>, count: usize) -> Self {
        assert!(count > 0 && count <= 256);
        let bytes = std::array::from_fn(|_| meta.advice_column());
        let selected = meta.fixed_column();
        let byte_table = meta.fixed_column();
        meta.create_gate("carried metadata is an exact u32", |meta| {
            let reconstructed = bytes.iter().enumerate().fold(Expression::Constant(F::zero()), |sum,(index,col)|
                sum + meta.query_advice(*col,Rotation::cur()) * F::from(1u64 << (8*index)));
            vec![meta.query_fixed(selected,Rotation::cur()) * (meta.query_advice(value,Rotation::cur()) - reconstructed)]
        });
        for byte in bytes {
            meta.lookup_any("carried metadata byte range", |meta| vec![(
                meta.query_fixed(selected,Rotation::cur()) * meta.query_advice(byte,Rotation::cur()),
                meta.query_fixed(byte_table,Rotation::cur()))]);
        }
        Self { bytes,selected,byte_table,count,_field:std::marker::PhantomData }
    }
    pub fn assign(&self, region: &Region<'_,F>, values: &[F], usable: usize) -> Result<(),Error> {
        if values.len()!=self.count || usable<256 { return Err(Error::Synthesis); }
        for row in 0..usable {
            region.assign_fixed(||"metadata selector",self.selected,row,||Ok(F::from((row<self.count) as u64)))?;
            region.assign_fixed(||"metadata byte table",self.byte_table,row,||Ok(F::from(if row<256 {row as u64} else {0})))?;
            let representation=values.get(row).map(|value| value.to_repr());
            for index in 0..4 {
                let byte=representation.as_ref().map_or(0,|repr|repr.as_ref()[index]);
                region.assign_advice(||"metadata byte",self.bytes[index],row,||Ok(F::from(byte as u64)))?;
            }
        }
        Ok(())
    }
}
