//! Isolated research CLI. TEST ONLY SRS; no production setup or aggregation.
use anyhow::{anyhow,bail,Context,Result};
use delphinus_zkwasm::{circuits::{ZkWasmCircuit,banked_chain::{verify_banked_chain,ImageAnchor},utils::banked_io::encode_public_io},
    loader::{ZkWasmLoader,slice::Slices},runtime::{host::{default_env::{DefaultHostEnvBuilder,ExecutionArg},HostEnvBuilder},monitor::table_monitor::TableMonitor}};
use halo2_proofs::{helpers::Serializable,pairing::bn256::{Bn256,Fr,G1Affine},
    plonk::{Circuit,create_proof_ext,keygen_pk,keygen_vk,verify_proof_ext,ProvingKey,SingleVerifier,VerifyingKey},poly::commitment::Params};
use halo2aggregator_s::transcript::poseidon::{PoseidonRead,PoseidonWrite,PoseidonEncodedChallenge};
use rand::rngs::OsRng;
use serde::{Serialize,Deserialize};
use serde_json::json;
use sha2::{Digest,Sha256};
use specs::{CompilationTable,Tables,slice_backend::{SliceBackend,SliceBackendBuilder,Slice as TraceSlice}};
use std::{fs::{self,File,OpenOptions},io::{self,BufReader,BufWriter,Write,Cursor},path::{Path,PathBuf},time::{Instant,SystemTime,UNIX_EPOCH}};
const K:u32=12;
const PROTOCOL:&str="experimental-banked-k12-shplonk-poseidon-v1-TEST-ONLY";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Statement { inputs:Vec<u64>, io:Vec<u64> }
#[derive(Serialize,Deserialize)]
struct DiskSlice { path:PathBuf }
impl From<DiskSlice> for TraceSlice {
    fn from(s:DiskSlice)->Self {serde_json::from_reader(BufReader::new(File::open(&s.path).expect("open saved trace"))).expect("read saved trace")}
}
impl SliceBackend for DiskSlice {
    fn write(&self,event:&Path,frame:&Path,external:&Path)->io::Result<()> {
        let slice:TraceSlice=serde_json::from_reader(BufReader::new(File::open(&self.path)?))?;
        slice.etable.write(event)?;slice.frame_table.write(frame)?;slice.external_host_call_table.write(external)
    }
}
struct DiskBuilder { dir:PathBuf,index:usize }
impl SliceBackendBuilder for DiskBuilder {
    type Output=DiskSlice;
    fn build(&mut self,slice:TraceSlice)->DiskSlice {
        let path=self.dir.join(format!("trace-{}.json",self.index));self.index+=1;
        let mut writer=BufWriter::new(new_file(&path).expect("new trace file"));
        serde_json::to_writer(&mut writer,&slice).expect("serialize trace");writer.flush().expect("flush trace");
        DiskSlice{path}
    }
}
fn new_file(path:&Path)->io::Result<File>{OpenOptions::new().write(true).create_new(true).open(path)}
fn save_json(path:&Path,value:&impl Serialize)->Result<()> {
    let mut writer=BufWriter::new(new_file(path)?);serde_json::to_writer_pretty(&mut writer,value)?;writer.flush()?;Ok(())
}
fn wasm(path:&Path)->Result<Vec<u8>> {
    let bytes=fs::read(path)?;
    if bytes.starts_with(b"\0asm"){Ok(bytes)}else{Ok(wabt::wat2wasm(bytes)?)}
}
fn statement(path:&Path)->Result<Statement> {
    let s:Statement=serde_json::from_reader(File::open(path)?)?;
    encode_public_io(&s.io.iter().map(|v|Fr::from(*v)).collect::<Vec<_>>()).map_err(anyhow::Error::msg)?;Ok(s)
}
fn env(inputs:Vec<u64>)->(DefaultHostEnvBuilder,delphinus_zkwasm::runtime::host::host_env::HostEnv) {
    let b=DefaultHostEnvBuilder::new(K);
    let e=b.create_env(ExecutionArg{public_inputs:inputs,private_inputs:vec![],context_inputs:vec![],indexed_witness:Default::default(),tree_db:None});(b,e)
}
fn compile(bytes:&Vec<u8>)->Result<CompilationTable> {
    let module=ZkWasmLoader::parse_module(bytes)?;let(b,e)=env(vec![]);
    let mut monitor=TableMonitor::new(K,specs::slice_backend::InMemoryBackendBuilder,b.create_flush_strategy(),&[],&e);
    let loader=ZkWasmLoader::new(K,e)?;let _=loader.compile(&module,&mut monitor)?;
    Ok(monitor.into_compilation_table())
}
fn shapes(c:&CompilationTable)->Result<(delphinus_zkwasm::circuits::OngoingCircuit<Fr>,delphinus_zkwasm::circuits::LastSliceCircuit<Fr>)> {
    Ok((delphinus_zkwasm::circuits::OngoingCircuit::new(K,specs::slice::Slice::from_compilation_table(c,false))?,
        delphinus_zkwasm::circuits::LastSliceCircuit::new(K,specs::slice::Slice::from_compilation_table(c,true))?))
}
fn trace(bytes:&Vec<u8>,s:&Statement,dir:&Path)->Result<Tables<DiskSlice>> {
    fs::create_dir(dir)?;
    let started=Instant::now();let module=ZkWasmLoader::parse_module(bytes)?;let(b,e)=env(s.inputs.clone());
    let backend=DiskBuilder{dir:dir.canonicalize()?,index:0};
    let mut monitor=TableMonitor::new(K,backend,b.create_flush_strategy(),&[],&e);
    let loader=ZkWasmLoader::new(K,e)?;let runner=loader.compile(&module,&mut monitor)?;
    let execution=loader.run(runner,&mut monitor)?;
    let tables=monitor.into_tables();
    save_json(&dir.join("execution.json"),&json!({"protocol":PROTOCOL,"k":K,"wasm_sha256":hex::encode(Sha256::digest(bytes)),
        "instructions":execution.guest_statics,"slices":tables.execution_tables.slice_backend.len(),"public_scalars":execution.public_inputs_and_outputs.len(),
        "outputs":execution.outputs,"trace_elapsed_seconds":started.elapsed().as_secs_f64(),"expected_io_matches":execution.public_inputs_and_outputs==s.io}))?;
    if execution.public_inputs_and_outputs!=s.io {bail!("executed IO differs from the trusted statement; execution.json preserved");}
    // Reject initial heap/bounds/unsupported opcodes before proving or mock checks.
    let _=shapes(&tables.compilation_tables)?;
    println!("TRACE slices={} instructions={} public_scalars={} expected_io_matches=true seconds={:.3}",tables.execution_tables.slice_backend.len(),execution.guest_statics,s.io.len(),started.elapsed().as_secs_f64());
    Ok(tables)
}
fn prove_slice(params:&Params<G1Affine>,pk:&ProvingKey<G1Affine>,circuit:ZkWasmCircuit<Fr>,io:&[Fr])->Result<Vec<u8>> {
    let columns=encode_public_io(io).map_err(anyhow::Error::msg)?;let refs:Vec<_>=columns.iter().map(Vec::as_slice).collect();
    let mut t=PoseidonWrite::<_,G1Affine,PoseidonEncodedChallenge<G1Affine>>::init(vec![]);
    match circuit {
        ZkWasmCircuit::Ongoing(c)=>create_proof_ext(params,pk,&[c],&[refs.as_slice()],OsRng,&mut t,false)?,
        ZkWasmCircuit::LastSliceCircuit(c)=>create_proof_ext(params,pk,&[c],&[refs.as_slice()],OsRng,&mut t,false)?,
    };Ok(t.finalize())
}
fn verify_single(params:&Params<G1Affine>,vk:&VerifyingKey<G1Affine>,proof:&[u8],io:&[Fr])->Result<()> {
    let columns=encode_public_io(io).map_err(anyhow::Error::msg)?;let refs:Vec<_>=columns.iter().map(Vec::as_slice).collect();
    let pv=params.verifier::<Bn256>(columns.iter().map(Vec::len).max().unwrap())?;
    let mut cursor=Cursor::new(proof);
    let mut reader=PoseidonRead::<_,G1Affine,PoseidonEncodedChallenge<G1Affine>>::init(&mut cursor);
    verify_proof_ext(&pv,vk,SingleVerifier::new(&pv),&[refs.as_slice()],&mut reader,false)?;
    if cursor.position() as usize!=proof.len(){bail!("trailing transcript data");}Ok(())
}
fn load_params(path:&Path)->Result<Params<G1Affine>> {
    let params=Params::read(BufReader::new(File::open(path)?))?;
    if params.g.len()!=(1usize<<K) || params.g_lagrange.len()!=(1usize<<K) {bail!("expected K12 trusted parameters");}Ok(params)
}
fn run_proofs(bytes:&Vec<u8>,s:&Statement,dir:&Path,params:Params<G1Affine>,limit:usize)->Result<()> {
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let tables=trace(bytes,s,&dir.join(format!("trace-{stamp}")))?;
    let count=tables.execution_tables.slice_backend.len();let instances:Vec<_>=s.io.iter().map(|v|Fr::from(*v)).collect();
    let initial=ImageAnchor::from_trusted_compilation(K,&params,&tables.compilation_tables).map_err(anyhow::Error::msg)?;
    let (ongoing_shape,terminal_shape)=shapes(&tables.compilation_tables)?;
    let key_started=Instant::now();
    let ongoing=keygen_pk(&params,keygen_vk(&params,&ongoing_shape)?,&ongoing_shape)?;
    let terminal=keygen_pk(&params,keygen_vk(&params,&terminal_shape)?,&terminal_shape)?;
    println!("KEYGEN seconds={:.3}",key_started.elapsed().as_secs_f64());
    let mut proofs=Vec::with_capacity(count);let mut created=0;
    for(index,circuit)in Slices::new(K,tables,None)?.into_iter().enumerate(){
        let pk=if index+1==count{&terminal}else{&ongoing};let path=dir.join(format!("proof-{index}.bin"));
        let proof=if path.exists(){let p=fs::read(&path)?;verify_single(&params,pk.get_vk(),&p,&instances).context("saved proof failed; no artifact overwritten")?;p}else{
            if created==limit {println!("PARTIAL saved={} expected={} resume_required=true",proofs.len(),count);std::process::exit(3);}
            let started=Instant::now();let p=prove_slice(&params,pk,circuit,&instances)?;
            // Persist before verification so a failure remains inspectable.
            new_file(&path)?.write_all(&p)?;verify_single(&params,pk.get_vk(),&p,&instances)?;
            save_json(&dir.join(format!("proof-{index}.json")),&json!({"protocol":PROTOCOL,"index":index,"expected_count":count,
                "bytes":p.len(),"sha256":hex::encode(Sha256::digest(&p)),"proof_and_verification_seconds":started.elapsed().as_secs_f64()}))?;
            created+=1;println!("PROOF index={index} total={count} bytes={} verified=true seconds={:.3}",p.len(),started.elapsed().as_secs_f64());p
        };proofs.push(proof);
    }
    verify_banked_chain(&params,ongoing.get_vk(),terminal.get_vk(),&proofs,&instances,count,&initial,None).map_err(anyhow::Error::msg)?;
    save_json(&dir.join(format!("verified-{stamp}.json")),&json!({"protocol":PROTOCOL,"expected_count":count,"full_chain_verified":true,"test_only_srs":true}))?;
    println!("CHAIN verified=true slices={count} public_scalars={}",instances.len());Ok(())
}
fn verify(params_path:&Path,wasm_path:&Path,s_path:&Path,count:usize,dir:&Path)->Result<()> {
    let params=load_params(params_path)?;let bytes=wasm(wasm_path)?;let s=statement(s_path)?;
    let compilation=compile(&bytes)?;let initial=ImageAnchor::from_trusted_compilation(K,&params,&compilation).map_err(anyhow::Error::msg)?;
    let(ongoing,terminal)=shapes(&compilation)?;
    let ongoing=keygen_vk(&params,&ongoing)?;let terminal=keygen_vk(&params,&terminal)?;
    let proofs:Vec<_>=(0..count).map(|i|fs::read(dir.join(format!("proof-{i}.bin")))).collect::<io::Result<_>>()?;
    // Count is a trusted command input; reject additional proof files too.
    let actual=fs::read_dir(dir)?.filter_map(|e|e.ok()).filter(|e|{let n=e.file_name();let n=n.to_string_lossy();n.starts_with("proof-")&&n.ends_with(".bin")}).count();
    if actual!=count {bail!("proof file count differs from trusted expected count");}
    let instances:Vec<_>=s.io.iter().map(|v|Fr::from(*v)).collect();
    verify_banked_chain(&params,&ongoing,&terminal,&proofs,&instances,count,&initial,None).map_err(anyhow::Error::msg)?;
    println!("CHAIN verified=true slices={count} public_scalars={} keys=reconstructed_from_trusted_program protocol={PROTOCOL}",instances.len());Ok(())
}
fn main()->Result<()> {
    let a:Vec<_>=std::env::args().collect();
    let usage="Usage: zkwasm-banked-experimental trace WASM STATEMENT NEW_DIR [mock-all|mock-sample]\n  prove WASM STATEMENT NEW_DIR [MAX_NEW_PROOFS]\n  resume TRUSTED_PARAMS WASM STATEMENT RUN_DIR [MAX_NEW_PROOFS]\n  verify TRUSTED_PARAMS WASM STATEMENT EXPECTED_COUNT RUN_DIR\nStatement JSON: {\"inputs\":[u64,...],\"io\":[u64,...]}; K12, test-only SRS, bounded experimental profile.";
    match a.get(1).map(String::as_str) {
        Some("trace") if (5..=6).contains(&a.len())=>{
            let bytes=wasm(Path::new(&a[2]))?;let s=statement(Path::new(&a[3]))?;let dir=Path::new(&a[4]);
            let tables=trace(&bytes,&s,dir)?;
            if let Some(mode)=a.get(5){
                if mode!="mock-all"&&mode!="mock-sample"{bail!("{usage}");}
                let count=tables.execution_tables.slice_backend.len();let io=s.io.iter().map(|v|Fr::from(*v)).collect::<Vec<_>>();
                for(index,circuit)in Slices::new(K,tables,None)?.into_iter().enumerate(){
                    if mode=="mock-all"||index==0||index==count/2||index+1==count {circuit.mock_test(io.clone())?;println!("MOCK index={index} total={count} passed=true mode={mode}");}
                }
                save_json(&dir.join("mock-result.json"),&json!({"mode":mode,"slices":count,"passed":true,"cryptographic_proofs":false}))?;
            }
            Ok(())
        }
        Some("prove") if (5..=6).contains(&a.len())=>{
            let bytes=wasm(Path::new(&a[2]))?;let s=statement(Path::new(&a[3]))?;let dir=Path::new(&a[4]);fs::create_dir(dir)?;
            let params=Params::<G1Affine>::unsafe_setup::<Bn256>(K);params.write(&mut new_file(&dir.join("params.TEST-ONLY.k12.bin"))?)?;
            let limit=a.get(5).map(|v|v.parse()).transpose()?.unwrap_or(usize::MAX);
            run_proofs(&bytes,&s,dir,params,limit)
        }
        Some("resume") if (6..=7).contains(&a.len())=>{
            let params=load_params(Path::new(&a[2]))?;let bytes=wasm(Path::new(&a[3]))?;let s=statement(Path::new(&a[4]))?;
            let limit=a.get(6).map(|v|v.parse()).transpose()?.unwrap_or(usize::MAX);
            run_proofs(&bytes,&s,Path::new(&a[5]),params,limit)
        }
        Some("verify") if a.len()==7=>verify(Path::new(&a[2]),Path::new(&a[3]),Path::new(&a[4]),a[5].parse()?,Path::new(&a[6])),
        _=>Err(anyhow!(usage)),
    }
}
