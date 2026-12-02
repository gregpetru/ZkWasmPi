//! Actual experimental VM tests; component proof results are recorded separately.
#![cfg(feature = "experimental-banked-continuation")]
use delphinus_zkwasm::{
    circuits::{banked_chain::{verify_banked_chain, ImageAnchor}, ZkWasmCircuit},
    loader::{slice::Slices, ZkWasmLoader},
    runtime::{host::{default_env::{DefaultHostEnvBuilder, ExecutionArg}, HostEnvBuilder},
        monitor::table_monitor::TableMonitor},
};
use halo2_proofs::{
    helpers::Serializable,
    pairing::bn256::{Bn256, Fr, G1Affine},
    plonk::{create_proof_ext, keygen_pk, keygen_vk, verify_proof_ext, Circuit, ProvingKey, SingleVerifier, VerifyingKey},
    poly::commitment::Params,

};
use rand::rngs::OsRng;
use halo2aggregator_s::transcript::poseidon::{PoseidonRead,PoseidonWrite,PoseidonEncodedChallenge};
use delphinus_zkwasm::circuits::utils::banked_io::encode_public_io;
use specs::slice_backend::InMemoryBackendBuilder;
use std::{io::Write, sync::Arc};
const K: u32 = 12;
const PROGRAM: &str = r#"(module
  (import "env" "wasm_output" (func $out (param i64)))
  (memory (export "memory") 1 1)
  (global $g (mut i64) (i64.const 7))
  (func $pause (local $i i32)
    (loop $again
      local.get $i i32.const 1 i32.add local.tee $i
      i32.const 250 i32.lt_u br_if $again))
  (func (export "zkmain")
    i32.const 0 i64.const 42 i64.store
    i64.const 7 call $out
    call $pause
    i32.const 0 i64.load i64.const 42 i64.ne
    (if (then unreachable))
    global.get $g i64.const 7 i64.ne
    (if (then unreachable))
    i32.const 0 i64.load call $out))"#;

#[derive(Default)]
struct ReferenceOutput { values: Vec<u64> }
impl wasmi::ModuleImportResolver for ReferenceOutput {
    fn resolve_func(&self, name: &str, signature: &wasmi::Signature) -> Result<wasmi::FuncRef,wasmi::Error> {
        if name != "wasm_output" || signature != &wasmi::Signature::new(vec![wasmi::ValueType::I64],None) {
            return Err(wasmi::Error::Instantiation("unsupported reference import".into()));
        }
        Ok(wasmi::FuncInstance::alloc_host(signature.clone(),0))
    }
}
impl wasmi::Externals for ReferenceOutput {
    fn invoke_index(&mut self, index: usize, args: wasmi::RuntimeArgs) -> Result<Option<wasmi::RuntimeValue>,wasmi::Trap> {
        assert_eq!(index,0);
        self.values.push(args.nth_checked::<i64>(0)? as u64);
        Ok(None)
    }
}

