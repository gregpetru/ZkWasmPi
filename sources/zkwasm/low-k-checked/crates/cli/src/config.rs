use std::fs::File;
use std::io::Cursor;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use circuits_batcher::args::HashType;
use circuits_batcher::proof::ProofGenerationInfo;
use circuits_batcher::proof::ProofInfo;
use circuits_batcher::proof::ProofPieceInfo;
use circuits_batcher::proof::Prover;
use console::style;
use delphinus_zkwasm::circuits::ZkWasmCircuit;
use delphinus_zkwasm::loader::slice::Slices;
use delphinus_zkwasm::loader::Module;
use delphinus_zkwasm::loader::ZkWasmLoader;
use delphinus_zkwasm::runtime::host::default_env::ExecutionArg;
use delphinus_zkwasm::runtime::host::HostEnvBuilder;
use delphinus_zkwasm::runtime::monitor::statistic_monitor::StatisticMonitor;
use delphinus_zkwasm::runtime::monitor::table_monitor::TableMonitor;
use halo2_proofs::pairing::bn256::Bn256;
use halo2_proofs::pairing::bn256::G1Affine;
use halo2_proofs::plonk::CircuitData;
use halo2_proofs::poly::commitment::Params;
use indicatif::ProgressBar;
use serde::Deserialize;
use serde::Serialize;
use specs::slice_backend::SliceBackendBuilder;

use crate::args::HostMode;
use crate::args::Scheme;
use crate::names::name_of_circuit_data;
use crate::names::name_of_etable_slice;
use crate::names::name_of_external_host_call_table_slice;
use crate::names::name_of_frame_table_slice;
use crate::names::name_of_instance;
use crate::names::name_of_loadinfo;
use crate::names::name_of_params;
use crate::names::name_of_transcript;
use crate::names::name_of_witness;

fn print_phase_timing(phase: &str, started: Instant) {
    println!(
        "phase_timing phase={} elapsed_ms={}",
        phase,
        started.elapsed().as_millis()
    );
}

#[derive(Serialize, Deserialize)]
pub(crate) struct CircuitDataMd5 {
    pub(crate) circuit_data_md5: String,
    pub(crate) verifying_key_md5: String,
}

#[cfg(not(feature = "continuation"))]
#[derive(Serialize, Deserialize)]
pub(crate) struct CircuitDataConfig {
    pub(crate) finalized_circuit: CircuitDataMd5,
}

#[cfg(feature = "continuation")]
#[derive(Serialize, Deserialize)]
pub(crate) struct CircuitDataConfig {
    pub(crate) on_going_circuit: CircuitDataMd5,
    pub(crate) finalized_circuit: CircuitDataMd5,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Config {
    pub(crate) name: String,

    pub(crate) is_uniform_circuit: bool,
    pub(crate) k: u32,
    pub(crate) params: PathBuf,
    pub(crate) params_md5: String,
    pub(crate) wasm_image_md5: Option<String>,
    pub(crate) circuit_datas: CircuitDataConfig,

    pub(crate) checksum: (String, String),
    pub(crate) phantom_functions: Vec<String>,
    pub(crate) host_mode: HostMode,

    pub(crate) scheme: Scheme,
}

impl Config {
    fn image_consistent_check(&self, wasm_image: &[u8]) -> anyhow::Result<()> {
        if let Some(expected_wasm_image_md5) = &self.wasm_image_md5 {
            let wasm_image_md5 = format!("{:x}", md5::compute(wasm_image));

            if expected_wasm_image_md5 != &wasm_image_md5 {
                anyhow::bail!(
                    "Wasm image is inconsistent with the one used to build the circuit. \
                        Maybe you have changed the Wasm image after setup the circuit?",
                );
            }
        }

        Ok(())
    }

    fn params_consistent_check(&self, params: &[u8]) -> anyhow::Result<()> {
        let params_md5 = format!("{:x}", md5::compute(params));

        if params_md5 != self.params_md5 {
            anyhow::bail!(
                "Params is inconsistent with the one used to build the circuit. \
                    Maybe you have changed the params after setup the circuit?",
            );
        }

        Ok(())
    }

