//! C3-a EXPERIMENT ONLY: authenticated read lookups over a banked field image.
//! NOT wired to the VM memory table; no writes, u64 range proof, frames or IO.
//! The VM must supply range-checked encodings and constrain every required read.
//! Named commitments require trusted verifier anchors; no privacy claim.
use halo2_proofs::{
    arithmetic::Field,
    circuit::{floor_planner::V1, Layouter},
    dev::MockProver,
    helpers::Serializable,
    pairing::{bn256::{Bn256, Fr, G1Affine}, group::{Curve, GroupEncoding}},
    plonk::{
        create_proof_ext, get_advice_commitments_from_transcript, keygen_pk, keygen_vk,
        verify_proof_ext, Advice, Circuit, Column, ConstraintSystem, Error, Expression,
        Fixed, ProvingKey, SingleVerifier,
    },
    poly::{commitment::Params, Rotation},
    transcript::{Blake2bRead, Blake2bWrite, Challenge255},
};
use rand::rngs::OsRng;
use std::io::{Cursor, Write};

const K: u32 = 12;
const DOMAIN: usize = 1 << K;
const BANK_ROWS: usize = 2048;
// low-k-capacity stack/global limits; ONE heap page in this circuit fixture.
const STACK_WORDS: usize = 1024;
const GLOBAL_WORDS: usize = 1024;
const HEAP_WORDS: usize = 8192;
const WORDS: usize = STACK_WORDS + GLOBAL_WORDS + HEAP_WORDS;
const BANKS: usize = (WORDS + BANK_ROWS - 1) / BANK_ROWS;
type State = Vec<Vec<Fr>>;
type Anchor = [G1Affine; BANKS];

// Matches specs::mtable::LocationType. Keep location and offset as a tuple:
// packing without a constrained u32 offset would alias (Stack, 2^32) to (Heap, 0).
fn location(word: usize) -> (u64, u64) {
    assert!(word < WORDS);
    if word < STACK_WORDS { (1, word as u64) }
    else if word < STACK_WORDS + GLOBAL_WORDS { (3, (word - STACK_WORDS) as u64) }
    else { (2, (word - STACK_WORDS - GLOBAL_WORDS) as u64) }
}

fn power_of_two(bits: usize) -> Fr {
    (0..bits).fold(Fr::one(), |value, _| value + value)
}

// Fixture data matching continuation's InitMemory image encoding:
// 3*2^224 + mutable*2^96 + eid*2^64 + value. Production must use specs' encoder.
// These host u64/u32 types do NOT constitute range checks on circuit witnesses.
fn encoded(value: u64, eid: u32, mutable: bool) -> Fr {
    Fr::from(3) * power_of_two(224) + Fr::from(mutable as u64) * power_of_two(96)
        + Fr::from(eid as u64) * power_of_two(64) + Fr::from(value)
}

fn memory() -> State {
    (0..BANKS).map(|bank| (0..DOMAIN).map(|row| {
        if row < BANK_ROWS {
            let word = bank * BANK_ROWS + row;
            encoded((word + 42) as u64, (65536 + word) as u32, true)
        } else { Fr::zero() }
    }).collect()).collect()
}

#[derive(Clone)]
struct Query {
    enabled: Fr,
    ltype: Fr,
    offset: Fr,
    value: Fr,
    selected: [Fr; BANKS],
}

impl Query {
    fn disabled() -> Self {
        Self { enabled: Fr::zero(), ltype: Fr::zero(), offset: Fr::zero(),
            value: Fr::zero(), selected: [Fr::zero(); BANKS] }
    }

    fn read(state: &State, word: usize) -> Self {
        let (ltype, offset) = location(word);
        let mut selected = [Fr::zero(); BANKS];
        selected[word / BANK_ROWS] = Fr::one();
        Self { enabled: Fr::one(), ltype: Fr::from(ltype), offset: Fr::from(offset),
            value: state[word / BANK_ROWS][word % BANK_ROWS], selected }
    }
}