fn execute(program: &str) -> (Vec<ZkWasmCircuit<Fr>>, Vec<Fr>, specs::CompilationTable) {
    let wasm = wabt::wat2wasm(program).unwrap();
    // Separate unmonitored execution checks the observable memory result.
    let reference_module = wasmi::Module::from_buffer(&wasm).unwrap();
    let mut reference_output = ReferenceOutput::default();
    let reference = wasmi::ModuleInstance::new(&reference_module,
        &wasmi::ImportsBuilder::new().with_resolver("env",&reference_output)).unwrap().assert_no_start();
    reference.invoke_export("zkmain", &[], &mut reference_output).unwrap();
    assert_eq!(reference_output.values,vec![7,42]);
    let memory = reference.export_by_name("memory").unwrap().as_memory().unwrap().clone();
    assert_eq!(memory.get(0, 8).unwrap(), 42u64.to_le_bytes());
    let module = ZkWasmLoader::parse_module(&wasm).unwrap();
    let builder = DefaultHostEnvBuilder::new(K);
    let env = builder.create_env(ExecutionArg { public_inputs: vec![], private_inputs: vec![],
        context_inputs: vec![], indexed_witness: Default::default(), tree_db: None });
    let mut monitor = TableMonitor::new(K, InMemoryBackendBuilder, builder.create_flush_strategy(), &vec![], &env);
    let loader = ZkWasmLoader::new(K, env).unwrap();
    let runner = loader.compile(&module, &mut monitor).unwrap();
    let execution = loader.run(runner, &mut monitor).unwrap();
    assert_eq!(execution.outputs,reference_output.values);
    let instances = execution.public_inputs_and_outputs();
    let tables = monitor.into_tables();
    let original = &tables.compilation_tables;
    let compilation = specs::CompilationTable {
        itable: original.itable.clone(), imtable: original.imtable.clone(),
        br_table: original.br_table.clone(), elem_table: original.elem_table.clone(),
        configure_table: original.configure_table.clone(), initial_frame_table: original.initial_frame_table.clone(),
        initialization_state: original.initialization_state.clone(),
    };
    let circuits: Vec<_> = Slices::new(K, tables, None).unwrap().into_iter().collect();
    println!("BANKED_VM k={K} slices={} reference_heap_word=42", circuits.len());
    assert!(circuits.len() >= 3);
    (circuits, instances, compilation)
}

#[test]
fn banked_vm_k12_write_42_preserves_frames_globals_and_reads_after_boundary() {
    let (circuits, instances, _) = execute(PROGRAM);
    for (index, circuit) in circuits.iter().enumerate() {
        circuit.mock_test(instances.clone()).unwrap();
        println!("BANKED_VM mock_slice={index} passed");
    }
}

#[test]
fn banked_vm_k12_last_word_of_eighth_page_survives_boundary() {
    let program=PROGRAM.replace("(memory (export \"memory\") 1 1)","(memory (export \"memory\") 8 8)")
        .replace("i32.const 0 i64.const 42 i64.store","i32.const 524280 i64.const 99 i64.store\n i32.const 0 i64.const 42 i64.store")
        .replace("i32.const 0 i64.load call $out","i32.const 524280 i64.load i64.const 99 i64.ne (if (then unreachable))\n i32.const 0 i64.load call $out");
    let (circuits,instances,_)=execute(&program);
    for circuit in circuits { circuit.mock_test(instances.clone()).unwrap(); }
    println!("BANKED_VM last_page=8 last_word=65535 bank=32 cross_boundary=passed");
}

fn execute_outputs(program:&str, expected:&[u64])->(Vec<ZkWasmCircuit<Fr>>,Vec<Fr>) {
    let wasm=wabt::wat2wasm(program).unwrap();
    let module=ZkWasmLoader::parse_module(&wasm).unwrap();
    let builder=DefaultHostEnvBuilder::new(K);
    let env=builder.create_env(ExecutionArg{public_inputs:vec![],private_inputs:vec![],context_inputs:vec![],indexed_witness:Default::default(),tree_db:None});
    let mut monitor=TableMonitor::new(K,InMemoryBackendBuilder,builder.create_flush_strategy(),&[],&env);
    let loader=ZkWasmLoader::new(K,env).unwrap();
    let runner=loader.compile(&module,&mut monitor).unwrap();
    let execution=loader.run(runner,&mut monitor).unwrap();
    assert_eq!(execution.outputs,expected);
    let instances=execution.public_inputs_and_outputs();
    (Slices::new(K,monitor.into_tables(),None).unwrap().into_iter().collect(),instances)
}

fn valid_mock(circuit:&ZkWasmCircuit<Fr>,instances:&[Fr])->bool {
    let columns=encode_public_io(instances).unwrap();
    match circuit {
        ZkWasmCircuit::Ongoing(c)=>halo2_proofs::dev::MockProver::run(K,c,columns).unwrap().verify().is_ok(),
        ZkWasmCircuit::LastSliceCircuit(c)=>halo2_proofs::dev::MockProver::run(K,c,columns).unwrap().verify().is_ok(),
    }
}