    fn veryfying_key_consistent_check(
        &self,
        verifying_key: &[u8],
        expected_md5: &str,
    ) -> anyhow::Result<()> {
        let verifying_key_md5 = format!("{:x}", md5::compute(verifying_key));

        if verifying_key_md5 != expected_md5 {
            anyhow::bail!(
                "Verifying key is inconsistent with the one used to build the circuit. \
                    Maybe you have changed the circuit data after setup the circuit?",
            );
        }

        Ok(())
    }
}

impl Config {
    pub(crate) fn write(&self, fd: &mut File) -> anyhow::Result<()> {
        fd.write_all(&bincode::serialize(self)?)?;

        Ok(())
    }

    pub(crate) fn read(fd: &mut File) -> anyhow::Result<Self> {
        let mut buf = Vec::new();
        fd.read_to_end(&mut buf)?;
        let config = bincode::deserialize(&buf)?;

        Ok(config)
    }
}

impl Config {
    fn read_wasm_image(&self, wasm_image: &Path) -> anyhow::Result<Module> {
        let mut buf = Vec::new();
        let started = Instant::now();
        File::open(wasm_image)?.read_to_end(&mut buf)?;
        print_phase_timing("io.read_wasm", started);

        let started = Instant::now();
        self.image_consistent_check(&buf)?;
        print_phase_timing("integrity.check_wasm_md5", started);

        let started = Instant::now();
        let module = ZkWasmLoader::parse_module(&buf)?;
        print_phase_timing("wasm.parse_module", started);

        Ok(module)
    }

    fn read_params(&self, params_dir: &Path) -> anyhow::Result<Params<G1Affine>> {
        let path = params_dir.join(name_of_params(self.k));

        let mut buf = Vec::new();
        let started = Instant::now();
        File::open(path)?.read_to_end(&mut buf)?;
        print_phase_timing("io.read_params", started);

        let started = Instant::now();
        self.params_consistent_check(&buf)?;
        print_phase_timing("integrity.check_params_md5", started);

        let started = Instant::now();
        let params = Params::<G1Affine>::read(&mut Cursor::new(&mut buf))?;
        print_phase_timing("halo2.deserialize_params", started);

        Ok(params)
    }

    fn read_circuit_data(
        &self,
        path: &PathBuf,
        expected_md5: &str,
    ) -> anyhow::Result<CircuitData<G1Affine>> {
        let mut buf = Vec::new();
        let started = Instant::now();
        File::open(path)?.read_to_end(&mut buf)?;
        print_phase_timing("io.read_circuit_data", started);

        let started = Instant::now();
        let circuit_data_md5 = format!("{:x}", md5::compute(&buf));

        if circuit_data_md5 != expected_md5 {
            anyhow::bail!(
                "Circuit data is inconsistent with the one used to build the circuit. \
                    Maybe you have changed the circuit data after setup the circuit?",
            );
        }
        print_phase_timing("integrity.check_circuit_data_md5", started);

        let started = Instant::now();
        let circuit_data = CircuitData::<G1Affine>::read(&mut File::open(path)?)?;
        print_phase_timing("halo2.deserialize_circuit_data", started);

        Ok(circuit_data)
    }

    pub(crate) fn dry_run(
        self,
        env_builder: &dyn HostEnvBuilder,
        wasm_image: &Path,
        output_dir: &Path,
        arg: ExecutionArg,
        context_output_filename: Option<String>,
        instruction_limit: Option<usize>,
    ) -> Result<()> {
        let module = self.read_wasm_image(wasm_image)?;

        let env = env_builder.create_env(arg);

        let mut monitor = StatisticMonitor::new(&self.phantom_functions, &env, instruction_limit);

        let result = {
            let loader = ZkWasmLoader::new(self.k, env)?;

            let started = Instant::now();
            let runner = loader.compile(&module, &mut monitor)?;
            print_phase_timing("dry_run.compile_wasm_runtime", started);

            println!("{} Executing...", style("[1/2]").bold().dim(),);
            let started = Instant::now();
            let result = loader.run(runner, &mut monitor)?;
            print_phase_timing("dry_run.execute_wasm", started);

            println!("total guest instructions used {:?}", result.guest_statics);
            println!("total host api used {:?}", result.host_statics);

            result
        };

        {
            let started = Instant::now();
            if let Some(context_output_filename) = context_output_filename {
                let context_output_path = output_dir.join(context_output_filename);

                println!(
                    "{} Write context output to file {:?}...",
                    style("[2/2]").bold().dim(),
                    context_output_path
                );

                result
                    .context_outputs
                    .write(&mut File::create(&context_output_path)?)?;
            } else {
                println!(
                    "{} Context output is not specified. Skip writing context output...",
                    style("[2/2]").bold().dim()
                );
            }
            print_phase_timing("dry_run.write_context", started);
        }

        Ok(())
    }

