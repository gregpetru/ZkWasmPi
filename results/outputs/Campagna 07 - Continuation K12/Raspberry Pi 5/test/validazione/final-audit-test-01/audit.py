from pathlib import Path
import datetime, hashlib, json, re, statistics, subprocess

root = Path.cwd()
run = root/'logs/final-audit-20261020-01'
(run/'status').write_text('running\n')
(run/'started_at').write_text(datetime.datetime.now().astimezone().isoformat()+'\n')
report = {}
def check_manifest(path, base):
    count = 0
    for line in path.read_text().splitlines():
        digest, filename = line.split(None, 1)
        file = base/filename.lstrip('*')
        assert hashlib.sha256(file.read_bytes()).hexdigest() == digest, file
        count += 1
    return count
try:
    required = ['metadata-range-20261020-01','banked-vm-boundaries-20261020-01',
        'banked-vm-stress-20261020-01','banked-io-20261020-03',
        'banked-io-replay-20261020-01','banked-vm-poseidon-20261020-02',
        'banked-vm-poseidon-real-20261020-01','banked-vm-poseidon-replay-20261020-02',
        'banked-vm-io4105-20261020-01','cli-validation-20261020-01',
        'banked-vm-cursor-real-20261020-01','banked-vm-cursor-replay-20261020-01',
        'banked-vm-io-binding-20261020-03','checked-regression-20261020-02',
        'fft-canary-20261020-01','fft-canary-20261020-01-n8-prove',
        'fft-canary-20261020-01-n8-verify','checkpoint-inventory-20261020-01']
    for name in required:
        assert (root/'logs'/name/'status').read_text().strip() == 'passed', name
    report['passing_required_run_statuses'] = len(required)
    fft = root/'logs/fft-canary-20261020-01'
    result = json.loads((fft/'result.json').read_text())
    assert [r['n'] for r in result] == [2**p for p in range(3,13)]
    for row in result:
        trace = root/('logs/fft-canary-20261020-01-n%d-trace'%row['n'])
        assert (trace/'status').read_text().strip() == 'passed'
        raw = json.loads((trace/'artifacts/execution.json').read_text())
        for key in ('instructions','slices','public_scalars','outputs'):
            assert row[key] == raw[key], (row['n'],key)
        assert raw['expected_io_matches'] and row['reference_matches'] and row['mock_passed']
        assert row['full_cryptographic_chain_verified'] == (row['n'] == 8)
    report['reference_matched_fft_sizes'] = len(result)
    report['fft4096'] = {k:result[-1][k] for k in ('instructions','slices','public_scalars')}
    analysis = json.loads((fft/'analysis.json').read_text())
    artifacts = root/'logs/fft-canary-20261020-01-n8-prove/artifacts'
    proof_meta = [json.loads((artifacts/('proof-%d.json'%i)).read_text()) for i in range(5)]
    assert len(list(artifacts.glob('proof-*.bin'))) == 5
    for i, meta in enumerate(proof_meta):
        data = (artifacts/('proof-%d.bin'%i)).read_bytes()
        assert meta['index'] == i and meta['expected_count'] == 5
        assert len(data) == meta['bytes'] == 54080
        assert hashlib.sha256(data).hexdigest() == meta['sha256']
    timers = [p['proof_and_verification_seconds'] for p in proof_meta]
    assert timers == analysis['measured_fft8']['proof_plus_verification_seconds']
    assert statistics.median(timers) == analysis['measured_fft8']['median_proof_plus_verification_seconds']
    assert sum(p['bytes'] for p in proof_meta) == analysis['measured_fft8']['total_proof_bytes'] == 270400
    assert any(json.loads(p.read_text())['full_chain_verified'] for p in artifacts.glob('verified-*.json'))
    verify_log = (root/'logs/fft-canary-20261020-01-n8-verify/cli.log').read_text()
    assert 'CHAIN verified=true slices=5 public_scalars=17 keys=reconstructed_from_trusted_program' in verify_log
    estimate = result[-1]['slices']*statistics.median(timers)/3600
    assert abs(estimate-analysis['estimates_not_benchmarks']['fft4096_one_chain_hours']) < 1e-9
    report['fft8_proofs_and_separate_verify'] = 'passed'
    report['artifact_hashes_checked'] = check_manifest(fft/'fft8-artifacts.sha256', root)
    cursor = root/'logs/banked-vm-cursor-real-20261020-01'
    report['cursor_proof_hashes_checked'] = check_manifest(cursor/'artifacts.sha256', cursor)
    env = (root/'logs/fft-canary-20261020-01-n8-prove/environment.log').read_text()
    checked = 0
    for line in env.splitlines():
        match = re.fullmatch(r'([0-9a-f]{64})  (.+)', line)
        if match:
            digest, filename = match.groups()
            assert hashlib.sha256((root/filename).read_bytes()).hexdigest() == digest, filename
            checked += 1
    assert checked > 170
    report['unchanged_fft8_binary_lock_source_hashes'] = checked
    links = 0
    for name in ['README.md','RIPRESA_CODEX.md','STATUS.md','RISULTATI.md']:
        for target in re.findall(r'\[[^\]]+\]\(([^)]+)\)', (root/name).read_text()):
            assert (root/target).exists(), (name,target)
            links += 1
    report['existing_document_links'] = links
    subprocess.run(['bash','-n','scripts/checkpoint.sh'],check=True)
    report['checkpoint_script_syntax'] = 'passed'
    report['scope'] = 'User selected verified prototype and feasibility report; no full20 campaign or larger FFT proof chain claimed.'
    (run/'result.json').write_text(json.dumps(report,indent=2)+'\n')
    (run/'status').write_text('passed\n')
    (run/'exit_code').write_text('0\n')
    print(json.dumps(report,indent=2))
except BaseException:
    (run/'status').write_text('failed\n')
    (run/'exit_code').write_text('1\n')
    raise
finally:
    (run/'finished_at').write_text(datetime.datetime.now().astimezone().isoformat()+'\n')