#[test]
fn banked_vm_k12_empty_and_zero_public_io() {
    for (program,expected) in [
        ("(module (memory 1 1) (func (export \"zkmain\")))",vec![]),
        ("(module (import \"env\" \"wasm_output\" (func $out (param i64))) (memory 1 1) (func (export \"zkmain\") i64.const 0 call $out))",vec![0]),
    ] {
        let (circuits,instances)=execute_outputs(program,&expected);
        for circuit in circuits {
            assert!(matches!(&circuit,ZkWasmCircuit::LastSliceCircuit(_)));
            circuit.mock_test(instances.clone()).unwrap();
            // MockProver has no Fiat-Shamir transcript: these negatives check
            // the actual terminal constraint, beyond proof/instance reuse.
            let mut extra=instances.clone();extra.push(Fr::zero());
            assert!(!valid_mock(&circuit,&extra),"accepted an unconsumed zero IO value");
            // The colluding post-cursor forgery is checked cryptographically
            // below. Pinned MockProver crashes in failure-location diagnostics
            // for its failed gate; the archived io-binding-02 run reproduces it.
        }
    }
    println!("BANKED_VM empty_and_zero_public_io=mock_passed");
}

#[test]
#[ignore="long actual IO boundary test, run separately"]
fn banked_vm_io_4105_zero_outputs() {
    let program=r#"(module (import "env" "wasm_output" (func $out (param i64)))
        (memory 1 1) (func (export "zkmain") (local $i i32)
        (loop $again i64.const 0 call $out
        local.get $i i32.const 1 i32.add local.tee $i
        i32.const 4105 i32.lt_u br_if $again)))"#;
    let (circuits,instances)=execute_outputs(program,&vec![0;4105]);
    assert_eq!(instances.len(),4105);
    assert_eq!(slice_of(circuits.last().unwrap()).post_initialization_state.host_public_inputs,4106);
    let count=circuits.len();
    for (index,circuit) in circuits.into_iter().enumerate() {
        circuit.mock_test(instances.clone()).unwrap();
        if index%16==0 || index+1==count {println!("BANKED_VM_IO slice={index} total={count} public_scalars=4105 passed");}
    }
}

#[test]
#[ignore = "long actual Wasm trace above eid 65535; run after basic VM constraints"]
fn banked_vm_eid_above_65535_and_late_call() {
    let program=PROGRAM.replace("i32.const 250","i32.const 10000")
        .replace("(func (export \"zkmain\")","(func $late)\n (func (export \"zkmain\")")
        .replace("call $pause","call $pause call $late");
    let (circuits,instances,_)=execute(&program);
    let max_eid=circuits.iter().filter_map(|c|slice_of(c).etable.entries().last().map(|e|e.eid)).max().unwrap();
    assert!(max_eid>65535);
    let count=circuits.len();
    for (index,circuit) in circuits.into_iter().enumerate(){
        circuit.mock_test(instances.clone()).unwrap();
        if index%16==0 || index+1==count {println!("BANKED_VM_EID_STRESS slice={index} total={count} max_eid={max_eid} passed");}
    }
}

fn prove(params: &Params<G1Affine>, pk: &ProvingKey<G1Affine>, circuit: ZkWasmCircuit<Fr>, instances: &[Fr]) -> Vec<u8> {
    let columns=encode_public_io(instances).unwrap();
    let refs:Vec<_>=columns.iter().map(Vec::as_slice).collect();
    let mut transcript = PoseidonWrite::<_, G1Affine, PoseidonEncodedChallenge<G1Affine>>::init(vec![]);
    match circuit {
        ZkWasmCircuit::Ongoing(c) => create_proof_ext(params, pk, &[c], &[refs.as_slice()], OsRng, &mut transcript, false).unwrap(),
        ZkWasmCircuit::LastSliceCircuit(c) => create_proof_ext(params, pk, &[c], &[refs.as_slice()], OsRng, &mut transcript, false).unwrap(),
    }
    transcript.finalize()
}