#[derive(Clone, Debug)]
struct Config {
    image: [Column<Advice>; BANKS],
    selected: [Column<Advice>; BANKS],
    enabled: Column<Advice>,
    ltype: Column<Advice>,
    offset: Column<Advice>,
    value: Column<Advice>,
    lookup_selected: [Column<Advice>; BANKS],
    lookup_ltype: Column<Advice>,
    lookup_offset: Column<Advice>,
    lookup_value: Column<Advice>,
    usable: usize,
    q: Column<Fixed>,
    table_active: [Column<Fixed>; BANKS],
    table_ltype: [Column<Fixed>; BANKS],
    table_offset: [Column<Fixed>; BANKS],
}

#[derive(Clone)]
struct ReadImage { state: State, queries: Vec<Query>, lookup_queries: Vec<Query> }

impl ReadImage {
    fn sample() -> Self {
        let state = memory();
        let words = [0, STACK_WORDS - 1, STACK_WORDS, STACK_WORDS + GLOBAL_WORDS - 1,
            STACK_WORDS + GLOBAL_WORDS, BANK_ROWS * 2 - 1, BANK_ROWS * 2,
            BANK_ROWS * 3, BANK_ROWS * 4, WORDS - 1];
        let queries: Vec<_> = words.iter().map(|word| Query::read(&state, *word)).collect();
        Self { state, lookup_queries: queries.clone(), queries }
    }
}

impl Circuit<Fr> for ReadImage {
    type Config = Config;
    type FloorPlanner = V1;

    fn without_witnesses(&self) -> Self {
        Self { state: vec![vec![Fr::zero(); DOMAIN]; BANKS], queries: vec![], lookup_queries: vec![] }
    }

    fn configure(meta: &mut ConstraintSystem<Fr>) -> Config {
        let image = std::array::from_fn(|bank| meta.named_advice_column(format!("read_image_bank_{bank}")));
        let selected = std::array::from_fn(|_| meta.advice_column());
        let enabled = meta.advice_column();
        let ltype = meta.advice_column();
        let offset = meta.advice_column();
        let value = meta.advice_column();
        // This fork panics while proving an unmatched lookup. A separate bus,
        // fully bound by equality gates, permits real invalid-gate proofs with
        // valid lookup witnesses. No relation is checked only by the host.
        let lookup_selected = std::array::from_fn(|_| meta.advice_column());
        let lookup_ltype = meta.advice_column();
        let lookup_offset = meta.advice_column();
        let lookup_value = meta.advice_column();
        let q = meta.fixed_column();
        let table_active = std::array::from_fn(|_| meta.fixed_column());
        let table_ltype = std::array::from_fn(|_| meta.fixed_column());
        let table_offset = std::array::from_fn(|_| meta.fixed_column());

        meta.create_gate("bind claimed reads to the authenticated lookup bus", |meta| {
            [(ltype, lookup_ltype), (offset, lookup_offset), (value, lookup_value)]
                .into_iter().chain(selected.iter().copied().zip(lookup_selected.iter().copied()))
                .map(|(claimed, actual)| meta.query_fixed(q, Rotation::cur())
                    * (meta.query_advice(claimed, Rotation::cur()) - meta.query_advice(actual, Rotation::cur())))
                .collect::<Vec<_>>()
        });

        meta.create_gate("read enabled bit and canonical disabled tuple", |meta| {
            let q = meta.query_fixed(q, Rotation::cur());
            let enabled = meta.query_advice(enabled, Rotation::cur());
            let one = Expression::Constant(Fr::one());
            vec![q.clone() * enabled.clone() * (enabled.clone() - one.clone()),
                q.clone() * (one.clone() - enabled.clone()) * meta.query_advice(ltype, Rotation::cur()),
                q.clone() * (one.clone() - enabled.clone()) * meta.query_advice(offset, Rotation::cur()),
                q * (one - enabled) * meta.query_advice(value, Rotation::cur())]
        });
        meta.create_gate("exactly one selected bank for each enabled read", |meta| {
            let sum = selected.iter().fold(Expression::Constant(Fr::zero()), |sum, col|
                sum + meta.query_advice(*col, Rotation::cur()));
            vec![meta.query_fixed(q, Rotation::cur())
                * (sum - meta.query_advice(enabled, Rotation::cur()))]
        });
        for bank in 0..BANKS {
            meta.create_gate("bank selector bit and canonical image padding", |meta| {
                let q = meta.query_fixed(q, Rotation::cur());
                let active = meta.query_fixed(table_active[bank], Rotation::cur());
                let select = meta.query_advice(selected[bank], Rotation::cur());
                vec![q.clone() * select.clone() * (select - Expression::Constant(Fr::one())),
                    (q - active) * meta.query_advice(image[bank], Rotation::cur())]
            });
            // The leading membership bit distinguishes real memory from the
            // canonical default tuple (0,0,0,0), even for all-zero image values.
            // Every bank receives a lookup; bank choice is constrained advice.
            meta.lookup_any("authenticated bank read (member, location, offset, encoding)", |meta| {
                let select = meta.query_advice(lookup_selected[bank], Rotation::cur());
                let active = meta.query_fixed(table_active[bank], Rotation::cur());
                vec![(select.clone(), active.clone()),
                    (select.clone() * meta.query_advice(lookup_ltype, Rotation::cur()),
                        meta.query_fixed(table_ltype[bank], Rotation::cur())),
                    (select.clone() * meta.query_advice(lookup_offset, Rotation::cur()),
                        meta.query_fixed(table_offset[bank], Rotation::cur())),
                    (select * meta.query_advice(lookup_value, Rotation::cur()),
                        active * meta.query_advice(image[bank], Rotation::cur()))]
            });
        }
        let usable = DOMAIN - meta.blinding_factors() - 1;
        assert!(BANK_ROWS < usable);
        Config { image, selected, enabled, ltype, offset, value, usable, q,
            table_active, table_ltype, table_offset, lookup_selected, lookup_ltype,
            lookup_offset, lookup_value }
    }

