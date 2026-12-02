use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use ark_std::end_timer;
use ark_std::start_timer;
use halo2_proofs::arithmetic::FieldExt;
use halo2_proofs::circuit::floor_planner::FlatFloorPlanner;
use halo2_proofs::circuit::AssignedCell;
use halo2_proofs::circuit::Layouter;
use halo2_proofs::plonk::Circuit;
use halo2_proofs::plonk::Column;
use halo2_proofs::plonk::ConstraintSystem;
use halo2_proofs::plonk::Error;
use halo2_proofs::plonk::Fixed;
use log::debug;
use log::info;
use specs::etable::EventTable;
use specs::external_host_call_table::ExternalHostCallTable;
#[cfg(any(feature = "profile", feature = "timing"))]
use specs::itable::OpcodeClass;
use specs::jtable::CalledFrameTable;
use specs::jtable::INHERITED_FRAME_TABLE_ENTRIES;
#[cfg(any(feature = "profile", feature = "timing"))]
use specs::mtable::AccessType;
#[cfg(any(feature = "profile", feature = "timing"))]
use specs::mtable::LocationType;
#[cfg(any(feature = "profile", feature = "timing"))]
use specs::mtable::MTable;
use specs::slice::FrameTableSlice;
use specs::slice::Slice;

use crate::circuits::bit_table::BitTableChip;
use crate::circuits::bit_table::BitTableConfig;
use crate::circuits::bit_table::BitTableTrait;
use crate::circuits::compute_slice_capability;
use crate::circuits::etable::EventTableChip;
use crate::circuits::etable::EventTableConfig;
#[cfg(any(feature = "profile", feature = "timing"))]
use crate::circuits::etable::EVENT_TABLE_ENTRY_ROWS;
use crate::circuits::external_host_call_table::ExternalHostCallChip;
use crate::circuits::external_host_call_table::ExternalHostCallTableConfig;
use crate::circuits::image_table::compute_maximal_pages;
use crate::circuits::image_table::ImageTableChip;
use crate::circuits::jtable::JumpTableChip;
use crate::circuits::jtable::JumpTableConfig;
use crate::circuits::mtable::MemoryTableChip;
use crate::circuits::mtable::MemoryTableConfig;
use crate::circuits::post_image_table::PostImageTableChip;
use crate::circuits::rtable::RangeTableChip;
use crate::circuits::rtable::RangeTableConfig;
use crate::circuits::utils::image_table::EncodeImageTable;
use crate::circuits::utils::image_table::ImageTableAssigner;
use crate::circuits::utils::image_table::ImageTableLayouter;
use crate::circuits::utils::table_entry::EventTableWithMemoryInfo;
use crate::circuits::utils::table_entry::MemoryWritingTable;
use crate::exec_with_profile;
use crate::foreign::context::circuits::assign::ContextContHelperTableChip;
use crate::foreign::context::circuits::ContextContHelperTableConfig;
use crate::foreign::context::circuits::CONTEXT_FOREIGN_TABLE_KEY;
use crate::foreign::foreign_table_enable_lines;
use crate::foreign::wasm_input_helper::circuits::WasmInputHelperTableConfig;
use crate::foreign::wasm_input_helper::circuits::WASM_INPUT_FOREIGN_TABLE_KEY;
use crate::foreign::ForeignTableConfig;
use crate::runtime::memory_event_of_step;

use super::etable::assign::EventTablePermutationCells;
use super::image_table::ImageTableConfig;
use super::jtable::FrameEtablePermutationCells;
use super::post_image_table::PostImageTableConfig;
use super::LastSliceCircuit;
use super::OngoingCircuit;

#[cfg(not(feature = "low-k-checked"))]
pub const VAR_COLUMNS: usize = 40;
// In this profile the seven common-range logical columns (one in mtable and
// six in etable) are allocated together with their checked byte columns.
#[cfg(all(feature = "low-k-checked", not(feature = "experimental-banked-continuation")))]
pub const VAR_COLUMNS: usize = 33;
// Continuation and the four extra public IO routing cells need three additional ordinary columns.
// U16/U32/byte columns remain allocated and checked separately.
#[cfg(feature = "experimental-banked-continuation")]
pub const VAR_COLUMNS: usize = 36;