fn slice_of(circuit: &ZkWasmCircuit<Fr>) -> &specs::slice::Slice {
    match circuit { ZkWasmCircuit::Ongoing(c) => &c.slice, ZkWasmCircuit::LastSliceCircuit(c) => &c.slice }
}
fn copy_slice(circuit: &ZkWasmCircuit<Fr>) -> specs::slice::Slice {
    let s = slice_of(circuit);
    specs::slice::Slice {
        itable:s.itable.clone(), br_table:s.br_table.clone(), elem_table:s.elem_table.clone(),
        configure_table:s.configure_table.clone(), initial_frame_table:s.initial_frame_table.clone(),
        etable:s.etable.clone(), frame_table:s.frame_table.clone(), post_inherited_frame_table:s.post_inherited_frame_table.clone(),
        imtable:s.imtable.clone(), post_imtable:s.post_imtable.clone(), initialization_state:s.initialization_state.clone(),
        post_initialization_state:s.post_initialization_state.clone(), external_host_call_table:s.external_host_call_table.clone(),
        context_input_table:s.context_input_table.clone(), context_output_table:s.context_output_table.clone(), is_last_slice:s.is_last_slice,
    }
}
fn individually_valid(params: &Params<G1Affine>, vk: &VerifyingKey<G1Affine>, proof: &[u8], instances: &[Fr]) -> bool {
    let columns=encode_public_io(instances).unwrap();
    let refs:Vec<_>=columns.iter().map(Vec::as_slice).collect();
    let pv = params.verifier::<Bn256>(columns.iter().map(Vec::len).max().unwrap()).unwrap();
    let mut reader = PoseidonRead::<_, G1Affine, PoseidonEncodedChallenge<G1Affine>>::init(proof);
    verify_proof_ext(&pv, vk, SingleVerifier::new(&pv), &[refs.as_slice()], &mut reader, false).is_ok()
}
fn artifact_file(directory: &std::path::Path, name: &str) -> std::fs::File {
    std::fs::OpenOptions::new().write(true).create_new(true).open(directory.join(name)).unwrap()
}
fn persist_proof(directory: &Option<std::path::PathBuf>, name: &str, proof: &[u8]) {
    if let Some(directory) = directory { artifact_file(directory,name).write_all(proof).unwrap(); }
}