    fn synthesize(&self, c: Config, layouter: impl Layouter<Fr>) -> Result<(), Error> {
        if self.state.len() != BANKS || self.state.iter().any(|b| b.len() != DOMAIN)
            || self.queries.len() > c.usable || self.lookup_queries.len() > c.usable {
            return Err(Error::Synthesis);
        }
        layouter.assign_region(|| "fixed bank image and constrained read bus", |region| {
            let disabled = Query::disabled();
            // Always assign identical fixed layout and region height, including
            // disabled query rows. No fixed selector depends on private queries.
            for row in 0..c.usable {
                let query = self.queries.get(row).unwrap_or(&disabled);
                let lookup = self.lookup_queries.get(row).unwrap_or(&disabled);
                region.assign_fixed(|| "usable", c.q, row, || Ok(Fr::one()))?;
                for (col, value) in [(c.enabled, query.enabled), (c.ltype, query.ltype),
                    (c.offset, query.offset), (c.value, query.value),
                    (c.lookup_ltype, lookup.ltype), (c.lookup_offset, lookup.offset),
                    (c.lookup_value, lookup.value)] {
                    region.assign_advice(|| "query", col, row, || Ok(value))?;
                }
                for bank in 0..BANKS {
                    let active = row < BANK_ROWS && bank * BANK_ROWS + row < WORDS;
                    let (ltype, offset) = if active { location(bank * BANK_ROWS + row) } else { (0, 0) };
                    for (col, value) in [(c.table_active[bank], active as u64),
                        (c.table_ltype[bank], ltype), (c.table_offset[bank], offset)] {
                        region.assign_fixed(|| "trusted address layout", col, row, || Ok(Fr::from(value)))?;
                    }
                    region.assign_advice(|| "image", c.image[bank], row, || Ok(self.state[bank][row]))?;
                    region.assign_advice(|| "selected", c.selected[bank], row, || Ok(query.selected[bank]))?;
                    region.assign_advice(|| "lookup selected", c.lookup_selected[bank], row, || Ok(lookup.selected[bank]))?;
                }
            }
            Ok(())
        })
    }
}