// Reserve 128 rows(greater than step size of all tables) to keep usable rows away from
//   blind rows and range checking rows.
// Reserve (1 << 16) / 2 to allow u16 range checking based on shuffle with step 2.
#[cfg(all(not(feature = "unsafe-low-k"), not(feature = "low-k-checked")))]
pub(crate) const RESERVE_ROWS: usize = 128 + (1 << 15);
#[cfg(all(
    feature = "unsafe-low-k",
    not(feature = "low-k-byte-range"),
    not(feature = "low-k-checked")
))]
pub(crate) const RESERVE_ROWS: usize = 128;
// Byte range columns need 256 technical rows, shared in parallel by all
// byte-decomposed u16 columns.
#[cfg(any(feature = "low-k-byte-range", feature = "low-k-checked"))]
pub(crate) const RESERVE_ROWS: usize = 128 + (1 << 8);

#[derive(Default, Clone)]
struct AssignedCells<F: FieldExt> {
    pre_image_table_cells: Arc<Mutex<Option<ImageTableLayouter<AssignedCell<F, F>>>>>,
    post_image_table_cells:
        Arc<Mutex<Option<Option<(ImageTableLayouter<AssignedCell<F, F>>, AssignedCell<F, F>)>>>>,
    mtable_rest_mops: Arc<Mutex<Option<AssignedCell<F, F>>>>,
    rest_memory_finalize_ops_cell: Arc<Mutex<Option<Option<AssignedCell<F, F>>>>>,
    etable_cells: Arc<Mutex<Option<EventTablePermutationCells<F>>>>,
    rest_ops_cell_in_frame_table: Arc<Mutex<Option<FrameEtablePermutationCells<F>>>>,
    inherited_frame_entry_in_frame_table:
        Arc<Mutex<Option<Box<[AssignedCell<F, F>; INHERITED_FRAME_TABLE_ENTRIES]>>>>,
}

#[cfg(any(feature = "profile", feature = "timing"))]
#[derive(Default)]
struct OpcodeTraceStats {
    events: usize,
    raw_memory_ops: usize,
    raw_read_ops: usize,
    raw_write_ops: usize,
}

