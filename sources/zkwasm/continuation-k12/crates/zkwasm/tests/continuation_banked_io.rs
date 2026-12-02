#![cfg(feature="experimental-banked-continuation")]
use delphinus_zkwasm::circuits::utils::banked_io::{encode_public_io,BankedIoConfig,IO_BANKS,IO_CAPACITY};
use halo2_proofs::{circuit::{Layouter,floor_planner::V1},dev::MockProver,
    pairing::bn256::{Bn256,Fr,G1Affine},plonk::{Advice,Circuit,Column,ConstraintSystem,Error,create_proof_ext,keygen_vk,keygen_pk,verify_proof_ext,SingleVerifier},poly::{Rotation,commitment::Params},helpers::Serializable};
use halo2aggregator_s::transcript::poseidon::{PoseidonRead,PoseidonWrite,PoseidonEncodedChallenge};
use rand::rngs::OsRng;
use std::io::{Cursor,Write};
const K:u32=12;
const USABLE:usize=4000;
#[derive(Clone)]
struct Config { io:BankedIoConfig, query:[Column<Advice>;6], cursor:Column<Advice> }
#[derive(Clone,Default)]
struct IoCircuit { queries:Vec<[Fr;6]>, cursor:u64 }
fn query(index:usize,value:Fr)->[Fr;6] {
    let mut q=[Fr::zero();6]; q[0]=Fr::one();q[1]=Fr::from(index as u64);q[2]=value;
    if index>0 && index<=IO_CAPACITY {q[3+(index-1)/2048]=Fr::one();} q
}
impl Circuit<Fr> for IoCircuit {
    type Config=Config;type FloorPlanner=V1;
    fn without_witnesses(&self)->Self{Self::default()}
    fn configure(meta:&mut ConstraintSystem<Fr>)->Config{
        let io=BankedIoConfig::configure(meta);
        let query=std::array::from_fn(|_|meta.advice_column());
        let cursor=meta.advice_column();meta.enable_equality(cursor);
        io.bind(meta,&|meta|query.iter().map(|col|meta.query_advice(*col,Rotation::cur())).collect());
        Config{io,query,cursor}
    }
    fn synthesize(&self,cfg:Config,mut layouter:impl Layouter<Fr>)->Result<(),Error>{
        let cursor=layouter.assign_region(||"actual public IO module",|region|{
            cfg.io.assign(region,USABLE)?;
            let cursor=region.assign_advice(||"terminal consumed cursor",cfg.cursor,0,||Ok(Fr::from(self.cursor)))?;
            for row in 0..USABLE{
                let q=self.queries.get(row).copied().unwrap_or([Fr::zero();6]);
                for (index,col) in cfg.query.iter().enumerate(){region.assign_advice(||"IO query",*col,row,||Ok(q[index]))?;}
            }
            Ok(cursor)
        })?;
        layouter.constrain_instance(cursor.cell(),cfg.io.header,0)
    }
}
fn check(c:&IoCircuit,values:&[Fr])->bool{
    MockProver::run(K,c,encode_public_io(values).unwrap()).unwrap().verify().is_ok()
}
#[test]
fn io_exact_boundaries_and_adversarial_routing(){
    let values:Vec<_>=(0..4105).map(|i|Fr::from(i as u64+17)).collect();
    let circuit=IoCircuit{cursor:4106,queries:[1,2048,2049,4096,4097,4105].iter().map(|i|query(*i,values[*i-1])).collect()};
    assert!(check(&circuit,&values));
    let mut bad=circuit.clone();bad.queries[2][3]=Fr::one();bad.queries[2][4]=Fr::zero();assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.queries[0][2]+=Fr::one();assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.queries[0][1]=Fr::from(2049);assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.queries[0][3]=Fr::from(2);assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.queries[0][4]=Fr::one();assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.queries[0][0]=Fr::zero();assert!(!check(&bad,&values));
    let mut bad=circuit.clone();bad.cursor-=1;assert!(!check(&bad,&values));
    assert!(!check(&circuit,&values[..4104]));
    let mut extra=values.clone();extra.push(Fr::zero());assert!(!check(&circuit,&extra));
    assert!(encode_public_io(&vec![Fr::zero();IO_CAPACITY]).is_ok());
    assert!(encode_public_io(&vec![Fr::zero();IO_CAPACITY+1]).is_err());
    println!("BANKED_IO boundary_2048_4096_4105=passed wrong_value_index_bank_selector_length=rejected capacity={IO_CAPACITY}");
}
fn proof(params:&Params<G1Affine>,pk:&halo2_proofs::plonk::ProvingKey<G1Affine>,c:IoCircuit,values:&[Fr])->Vec<u8>{
    let cols=encode_public_io(values).unwrap();let refs:Vec<_>=cols.iter().map(Vec::as_slice).collect();
    let mut t=PoseidonWrite::<_,G1Affine,PoseidonEncodedChallenge<G1Affine>>::init(vec![]);
    create_proof_ext(params,pk,&[c],&[refs.as_slice()],OsRng,&mut t,false).unwrap();t.finalize()
}
fn verify(params:&Params<G1Affine>,vk:&halo2_proofs::plonk::VerifyingKey<G1Affine>,proof:&[u8],values:&[Fr])->bool{
    let cols=encode_public_io(values).unwrap();let refs:Vec<_>=cols.iter().map(Vec::as_slice).collect();
    let pv=params.verifier::<Bn256>(cols.iter().map(Vec::len).max().unwrap()).unwrap();
    let mut cursor=Cursor::new(proof);let mut t=PoseidonRead::<_,G1Affine,PoseidonEncodedChallenge<G1Affine>>::init(&mut cursor);
    let valid=verify_proof_ext(&pv,vk,SingleVerifier::new(&pv),&[refs.as_slice()],&mut t,false).is_ok();
    valid && cursor.position() as usize==proof.len()
}
#[test]
fn io_poseidon_real_proofs_zero_empty_and_4105(){
    let params=Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let shape=IoCircuit::default();let vk=keygen_vk(&params,&shape).unwrap();let pk=keygen_pk(&params,vk,&shape).unwrap();
    let artifacts=std::env::var_os("IO_ARTIFACT_DIR").map(std::path::PathBuf::from);
    if let Some(p)=&artifacts{std::fs::create_dir(p).unwrap();params.write(&mut std::fs::File::create(p.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();pk.get_vk().store(&mut std::fs::File::create(p.join("io.vkey.bin")).unwrap()).unwrap();}
    for (label,values) in [("empty",vec![]),("zeros",vec![Fr::zero();4105]),("fft_capacity",(0..4105).map(|i|Fr::from(i+1)).collect())]{
        let c=IoCircuit{cursor:values.len() as u64+1,queries:if values.is_empty(){vec![]}else{[1,2048,2049,4096,4097,4105].iter().map(|i|query(*i,values[*i-1])).collect()}};
        let populated=keygen_vk(&params,&c).unwrap();let mut a=vec![];let mut b=vec![];populated.store(&mut a).unwrap();pk.get_vk().store(&mut b).unwrap();assert!(a==b);
        let p=proof(&params,&pk,c,&values);assert!(verify(&params,pk.get_vk(),&p,&values));
        let mut wrong=values.clone();wrong.push(Fr::zero());assert!(!verify(&params,pk.get_vk(),&p,&wrong));
        if !values.is_empty(){let mut wrong=values.clone();wrong[2048]+=Fr::one();assert!(!verify(&params,pk.get_vk(),&p,&wrong));assert!(!verify(&params,pk.get_vk(),&p,&values[..4104]));}
        if let Some(dir)=&artifacts{let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(format!("{label}.bin"))).unwrap();f.write_all(&p).unwrap();}
        println!("BANKED_IO real={label} bytes={} verified=true wrong_public_io=rejected banks={IO_BANKS}",p.len());
    }
    if let Some(dir)=&artifacts{std::fs::write(dir.join("result.txt"),"PASS: three real Poseidon proofs, public IO/length negatives and key shape equality\n").unwrap();}
}

#[test]
#[ignore="requires matching IO_REPLAY_DIR"]
fn io_saved_poseidon_proofs_replay(){
    let dir=std::path::PathBuf::from(std::env::var_os("IO_REPLAY_DIR").unwrap());
    let params=Params::<G1Affine>::read(std::fs::File::open(dir.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    // Reconstruct from the shared circuit; never trust the bundle's saved key.
    let vk=keygen_vk(&params,&IoCircuit::default()).unwrap();
    for(label,values)in [("empty",vec![]),("zeros",vec![Fr::zero();4105]),("fft_capacity",(0..4105).map(|i|Fr::from(i+1)).collect())]{
        let proof=std::fs::read(dir.join(format!("{label}.bin"))).unwrap();
        assert!(verify(&params,&vk,&proof,&values));
        let mut extra=values.clone();extra.push(Fr::zero());
        assert!(!verify(&params,&vk,&proof,&extra));
        if !values.is_empty(){let mut wrong=values.clone();wrong[2048]+=Fr::one();assert!(!verify(&params,&vk,&proof,&wrong));}
        println!("BANKED_IO_REPLAY {label}=passed altered_public_io=rejected");
    }
}