fn constraints_hold(circuit: &ReadImage) -> bool {
    // MockProver can test unmatched lookups directly. Align both buses so that
    // negative tests exercise the lookup itself, not just the bridge equality.
    let mut direct = circuit.clone();
    direct.lookup_queries = direct.queries.clone();
    MockProver::run(K, &direct, vec![]).unwrap().verify().is_ok()
}

#[test]
fn k12_reads_stack_globals_heap_and_all_bank_boundaries() {
    let circuit = ReadImage::sample();
    assert!(constraints_hold(&circuit));
    let (config, cs) = ConstraintSystem::<Fr>::default().circuit_configure::<ReadImage>();
    println!("BANKED_LOOKUP_COMPONENT_ONLY k={K} banks={BANKS} words={WORDS} bank_rows={BANK_ROWS} usable_rows={} advice_columns={} fixed_columns={} degree={} lookup_arguments={}",
        config.usable, cs.num_advice_columns, 1 + 3 * BANKS, cs.degree(), cs.lookups.len());
}

#[test]
fn rejects_skipped_multiple_fractional_wrong_and_disabled_bank_selection() {
    let valid = ReadImage::sample();
    let mut skipped = valid.clone();
    skipped.queries[0].selected = [Fr::zero(); BANKS];
    assert!(!constraints_hold(&skipped));
    let mut multiple = valid.clone();
    multiple.queries[0].selected[1] = Fr::one();
    assert!(!constraints_hold(&multiple));
    let mut fractional = valid.clone();
    fractional.queries[0].selected[0] = Fr::from(2).invert().unwrap();
    fractional.queries[0].selected[1] = Fr::from(2).invert().unwrap();
    assert!(!constraints_hold(&fractional));
    let mut wrong = valid.clone();
    wrong.queries[0].selected.swap(0, 1);
    assert!(!constraints_hold(&wrong));
    let mut disabled = valid.clone();
    disabled.queries[0].enabled = Fr::zero();
    assert!(!constraints_hold(&disabled));
    let mut enabled = valid;
    enabled.queries[0].enabled = Fr::from(2);
    assert!(!constraints_hold(&enabled));
}

#[test]
fn rejects_address_aliases_out_of_bounds_and_default_tuple_as_memory() {
    let mut bad = ReadImage::sample();
    // Same packed address as (Heap, 0), but an invalid offset for Stack.
    bad.queries = vec![Query::read(&bad.state, STACK_WORDS + GLOBAL_WORDS)];
    bad.queries[0].ltype = Fr::one();
    bad.queries[0].offset = power_of_two(32);
    assert!(!constraints_hold(&bad));
    for (ltype, offset) in [(0, 0), (1, STACK_WORDS), (3, GLOBAL_WORDS), (2, HEAP_WORDS)] {
        let mut bad = ReadImage::sample();
        bad.queries[0].ltype = Fr::from(ltype);
        bad.queries[0].offset = Fr::from(offset as u64);
        bad.queries[0].value = Fr::zero();
        assert!(!constraints_hold(&bad));
    }
    let mut row_alias = ReadImage::sample();
    row_alias.queries[0].offset = Fr::from(BANK_ROWS as u64);
    assert!(!constraints_hold(&row_alias));
}

#[test]
fn rejects_forged_value_eid_mutability_and_noncanonical_padding() {
    let valid = ReadImage::sample();
    for delta in [Fr::one(), power_of_two(64), power_of_two(96)] {
        let mut bad = valid.clone();
        bad.queries[0].value += delta;
        assert!(!constraints_hold(&bad));
    }
    for bank in 0..BANKS {
        let mut bad = valid.clone();
        bad.state[bank][BANK_ROWS] = Fr::one();
        assert!(!constraints_hold(&bad));
    }
}

fn prove(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, circuit: ReadImage) -> Vec<u8> {
    let mut transcript = Blake2bWrite::<_, G1Affine, Challenge255<G1Affine>>::init(vec![]);
    let empty: &[&[Fr]] = &[];
    create_proof_ext(params, pk, &[circuit], &[empty], OsRng, &mut transcript, false).unwrap();
    transcript.finalize()
}

