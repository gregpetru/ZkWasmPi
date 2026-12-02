//! EXPERIMENT ONLY. This proves a field-state increment, NOT Wasm execution,
//! memory read/write semantics, u64 ranges, or FFT correctness.
//! It is an integration TEST, not linked into any CLI. The checked/continuation
//! compile guard remains unchanged until VM integration is validated separately.
#[path = "support/bank_layout.rs"]
mod bank_layout;

use bank_layout::BankLayout;
use halo2_proofs::{
    circuit::{floor_planner::V1, Layouter},
    dev::MockProver,
    helpers::Serializable,
    pairing::{bn256::{Bn256, Fr, G1Affine}, group::{Curve, GroupEncoding}},
    plonk::{
        create_proof_ext, get_advice_commitments_from_transcript, keygen_pk, keygen_vk,
        verify_proof_ext, Advice, Circuit, Column, ConstraintSystem, Error, Fixed,
        ProvingKey, SingleVerifier, VerifyingKey,
    },
    poly::{commitment::Params, Rotation},
    transcript::{Blake2bRead, Blake2bWrite, Challenge255},
};
use rand::rngs::OsRng;
use std::io::{Cursor, Write};

const K: u32 = 12;
const DOMAIN: usize = 1 << K;
const BANK_ROWS: usize = 2048;
const BANKS: usize = 4;
type State = Vec<Vec<Fr>>;
type Commitments = [G1Affine; BANKS];

fn initial_state() -> State {
    // Distinct banks and nonzero commitments, including the initial state.
    // These are encoded FIELD cells; no u64 interpretation is claimed here.
    (0..BANKS).map(|bank| {
        (0..DOMAIN).map(|row| {
            if row < BANK_ROWS { Fr::from((bank * BANK_ROWS + row + 1) as u64) }
            else { Fr::zero() }
        }).collect()
    }).collect()
}

#[derive(Clone, Debug)]
struct Config {
    pre: [Column<Advice>; BANKS],
    post: [Column<Advice>; BANKS],
    active: Column<Fixed>,
    padding: Column<Fixed>,
    first: Column<Fixed>,
    blind_helper: Column<Advice>,
    usable: usize,
}

#[derive(Clone)]
struct Step<const DELTA: u64> { pre: State, post: State }

impl<const DELTA: u64> Step<DELTA> {
    fn from_state(pre: State) -> Self {
        let mut post = pre.clone();
        post[0][0] += Fr::from(DELTA);
        Self { pre, post }
    }
}

impl<const DELTA: u64> Circuit<Fr> for Step<DELTA> {
    type Config = Config;
    type FloorPlanner = V1;

    fn without_witnesses(&self) -> Self { Self::from_state(initial_state()) }

    fn configure(meta: &mut ConstraintSystem<Fr>) -> Config {
        let pre = std::array::from_fn(|bank| meta.named_advice_column(format!("pre_bank_{bank}")));
        let post = std::array::from_fn(|bank| meta.named_advice_column(format!("post_bank_{bank}")));
        let active = meta.fixed_column();
        let padding = meta.fixed_column();
        let first = meta.fixed_column();
        // Keep one normally blinded column. An all-named, exactly linear toy
        // circuit can otherwise produce zero polynomial commitments that this
        // fork's Blake2b transcript rejects as points at infinity.
        let blind_helper = meta.advice_column();
        meta.create_gate("blinded helper is zero on active rows", |meta| {
            vec![meta.query_fixed(active, Rotation::cur())
                * meta.query_advice(blind_helper, Rotation::cur())]
        });
        for bank in 0..BANKS {
            meta.create_gate("banked component transition and padding", |meta| {
                let before = meta.query_advice(pre[bank], Rotation::cur());
                let after = meta.query_advice(post[bank], Rotation::cur());
                let q = meta.query_fixed(active, Rotation::cur());
                let pad = meta.query_fixed(padding, Rotation::cur());
                let increment = meta.query_fixed(first, Rotation::cur())
                    * Fr::from(if bank == 0 { DELTA } else { 0 });
                vec![q * (after.clone() - before.clone() - increment),
                     pad.clone() * before, pad * after]
            });
        }
        let usable = DOMAIN - meta.blinding_factors() - 1;
        assert!(BANK_ROWS < usable);
        Config { pre, post, active, padding, first, blind_helper, usable }
    }

