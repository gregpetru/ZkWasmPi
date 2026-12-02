//! C3-b field-image/finalized-write component. Not Wasm execution or u64 semantics.
//! Exercises the SAME reusable banked_memory.rs intended for the VM adapter.
#[path = "../src/circuits/utils/banked_memory.rs"]
mod banked_memory;
use banked_memory::{BankedMemoryConfig, Geometry, PostWitness, BANK_ROWS};
use halo2_proofs::{
    circuit::{floor_planner::V1, Layouter}, dev::MockProver, helpers::Serializable,
    pairing::{bn256::{Bn256, Fr, G1Affine}, group::{Curve, GroupEncoding}},
    plonk::{create_proof_ext, get_advice_commitments_from_transcript, keygen_pk,
        keygen_vk, verify_proof_ext, Advice, Circuit, Column, ConstraintSystem,
        Error, ProvingKey, SingleVerifier},
    poly::{commitment::Params, Rotation},
    transcript::{Blake2bRead, Blake2bWrite, Challenge255},
};
use rand::rngs::OsRng;
use std::io::{Cursor, Write};
const K: u32 = 12;
const DOMAIN: usize = 1 << K;
type State = Vec<Vec<Fr>>;
type Anchor = Vec<G1Affine>;

#[derive(Clone)]
struct Config { memory: BankedMemoryConfig<Fr>, writes: [Column<Advice>; 4], usable: usize }
#[derive(Clone)]
struct Transition { pre: State, after: PostWitness<Fr>, writes: Vec<[Fr; 4]> }
fn configured() -> (Config, ConstraintSystem<Fr>) {
    ConstraintSystem::<Fr>::default().circuit_configure::<Transition>()
}
fn initial() -> State {
    let (c, _) = configured();
    (0..c.memory.geometry.banks()).map(|bank| (0..c.usable).map(|row| {
        if row < BANK_ROWS { Fr::from((100 + bank * BANK_ROWS + row) as u64) } else { Fr::zero() }
    }).collect()).collect()
}
impl Transition {
    fn new(pre: State, edits: &[(usize, u64)]) -> Self {
        let (c, _) = configured();
        let mut post = pre.clone();
        let mut updates = vec![vec![Fr::zero(); c.usable]; c.memory.geometry.banks()];
        let mut writes = vec![[Fr::zero(); 4]; c.usable];
        for (index, (word, value)) in edits.iter().enumerate() {
            let (ltype, offset) = c.memory.geometry.location(*word);
            post[word / BANK_ROWS][word % BANK_ROWS] = Fr::from(*value);
            updates[word / BANK_ROWS][word % BANK_ROWS] = Fr::one();
            writes[index] = [Fr::one(), Fr::from(ltype), Fr::from(offset), Fr::from(*value)];
        }
        let flags: Vec<_> = writes.iter().map(|w| w[0]).collect();
        Self { pre, after: PostWitness::new(post, updates, &flags), writes }
    }
    fn align_lookup(&mut self) {
        self.after.lookup_update = self.after.update.clone();
        self.after.lookup_value = self.after.update.iter().zip(&self.after.post)
            .map(|(u, p)| u.iter().zip(p).map(|(u, p)| *u * p).collect()).collect();
    }
}
impl Circuit<Fr> for Transition {
    type Config = Config;
    type FloorPlanner = V1;
    fn without_witnesses(&self) -> Self {
        let (c, _) = configured();
        Self::new(vec![vec![Fr::zero(); c.usable]; c.memory.geometry.banks()], &[])
    }
    fn configure(meta: &mut ConstraintSystem<Fr>) -> Config {
        let memory = BankedMemoryConfig::configure(meta, Geometry::new(1));
        let writes = std::array::from_fn(|_| meta.advice_column());
        memory.bind_finalized_writes(meta, |meta|
            writes.map(|col| meta.query_advice(col, Rotation::cur())));
        let usable = DOMAIN - meta.blinding_factors() - 1;
        Config { memory, writes, usable }
    }
    fn synthesize(&self, c: Config, layouter: impl Layouter<Fr>) -> Result<(), Error> {
        if self.writes.len() != c.usable { return Err(Error::Synthesis); }
        layouter.assign_region(|| "banked state and finalized write bus", |region| {
            c.memory.assign_pre(region, &self.pre, c.usable)?;
            c.memory.assign_post(region, &self.after, c.usable)?;
            for row in 0..c.usable {
                for (index, col) in c.writes.iter().enumerate() {
                    region.assign_advice(|| "finalized write", *col, row, || Ok(self.writes[row][index]))?;
                }
            }
            Ok(())
        })
    }
}
fn constraints_hold(circuit: &Transition) -> bool {
    MockProver::run(K, circuit, vec![]).unwrap().verify().is_ok()
}
fn chain() -> Vec<Transition> {
    let first = Transition::new(initial(), &[(2048, 42), (0, 55), (1024, 66), (10239, 77)]);
    let middle = Transition::new(first.after.post.clone(), &[]);
    let last = Transition::new(middle.after.post.clone(), &[(4096, 88)]);
    vec![first, middle, last]
}