#[cfg(any(feature = "profile", feature = "timing"))]
fn print_trace_profile(
    k: u32,
    max_available_rows: usize,
    slice: &Slice,
    memory_table: &MTable,
    memory_writing_table: &MemoryWritingTable,
) {
    let event_entries = slice.etable.entries().len();
    let event_capacity = compute_slice_capability(k) as usize;
    let event_padding_entries = event_capacity.saturating_sub(event_entries);
    let event_padding_ratio_ppm = if event_capacity == 0 {
        0
    } else {
        event_padding_entries * 1_000_000 / event_capacity
    };

    let last_allocated_memory_pages = slice
        .etable
        .entries()
        .last()
        .map(|entry| entry.allocated_memory_pages)
        .unwrap_or(slice.initialization_state.initial_memory_pages);
    let max_allocated_memory_pages = slice
        .etable
        .entries()
        .iter()
        .map(|entry| entry.allocated_memory_pages)
        .max()
        .unwrap_or(slice.initialization_state.initial_memory_pages);

    let mut raw_memory_ops = 0usize;
    let mut raw_read_ops = 0usize;
    let mut raw_write_ops = 0usize;
    let mut opcode_stats = BTreeMap::<String, OpcodeTraceStats>::new();

    for entry in slice.etable.entries() {
        let instruction = entry.get_instruction(&slice.itable);
        let opcode = format!("{:?}", OpcodeClass::from(&instruction.opcode)).to_ascii_lowercase();
        let memory_ops = memory_event_of_step(entry);

        let stats = opcode_stats.entry(opcode).or_default();
        stats.events += 1;
        stats.raw_memory_ops += memory_ops.len();
        raw_memory_ops += memory_ops.len();

        for memory_op in memory_ops {
            match memory_op.atype {
                AccessType::Read => {
                    stats.raw_read_ops += 1;
                    raw_read_ops += 1;
                }
                AccessType::Write => {
                    stats.raw_write_ops += 1;
                    raw_write_ops += 1;
                }
                AccessType::Init => {}
            }
        }
    }

    let mut mtable_read_entries = 0usize;
    let mut mtable_write_entries = 0usize;
    let mut mtable_init_entries = 0usize;
    let mut mtable_stack_entries = 0usize;
    let mut mtable_heap_entries = 0usize;
    let mut mtable_global_entries = 0usize;

    for entry in memory_table.entries() {
        match entry.atype {
            AccessType::Read => mtable_read_entries += 1,
            AccessType::Write => mtable_write_entries += 1,
            AccessType::Init => mtable_init_entries += 1,
        }

        match entry.ltype {
            LocationType::Stack => mtable_stack_entries += 1,
            LocationType::Heap => mtable_heap_entries += 1,
            LocationType::Global => mtable_global_entries += 1,
        }
    }

    println!(
        "trace_summary k={} is_last_slice={} event_entries={} event_capacity={} event_padding_entries={} event_padding_ratio_ppm={} max_available_rows={} mtable_entries={} memory_writing_entries={} raw_memory_ops={} raw_read_ops={} raw_write_ops={} mtable_read_entries={} mtable_write_entries={} mtable_init_entries={} mtable_stack_entries={} mtable_heap_entries={} mtable_global_entries={} init_memory_pages={} last_allocated_memory_pages={} max_allocated_memory_pages={} max_memory_pages={} context_inputs={} context_outputs={} external_host_calls={}",
        k,
        slice.is_last_slice,
        event_entries,
        event_capacity,
        event_padding_entries,
        event_padding_ratio_ppm,
        max_available_rows,
        memory_table.entries().len(),
        memory_writing_table.0.len(),
        raw_memory_ops,
        raw_read_ops,
        raw_write_ops,
        mtable_read_entries,
        mtable_write_entries,
        mtable_init_entries,
        mtable_stack_entries,
        mtable_heap_entries,
        mtable_global_entries,
        slice.configure_table.init_memory_pages,
        last_allocated_memory_pages,
        max_allocated_memory_pages,
        slice.configure_table.maximal_memory_pages,
        slice.context_input_table.len(),
        slice.context_output_table.len(),
        slice.external_host_call_table.entries().len(),
    );

    let event_table_entry_rows = EVENT_TABLE_ENTRY_ROWS as usize;

    println!(
        "row_usage table=etable live_entries={} padded_entries={} rows_per_entry={} live_rows={} padded_rows={} padding_rows={}",
        event_entries,
        event_capacity,
        event_table_entry_rows,
        event_entries * event_table_entry_rows,
        event_capacity * event_table_entry_rows,
        event_padding_entries * event_table_entry_rows,
    );

    println!(
        "row_usage table=mtable logical_entries={} max_available_rows={} estimated_padding_rows={}",
        memory_table.entries().len(),
        max_available_rows,
        max_available_rows.saturating_sub(memory_table.entries().len()),
    );

    for (opcode, stats) in opcode_stats {
        println!(
            "trace_opcode opcode={} events={} raw_memory_ops={} raw_read_ops={} raw_write_ops={}",
            opcode, stats.events, stats.raw_memory_ops, stats.raw_read_ops, stats.raw_write_ops
        );
    }
}

#[derive(Clone)]
pub struct ZkWasmCircuitConfig<F: FieldExt> {
    shuffle_range_check_helper: (Column<Fixed>, Column<Fixed>, Column<Fixed>),
    rtable: RangeTableConfig<F>,
    image_table: ImageTableConfig<F>,
    post_image_table: PostImageTableConfig<F>,
    mtable: MemoryTableConfig<F>,
    frame_table: JumpTableConfig<F>,
    etable: EventTableConfig<F>,
    bit_table: BitTableConfig<F>,
    external_host_call_table: ExternalHostCallTableConfig<F>,
    context_helper_table: ContextContHelperTableConfig<F>,

    foreign_table_from_zero_index: Column<Fixed>,

    blinding_factors: usize,
}

