//! Experimental banked image argument. Addresses are fixed by geometry;
//! final writes must be supplied as CONSTRAINED circuit expressions.
//! Opaque image encodings retain the caller's range/type obligations.
use halo2_proofs::{
    arithmetic::FieldExt,
    circuit::{AssignedCell, Region},
    plonk::{Advice, Column, ConstraintSystem, Error, Expression, Fixed, VirtualCells},
    poly::Rotation,
};

pub const BANK_ROWS: usize = 2048;
pub const STACK_WORDS: usize = 1024;
pub const GLOBAL_WORDS: usize = 1024;
pub const PAGE_WORDS: usize = 8192;

#[derive(Clone, Copy, Debug)]
pub struct Geometry { pages: usize }

impl Geometry {
    pub fn new(pages: usize) -> Self {
        assert!(pages <= 8, "checked banking supports at most eight heap pages");
        Self { pages }
    }
    pub fn words(self) -> usize { STACK_WORDS + GLOBAL_WORDS + self.pages * PAGE_WORDS }
    pub fn banks(self) -> usize { (self.words() + BANK_ROWS - 1) / BANK_ROWS }
    pub fn location(self, word: usize) -> (u64, u64) {
        assert!(word < self.words());
        if word < STACK_WORDS { (1, word as u64) }
        else if word < STACK_WORDS + GLOBAL_WORDS { (3, (word - STACK_WORDS) as u64) }
        else { (2, (word - STACK_WORDS - GLOBAL_WORDS) as u64) }
    }
}

#[derive(Clone, Debug)]
pub struct BankedMemoryConfig<F: FieldExt> {
    pub geometry: Geometry,
    pub pre: Vec<Column<Advice>>,
    pub post: Vec<Column<Advice>>,
    pub update: Vec<Column<Advice>>,
    pub lookup_update: Vec<Column<Advice>>,
    pub lookup_value: Vec<Column<Advice>>,
    pub rest_updates: Column<Advice>,
    pub rest_writes: Column<Advice>,
    q: Column<Fixed>,
    first: Column<Fixed>,
    last: Column<Fixed>,
    active: Vec<Column<Fixed>>,
    ltype: Vec<Column<Fixed>>,
    offset: Vec<Column<Fixed>>,
    _field: std::marker::PhantomData<F>,
}

impl<F: FieldExt> BankedMemoryConfig<F> {
    pub fn configure(meta: &mut ConstraintSystem<F>, geometry: Geometry) -> Self {
        let banks = geometry.banks();
        let pre: Vec<_> = (0..banks).map(|b| meta.named_advice_column(format!("banked_pre_{b}"))).collect();
        let post: Vec<_> = (0..banks).map(|b| meta.named_advice_column(format!("banked_post_{b}"))).collect();
        for col in pre.iter().chain(&post) { meta.enable_equality(*col); }
        let update: Vec<_> = (0..banks).map(|_| meta.advice_column()).collect();
        // Staging permits invalid-gate proofs without unmatched logup inputs.
        // Both fields are completely bound to update/post by gates below.
        let lookup_update: Vec<_> = (0..banks).map(|_| meta.advice_column()).collect();
        let lookup_value: Vec<_> = (0..banks).map(|_| meta.advice_column()).collect();
        let rest_updates = meta.advice_column();
        let rest_writes = meta.advice_column();
        meta.enable_equality(rest_updates);
        let q = meta.fixed_column();
        let first = meta.fixed_column();
        let last = meta.fixed_column();
        let active: Vec<_> = (0..banks).map(|_| meta.fixed_column()).collect();
        let ltype: Vec<_> = (0..banks).map(|_| meta.fixed_column()).collect();
        let offset: Vec<_> = (0..banks).map(|_| meta.fixed_column()).collect();
        for bank in 0..banks {
            meta.create_gate("banked state preservation, update and padding", |meta| {
                let q = meta.query_fixed(q, Rotation::cur());
                let active = meta.query_fixed(active[bank], Rotation::cur());
                let bit = meta.query_advice(update[bank], Rotation::cur());
                let before = meta.query_advice(pre[bank], Rotation::cur());
                let after = meta.query_advice(post[bank], Rotation::cur());
                let one = Expression::Constant(F::one());
                vec![q.clone() * bit.clone() * (bit.clone() - one.clone()),
                    (q.clone() - active.clone()) * bit.clone(),
                    active.clone() * (one - bit.clone()) * (after.clone() - before.clone()),
                    (q.clone() - active.clone()) * before,
                    (q.clone() - active) * after.clone(),
                    q.clone() * (meta.query_advice(lookup_update[bank], Rotation::cur()) - bit.clone()),
                    q * (meta.query_advice(lookup_value[bank], Rotation::cur()) - bit * after)]
            });
        }
        meta.create_gate("banked exact update count and zero terminal counts", |meta| {
            let q = meta.query_fixed(q, Rotation::cur());
            let last = meta.query_fixed(last, Rotation::cur());
            let sum = update.iter().fold(Expression::Constant(F::zero()), |sum, col|
                sum + meta.query_advice(*col, Rotation::cur()));
            vec![(q - last.clone()) * (meta.query_advice(rest_updates, Rotation::cur())
                    - meta.query_advice(rest_updates, Rotation::next()) - sum),
                last.clone() * meta.query_advice(rest_updates, Rotation::cur()),
                last * meta.query_advice(rest_writes, Rotation::cur()),
                meta.query_fixed(first, Rotation::cur())
                    * (meta.query_advice(rest_updates, Rotation::cur()) - meta.query_advice(rest_writes, Rotation::cur()))]
        });
        Self { geometry, pre, post, update, lookup_update, lookup_value, rest_updates,
            rest_writes, q, first, last, active, ltype, offset, _field: std::marker::PhantomData }
    }

