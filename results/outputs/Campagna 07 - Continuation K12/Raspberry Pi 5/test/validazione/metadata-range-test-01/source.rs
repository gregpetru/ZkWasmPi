//! Shared VM metadata range gadget: proves u32 bounds, not Wasm execution.
#[path="../src/circuits/utils/metadata_range.rs"] mod metadata_range;
use metadata_range::MetadataRangeConfig;
use halo2_proofs::{circuit::{floor_planner::V1,Layouter},dev::MockProver,
    pairing::bn256::{Bn256,Fr,G1Affine},plonk::{Circuit,ConstraintSystem,Advice,Instance,Column,Error,
    keygen_vk,keygen_pk,create_proof_ext,verify_proof_ext,SingleVerifier},poly::commitment::Params,
    transcript::{Blake2bRead,Blake2bWrite,Challenge255}};
use rand::rngs::OsRng;
const K:u32=12;
#[derive(Clone)] struct Metadata([Fr;4]);
#[derive(Clone)] struct Config { value:Column<Advice>,public:Column<Instance>,range:MetadataRangeConfig<Fr>,usable:usize }
impl Circuit<Fr> for Metadata {
    type Config=Config; type FloorPlanner=V1;
    fn without_witnesses(&self)->Self{ Self([Fr::zero();4]) }
    fn configure(meta:&mut ConstraintSystem<Fr>)->Config{
        let value=meta.advice_column(); let public=meta.instance_column();
        meta.enable_equality(value); meta.enable_equality(public);
        let range=MetadataRangeConfig::configure(meta,value,4);
        Config{value,public,range,usable:(1<<K)-meta.blinding_factors()-1}
    }
    fn synthesize(&self,c:Config,layouter:impl Layouter<Fr>)->Result<(),Error>{
        let cells=layouter.assign_region(||"actual VM carried metadata range",|region|{
            c.range.assign(region,&self.0,c.usable)?;
            self.0.iter().enumerate().map(|(row,value)|region.assign_advice(||"metadata",c.value,row,||Ok(*value))).collect::<Result<Vec<_>,_>>()
        })?;
        for (row,cell) in cells.iter().enumerate(){layouter.constrain_instance(cell.cell(),c.public,row)?;}
        Ok(())
    }
}
#[test]
fn actual_metadata_gadget_accepts_above_65535_and_rejects_overflow(){
    let valid=Metadata([Fr::zero(),Fr::from(65535),Fr::from(65536),Fr::from(u32::MAX as u64)]);
    assert!(MockProver::run(K,&valid,vec![valid.0.to_vec()]).unwrap().verify().is_ok());
    for overflow in [Fr::from(1u64<<32),-Fr::one()]{
        let mut bad=valid.clone();bad.0[3]=overflow;
        assert!(MockProver::run(K,&bad,vec![bad.0.to_vec()]).unwrap().verify().is_err());
    }
}
#[test]
fn real_metadata_proofs_reject_public_u32_overflow(){
    let valid=Metadata([Fr::zero(),Fr::one(),Fr::from(65536),Fr::from(u32::MAX as u64)]);
    let params=Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let shape=valid.without_witnesses();
    let pk=keygen_pk(&params,keygen_vk(&params,&shape).unwrap(),&shape).unwrap();
    let pv=params.verifier::<Bn256>(4).unwrap();
    let mut cases=vec![("valid_u32",valid.clone())];
    for (label,value) in [("u32_overflow",Fr::from(1u64<<32)),("negative_scalar",-Fr::one())]{
        let mut bad=valid.clone();bad.0[3]=value;cases.push((label,bad));
    }
    for (label,circuit) in cases{
        let instances=circuit.0.to_vec();
        let mut writer=Blake2bWrite::<_,G1Affine,Challenge255<G1Affine>>::init(vec![]);
        create_proof_ext(&params,&pk,&[circuit],&[&[&instances]],OsRng,&mut writer,false).unwrap();
        let proof=writer.finalize();
        let mut reader=Blake2bRead::<_,G1Affine,Challenge255<G1Affine>>::init(proof.as_slice());
        let result=verify_proof_ext(&pv,pk.get_vk(),SingleVerifier::new(&pv),&[&[&instances]],&mut reader,false);
        assert_eq!(result.is_ok(),label=="valid_u32","{label}");
        println!("METADATA_U32_COMPONENT label={label} cryptographic_acceptance={}",result.is_ok());
    }
}
