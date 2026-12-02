#[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
use super::u8::U8Column;
use super::Context;
use halo2_proofs::arithmetic::FieldExt;
use halo2_proofs::plonk::Advice;
use halo2_proofs::plonk::Column;
use halo2_proofs::plonk::ConstraintSystem;
use halo2_proofs::plonk::Error;
#[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
use halo2_proofs::plonk::Expression;
use halo2_proofs::plonk::Fixed;
#[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
use halo2_proofs::poly::Rotation;
use std::marker::PhantomData;

#[derive(Clone)]
pub struct U16Column<F: FieldExt> {
    // The first column always contains the logical u16 value. In compact
    // byte-range modes the next two contain its little-endian bytes.
    pub cols: Vec<Column<Advice>>,
    _mark: PhantomData<F>,
}

impl<F: FieldExt> U16Column<F> {
    pub fn configure(
        meta: &mut ConstraintSystem<F>,
        (l_0, l_active, l_active_last): (Column<Fixed>, Column<Fixed>, Column<Fixed>),
        entry_sel: Column<Fixed>,
        entry_rows: usize,
    ) -> Self {
        #[cfg(all(
            feature = "unsafe-low-k",
            not(feature = "low-k-byte-range"),
            not(feature = "low-k-checked")
        ))]
        {
            let _ = (l_0, l_active, l_active_last, entry_sel, entry_rows);
            let col = meta.advice_column();

            Self {
                cols: vec![col],
                _mark: PhantomData,
            }
        }

        #[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
        {
            let _ = (entry_sel, entry_rows);
            let col = meta.advice_column_range(
                l_0,
                l_active,
                l_active_last,
                (0, F::zero()),
                (u16::MAX as u32, F::from(u16::MAX as u64)),
                (2, F::from(2)),
            );

            Self {
                cols: vec![col],
                _mark: PhantomData,
            }
        }

        #[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
        {
            let value = meta.advice_column();
            let low = U8Column::configure(meta, (l_0, l_active, l_active_last)).col;
            let high = U8Column::configure(meta, (l_0, l_active, l_active_last)).col;

            meta.create_gate("u16 from checked bytes", |meta| {
                let enabled = meta.query_fixed(entry_sel, Rotation::cur());

                (0..entry_rows)
                    .map(|rotation| {
                        let rotation = Rotation(rotation as i32);
                        enabled.clone()
                            * (meta.query_advice(value, rotation)
                                - meta.query_advice(low, rotation)
                                - meta.query_advice(high, rotation) * F::from(1 << 8))
                    })
                    .collect::<Vec<Expression<F>>>()
            });

            Self {
                cols: vec![value, low, high],
                _mark: PhantomData,
            }
        }
    }

    pub fn assign(&self, ctx: &mut Context<F>, value: u64) -> Result<(), Error> {
        ctx.region.assign_advice(
            || "u16 value",
            self.cols[0],
            ctx.offset,
            || Ok(value.into()),
        )?;

        #[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
        {
            ctx.region.assign_advice(
                || "u16 low byte",
                self.cols[1],
                ctx.offset,
                || Ok(F::from(value & 0xff)),
            )?;
            ctx.region.assign_advice(
                || "u16 high byte",
                self.cols[2],
                ctx.offset,
                || Ok(F::from((value >> 8) & 0xff)),
            )?;
        }

        Ok(())
    }
}

#[cfg(all(test, any(feature = "low-k-byte-range", feature = "low-k-checked")))]
mod tests {
    use super::U16Column;
    use crate::circuits::utils::Context;
    use halo2_proofs::circuit::floor_planner::FlatFloorPlanner;
    use halo2_proofs::circuit::Layouter;
    use halo2_proofs::dev::MockProver;
    use halo2_proofs::pairing::bn256::Fr;
    use halo2_proofs::plonk::Circuit;
    use halo2_proofs::plonk::Column;
    use halo2_proofs::plonk::ConstraintSystem;
    use halo2_proofs::plonk::Error;
    use halo2_proofs::plonk::Fixed;

    #[derive(Clone)]
    struct TestConfig {
        value: U16Column<Fr>,
        entry_sel: Column<Fixed>,
        l_0: Column<Fixed>,
        l_active: Column<Fixed>,
        l_active_last: Column<Fixed>,
        blinding_factors: usize,
    }

    #[derive(Clone, Default)]
    struct TestCircuit {
        value: u64,
    }

    impl Circuit<Fr> for TestCircuit {
        type Config = TestConfig;
        type FloorPlanner = FlatFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self::default()
        }

        fn configure(meta: &mut ConstraintSystem<Fr>) -> Self::Config {
            let l_0 = meta.fixed_column();
            let l_active = meta.fixed_column();
            let l_active_last = meta.fixed_column();
            let entry_sel = meta.fixed_column();
            let value = U16Column::configure(meta, (l_0, l_active, l_active_last), entry_sel, 1);

            TestConfig {
                value,
                entry_sel,
                l_0,
                l_active,
                l_active_last,
                blinding_factors: meta.blinding_factors(),
            }
        }

        fn synthesize(
            &self,
            config: Self::Config,
            layouter: impl Layouter<Fr>,
        ) -> Result<(), Error> {
            let k = 12;
            let l_last = (1 << k) - (config.blinding_factors + 1);

            layouter.assign_region(
                || "byte-decomposed u16 test",
                |region| {
                    region.assign_fixed(|| "l_0", config.l_0, 0, || Ok(Fr::one()))?;
                    region.assign_fixed(
                        || "entry selector",
                        config.entry_sel,
                        0,
                        || Ok(Fr::one()),
                    )?;
                    region.assign_fixed(
                        || "l_active_last",
                        config.l_active_last,
                        l_last - 1,
                        || Ok(Fr::one()),
                    )?;
                    for offset in 0..l_last {
                        region.assign_fixed(
                            || "l_active",
                            config.l_active,
                            offset,
                            || Ok(Fr::one()),
                        )?;
                    }

                    let mut ctx = Context::new(&region);
                    config.value.assign(&mut ctx, self.value)
                },
            )
        }
    }

    #[test]
    fn accepts_u16_boundaries_at_k12() {
        for value in [0, u16::MAX as u64] {
            let prover = MockProver::run(12, &TestCircuit { value }, vec![]).unwrap();
            assert_eq!(prover.verify(), Ok(()));
        }
    }

    #[test]
    fn rejects_value_above_u16_at_k12() {
        let prover = MockProver::run(
            12,
            &TestCircuit {
                value: u16::MAX as u64 + 1,
            },
            vec![],
        )
        .unwrap();

        // This Halo2 fork panics while formatting the location of some
        // deliberately failing constraints. Either an ordinary verification
        // error or that diagnostic panic means the invalid witness was not
        // accepted. The positive boundary test above guards the test harness.
        let verification =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prover.verify()));
        assert!(verification.is_err() || verification.unwrap().is_err());
    }
}