fn anchor(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, state: &State) -> Anchor {
    std::array::from_fn(|bank| {
        let poly = pk.get_vk().get_domain().lagrange_from_vec(state[bank].clone());
        params.commit_lagrange_with_bound(&poly, 256).to_affine()
    })
}

fn verify(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, proof: &[u8], expected: &Anchor) -> Result<(), String> {
    let pv = params.verifier::<Bn256>(0).map_err(|e| format!("params: {e:?}"))?;
    let empty: &[&[Fr]] = &[];
    let mut cursor = Cursor::new(proof);
    {
        let mut reader = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(&mut cursor);
        verify_proof_ext(&pv, pk.get_vk(), SingleVerifier::new(&pv), &[empty], &mut reader, false)
            .map_err(|e| format!("invalid proof: {e:?}"))?;
    }
    if cursor.position() as usize != proof.len() { return Err("trailing transcript data".into()); }
    let mut reader = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(proof);
    let commitments = get_advice_commitments_from_transcript::<Bn256, _, _>(pk.get_vk(), &mut reader)
        .map_err(|e| format!("commitments: {e:?}"))?;
    for bank in 0..BANKS {
        let name = format!("read_image_bank_{bank}");
        let cols: Vec<_> = pk.get_vk().cs.named_advices.iter().filter(|(n, _)| n == &name).collect();
        if cols.len() != 1 { return Err("missing/duplicate bank".into()); }
        if commitments.get(cols[0].1 as usize) != Some(&expected[bank]) {
            return Err(format!("image anchor mismatch at bank {bank}"));
        }
    }
    Ok(())
}

fn invalid_witnesses() -> Vec<ReadImage> {
    let valid = ReadImage::sample();
    let mut wrong_value = valid.clone();
    wrong_value.queries[0].value += Fr::one();
    let mut skipped = valid.clone();
    skipped.queries[0].selected = [Fr::zero(); BANKS];
    let mut alias = valid.clone();
    alias.queries = vec![Query::read(&alias.state, STACK_WORDS + GLOBAL_WORDS)];
    alias.lookup_queries = alias.queries.clone();
    alias.queries[0].ltype = Fr::one();
    alias.queries[0].offset = power_of_two(32);
    let mut padding = valid;
    padding.state[BANKS - 1][BANK_ROWS] = Fr::one();
    vec![wrong_value, skipped, alias, padding]
}

#[test]
fn real_proofs_bind_all_banks_and_reject_forged_read_witnesses() {
    let params = Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let circuit = ReadImage::sample();
    let shape = circuit.without_witnesses();
    let pk = keygen_pk(&params, keygen_vk(&params, &shape).unwrap(), &shape).unwrap();
    let expected = anchor(&params, &pk, &circuit.state);
    let valid = prove(&params, &pk, circuit.clone());
    assert_eq!(verify(&params, &pk, &valid, &expected), Ok(()));
    let mut proofs = vec![valid.clone()];
    for bad in invalid_witnesses() {
        let bad_anchor = anchor(&params, &pk, &bad.state);
        let proof = prove(&params, &pk, bad);
        let error = verify(&params, &pk, &proof, &bad_anchor).unwrap_err();
        assert!(error.starts_with("invalid proof:"), "cryptographic rejection required: {error}");
        proofs.push(proof);
    }
    // Internally consistent reads from a changed image are valid proofs but
    // must fail the verifier's trusted anchor, including an UNREAD bank cell.
    let mut foreign = circuit.clone();
    foreign.state[BANKS - 1][BANK_ROWS - 2] += Fr::one();
    assert!(constraints_hold(&foreign));
    let foreign_anchor = anchor(&params, &pk, &foreign.state);
    let foreign_proof = prove(&params, &pk, foreign);
    assert_eq!(verify(&params, &pk, &foreign_proof, &foreign_anchor), Ok(()));
    assert!(verify(&params, &pk, &foreign_proof, &expected).unwrap_err().starts_with("image anchor mismatch"));
    proofs.push(foreign_proof);
    for bank in 0..BANKS {
        let mut bad_anchor = expected;
        bad_anchor[bank] = expected[(bank + 1) % BANKS];
        assert!(verify(&params, &pk, &valid, &bad_anchor).is_err());
    }
    let mut corrupted = valid.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    assert!(verify(&params, &pk, &corrupted, &expected).is_err());
    let mut trailing = valid;
    trailing.push(0);
    assert_eq!(verify(&params, &pk, &trailing, &expected), Err("trailing transcript data".into()));

    // Keygen must not change with query count, enable bits or memory contents.
    let populated_vk = keygen_vk(&params, &circuit).unwrap();
    let mut a = vec![];
    let mut b = vec![];
    pk.get_vk().store(&mut a).unwrap();
    populated_vk.store(&mut b).unwrap();
    assert_eq!(a, b, "witness-dependent verification key");
    save_artifacts(&params, &pk, &proofs, &expected);
    println!("BANKED_LOOKUP_COMPONENT_ONLY real_proofs={} valid_read=passed invalid_witnesses=4_rejected foreign_image=rejected shape=stable", proofs.len());
}