    pub(crate) fn prove<B: SliceBackendBuilder>(
        self,
        slice_backend_builder: B,
        env_builder: &dyn HostEnvBuilder,
        wasm_image: &Path,
        params_dir: &Path,
        output_dir: &Path,
        arg: ExecutionArg,
        context_output_filename: Option<String>,
        mock_test: bool,
        skip: usize,
        padding: Option<usize>,
    ) -> anyhow::Result<()> {
        let mut cached_proving_key = None;

        println!("{} Load image...", style("[1/8]").bold().dim(),);
        let started = Instant::now();
        let module = self.read_wasm_image(wasm_image)?;
        print_phase_timing("prove.load_image", started);

        println!("{} Load params...", style("[2/8]").bold().dim(),);
        let started = Instant::now();
        let params = self.read_params(params_dir)?;
        print_phase_timing("prove.load_params", started);

        let env = env_builder.create_env(arg);

        let mut monitor = TableMonitor::new(
            self.k,
            slice_backend_builder,
            env_builder.create_flush_strategy(),
            &self.phantom_functions,
            &env,
        );

        let (result, tables) = {
            println!("{} Executing...", style("[3/8]").bold().dim(),);

            let loader = ZkWasmLoader::new(self.k, env)?;
            let started = Instant::now();
            let runner = loader.compile(&module, &mut monitor)?;
            print_phase_timing("prove.compile_wasm_runtime", started);

            let started = Instant::now();
            let result = loader.run(runner, &mut monitor)?;
            print_phase_timing("prove.execute_wasm", started);

            println!("total guest instructions used {:?}", result.guest_statics);
            println!("total host api used {:?}", result.host_statics);

            let started = Instant::now();
            let tables = monitor.into_tables();
            print_phase_timing("prove.finalize_execution_tables", started);

            (result, tables)
        };

        {
            let started = Instant::now();
            if let Some(context_output_filename) = context_output_filename {
                let context_output_path = output_dir.join(context_output_filename);

                println!(
                    "{} Write context output to file {:?}...",
                    style("[4/8]").bold().dim(),
                    context_output_path
                );

                result
                    .context_outputs
                    .write(&mut File::create(&context_output_path)?)?;
            } else {
                println!(
                    "{} Context output is not specified. Skip writing context output...",
                    style("[4/8]").bold().dim()
                );
            }
            print_phase_timing("prove.write_context", started);
        }

        {
            let dir = output_dir.join("traces");
            let started = Instant::now();

            println!(
                "{} Writing traces to {:?}...",
                style("[5/8]").bold().dim(),
                dir
            );
            tables.write(
                &dir,
                |index| name_of_frame_table_slice(&self.name, index),
                |index| name_of_etable_slice(&self.name, index),
                |index| name_of_external_host_call_table_slice(&self.name, index),
            )?;
            print_phase_timing("prove.write_traces", started);
        }

        println!("{} Build circuit(s)...", style("[6/8]").bold().dim(),);
        let started = Instant::now();
        let instances = result
            .public_inputs_and_outputs
            .iter()
            .map(|v| (*v).into())
            .collect::<Vec<_>>();
        print_phase_timing("prove.build_public_instances", started);

        println!("{} Creating proof(s)...", style("[7/8]").bold().dim(),);

        let mut proof_load_info =
            ProofGenerationInfo::new(&self.name, self.k as usize, HashType::Poseidon);

        let progress_bar = ProgressBar::new(if let Some(padding) = padding {
            usize::max(tables.execution_tables.slice_backend.len(), padding) as u64
        } else {
            tables.execution_tables.slice_backend.len() as u64
        });

        if skip != 0 {
            progress_bar.inc(skip as u64);
            println!("skip first {} slice(s)", skip);
        }

        #[cfg(feature = "continuation")]
        let mut last_post_image_table_commitment: Option<(String, String)> = None;

        let mut slices = Slices::new(self.k, tables, padding)?
            .into_iter()
            .enumerate()
            .skip(skip)
            .peekable();
        while let Some((index, circuit)) = slices.next() {
            let _is_finalized_circuit = slices.peek().is_none();

            if mock_test {
                println!("mock test for slice {}...", index);
                let started = Instant::now();
                circuit.mock_test(instances.clone())?;
                print_phase_timing("prove.mock_test", started);
            }

            let mut cached_proving_key_or_read =
                |file_name: &str, is_last_circuit, expected_md5| -> anyhow::Result<()> {
                    if let Some((name, _)) = cached_proving_key.as_ref() {
                        if name == file_name {
                            return Ok(());
                        }
                    }

                    let circuit_data = self.read_circuit_data(
                        &params_dir.join(name_of_circuit_data(&self.name, is_last_circuit)),
                        expected_md5,
                    )?;
                    let started = Instant::now();
                    let pk = circuit_data.into_proving_key(&params);
                    print_phase_timing("halo2.into_proving_key", started);

                    cached_proving_key = Some((file_name.to_string(), pk));

                    Ok(())
                };

            let started = Instant::now();

            #[cfg(feature = "continuation")]
            if _is_finalized_circuit {
                cached_proving_key_or_read(
                    &self.circuit_datas.finalized_circuit.circuit_data_md5,
                    true,
                    &self.circuit_datas.finalized_circuit.circuit_data_md5,
                )?
            } else {
                cached_proving_key_or_read(
                    &self.circuit_datas.on_going_circuit.circuit_data_md5,
                    false,
                    &self.circuit_datas.on_going_circuit.circuit_data_md5,
                )?
            };

            #[cfg(not(feature = "continuation"))]
            cached_proving_key_or_read(
                &self.circuit_datas.finalized_circuit.circuit_data_md5,
                true,
                &self.circuit_datas.finalized_circuit.circuit_data_md5,
            )?;
            print_phase_timing("prove.load_proving_key", started);

            let circuit_data_name = name_of_circuit_data(&self.name, _is_finalized_circuit);

            let proof_piece_info = ProofPieceInfo {
                circuit: circuit_data_name,
                instance_size: instances.len() as u32,
                witness: name_of_witness(&self.name, index),
                instance: name_of_instance(&self.name, index),
                transcript: name_of_transcript(&self.name, index),
            };

            let pkey = &cached_proving_key.as_ref().unwrap().1;

            let started = Instant::now();
            let proof = match circuit {
                ZkWasmCircuit::Ongoing(circuit) => proof_piece_info.create_proof::<Bn256, _>(
                    &circuit,
                    &vec![instances.clone()],
                    &params,
                    pkey,
                    proof_load_info.hashtype,
                    self.scheme.into(),
                ),
                ZkWasmCircuit::LastSliceCircuit(circuit) => proof_piece_info
                    .create_proof::<Bn256, _>(
                        &circuit,
                        &vec![instances.clone()],
                        &params,
                        pkey,
                        proof_load_info.hashtype,
                        self.scheme.into(),
                    ),
            };
            print_phase_timing("prove.create_proof", started);

            #[cfg(feature = "continuation")]
            {
                use crate::utils::get_named_advice_commitment;
                use delphinus_zkwasm::circuits::image_table::IMAGE_COL_NAME;
                use delphinus_zkwasm::circuits::post_image_table::POST_IMAGE_TABLE;

                // checks pre image col equals to last's post image col commitment
                let pre_image_table_msm =
                    get_named_advice_commitment(pkey.get_vk(), &proof, IMAGE_COL_NAME);

                let last_post_image_table_msm = last_post_image_table_commitment.take();
                if let Some(last_post_image_table_msm) = last_post_image_table_msm {
                    assert_eq!(
                        pre_image_table_msm.x.to_string(),
                        last_post_image_table_msm.0
                    );
                    assert_eq!(
                        pre_image_table_msm.y.to_string(),
                        last_post_image_table_msm.1
                    );
                }

                let post_image_table_msm =
                    get_named_advice_commitment(pkey.get_vk(), &proof, POST_IMAGE_TABLE);

                last_post_image_table_commitment = Some((
                    post_image_table_msm.x.to_string(),
                    post_image_table_msm.y.to_string(),
                ));
            }

            let started = Instant::now();
            proof_piece_info.save_proof_data(&vec![instances.clone()], &proof, output_dir);
            print_phase_timing("prove.save_proof", started);

            proof_load_info.append_single_proof(proof_piece_info);

            progress_bar.inc(1);
        }
        progress_bar.finish_and_clear();

        {
            let proof_load_info_path = output_dir.join(name_of_loadinfo(&self.name));
            let started = Instant::now();
            println!(
                "{} Saving proof load info to {:?}...",
                style("[8/8]").bold().dim(),
                proof_load_info_path
            );
            proof_load_info.save(proof_load_info_path.parent().unwrap());
            print_phase_timing("prove.save_loadinfo", started);
        }

        Ok(())
    }