macro_rules! impl_zkwasm_circuit {
    ($name:ident, $last_slice:expr) => {
        impl<F: FieldExt> Circuit<F> for $name<F> {
            type Config = ZkWasmCircuitConfig<F>;

            type FloorPlanner = FlatFloorPlanner;

            fn without_witnesses(&self) -> Self {
                $name::new(
                    self.k,
                    // fill slice like circuit_without_witness
                    Slice {
                        itable: self.slice.itable.clone(),
                        br_table: self.slice.br_table.clone(),
                        elem_table: self.slice.elem_table.clone(),
                        configure_table: self.slice.configure_table.clone(),
                        initial_frame_table: self.slice.initial_frame_table.clone(),

                        etable: Arc::new(EventTable::default()),
                        frame_table: Arc::new(FrameTableSlice {
                            inherited: self.slice.initial_frame_table.clone(),
                            called: CalledFrameTable::default(),
                        }),
                        post_inherited_frame_table: self.slice.initial_frame_table.clone(),

                        imtable: self.slice.imtable.clone(),
                        post_imtable: self.slice.imtable.clone(),

                        initialization_state: self.slice.initialization_state.clone(),
                        post_initialization_state: self.slice.initialization_state.clone(),

                        external_host_call_table: ExternalHostCallTable::default().into(),
                        context_input_table: Arc::new(Vec::new()),
                        context_output_table: Arc::new(Vec::new()),

                        is_last_slice: self.slice.is_last_slice,
                    },
                )
                .unwrap()
            }

            fn configure(meta: &mut ConstraintSystem<F>) -> Self::Config {
                /*
                 * Allocate a column to enable assign_advice_from_constant.
                 */
                {
                    let constants = meta.fixed_column();
                    meta.enable_constant(constants);
                    meta.enable_equality(constants);
                }

                let (l_0, l_active, l_active_last) = (
                    meta.fixed_column(),
                    meta.fixed_column(),
                    meta.fixed_column(),
                );

                let memory_addr_sel = if cfg!(feature = "continuation") {
                    Some(meta.fixed_column())
                } else {
                    None
                };

                let foreign_table_from_zero_index = meta.fixed_column();

                let mut cols = [(); VAR_COLUMNS].map(|_| meta.advice_column()).into_iter();

                let rtable = RangeTableConfig::configure(meta);
                let image_table = ImageTableConfig::configure(meta, memory_addr_sel);
                let mtable = MemoryTableConfig::configure(
                    meta,
                    (l_0, l_active, l_active_last),
                    &mut cols,
                    &rtable,
                    &image_table,
                );
                let frame_table = JumpTableConfig::configure(meta, $last_slice);
                #[cfg(not(feature = "experimental-banked-continuation"))]
                let post_image_table = PostImageTableConfig::configure(
                    meta,
                    memory_addr_sel,
                    &mtable,
                    &frame_table,
                    &image_table,
                );
                #[cfg(feature = "experimental-banked-continuation")]
                let post_image_table = PostImageTableConfig::configure(
                    meta, memory_addr_sel, &mtable, &frame_table, &image_table, $last_slice);
                let external_host_call_table = ExternalHostCallTableConfig::configure(meta);
                let bit_table = BitTableConfig::configure(meta, &rtable);

                #[cfg(not(feature = "experimental-banked-continuation"))]
                let wasm_input_helper_table =
                    WasmInputHelperTableConfig::configure(meta, foreign_table_from_zero_index);
                #[cfg(feature = "experimental-banked-continuation")]
                let wasm_input_helper_table = WasmInputHelperTableConfig::configure_banked(image_table.public_io.clone());
                let context_helper_table =
                    ContextContHelperTableConfig::configure(meta, foreign_table_from_zero_index);

                let mut foreign_table_configs: BTreeMap<_, Box<dyn ForeignTableConfig<F>>> =
                    BTreeMap::new();
                foreign_table_configs.insert(
                    WASM_INPUT_FOREIGN_TABLE_KEY,
                    Box::new(wasm_input_helper_table.clone()),
                );
                foreign_table_configs.insert(
                    CONTEXT_FOREIGN_TABLE_KEY,
                    Box::new(context_helper_table.clone()),
                );

                let etable = EventTableConfig::configure(
                    meta,
                    (l_0, l_active, l_active_last),
                    &mut cols,
                    &rtable,
                    &image_table,
                    &mtable,
                    &frame_table,
                    &bit_table,
                    &external_host_call_table,
                    &foreign_table_configs,
                );

                assert_eq!(cols.count(), 0);

                #[cfg(any(feature = "profile", feature = "timing"))]
                {
                    let gate_polys = meta
                        .gates
                        .iter()
                        .map(|gate| gate.polys.len())
                        .sum::<usize>();
                    let gate_queried_cells = meta
                        .gates
                        .iter()
                        .map(|gate| gate.queried_cells.len())
                        .sum::<usize>();
                    let lookup_input_sets = meta
                        .lookups
                        .iter()
                        .map(|lookup| lookup.input_expressions_sets.len())
                        .sum::<usize>();
                    let lookup_input_exprs = meta
                        .lookups
                        .iter()
                        .map(|lookup| {
                            lookup
                                .input_expressions_sets
                                .iter()
                                .map(|set| {
                                    set.0.iter().map(|inputs| inputs.len()).sum::<usize>()
                                })
                                .sum::<usize>()
                        })
                        .sum::<usize>();
                    let lookup_table_exprs = meta
                        .lookups
                        .iter()
                        .map(|lookup| lookup.table_expressions.len())
                        .sum::<usize>();
                    let lookup_tracer_entries = meta
                        .lookup_tracer
                        .as_ref()
                        .map(|lookup_tracer| lookup_tracer.len())
                        .unwrap_or(0);
                    let lookup_tracer_input_sets = meta
                        .lookup_tracer
                        .as_ref()
                        .map(|lookup_tracer| {
                            lookup_tracer
                                .values()
                                .map(|lookup| lookup.input_expression_set.len())
                                .sum::<usize>()
                        })
                        .unwrap_or(0);
                    let lookup_tracer_input_exprs = meta
                        .lookup_tracer
                        .as_ref()
                        .map(|lookup_tracer| {
                            lookup_tracer
                                .values()
                                .map(|lookup| {
                                    lookup
                                        .input_expression_set
                                        .iter()
                                        .map(|(_, inputs)| inputs.len())
                                        .sum::<usize>()
                                })
                                .sum::<usize>()
                        })
                        .unwrap_or(0);
                    let lookup_tracer_table_exprs = meta
                        .lookup_tracer
                        .as_ref()
                        .map(|lookup_tracer| {
                            lookup_tracer
                                .values()
                                .map(|lookup| lookup.table_expressions.len())
                                .sum::<usize>()
                        })
                        .unwrap_or(0);
                    let shuffle_units = meta
                        .shuffles
                        .iter()
                        .map(|shuffle| shuffle.0.len())
                        .sum::<usize>();
                    let shuffle_exprs = meta
                        .shuffles
                        .iter()
                        .map(|shuffle| {
                            shuffle
                                .0
                                .iter()
                                .map(|unit| {
                                    unit.input_expressions.len() + unit.shuffle_expressions.len()
                                })
                                .sum::<usize>()
                        })
                        .sum::<usize>();
                    let shuffle_tracer_units = meta.shuffle_tracer.len();
                    let shuffle_tracer_exprs = meta
                        .shuffle_tracer
                        .iter()
                        .map(|unit| unit.input_expressions.len() + unit.shuffle_expressions.len())
                        .sum::<usize>();

                    println!(
                        "circuit_shape advice_columns={} instance_columns={} gates={} gate_polys={} gate_queried_cells={} advice_queries={} instance_queries={} fixed_queries={} lookups={} lookup_input_sets={} lookup_input_exprs={} lookup_table_exprs={} lookup_tracer_entries={} lookup_tracer_input_sets={} lookup_tracer_input_exprs={} lookup_tracer_table_exprs={} shuffles={} shuffle_units={} shuffle_exprs={} shuffle_tracer_units={} shuffle_tracer_exprs={} range_check_rels={} permutation_columns={} degree={} blinding_factors={}",
                        meta.num_advice_columns,
                        meta.num_instance_columns,
                        meta.gates.len(),
                        gate_polys,
                        gate_queried_cells,
                        meta.advice_queries.len(),
                        meta.instance_queries.len(),
                        meta.fixed_queries.len(),
                        meta.lookups.len(),
                        lookup_input_sets,
                        lookup_input_exprs,
                        lookup_table_exprs,
                        lookup_tracer_entries,
                        lookup_tracer_input_sets,
                        lookup_tracer_input_exprs,
                        lookup_tracer_table_exprs,
                        meta.shuffles.len(),
                        shuffle_units,
                        shuffle_exprs,
                        shuffle_tracer_units,
                        shuffle_tracer_exprs,
                        meta.range_check.0.len(),
                        meta.permutation.columns.len(),
                        meta.degree(),
                        meta.blinding_factors(),
                    );
                }

                Self::Config {
                    shuffle_range_check_helper: (l_0, l_active, l_active_last),
                    rtable,
                    image_table,
                    post_image_table,
                    mtable,
                    frame_table,
                    etable,
                    bit_table,
                    external_host_call_table,
                    context_helper_table,
                    foreign_table_from_zero_index,

                    blinding_factors: meta.blinding_factors(),
                }
            }

            fn synthesize(
                &self,
                config: Self::Config,
                layouter: impl Layouter<F>,
            ) -> Result<(), Error> {
                #[cfg(any(feature = "profile", feature = "timing"))]
                let function_started = std::time::Instant::now();
                let timer = start_timer!(|| "Prepare assignment");

                let l_last = (1 << self.k) - (config.blinding_factors + 1);
                let max_available_rows =
                    (1 << self.k) - (config.blinding_factors + 1 + RESERVE_ROWS);
                debug!("max_available_rows: {:?}", max_available_rows);

                let instruction_number = self.slice.itable.len() + 1;
                let br_table_number = self.slice.br_table.entries().len()
                    + self.slice.elem_table.entries().len()
                    + 1;
                let circuit_maximal_pages =
                    compute_maximal_pages(self.k, instruction_number, br_table_number);
                #[cfg(any(feature = "profile", feature = "timing"))]
                println!(
                    "circuit_capacity k={} domain_rows={} max_available_rows={} event_entries={} maximal_pages={} instruction_entries={} br_entries={}",
                    self.k,
                    1usize << self.k,
                    max_available_rows,
                    compute_slice_capability(self.k),
                    circuit_maximal_pages,
                    instruction_number,
                    br_table_number
                );
                info!(
                    "Circuit K: {} supports up to {} pages.",
                    self.k, circuit_maximal_pages
                );

                let rchip = RangeTableChip::new(config.rtable);
                let image_chip = ImageTableChip::new(config.image_table);
                let post_image_chip = PostImageTableChip::new(config.post_image_table);
                let mchip = MemoryTableChip::new(config.mtable, max_available_rows);
                let frame_table_chip = JumpTableChip::new(config.frame_table, max_available_rows);
                let echip = EventTableChip::new(
                    config.etable,
                    compute_slice_capability(self.k) as usize,
                    max_available_rows,
                );
                let bit_chip = BitTableChip::new(config.bit_table, max_available_rows);
                let external_host_call_chip =
                    ExternalHostCallChip::new(config.external_host_call_table, max_available_rows);
                let context_chip = ContextContHelperTableChip::new(config.context_helper_table);

                let image_table_assigner = exec_with_profile!(|| "Prepare image table assigner", {
                    ImageTableAssigner::new(
                        instruction_number,
                        br_table_number,
                        circuit_maximal_pages,
                    )
                });

                let memory_writing_table: MemoryWritingTable = exec_with_profile!(|| "Prepare mtable", {
                    let memory_table = self.slice.create_memory_table(memory_event_of_step);

                    #[cfg(any(feature = "profile", feature = "timing"))]
                    let memory_writing_table = MemoryWritingTable::from(self.k, memory_table.clone());

                    #[cfg(any(feature = "profile", feature = "timing"))]
                    print_trace_profile(
                        self.k,
                        max_available_rows,
                        &self.slice,
                        &memory_table,
                        &memory_writing_table,
                    );

                    #[cfg(not(any(feature = "profile", feature = "timing")))]
                    let memory_writing_table = MemoryWritingTable::from(self.k, memory_table);

                    memory_writing_table
                });

                let etable = exec_with_profile!(
                    || "Prepare memory info for etable",
                    EventTableWithMemoryInfo::new(&self.slice.etable, &memory_writing_table,)
                );

                let assigned_cells = AssignedCells::default();

                let layouter_cloned = layouter.clone();
                let assigned_cells_cloned = assigned_cells.clone();
                end_timer!(timer);
                #[cfg(any(feature = "profile", feature = "timing"))]
                println!(
                    "function_timing function=circuit.prepare_assignment elapsed_us={}",
                    function_started.elapsed().as_micros()
                );

                #[cfg(any(feature = "profile", feature = "timing"))]
                let function_started = std::time::Instant::now();
                let timer = start_timer!(|| "Assign");
                rayon::scope(move |s| {
                    let memory_writing_table = Arc::new(memory_writing_table);
                    let etable = Arc::new(etable);

                    let _layouter = layouter.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Init range chip", {
                            let (l_0, l_active, l_active_last) = config.shuffle_range_check_helper;

                            _layouter
                                .assign_region(
                                    || "range check sel helper",
                                    |region| {
                                        region
                                            .assign_fixed(|| "l_0", l_0, 0, || Ok(F::one()))
                                            .unwrap();

                                        region
                                            .assign_fixed(
                                                || "l_active_last",
                                                l_active_last,
                                                l_last - 1,
                                                || Ok(F::one()),
                                            )
                                            .unwrap();

                                        for offset in 0..l_last {
                                            region
                                                .assign_fixed(
                                                    || "l_active_last",
                                                    l_active,
                                                    offset,
                                                    || Ok(F::one()),
                                                )
                                                .unwrap();
                                        }

                                        Ok(())
                                    },
                                )
                                .unwrap();

                            rchip.init(_layouter, self.k).unwrap()
                        });
                    });

                    let _layouter = layouter.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(
                            || "Init foreign table index",
                            _layouter
                                .assign_region(
                                    || "foreign helper",
                                    |region| {
                                        for offset in 0..foreign_table_enable_lines(self.k) {
                                            region.assign_fixed(
                                                || "foreign table from zero index",
                                                config.foreign_table_from_zero_index,
                                                offset,
                                                || Ok(F::from(offset as u64)),
                                            )?;
                                        }

                                        Ok(())
                                    },
                                )
                                .unwrap()
                        );
                    });

                    let _layouter = layouter.clone();
                    let _etable = etable.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(
                            || "Assign bit table",
                            bit_chip
                                .assign(_layouter, _etable.filter_bit_table_entries())
                                .unwrap()
                        );
                    });

                    let _layouter = layouter.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(
                            || "Assign external host call table",
                            external_host_call_chip
                                .assign(_layouter, &self.slice.external_host_call_table,)
                                .unwrap()
                        );
                    });

                    let _layouter = layouter.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(
                            || "Assign context cont chip",
                            context_chip
                                .assign(
                                    _layouter,
                                    &self.slice.context_input_table,
                                    &self.slice.context_output_table
                                )
                                .unwrap()
                        );
                    });

                    let _layouter = layouter.clone();
                    let _assigned_cells = assigned_cells.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Assign pre image table chip", {
                            let pre_image_table =
                                self.slice.encode_pre_compilation_table_values(self.k);

                            let cells = image_chip
                                .assign(_layouter, &image_table_assigner, pre_image_table, l_last)
                                .unwrap();

                            *_assigned_cells.pre_image_table_cells.lock().unwrap() = Some(cells);
                        });
                    });

                    let _layouter = layouter.clone();
                    let _assigned_cells = assigned_cells.clone();
                    let _memory_writing_table = memory_writing_table.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Assign post image table chip", {
                            let post_image_table: ImageTableLayouter<F> =
                                self.slice.encode_post_compilation_table_values(self.k);

                            let (rest_memory_writing_ops, memory_finalized_set) =
                                _memory_writing_table.count_rest_memory_finalize_ops();

                            #[cfg(not(feature = "experimental-banked-continuation"))]
                            let cells = post_image_chip
                                .assign(
                                    _layouter,
                                    &image_table_assigner,
                                    post_image_table,
                                    rest_memory_writing_ops,
                                    memory_finalized_set,
                                )
                                .unwrap();

                            #[cfg(feature = "experimental-banked-continuation")]
                            let cells = post_image_chip.assign(
                                _layouter, &image_table_assigner, post_image_table,
                                rest_memory_writing_ops, memory_finalized_set, l_last,
                                &_memory_writing_table).unwrap();

                            *_assigned_cells.post_image_table_cells.lock().unwrap() = Some(cells);
                        });
                    });

                    let _layouter = layouter.clone();
                    let _assigned_cells = assigned_cells.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Assign frame table", {
                            let (rest_ops_cell, inherited_frame_entry_cells) = frame_table_chip
                                .assign(_layouter, &self.slice.frame_table)
                                .unwrap();

                            *_assigned_cells.rest_ops_cell_in_frame_table.lock().unwrap() =
                                Some(rest_ops_cell);
                            *_assigned_cells
                                .inherited_frame_entry_in_frame_table
                                .lock()
                                .unwrap() = Some(inherited_frame_entry_cells);
                        });
                    });

                    let _layouter = layouter.clone();
                    let _assigned_cells = assigned_cells.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Assign mtable", {
                            let (rest_mops, rest_memory_finalize_ops_cell) =
                                mchip.assign(_layouter, &memory_writing_table).unwrap();

                            *_assigned_cells.mtable_rest_mops.lock().unwrap() = Some(rest_mops);
                            *_assigned_cells
                                .rest_memory_finalize_ops_cell
                                .lock()
                                .unwrap() = Some(rest_memory_finalize_ops_cell);
                        });
                    });

                    let _layouter = layouter.clone();
                    let _assigned_cells = assigned_cells.clone();
                    s.spawn(move |_| {
                        exec_with_profile!(|| "Assign etable", {
                            let cells = echip
                                .assign(
                                    _layouter,
                                    &self.slice.itable,
                                    &etable,
                                    &self.slice.configure_table,
                                    &self.slice.frame_table,
                                    &self.slice.initialization_state,
                                    &self.slice.post_initialization_state,
                                    self.slice.is_last_slice,
                                )
                                .unwrap();

                            *_assigned_cells.etable_cells.lock().unwrap() = Some(cells);
                        });
                    });
                });
                end_timer!(timer);
                #[cfg(any(feature = "profile", feature = "timing"))]
                println!(
                    "function_timing function=circuit.assign_all_chips elapsed_us={}",
                    function_started.elapsed().as_micros()
                );

                macro_rules! into_inner {
                    ($arc:ident) => {
                        let $arc = Arc::try_unwrap(assigned_cells_cloned.$arc)
                            .unwrap()
                            .into_inner()
                            .unwrap()
                            .unwrap();
                    };
                }

                into_inner!(inherited_frame_entry_in_frame_table);
                into_inner!(etable_cells);
                into_inner!(mtable_rest_mops);
                into_inner!(rest_memory_finalize_ops_cell);
                into_inner!(pre_image_table_cells);
                into_inner!(post_image_table_cells);
                into_inner!(rest_ops_cell_in_frame_table);
                /*
                 * Permutation between chips
                 */
                #[cfg(any(feature = "profile", feature = "timing"))]
                let function_started = std::time::Instant::now();
                let timer = start_timer!(|| "permutation");
                layouter_cloned.assign_region(
                    || "permutation between tables",
                    |region| {
                        // 1. inherited frame entries
                        // 1.1. between frame table and pre image table
                        for (left, right) in inherited_frame_entry_in_frame_table
                            .iter()
                            .zip(pre_image_table_cells.inherited_frame_entries.iter())
                        {
                            region.constrain_equal(left.cell(), right.cell())?;
                        }

                        // 2. rest jops between event chip and frame chip
                        region.constrain_equal(
                            etable_cells.rest_jops.rest_call_ops.cell(),
                            rest_ops_cell_in_frame_table.rest_call_ops.cell(),
                        )?;

                        region.constrain_equal(
                            etable_cells.rest_jops.rest_return_ops.cell(),
                            rest_ops_cell_in_frame_table.rest_return_ops.cell(),
                        )?;

                        // 3. rest_mops between event chip and memory chip
                        region.constrain_equal(
                            etable_cells.rest_mops.cell(),
                            mtable_rest_mops.cell(),
                        )?;

                        // 4. (if continuation) memory finalized count between memory chip and post image chip
                        if let Some((_, rest_memory_finalized_ops_in_post_image_table)) =
                            post_image_table_cells.as_ref()
                        {
                            region.constrain_equal(
                                rest_memory_finalized_ops_in_post_image_table.cell(),
                                rest_memory_finalize_ops_cell.as_ref().unwrap().cell(),
                            )?;
                        }

                        // 5. initialization state
                        // 5.1 between event chip and pre image chip
                        etable_cells
                            .pre_initialization_state
                            .zip_for_each(&pre_image_table_cells.initialization_state, |l, r| {
                                region.constrain_equal(l.cell(), r.cell())
                            })?;

                        // 5.2 (if continuation) between event chip and post image chip
                        if let Some((post_image_table_cells, _)) = post_image_table_cells.as_ref() {
                            etable_cells.post_initialization_state.zip_for_each(
                                &post_image_table_cells.initialization_state,
                                |l, r| region.constrain_equal(l.cell(), r.cell()),
                            )?;
                        }

                        // 6. fixed part(instructions, br_tables, padding) within pre image chip and post image chip
                        if let Some((post_image_table_cells, _)) = post_image_table_cells.as_ref() {
                            for (l, r) in pre_image_table_cells
                                .instructions
                                .iter()
                                .zip(post_image_table_cells.instructions.iter())
                            {
                                region.constrain_equal(l.cell(), r.cell())?;
                            }

                            for (l, r) in pre_image_table_cells
                                .br_table_entires
                                .iter()
                                .zip(post_image_table_cells.br_table_entires.iter())
                            {
                                region.constrain_equal(l.cell(), r.cell())?;
                            }

                            for (l, r) in pre_image_table_cells
                                .padding_entires
                                .iter()
                                .zip(post_image_table_cells.padding_entires.iter())
                            {
                                region.constrain_equal(l.cell(), r.cell())?;
                            }
                        }

                        Ok(())
                    },
                )?;
                end_timer!(timer);
                #[cfg(any(feature = "profile", feature = "timing"))]
                println!(
                    "function_timing function=circuit.constrain_permutations elapsed_us={}",
                    function_started.elapsed().as_micros()
                );

                Ok(())
            }
        }
    };
}

impl_zkwasm_circuit!(OngoingCircuit, false);
impl_zkwasm_circuit!(LastSliceCircuit, true);