#[test]
fn preserves_state_and_binds_writes_across_all_banks_and_locations() {
    for circuit in chain() { assert!(constraints_hold(&circuit)); }
    let (c, cs) = configured();
    println!("BANKED_MEMORY_COMPONENT_ONLY k={K} banks={} words={} advice={} fixed={} usable={} degree={} lookups={}",
        c.memory.geometry.banks(), c.memory.geometry.words(), cs.num_advice_columns,
        3 + 3 * c.memory.geometry.banks(), c.usable, cs.degree(), cs.lookups.len());
}

fn bad_cases() -> Vec<(&'static str, Transition)> {
    let valid = chain().remove(0);
    let mut unchanged = valid.clone();
    unchanged.after.post[2][100] += Fr::one();
    let mut missing_update = valid.clone();
    missing_update.after.update[1][0] = Fr::zero();
    let mut duplicate = valid.clone();
    duplicate.writes[4] = duplicate.writes[0];
    let flags: Vec<_> = duplicate.writes.iter().map(|w| w[0]).collect();
    duplicate.after = PostWitness::new(duplicate.after.post.clone(), duplicate.after.update.clone(), &flags);
    let mut missing_write = valid.clone();
    missing_write.writes[0] = [Fr::zero(); 4];
    missing_write.after.lookup_update[1][0] = Fr::zero();
    missing_write.after.lookup_value[1][0] = Fr::zero();
    let flags: Vec<_> = missing_write.writes.iter().map(|w| w[0]).collect();
    missing_write.after.rest_writes = PostWitness::new(missing_write.after.post.clone(), missing_write.after.update.clone(), &flags).rest_writes;
    let mut alias = valid.clone();
    alias.writes[0][1] = Fr::one();
    alias.writes[0][2] = Fr::from(1u64 << 32);
    alias.after.lookup_update[1][0] = Fr::zero();
    alias.after.lookup_value[1][0] = Fr::zero();
    let mut nonboolean = valid.clone();
    nonboolean.after.update[1][0] = Fr::from(2);
    let mut count = valid.clone();
    count.after.rest_updates[17] += Fr::one();
    let mut padding = valid.clone();
    padding.pre[4][BANK_ROWS] = Fr::one();
    padding.after.post[4][BANK_ROWS] = Fr::one();
    let mut wrong_post = valid;
    wrong_post.after.post[1][0] = Fr::from(43);
    vec![("unchanged_cell", unchanged), ("missing_update", missing_update),
        ("duplicate_write", duplicate), ("missing_write", missing_write),
        ("address_alias", alias), ("nonboolean_update", nonboolean),
        ("forged_count", count), ("padding", padding), ("wrong_post", wrong_post)]
}

#[test]
fn rejects_omissions_duplicates_aliases_padding_counts_and_unbound_writes() {
    for (label, bad) in bad_cases() {
        assert!(!constraints_hold(&bad), "accepted {label}");
        let mut direct = bad.clone();
        direct.align_lookup();
        assert!(!constraints_hold(&direct), "accepted direct lookup {label}");
    }
}

#[test]
fn rejects_out_of_bounds_and_forged_finalized_flags() {
    for (ltype, offset) in [(0, 0), (1, 1024), (3, 1024), (2, 8192)] {
        let mut bad = chain().remove(0);
        bad.writes[0][1] = Fr::from(ltype);
        bad.writes[0][2] = Fr::from(offset);
        assert!(!constraints_hold(&bad));
    }
    let mut bad = chain().remove(0);
    bad.writes[0][0] = Fr::from(2);
    assert!(!constraints_hold(&bad));
    let mut bad = chain().remove(0);
    let last = bad.writes.len() - 1;
    bad.writes[last] = bad.writes[0];
    assert!(!constraints_hold(&bad));
}