    fn synthesize(&self, c: Config, layouter: impl Layouter<Fr>) -> Result<(), Error> {
        if self.pre.len() != BANKS || self.post.len() != BANKS
            || self.pre.iter().chain(&self.post).any(|v| v.len() != DOMAIN) {
            return Err(Error::Synthesis);
        }
        layouter.assign_region(|| "four bank state component", |region| {
            // All usable padding is constrained to zero. Named columns skip
            // the fork's normal blinding-row randomization; no privacy claim.
            for row in 0..c.usable {
                region.assign_fixed(|| "active", c.active, row,
                    || Ok(Fr::from((row < BANK_ROWS) as u64)))?;
                region.assign_fixed(|| "padding", c.padding, row,
                    || Ok(Fr::from((row >= BANK_ROWS) as u64)))?;
                region.assign_fixed(|| "first", c.first, row,
                    || Ok(Fr::from((row == 0) as u64)))?;
                region.assign_advice(|| "blinded helper", c.blind_helper, row, || Ok(Fr::zero()))?;
                for bank in 0..BANKS {
                    region.assign_advice(|| "pre", c.pre[bank], row, || Ok(self.pre[bank][row]))?;
                    region.assign_advice(|| "post", c.post[bank], row, || Ok(self.post[bank][row]))?;
                }
            }
            Ok(())
        })
    }
}

fn constraints_hold(step: &Step<1>) -> bool {
    MockProver::run(K, step, vec![]).unwrap().verify().is_ok()
}

#[test]
fn k12_holds_8192_state_cells_and_preserves_untouched_banks() {
    let layout = BankLayout::new(K, 384, BANK_ROWS, BANKS * BANK_ROWS).unwrap();
    assert_eq!(layout.banks, BANKS);
    let a = Step::<1>::from_state(initial_state());
    let b = Step::<1>::from_state(a.post.clone());
    let c = Step::<1>::from_state(b.post.clone());
    for step in [&a, &b, &c] { assert!(constraints_hold(step)); }
    for bank in 1..BANKS { assert_eq!(a.pre[bank], c.post[bank]); }
}

#[test]
fn rejects_missing_update_and_changes_in_every_bank() {
    let valid = Step::<1>::from_state(initial_state());
    let mut missing = valid.clone();
    missing.post[0][0] = missing.pre[0][0];
    assert!(!constraints_hold(&missing));
    for bank in 0..BANKS {
        for row in [1, BANK_ROWS - 1] {
            let mut bad = valid.clone();
            bad.post[bank][row] += Fr::one();
            assert!(!constraints_hold(&bad));
        }
    }
}

#[test]
fn rejects_noncanonical_usable_padding() {
    for bank in 0..BANKS {
        let mut bad = Step::<1>::from_state(initial_state());
        // Alter BOTH sides: unchanged-cell equality alone would accept this.
        bad.pre[bank][BANK_ROWS] = Fr::one();
        bad.post[bank][BANK_ROWS] = Fr::one();
        assert!(!constraints_hold(&bad));
    }
}

#[test]
fn malformed_bank_count_is_rejected_at_synthesis() {
    let mut bad = Step::<1>::from_state(initial_state());
    bad.pre.pop();
    assert!(MockProver::run(K, &bad, vec![]).is_err());
}

fn prove<const DELTA: u64>(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, step: Step<DELTA>) -> Vec<u8> {
    let mut transcript = Blake2bWrite::<_, G1Affine, Challenge255<G1Affine>>::init(vec![]);
    let empty: &[&[Fr]] = &[];
    create_proof_ext(params, pk, &[step], &[empty], OsRng, &mut transcript, false).unwrap();
    transcript.finalize()
}

fn state_commitments(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, state: &State) -> Commitments {
    std::array::from_fn(|bank| {
        let poly = pk.get_vk().get_domain().lagrange_from_vec(state[bank].clone());
        params.commit_lagrange_with_bound(&poly, 256).to_affine()
    })
}

fn save_component_artifacts(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>,
    other_pk: &ProvingKey<G1Affine>, proofs: &[Vec<u8>], initial: &Commitments, terminal: &Commitments) {
    let directory = match std::env::var_os("COMPONENT_ARTIFACT_DIR") {
        Some(path) => std::path::PathBuf::from(path), None => return,
    };
    std::fs::create_dir(&directory).expect("artifact directory must be new");
    let create = |name: &str| std::fs::OpenOptions::new().write(true).create_new(true)
        .open(directory.join(name)).unwrap();
    params.write(&mut create("params.TEST-ONLY.k12.bin")).unwrap();
    pk.get_vk().store(&mut create("increment-one.vkey.bin")).unwrap();
    other_pk.get_vk().store(&mut create("increment-two.vkey.bin")).unwrap();
    for (index, proof) in proofs.iter().enumerate() {
        create(&format!("proof-{index}.bin")).write_all(proof).unwrap();
    }
    let encode = |values: &Commitments| values.iter().map(|v| hex::encode(v.to_bytes())).collect::<Vec<_>>();
    let manifest = serde_json::json!({
        "scope": "NON-WASM field-state component; test-only SRS; no u64/FFT/privacy claim",
        "k": K, "bank_rows": BANK_ROWS, "banks": BANKS,
        "protocol": "shplonk", "transcript": "blake2b",
        "valid_chain": [0, 1, 2], "unrelated_state_proof": 3, "different_transition_proof": 4,
        "invalid_constraint_proofs": [5, 6],
        "initial_commitments": encode(initial), "terminal_commitments": encode(terminal),
        "proof_bytes": proofs.iter().map(Vec::len).collect::<Vec<_>>(),
    });
    create("manifest.json").write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes()).unwrap();
}