    pub(crate) fn verify(self, params_dir: &Path, output_dir: &PathBuf) -> anyhow::Result<()> {
        let mut maximal_public_inputs_size = 0;

        let mut proofs = {
            let started = Instant::now();
            println!(
                "{} Reading proofs from {:?}",
                style("[1/2]").bold().dim(),
                output_dir
            );

            let proof_load_info =
                ProofGenerationInfo::load(&output_dir.join(name_of_loadinfo(&self.name)));

            let proofs: Vec<ProofInfo<Bn256>> =
                ProofInfo::load_proof(output_dir, params_dir, &proof_load_info);

            for proof in &proofs {
                maximal_public_inputs_size = usize::max(
                    maximal_public_inputs_size,
                    proof
                        .instances
                        .iter()
                        .fold(0, |acc, x| usize::max(acc, x.len())),
                );
            }

            print_phase_timing("verify.load_proofs", started);

            proofs
        }
        .into_iter()
        .peekable();

        println!(
            "{} Found {} proofs, verifying..",
            style("[2/2]").bold().dim(),
            proofs.len()
        );

        let params_verifier = {
            let started = Instant::now();
            let params = self.read_params(params_dir)?;
            let verifier = params.verifier(maximal_public_inputs_size)?;
            print_phase_timing("verify.load_params", started);
            verifier
        };

        let progress_bar = ProgressBar::new(proofs.len() as u64);
        while let Some(proof) = proofs.next() {
            let started = Instant::now();
            {
                let mut buf = Vec::new();
                proof.vkey.write(&mut Cursor::new(&mut buf))?;

                #[cfg(feature = "continuation")]
                if proofs.peek().is_none() {
                    self.veryfying_key_consistent_check(
                        &buf,
                        &self.circuit_datas.finalized_circuit.verifying_key_md5,
                    )?;
                } else {
                    self.veryfying_key_consistent_check(
                        &buf,
                        &self.circuit_datas.on_going_circuit.verifying_key_md5,
                    )?;
                }

                #[cfg(not(feature = "continuation"))]
                self.veryfying_key_consistent_check(
                    &buf,
                    &self.circuit_datas.finalized_circuit.verifying_key_md5,
                )?;
            };

            proof
                .verify_proof(&params_verifier, self.scheme.into())
                .unwrap();
            print_phase_timing("verify.verify_proof", started);

            progress_bar.inc(1);
        }
        progress_bar.finish_and_clear();

        println!("{}", style("Verification succeeded!").green().bold().dim(),);

        Ok(())
    }
}