fn prove(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, circuit: Transition) -> Vec<u8> {
    let mut transcript = Blake2bWrite::<_, G1Affine, Challenge255<G1Affine>>::init(vec![]);
    let empty: &[&[Fr]] = &[];
    create_proof_ext(params, pk, &[circuit], &[empty], OsRng, &mut transcript, false).unwrap();
    transcript.finalize()
}
fn anchor(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, state: &State) -> Anchor {
    state.iter().map(|bank| {
        let mut values = bank.clone(); values.resize(DOMAIN, Fr::zero());
        params.commit_lagrange_with_bound(&pk.get_vk().get_domain().lagrange_from_vec(values), 256).to_affine()
    }).collect()
}
fn verify_chain(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, proofs: &[Vec<u8>],
    count: usize, initial: &Anchor, terminal: &Anchor) -> Result<(), String> {
    let banks = Geometry::new(1).banks();
    if count == 0 || proofs.len() != count || initial.len() != banks || terminal.len() != banks {
        return Err("wrong chain or anchor length".into());
    }
    let pv = params.verifier::<Bn256>(0).map_err(|e| format!("params: {e:?}"))?;
    let mut expected = initial.clone();
    for (index, proof) in proofs.iter().enumerate() {
        let empty: &[&[Fr]] = &[];
        let mut cursor = Cursor::new(proof.as_slice());
        {
            let mut transcript = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(&mut cursor);
            verify_proof_ext(&pv, pk.get_vk(), SingleVerifier::new(&pv), &[empty], &mut transcript, false)
                .map_err(|e| format!("invalid proof {index}: {e:?}"))?;
        }
        if cursor.position() as usize != proof.len() { return Err("trailing transcript data".into()); }
        let mut transcript = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(proof.as_slice());
        let commitments = get_advice_commitments_from_transcript::<Bn256, _, _>(pk.get_vk(), &mut transcript)
            .map_err(|e| format!("commitments: {e:?}"))?;
        let get = |prefix: &str| -> Result<Anchor, String> {
            (0..banks).map(|bank| {
                let name = format!("banked_{prefix}_{bank}");
                let cols: Vec<_> = pk.get_vk().cs.named_advices.iter().filter(|(n, _)| n == &name).collect();
                if cols.len() != 1 { return Err("missing/duplicate bank".into()); }
                commitments.get(cols[0].1 as usize).copied().ok_or_else(|| "bad advice index".into())
            }).collect()
        };
        if get("pre")? != expected { return Err(format!("state link mismatch at {index}")); }
        expected = get("post")?;
    }
    if &expected != terminal { return Err("wrong terminal state".into()); }
    Ok(())
}

