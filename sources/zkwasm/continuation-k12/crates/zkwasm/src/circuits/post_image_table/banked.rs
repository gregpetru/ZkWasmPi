//! Experimental VM adapter for the shared banked image/finalized-write argument.
use std::collections::HashSet;
use halo2_proofs::{
    arithmetic::FieldExt,
    circuit::{AssignedCell, Layouter, Region},
    plonk::{Advice, Column, ConstraintSystem, Error, Fixed},
    poly::Rotation,
};
use specs::{mtable::{AccessType, LocationType}, jtable::INHERITED_FRAME_TABLE_ENTRIES};
use crate::circuits::{
    image_table::ImageTableConfig, jtable::JumpTableConfig, mtable::MemoryTableConfig,
    utils::{banked_memory::{BankedMemoryConfig, PostWitness, BANK_ROWS},
        metadata_range::MetadataRangeConfig,
        image_table::{ImageTableAssigner, ImageTableLayouter}, table_entry::MemoryWritingTable},
};
pub const POST_IMAGE_TABLE: &str = "post_img_col";

#[derive(Clone)]
pub(in crate::circuits) struct PostImageTableConfig<F: FieldExt> {
    col: Column<Advice>, frame_sel: Column<Fixed>, halt_sel: Column<Fixed>,
    terminal: bool, memory: BankedMemoryConfig<F>,
    metadata_range: MetadataRangeConfig<F>,
    public_io: crate::circuits::utils::banked_io::BankedIoConfig,
}
impl<F: FieldExt> PostImageTableConfig<F> {
    pub(in crate::circuits) fn configure(meta: &mut ConstraintSystem<F>,
        _memory_addr_sel: Option<Column<Fixed>>, memory_table: &MemoryTableConfig<F>,
        frame_table: &JumpTableConfig<F>, pre: &ImageTableConfig<F>, terminal: bool) -> Self {
        let col = meta.named_advice_column(POST_IMAGE_TABLE.into());
        meta.enable_equality(col);
        let metadata_range = MetadataRangeConfig::configure(meta,col,specs::state::InitializationState::<u32>::field_count());
        let frame_sel = meta.fixed_column();
        let halt_sel = meta.fixed_column();
        meta.create_gate("banked terminal VM has halted PC and frame", |meta| {
            vec![meta.query_fixed(halt_sel, Rotation::cur()) * meta.query_advice(col, Rotation::cur())]
        });
        let memory = pre.banked.clone();
        memory.bind_finalized_writes(meta, |meta| memory_table.banked_finalized_write(meta));
        frame_table.configure_lookup_in_frame_table(meta, "banked post image: live frames", |meta| {
            (meta.query_fixed(frame_sel, Rotation::cur()), crate::constant_from!(0),
                meta.query_advice(col, Rotation::cur()) * meta.query_fixed(frame_sel, Rotation::cur()))
        });
        Self { col, frame_sel, halt_sel, terminal, memory, metadata_range, public_io:pre.public_io.clone() }
    }
}
pub(in crate::circuits) struct PostImageTableChip<F: FieldExt> { config: PostImageTableConfig<F> }
fn assign_values<F: FieldExt>(region: &Region<'_, F>, col: Column<Advice>, offset: usize, values: &[F])
    -> Result<Vec<AssignedCell<F, F>>, Error> {
    values.iter().enumerate().map(|(index, value)|
        region.assign_advice(|| "banked image metadata", col, offset + index, || Ok(*value))).collect()
}
impl<F: FieldExt> PostImageTableChip<F> {
    pub(in crate::circuits) fn new(config: PostImageTableConfig<F>) -> Self { Self { config } }
    pub(in crate::circuits) fn assign(self, mut layouter: impl Layouter<F>, assigner: &ImageTableAssigner,
        image: ImageTableLayouter<F>, expected_count: u32, finalized: HashSet<(LocationType, u32)>,
        usable: usize, writes: &MemoryWritingTable)
        -> Result<Option<(ImageTableLayouter<AssignedCell<F, F>>, AssignedCell<F, F>)>, Error> {
        let result = layouter.assign_region(|| "banked post image and VM finalized writes", |region| {
            self.config.public_io.assign(region,usable)?;
            self.config.metadata_range.assign(region,&image.initialization_state.plain(),usable)?;
            // InitializationState ordering: eid, fid, iid, frame_id, sp, ...
            // These selectors are fixed by the trusted ongoing/terminal key.
            for row in 0..usable {
                region.assign_fixed(|| "terminal PC/frame selector", self.config.halt_sel, row,
                    || Ok(F::from((self.config.terminal && (1..=3).contains(&row)) as u64)))?;
            }
            let mut count_cell = None;
            let result = assigner.exec(
                |base| {
                    let mut row = base;
                    image.initialization_state.map(|value| {
                        let result = region.assign_advice(|| "post VM state", self.config.col, row, || Ok(*value));
                        row += 1; result
                    }).transpose()
                },
                |base| {
                    let mut cells = Vec::with_capacity(INHERITED_FRAME_TABLE_ENTRIES);
                    for (index, value) in image.inherited_frame_entries.iter().enumerate() {
                        region.assign_fixed(|| "live frame selector", self.config.frame_sel, base + index, || Ok(F::one()))?;
                        cells.push(region.assign_advice(|| "live post frame", self.config.col, base + index, || Ok(*value))?);
                    }
                    cells.try_into().map_err(|_| Error::Synthesis)
                },
                |base| assign_values(region, self.config.col, base, &image.instructions),
                |base| assign_values(region, self.config.col, base, &image.br_table_entires),
                |base, _end| assign_values(region, self.config.col, base, &image.padding_entires),
                |base| {
                    let memory = &self.config.memory;
                    if image.init_memory_entries.len() != memory.geometry.words() + 1 { return Err(Error::Synthesis); }
                    let mut cells = assign_values(region, self.config.col, base, &image.init_memory_entries[..1])?;
                    let mut post = vec![vec![F::zero(); usable]; memory.geometry.banks()];
                    let mut update = post.clone();
                    for (word, value) in image.init_memory_entries[1..].iter().enumerate() {
                        post[word / BANK_ROWS][word % BANK_ROWS] = *value;
                    }
                    for (ltype, offset) in &finalized {
                        let word = memory.word_for_location(*ltype as u64, *offset as usize).ok_or(Error::Synthesis)?;
                        update[word / BANK_ROWS][word % BANK_ROWS] = F::one();
                    }
                    let mut flags = vec![F::zero(); usable];
                    for (index, entry) in writes.0.iter().enumerate() {
                        let next = writes.0.get(index + 1);
                        let is_final = entry.entry.atype == AccessType::Write
                            && next.map_or(true, |next| !next.entry.is_same_location(&entry.entry));
                        let row = index * crate::circuits::mtable::MEMORY_TABLE_ENTRY_ROWS as usize;
                        if row + 1 >= usable { return Err(Error::Synthesis); }
                        flags[row] = F::from(is_final as u64);
                    }
                    let witness = PostWitness::new(post, update, &flags);
                    if witness.rest_updates[0] != F::from(expected_count as u64) { return Err(Error::Synthesis); }
                    let (bank_cells, count) = memory.assign_post(region, &witness, usable)?;
                    cells.extend(bank_cells); count_cell = Some(count);
                    Ok(cells)
                },
            )?;
            Ok(Some((result, count_cell.ok_or(Error::Synthesis)?)))
        })?;
        if self.config.terminal {
            let (image,_) = result.as_ref().ok_or(Error::Synthesis)?;
            layouter.constrain_instance(image.initialization_state.host_public_inputs.cell(),self.config.public_io.header,0)?;
        }
        Ok(result)
    }
}