#[test]
#[ignore = "run after the VM MockProver test passes; emits real VM proofs"]
fn banked_vm_real_chain_and_adversarial_bundles() {
    let (circuits, instances, compilation) = execute(PROGRAM);
    let params = Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let first = match &circuits[0] { ZkWasmCircuit::Ongoing(c) => c, _ => panic!("ongoing expected") };
    let last = match circuits.last().unwrap() { ZkWasmCircuit::LastSliceCircuit(c) => c, _ => panic!("terminal expected") };
    let ongoing_shape = first.without_witnesses();
    let terminal_shape = last.without_witnesses();
    let ongoing = keygen_pk(&params, keygen_vk(&params, &ongoing_shape).unwrap(), &ongoing_shape).unwrap();
    let terminal = keygen_pk(&params, keygen_vk(&params, &terminal_shape).unwrap(), &terminal_shape).unwrap();
    for (label,expected,actual) in [("ongoing",ongoing.get_vk(),keygen_vk(&params,first).unwrap()),
        ("terminal",terminal.get_vk(),keygen_vk(&params,last).unwrap())] {
        let mut a=vec![];let mut b=vec![];expected.store(&mut a).unwrap();actual.store(&mut b).unwrap();
        assert!(a==b,"witness-dependent actual VM {label} key");
    }
    println!("BANKED_VM key_shape=stable populated_and_empty_witnesses=true");
    let artifacts = std::env::var_os("VM_ARTIFACT_DIR").map(std::path::PathBuf::from);
    if let Some(directory) = &artifacts {
        std::fs::create_dir(directory).expect("new artifact directory");
        params.write(&mut artifact_file(directory,"params.TEST-ONLY.k12.bin")).unwrap();
        ongoing.get_vk().store(&mut artifact_file(directory,"ongoing.vkey.bin")).unwrap();
        terminal.get_vk().store(&mut artifact_file(directory,"terminal.vkey.bin")).unwrap();
        artifact_file(directory,"program.wat").write_all(PROGRAM.as_bytes()).unwrap();
    }
    let initial = ImageAnchor::from_trusted_compilation(K, &params, &compilation).unwrap();
    let count = circuits.len();
    // Forge data AFTER the honest trace builder. These unchanged globals have
    // no finalized write, so false type/mutability must fail preservation gates.
    let mut bad_states = vec![];
    for label in ["global_type", "global_mutability", "untouched_heap"] {
        let mut slice = copy_slice(&circuits[0]);
        let mut image = specs::imtable::InitMemoryTable(slice.post_imtable.0.clone());
        use specs::mtable::{LocationType, VarType};
        match label {
            "global_type" => image.0.get_mut(&(LocationType::Global,0)).unwrap().vtype = VarType::I32,
            "global_mutability" => image.0.get_mut(&(LocationType::Global,0)).unwrap().is_mutable = false,
            _ => { image.0.insert((LocationType::Heap,8191), specs::imtable::InitMemoryTableEntry {
                ltype:LocationType::Heap, offset:8191, is_mutable:true, vtype:VarType::I64, value:1, eid:0 }); }
        }
        slice.post_imtable = Arc::new(image);
        bad_states.push((label, ZkWasmCircuit::new(K,slice).unwrap()));
    }
    let middle = (1..count-1).find(|index| !slice_of(&circuits[*index]).etable.entries().iter()
        .flat_map(delphinus_zkwasm::runtime::memory_event_of_step)
        .any(|entry| entry.ltype == specs::mtable::LocationType::Heap)).expect("no-heap-access middle slice required");
    let mut foreign = copy_slice(&circuits[middle]);
    for image in [&mut foreign.imtable, &mut foreign.post_imtable] {
        let mut altered = specs::imtable::InitMemoryTable(image.0.clone());
        altered.0.get_mut(&(specs::mtable::LocationType::Heap,0)).unwrap().value = 43;
        *image = Arc::new(altered);
    }
    let foreign = ZkWasmCircuit::new(K,foreign).unwrap();
    let proofs: Vec<_> = circuits.into_iter().enumerate().map(|(index, circuit)| {
        let proof = prove(&params, if index + 1 == count { &terminal } else { &ongoing }, circuit, &instances);
        persist_proof(&artifacts,&format!("proof-{index}.bin"),&proof);
        println!("BANKED_VM proof={index} bytes={}", proof.len()); proof
    }).collect();
    let verify = |bundle: &[Vec<u8>]| verify_banked_chain(&params, ongoing.get_vk(), terminal.get_vk(), bundle, &instances, count, &initial, None);
    let final_image = verify(&proofs).unwrap();
    assert!(verify(&[]).is_err());
    assert!(verify(&proofs[..count - 1]).is_err());
    let mut reordered = proofs.clone(); reordered.swap(0, 1); assert!(verify(&reordered).is_err());
    let mut duplicate = proofs.clone(); duplicate[1] = duplicate[0].clone(); assert!(verify(&duplicate).is_err());
    let mut corrupted = proofs.clone(); let end = corrupted[0].len() - 1; corrupted[0][end] ^= 1;
    assert!(verify(&corrupted).is_err());
    let mut trailing = proofs.clone(); trailing[0].push(0); assert!(verify(&trailing).is_err());
    let mut wrong = initial.clone(); wrong.memory.swap(0, 1);
    assert!(verify_banked_chain(&params, ongoing.get_vk(), terminal.get_vk(), &proofs, &instances, count, &wrong, None).is_err());
    let mut wrong_program=initial.clone();wrong_program.metadata=wrong_program.memory[0];
    assert!(verify_banked_chain(&params,ongoing.get_vk(),terminal.get_vk(),&proofs,&instances,count,&wrong_program,None).is_err());
    assert!(verify_banked_chain(&params, ongoing.get_vk(), terminal.get_vk(), &proofs, &[Fr::from(1)], count, &initial, None).is_err());
    assert!(verify_banked_chain(&params, ongoing.get_vk(), terminal.get_vk(), &proofs[..count-1], &instances, count-1, &initial, None).is_err(),
        "an ongoing proof must not replace terminal halt verification");
    for (label, bad) in bad_states {
        let proof = prove(&params,&ongoing,bad,&instances);
        persist_proof(&artifacts,&format!("{label}.bin"),&proof);
        assert!(!individually_valid(&params,ongoing.get_vk(),&proof,&instances), "accepted {label}");
        println!("BANKED_VM invalid_witness={label} cryptographic_rejection=true");
    }
    let foreign_proof = prove(&params,&ongoing,foreign,&instances);
    persist_proof(&artifacts,"foreign_heap_43.bin",&foreign_proof);
    assert!(individually_valid(&params,ongoing.get_vk(),&foreign_proof,&instances));
    let mut spliced = proofs.clone(); spliced[middle] = foreign_proof.clone();
    assert!(verify(&spliced).unwrap_err().contains("state link mismatch"));
    println!("BANKED_VM carried_42_to_43=chain_rejected individually_valid_foreign_state=true");
    if let Some(directory) = &artifacts {
        artifact_file(directory,"result.txt").write_all(format!("VM K12 proof chain verified; slices={count}; TEST ONLY SRS; Poseidon\nfinal_image={final_image:?}\n").as_bytes()).unwrap();
    }
    println!("BANKED_VM real_chain=passed adversarial_bundles=passed reference_heap_word=42");
}