#[test]
fn real_three_proof_chain_and_cryptographic_invalid_witness_rejection() {
    let params = Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let circuits = chain();
    let shape = circuits[0].without_witnesses();
    let pk = keygen_pk(&params, keygen_vk(&params, &shape).unwrap(), &shape).unwrap();
    let initial = anchor(&params, &pk, &circuits[0].pre);
    let terminal = anchor(&params, &pk, &circuits[2].after.post);
    let proofs: Vec<_> = circuits.into_iter().map(|c| prove(&params, &pk, c)).collect();
    let check = |p: &[Vec<u8>]| verify_chain(&params, &pk, p, 3, &initial, &terminal);
    assert_eq!(check(&proofs), Ok(()));
    assert!(check(&[]).is_err());
    assert!(check(&proofs[..2]).is_err());
    assert!(check(&[proofs[1].clone(), proofs[0].clone(), proofs[2].clone()]).is_err());
    assert!(check(&[proofs[0].clone(), proofs[0].clone(), proofs[2].clone()]).is_err());
    let mut corrupted = proofs.clone();
    let end = corrupted[1].len() - 1; corrupted[1][end] ^= 1;
    assert!(check(&corrupted).is_err());
    let mut trailing = proofs.clone(); trailing[1].push(0);
    assert!(check(&trailing).is_err());
    let mut short = initial.clone(); short.pop();
    assert!(verify_chain(&params, &pk, &proofs, 3, &short, &terminal).is_err());
    let mut saved = proofs;
    for (label, bad) in bad_cases() {
        let before = anchor(&params, &pk, &bad.pre);
        let after = anchor(&params, &pk, &bad.after.post);
        let proof = prove(&params, &pk, bad);
        let error = verify_chain(&params, &pk, &[proof.clone()], 1, &before, &after).unwrap_err();
        assert!(error.starts_with("invalid proof 0:"), "{label} must fail cryptographically: {error}");
        println!("BANKED_MEMORY_COMPONENT_ONLY rejected={label} cryptographic=true");
        saved.push(proof);
    }
    let populated_vk = keygen_vk(&params, &chain()[0]).unwrap();
    let mut a = vec![]; let mut b = vec![];
    pk.get_vk().store(&mut a).unwrap(); populated_vk.store(&mut b).unwrap();
    assert_eq!(a, b, "witness-dependent circuit key");
    save_artifacts(&params, &pk, &saved, &initial, &terminal);
    println!("BANKED_MEMORY_COMPONENT_ONLY chain=passed preservation_slice=passed invalid_witnesses=9_rejected shape=stable");
}
fn save_artifacts(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, proofs: &[Vec<u8>], initial: &Anchor, terminal: &Anchor) {
    let directory = match std::env::var_os("COMPONENT_ARTIFACT_DIR") { Some(path) => std::path::PathBuf::from(path), None => return };
    std::fs::create_dir(&directory).expect("new artifact directory required");
    let create = |name: &str| std::fs::OpenOptions::new().write(true).create_new(true).open(directory.join(name)).unwrap();
    params.write(&mut create("params.TEST-ONLY.k12.bin")).unwrap();
    pk.get_vk().store(&mut create("banked-memory.vkey.bin")).unwrap();
    for (index, proof) in proofs.iter().enumerate() { create(&format!("proof-{index}.bin")).write_all(proof).unwrap(); }
    let encode = |a: &Anchor| a.iter().map(|p| hex::encode(p.to_bytes())).collect::<Vec<_>>();
    let manifest = serde_json::json!({"scope":"C3-b field image / finalized-write COMPONENT ONLY; no Wasm/u64/IO/privacy claim; TEST ONLY SRS",
        "k":K,"banks":Geometry::new(1).banks(),"bank_rows":BANK_ROWS,"valid_chain":[0,1,2],
        "invalid_witnesses":bad_cases().iter().enumerate().map(|(i,(label,_))|(*label,i+3)).collect::<std::collections::BTreeMap<_,_>>(),
        "initial":encode(initial),"terminal":encode(terminal),"proof_bytes":proofs.iter().map(Vec::len).collect::<Vec<_>>()});
    create("manifest.json").write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes()).unwrap();
}
#[test]
#[ignore = "requires COMPONENT_REPLAY_DIR from matching banked-memory run"]
fn saved_banked_memory_artifacts_replay() {
    let directory = std::path::PathBuf::from(std::env::var_os("COMPONENT_REPLAY_DIR").unwrap());
    let params = Params::<G1Affine>::read(&mut std::fs::File::open(directory.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    let circuits = chain(); let shape = circuits[0].without_witnesses();
    let pk = keygen_pk(&params, keygen_vk(&params, &shape).unwrap(), &shape).unwrap();
    let initial = anchor(&params, &pk, &circuits[0].pre);
    let terminal = anchor(&params, &pk, &circuits[2].after.post);
    let read = |index| std::fs::read(directory.join(format!("proof-{index}.bin"))).unwrap();
    assert_eq!(verify_chain(&params, &pk, &(0..3).map(read).collect::<Vec<_>>(), 3, &initial, &terminal), Ok(()));
    for (index, (label, bad)) in bad_cases().iter().enumerate() {
        let error = verify_chain(&params, &pk, &[read(index + 3)], 1, &anchor(&params, &pk, &bad.pre), &anchor(&params, &pk, &bad.after.post)).unwrap_err();
        assert!(error.starts_with("invalid proof 0:"), "{label}: {error}");
    }
    println!("REPLAY_BANKED_MEMORY_COMPONENT_ONLY chain=passed invalid_witnesses=9_rejected");
}