/// Component verifier. Expected VK, length and endpoint commitments must come
/// from the verifier's statement, NEVER from the supplied proof bundle.
fn verify_component_chain(
    params: &Params<G1Affine>, vk: &VerifyingKey<G1Affine>, proofs: &[Vec<u8>],
    expected_count: usize, initial: &Commitments, terminal: &Commitments,
) -> Result<(), String> {
    if expected_count == 0 || proofs.len() != expected_count {
        return Err("empty or unexpected chain length".into());
    }
    let pv = params.verifier::<Bn256>(0).map_err(|e| format!("params: {e:?}"))?;
    let mut expected_pre = *initial;
    for (index, proof) in proofs.iter().enumerate() {
        let empty: &[&[Fr]] = &[];
        let mut cursor = Cursor::new(proof.as_slice());
        {
            let mut reader = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(&mut cursor);
            verify_proof_ext(&pv, vk, SingleVerifier::new(&pv), &[empty], &mut reader, false)
                .map_err(|e| format!("invalid proof {index}: {e:?}"))?;
        }
        if cursor.position() as usize != proof.len() { return Err("trailing transcript data".into()); }
        let mut reader = Blake2bRead::<_, G1Affine, Challenge255<G1Affine>>::init(proof.as_slice());
        let commitments = get_advice_commitments_from_transcript::<Bn256, _, _>(vk, &mut reader)
            .map_err(|e| format!("commitments: {e:?}"))?;
        let extract = |prefix: &str| -> Result<Commitments, String> {
            let mut result = Vec::new();
            for bank in 0..BANKS {
                let name = format!("{prefix}_bank_{bank}");
                let matches: Vec<_> = vk.cs.named_advices.iter().filter(|(n, _)| n == &name).collect();
                if matches.len() != 1 { return Err(format!("missing/duplicate bank {name}")); }
                result.push(*commitments.get(matches[0].1 as usize).ok_or("invalid advice index")?);
            }
            result.try_into().map_err(|_| "wrong bank count".into())
        };
        if extract("pre")? != expected_pre { return Err(format!("state link mismatch at {index}")); }
        expected_pre = extract("post")?;
    }
    if &expected_pre != terminal { return Err("wrong terminal state".into()); }
    Ok(())
}