#[test]
#[ignore = "requires VM_REPLAY_DIR from matching actual VM run"]
fn banked_vm_saved_chain_replay() {
    let directory = std::path::PathBuf::from(std::env::var_os("VM_REPLAY_DIR").unwrap());
    let params = Params::<G1Affine>::read(&mut std::fs::File::open(directory.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    let (circuits,instances,compilation) = execute(PROGRAM);
    let first = match &circuits[0] { ZkWasmCircuit::Ongoing(c) => c, _ => panic!("ongoing expected") };
    let last = match circuits.last().unwrap() { ZkWasmCircuit::LastSliceCircuit(c) => c, _ => panic!("terminal expected") };
    let ongoing = keygen_vk(&params,&first.without_witnesses()).unwrap();
    let terminal = keygen_vk(&params,&last.without_witnesses()).unwrap();
    let initial = ImageAnchor::from_trusted_compilation(K,&params,&compilation).unwrap();
    let proofs:Vec<_> = (0..circuits.len()).map(|index| std::fs::read(directory.join(format!("proof-{index}.bin"))).unwrap()).collect();
    verify_banked_chain(&params,&ongoing,&terminal,&proofs,&instances,proofs.len(),&initial,None).unwrap();
    for label in ["global_type","global_mutability","untouched_heap"] {
        let proof = std::fs::read(directory.join(format!("{label}.bin"))).unwrap();
        assert!(!individually_valid(&params,&ongoing,&proof,&instances));
    }
    let foreign = std::fs::read(directory.join("foreign_heap_43.bin")).unwrap();
    assert!(individually_valid(&params,&ongoing,&foreign,&instances));
    let middle = (1..circuits.len()-1).find(|index| !slice_of(&circuits[*index]).etable.entries().iter()
        .flat_map(delphinus_zkwasm::runtime::memory_event_of_step)
        .any(|entry| entry.ltype == specs::mtable::LocationType::Heap)).unwrap();
    let mut spliced=proofs; spliced[middle]=foreign;
    assert!(verify_banked_chain(&params,&ongoing,&terminal,&spliced,&instances,circuits.len(),&initial,None).is_err());
    println!("BANKED_VM_REPLAY chain=passed invalid_witnesses=rejected foreign_43=chain_rejected");
}

#[test]
#[ignore="real proof of colluding false terminal cursor/public length"]
fn banked_vm_real_terminal_cursor_forgery() {
    let program="(module (memory 1 1) (func (export \"zkmain\")))";
    let(mut circuits,instances)=execute_outputs(program,&[]);
    assert_eq!(circuits.len(),1);
    let honest=circuits.pop().unwrap();
    let mut forged=copy_slice(&honest);
    let mut state=forged.post_initialization_state.map(|v|*v);
    state.host_public_inputs+=1;forged.post_initialization_state=Arc::new(state);
    let forged=ZkWasmCircuit::new(K,forged).unwrap();
    let shape=match &honest {ZkWasmCircuit::LastSliceCircuit(c)=>c.without_witnesses(),_=>panic!("terminal expected")};
    let params=Params::<G1Affine>::unsafe_setup::<Bn256>(K); // TEST ONLY
    let pk=keygen_pk(&params,keygen_vk(&params,&shape).unwrap(),&shape).unwrap();
    let artifacts=std::env::var_os("VM_ARTIFACT_DIR").map(std::path::PathBuf::from);
    if let Some(dir)=&artifacts {
        std::fs::create_dir(dir).unwrap();params.write(&mut artifact_file(dir,"params.TEST-ONLY.k12.bin")).unwrap();
        artifact_file(dir,"program.wat").write_all(program.as_bytes()).unwrap();
    }
    let valid=prove(&params,&pk,honest,&instances);persist_proof(&artifacts,"valid-empty.bin",&valid);
    assert!(individually_valid(&params,pk.get_vk(),&valid,&instances));
    let false_io=[Fr::zero()];
    let invalid=prove(&params,&pk,forged,&false_io);persist_proof(&artifacts,"forged-cursor.bin",&invalid);
    assert!(!individually_valid(&params,pk.get_vk(),&invalid,&false_io));
    if let Some(dir)=&artifacts {artifact_file(dir,"result.txt").write_all(b"PASS: honest empty VM proof accepted; forged post cursor and matching extended public IO rejected cryptographically; Poseidon TEST ONLY\n").unwrap();}
    println!("BANKED_VM_CURSOR_FORGERY honest=accepted colluding_cursor_and_public_length=cryptographically_rejected");
}

#[test]
#[ignore="requires matching VM_REPLAY_DIR for terminal cursor forgery"]
fn banked_vm_saved_terminal_cursor_forgery() {
    let dir=std::path::PathBuf::from(std::env::var_os("VM_REPLAY_DIR").unwrap());
    let params=Params::<G1Affine>::read(std::fs::File::open(dir.join("params.TEST-ONLY.k12.bin")).unwrap()).unwrap();
    let(mut circuits,instances)=execute_outputs("(module (memory 1 1) (func (export \"zkmain\")))",&[]);
    let c=circuits.pop().unwrap();let shape=match c{ZkWasmCircuit::LastSliceCircuit(c)=>c.without_witnesses(),_=>panic!()};
    let vk=keygen_vk(&params,&shape).unwrap();
    assert!(individually_valid(&params,&vk,&std::fs::read(dir.join("valid-empty.bin")).unwrap(),&instances));
    assert!(!individually_valid(&params,&vk,&std::fs::read(dir.join("forged-cursor.bin")).unwrap(),&[Fr::zero()]));
    println!("BANKED_VM_CURSOR_REPLAY honest=accepted colluding_forgery=rejected");
}