fn save_artifacts(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, proofs: &[Vec<u8>], expected: &Anchor) {
    let directory = match std::env::var_os("COMPONENT_ARTIFACT_DIR") {
        Some(path) => std::path::PathBuf::from(path), None => return,
    };
    std::fs::create_dir(&directory).expect("artifact directory must be new");
    let create = |name: &str| std::fs::OpenOptions::new().write(true).create_new(true)
        .open(directory.join(name)).unwrap();
    params.write(&mut create("params.TEST-ONLY.k12.bin")).unwrap();
    pk.get_vk().store(&mut create("banked-read.vkey.bin")).unwrap();
    for (index, proof) in proofs.iter().enumerate() {
        create(&format!("proof-{index}.bin")).write_all(proof).unwrap();
    }
    let manifest = serde_json::json!({
        "scope": "C3-a read COMPONENT ONLY; no VM writes/ranges/IO/privacy claim; TEST ONLY SRS",
        "k": K, "banks": BANKS, "bank_rows": BANK_ROWS, "words": WORDS,
        "protocol": "shplonk", "transcript": "blake2b", "valid_read": 0,
        "invalid_witnesses": {"wrong_value": 1, "skipped_bank": 2, "address_alias": 3, "padding": 4},
        "foreign_image": 5,
        "expected_anchor": expected.iter().map(|v| hex::encode(v.to_bytes())).collect::<Vec<_>>(),
        "proof_bytes": proofs.iter().map(Vec::len).collect::<Vec<_>>(),
    });
    create("manifest.json").write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes()).unwrap();
}

#[test]
#[ignore = "requires COMPONENT_REPLAY_DIR from a matching banked-lookup run"]
fn saved_banked_lookup_artifacts_replay() {
    let directory = std::path::PathBuf::from(std::env::var_os("COMPONENT_REPLAY_DIR").unwrap());
    let params = Params::<G1Affine>::read(&mut std::fs::File::open(directory.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    let circuit = ReadImage::sample();
    let shape = circuit.without_witnesses();
    let pk = keygen_pk(&params, keygen_vk(&params, &shape).unwrap(), &shape).unwrap();
    let expected = anchor(&params, &pk, &circuit.state);
    let read = |index| std::fs::read(directory.join(format!("proof-{index}.bin"))).unwrap();
    assert_eq!(verify(&params, &pk, &read(0), &expected), Ok(()));
    for (index, bad) in invalid_witnesses().iter().enumerate() {
        let error = verify(&params, &pk, &read(index + 1), &anchor(&params, &pk, &bad.state)).unwrap_err();
        assert!(error.starts_with("invalid proof:"));
    }
    assert!(verify(&params, &pk, &read(5), &expected).unwrap_err().starts_with("image anchor mismatch"));
    println!("REPLAY_BANKED_LOOKUP_COMPONENT_ONLY valid_read=passed invalid_witnesses=4_rejected foreign_image=rejected");
}