    /// `write` returns (finalized bit, location, offset, full image encoding).
    /// All fields must be constrained to the real memory table, not host labels.
    pub fn bind_finalized_writes(
        &self, meta: &mut ConstraintSystem<F>,
        write: impl Fn(&mut VirtualCells<'_, F>) -> [Expression<F>; 4],
    ) {
        meta.create_gate("banked exact finalized-write count", |meta| {
            let [enabled, _, _, _] = write(meta);
            let q = meta.query_fixed(self.q, Rotation::cur());
            let last = meta.query_fixed(self.last, Rotation::cur());
            vec![q.clone() * enabled.clone() * (enabled.clone() - Expression::Constant(F::one())),
                (q - last.clone()) * (meta.query_advice(self.rest_writes, Rotation::cur())
                    - meta.query_advice(self.rest_writes, Rotation::next()) - enabled.clone()),
                last * enabled]
        });
        for bank in 0..self.geometry.banks() {
            meta.lookup_any("banked update matches an exact finalized write", |meta| {
                let [enabled, ltype, offset, value] = write(meta);
                let selected = meta.query_advice(self.lookup_update[bank], Rotation::cur());
                vec![(selected.clone(), enabled.clone()),
                    (selected.clone() * meta.query_fixed(self.ltype[bank], Rotation::cur()), enabled.clone() * ltype),
                    (selected * meta.query_fixed(self.offset[bank], Rotation::cur()), enabled.clone() * offset),
                    (meta.query_advice(self.lookup_value[bank], Rotation::cur()), enabled * value)]
            });
        }
    }

    /// Authenticates every enabled input read, with constrained one-hot routing.
    /// Returns selector columns for the caller's ordinary witness assignment.
    pub fn bind_initial_reads(
        &self, meta: &mut ConstraintSystem<F>,
        read: impl Fn(&mut VirtualCells<'_, F>) -> [Expression<F>; 4],
    ) -> Vec<Column<Advice>> {
        let selected: Vec<_> = (0..self.geometry.banks()).map(|_| meta.advice_column()).collect();
        meta.create_gate("banked initial read routing is complete and exclusive", |meta| {
            let [enabled, _, _, _] = read(meta);
            let q = meta.query_fixed(self.q, Rotation::cur());
            let one = Expression::Constant(F::one());
            let mut constraints = vec![q.clone() * enabled.clone() * (enabled.clone() - one.clone())];
            let mut sum = Expression::Constant(F::zero());
            for col in &selected {
                let bit = meta.query_advice(*col, Rotation::cur());
                constraints.push(q.clone() * bit.clone() * (bit.clone() - one.clone()));
                sum = sum + bit;
            }
            constraints.push(q * (sum - enabled));
            constraints
        });
        for bank in 0..self.geometry.banks() {
            meta.lookup_any("banked authenticated initial memory read", |meta| {
                let [_, ltype, offset, value] = read(meta);
                let bit = meta.query_advice(selected[bank], Rotation::cur());
                let active = meta.query_fixed(self.active[bank], Rotation::cur());
                vec![(bit.clone(), active.clone()),
                    (bit.clone() * ltype, meta.query_fixed(self.ltype[bank], Rotation::cur())),
                    (bit.clone() * offset, meta.query_fixed(self.offset[bank], Rotation::cur())),
                    (bit * value, active * meta.query_advice(self.pre[bank], Rotation::cur()))]
            });
        }
        selected
    }

    pub fn word_for_location(&self, ltype: u64, offset: usize) -> Option<usize> {
        let word = match ltype {
            1 if offset < STACK_WORDS => offset,
            3 if offset < GLOBAL_WORDS => STACK_WORDS + offset,
            2 if offset < self.geometry.pages * PAGE_WORDS => STACK_WORDS + GLOBAL_WORDS + offset,
            _ => return None,
        };
        Some(word)
    }

    /// Assigns pre-image cells at fixed bank/row positions; no fixed values
    /// depend on private state. Returned handles retain ordinary copy constraints.
    pub fn assign_pre(&self, region: &Region<'_, F>, pre: &[Vec<F>], usable: usize)
        -> Result<Vec<AssignedCell<F, F>>, Error> {
        self.check_shape(pre, usable)?;
        let mut cells = Vec::with_capacity(self.geometry.words());
        for bank in 0..self.geometry.banks() {
            for row in 0..usable {
                let cell = region.assign_advice(|| "banked pre", self.pre[bank], row, || Ok(pre[bank][row]))?;
                if row < BANK_ROWS && bank * BANK_ROWS + row < self.geometry.words() { cells.push(cell); }
            }
        }
        Ok(cells)
    }

    pub fn assign_post(&self, region: &Region<'_, F>, witness: &PostWitness<F>, usable: usize)
        -> Result<(Vec<AssignedCell<F, F>>, AssignedCell<F, F>), Error> {
        for state in [&witness.post, &witness.update, &witness.lookup_update, &witness.lookup_value] {
            self.check_shape(state, usable)?;
        }
        if usable <= BANK_ROWS || witness.rest_updates.len() != usable || witness.rest_writes.len() != usable {
            return Err(Error::Synthesis);
        }
        let mut cells = Vec::with_capacity(self.geometry.words());
        let mut first_count = None;
        for row in 0..usable {
            for (col, value) in [(self.q, true), (self.first, row == 0), (self.last, row + 1 == usable)] {
                region.assign_fixed(|| "banked fixed selector", col, row, || Ok(F::from(value as u64)))?;
            }
            let count = region.assign_advice(|| "remaining bank updates", self.rest_updates, row, || Ok(witness.rest_updates[row]))?;
            if row == 0 { first_count = Some(count); }
            region.assign_advice(|| "remaining finalized writes", self.rest_writes, row, || Ok(witness.rest_writes[row]))?;
            for bank in 0..self.geometry.banks() {
                let word = bank * BANK_ROWS + row;
                let active = row < BANK_ROWS && word < self.geometry.words();
                let (ltype, offset) = if active { self.geometry.location(word) } else { (0, 0) };
                for (col, value) in [(self.active[bank], active as u64), (self.ltype[bank], ltype), (self.offset[bank], offset)] {
                    region.assign_fixed(|| "banked trusted address", col, row, || Ok(F::from(value)))?;
                }
                let cell = region.assign_advice(|| "banked post", self.post[bank], row, || Ok(witness.post[bank][row]))?;
                // Return bank-major handles, matching the pre-image order.
                if active { cells.push((word, cell)); }
                for (col, value) in [(self.update[bank], witness.update[bank][row]),
                    (self.lookup_update[bank], witness.lookup_update[bank][row]),
                    (self.lookup_value[bank], witness.lookup_value[bank][row])] {
                    region.assign_advice(|| "banked update witness", col, row, || Ok(value))?;
                }
            }
        }
        cells.sort_by_key(|(word, _)| *word);
        Ok((cells.into_iter().map(|(_, cell)| cell).collect(), first_count.ok_or(Error::Synthesis)?))
    }

    fn check_shape(&self, state: &[Vec<F>], usable: usize) -> Result<(), Error> {
        if usable <= BANK_ROWS || state.len() != self.geometry.banks() || state.iter().any(|bank| bank.len() != usable) {
            return Err(Error::Synthesis);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct PostWitness<F: FieldExt> {
    pub post: Vec<Vec<F>>,
    pub update: Vec<Vec<F>>,
    pub lookup_update: Vec<Vec<F>>,
    pub lookup_value: Vec<Vec<F>>,
    pub rest_updates: Vec<F>,
    pub rest_writes: Vec<F>,
}

impl<F: FieldExt> PostWitness<F> {
    /// Honest assignment helper only. Every relation is independently gated.
    pub fn new(post: Vec<Vec<F>>, update: Vec<Vec<F>>, write_flags: &[F]) -> Self {
        let usable = write_flags.len();
        let mut rest_updates = vec![F::zero(); usable];
        let mut rest_writes = vec![F::zero(); usable];
        for row in (0..usable - 1).rev() {
            rest_updates[row] = rest_updates[row + 1] + update.iter().map(|b| b[row]).fold(F::zero(), |a, b| a + b);
            rest_writes[row] = rest_writes[row + 1] + write_flags[row];
        }
        let lookup_value = update.iter().zip(&post).map(|(u, p)| u.iter().zip(p).map(|(u, p)| *u * p).collect()).collect();
        Self { post, lookup_update: update.clone(), update, lookup_value, rest_updates, rest_writes }
    }
}