#[test]
fn real_shplonk_chain_and_adversarial_bundles() {
    // TEST-ONLY SRS. Never install these params as campaign/production params.
    let params = Params::<G1Affine>::unsafe_setup::<Bn256>(K);
    let first = Step::<1>::from_state(initial_state());
    let vk = keygen_vk(&params, &first.without_witnesses()).unwrap();
    let pk = keygen_pk(&params, vk, &first.without_witnesses()).unwrap();
    let second = Step::<1>::from_state(first.post.clone());
    let third = Step::<1>::from_state(second.post.clone());
    let initial = state_commitments(&params, &pk, &first.pre);
    let terminal = state_commitments(&params, &pk, &third.post);
    let proofs = vec![prove(&params, &pk, first), prove(&params, &pk, second.clone()),
                      prove(&params, &pk, third)];
    let mut saved_proofs = proofs.clone();
    let verify = |bundle: &[Vec<u8>]| verify_component_chain(&params, pk.get_vk(), bundle, 3, &initial, &terminal);
    assert_eq!(verify(&proofs), Ok(()));
    assert!(verify(&[]).is_err());
    assert!(verify(&proofs[..2]).is_err());
    assert!(verify(&[proofs[1].clone(), proofs[0].clone(), proofs[2].clone()]).is_err());
    assert!(verify(&[proofs[0].clone(), proofs[0].clone(), proofs[2].clone()]).is_err());

    let mut changed_state = second.pre.clone();
    changed_state[BANKS - 1][BANK_ROWS - 1] += Fr::one();
    let foreign = Step::<1>::from_state(changed_state);
    assert!(constraints_hold(&foreign)); // Individually valid but unrelated.
    let foreign_initial = state_commitments(&params, &pk, &foreign.pre);
    let foreign_terminal = state_commitments(&params, &pk, &foreign.post);
    let foreign_proof = prove(&params, &pk, foreign);
    saved_proofs.push(foreign_proof.clone());
    assert_eq!(verify_component_chain(&params, pk.get_vk(), &[foreign_proof.clone()], 1,
        &foreign_initial, &foreign_terminal), Ok(()));
    assert!(verify(&[proofs[0].clone(), foreign_proof, proofs[2].clone()]).is_err());

    let mut wrong_anchor = initial;
    wrong_anchor.swap(0, 1);
    assert!(verify_component_chain(&params, pk.get_vk(), &proofs, 3, &wrong_anchor, &terminal).is_err());
    assert!(verify_component_chain(&params, pk.get_vk(), &proofs, 3, &initial, &initial).is_err());
    let mut corrupted = proofs.clone();
    let last = corrupted[1].len() - 1;
    corrupted[1][last] ^= 1;
    assert!(verify(&corrupted).is_err());
    let mut trailing = proofs.clone();
    trailing[1].push(0);
    assert!(verify(&trailing).is_err());

    // Different transition/verification key must not be accepted as this program.
    let other = Step::<2>::from_state(initial_state());
    let other_vk = keygen_vk(&params, &other.without_witnesses()).unwrap();
    let other_pk = keygen_pk(&params, other_vk, &other.without_witnesses()).unwrap();
    let other_proof = prove(&params, &other_pk, other);
    saved_proofs.push(other_proof.clone());
    assert!(verify(&[other_proof, proofs[1].clone(), proofs[2].clone()]).is_err());

    // Bypass the honest transition builder. These MUST fail cryptographic
    // verification, even when the endpoint commitments match the bad witness.
    let mut missing_update = Step::<1>::from_state(initial_state());
    missing_update.post[0][0] = missing_update.pre[0][0];
    let mut bad_padding = Step::<1>::from_state(initial_state());
    bad_padding.pre[1][BANK_ROWS] = Fr::one();
    bad_padding.post[1][BANK_ROWS] = Fr::one();
    for bad in [missing_update, bad_padding] {
        let bad_initial = state_commitments(&params, &pk, &bad.pre);
        let bad_terminal = state_commitments(&params, &pk, &bad.post);
        let bad_proof = prove(&params, &pk, bad);
        let error = verify_component_chain(&params, pk.get_vk(), &[bad_proof.clone()], 1,
            &bad_initial, &bad_terminal).unwrap_err();
        assert!(error.starts_with("invalid proof 0"), "must fail cryptographically: {error}");
        saved_proofs.push(bad_proof);
    }
    save_component_artifacts(&params, &pk, &other_pk, &saved_proofs, &initial, &terminal);
    println!("COMPONENT_ONLY k=12 banks=4 state_cells=8192 slices=3 proof_artifacts=7 chain_and_negative_checks=passed");
}

#[test]
#[ignore = "requires COMPONENT_REPLAY_DIR with artifacts from the matching source checkpoint"]
fn saved_component_artifacts_replay() {
    let directory = std::path::PathBuf::from(std::env::var_os("COMPONENT_REPLAY_DIR").unwrap());
    let params = Params::<G1Affine>::read(&mut std::fs::File::open(directory.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    let first = Step::<1>::from_state(initial_state());
    // Reconstruct the trusted key and endpoints from this known component,
    // not from prover-supplied keys or endpoint labels in a manifest.
    let vk = keygen_vk(&params, &first.without_witnesses()).unwrap();
    let pk = keygen_pk(&params, vk, &first.without_witnesses()).unwrap();
    let second = Step::<1>::from_state(first.post.clone());
    let third = Step::<1>::from_state(second.post.clone());
    let initial = state_commitments(&params, &pk, &first.pre);
    let terminal = state_commitments(&params, &pk, &third.post);
    let proofs: Vec<_> = (0..3).map(|i| std::fs::read(directory.join(format!("proof-{i}.bin"))).unwrap()).collect();
    assert_eq!(verify_component_chain(&params, pk.get_vk(), &proofs, 3, &initial, &terminal), Ok(()));
    let mut foreign = proofs.clone();
    foreign[1] = std::fs::read(directory.join("proof-3.bin")).unwrap();
    assert!(verify_component_chain(&params, pk.get_vk(), &foreign, 3, &initial, &terminal).is_err());
    let mut other_program = proofs;
    other_program[0] = std::fs::read(directory.join("proof-4.bin")).unwrap();
    assert!(verify_component_chain(&params, pk.get_vk(), &other_program, 3, &initial, &terminal).is_err());
    for index in [5, 6] {
        let bad = std::fs::read(directory.join(format!("proof-{index}.bin"))).unwrap();
        let error = verify_component_chain(&params, pk.get_vk(), &[bad], 1, &initial, &terminal).unwrap_err();
        assert!(error.starts_with("invalid proof 0"));
    }
    println!("REPLAY_COMPONENT_ONLY saved_chain=passed unrelated_state=rejected different_transition=rejected");
}
