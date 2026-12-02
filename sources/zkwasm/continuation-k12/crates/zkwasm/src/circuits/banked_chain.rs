//! Native Shplonk/Poseidon verifier for the experimental banked VM profile.
//! All keys, initial anchors, public IO and expected length are verifier inputs.
//! Proof bundles and their manifests cannot supply these trust anchors.
use halo2_proofs::{
    pairing::bn256::{Bn256, Fr, G1Affine},
    plonk::{get_advice_commitments_from_transcript, verify_proof_ext, SingleVerifier, VerifyingKey},
    poly::commitment::Params,

};
use std::{collections::BTreeSet, io::Cursor};
use halo2aggregator_s::transcript::poseidon::{PoseidonRead,PoseidonEncodedChallenge};
use super::utils::banked_io::encode_public_io;
use super::utils::banked_memory::Geometry;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAnchor {
    pub metadata: G1Affine,
    pub memory: Vec<G1Affine>,
}
impl ImageAnchor {
    /// Preferred initial-anchor constructor: enforces the experimental subset
    /// as well as the declared bounds and zero initial heap of the trusted image.
    pub fn from_trusted_compilation(k: u32, params: &Params<G1Affine>, compilation: &specs::CompilationTable) -> Result<Self, String> {
        use crate::checksum::ImageCheckSum;
        super::validate_low_k_checked_compilation(k, &compilation.configure_table, &compilation.imtable)
            .map_err(|e| e.to_string())?;
        super::validate_banked_instructions(&compilation.itable).map_err(|e| e.to_string())?;
        Self::from_trusted_checksum(&compilation.checksum(k, params))
    }
    /// Accept only a checksum derived from trusted compiled program/state data.
    pub fn from_trusted_checksum(checksum: &[G1Affine]) -> Result<Self, String> {
        if checksum.len() != Geometry::new(8).banks() + 1 { return Err("wrong trusted checksum size".into()); }
        Ok(Self { metadata: checksum[0], memory: checksum[1..].to_vec() })
    }
    fn check_shape(&self) -> Result<(), String> {
        if self.memory.len() != Geometry::new(8).banks() { return Err("wrong image bank count".into()); }
        Ok(())
    }
}

/// The terminal VK must be the known last-slice circuit with halt constraints.
/// The ongoing VK must be the known ongoing circuit for the same VM/profile/SRS.
/// `expected_terminal` is optional when the statement requires only halt and IO.
pub fn verify_banked_chain(
    params: &Params<G1Affine>, ongoing: &VerifyingKey<G1Affine>, terminal: &VerifyingKey<G1Affine>,
    proofs: &[Vec<u8>], instances: &[Fr], expected_count: usize, initial: &ImageAnchor,
    expected_terminal: Option<&ImageAnchor>,
) -> Result<ImageAnchor, String> {
    initial.check_shape()?;
    if let Some(anchor) = expected_terminal { anchor.check_shape()?; }
    if expected_count == 0 || proofs.len() != expected_count { return Err("empty or unexpected chain length".into()); }
    let columns=encode_public_io(instances)?;
    let refs:Vec<_>=columns.iter().map(Vec::as_slice).collect();
    let pv = params.verifier::<Bn256>(columns.iter().map(Vec::len).max().unwrap()).map_err(|e| format!("params: {e:?}"))?;
    let mut expected = initial.clone();
    let mut seen = BTreeSet::new();
    for (index, proof) in proofs.iter().enumerate() {
        if !seen.insert(proof.as_slice()) { return Err(format!("duplicate proof {index}")); }
        let vk = if index + 1 == proofs.len() { terminal } else { ongoing };
        let mut cursor = Cursor::new(proof.as_slice());
        {
            let mut reader = PoseidonRead::<_, G1Affine, PoseidonEncodedChallenge<G1Affine>>::init(&mut cursor);
            verify_proof_ext(&pv, vk, SingleVerifier::new(&pv), &[refs.as_slice()], &mut reader, false)
                .map_err(|e| format!("invalid proof {index}: {e:?}"))?;
        }
        if cursor.position() as usize != proof.len() { return Err("trailing transcript data".into()); }
        let mut reader = PoseidonRead::<_, G1Affine, PoseidonEncodedChallenge<G1Affine>>::init(proof.as_slice());
        let commitments = get_advice_commitments_from_transcript::<Bn256, _, _>(vk, &mut reader)
            .map_err(|e| format!("commitments: {e:?}"))?;
        let get = |name: &str| -> Result<G1Affine, String> {
            let matches: Vec<_> = vk.cs.named_advices.iter().filter(|(n, _)| n == name).collect();
            if matches.len() != 1 { return Err(format!("missing/duplicate commitment {name}")); }
            commitments.get(matches[0].1 as usize).copied().ok_or_else(|| "invalid advice index".into())
        };
        let extract = |prefix: &str, metadata: &str| -> Result<ImageAnchor, String> {
            Ok(ImageAnchor { metadata: get(metadata)?, memory: (0..Geometry::new(8).banks())
                .map(|bank| get(&format!("banked_{prefix}_{bank}"))).collect::<Result<_,_>>()? })
        };
        if extract("pre", super::image_table::IMAGE_COL_NAME)? != expected {
            return Err(format!("state link mismatch at {index}"));
        }
        expected = extract("post", super::post_image_table::POST_IMAGE_TABLE)?;
    }
    if expected_terminal.map_or(false, |anchor| anchor != &expected) { return Err("unexpected terminal image".into()); }
    Ok(expected)
}
