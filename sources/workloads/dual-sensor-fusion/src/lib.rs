#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {}
}

extern "C" {
    #[link_name = "wasm_input"]
    fn wasm_input(arg: i32) -> i64;

    #[link_name = "wasm_output"]
    fn wasm_output(value: i64);
}

const PUBLIC_INPUT: i32 = 1;
const MIN_VALID_TEMP: i64 = -4_000_000;
const MAX_VALID_TEMP: i64 = 8_500_000;
const WARN_TEMP: i64 = 3_000_000;
const CRITICAL_TEMP: i64 = 4_000_000;
const MAX_SENSOR_DELTA: i64 = 200_000; // 2.00000 C

#[inline(never)]
fn preprocess_temperature(raw: i64, calibration_offset: i64) -> i64 {
    let corrected = raw.wrapping_add(calibration_offset);
    let bounded = if corrected < MIN_VALID_TEMP {
        MIN_VALID_TEMP
    } else if corrected > MAX_VALID_TEMP {
        MAX_VALID_TEMP
    } else {
        corrected
    };
    bounded & !0x0f_i64
}

#[inline(never)]
fn classify_temperature(temp_scaled: i64) -> i64 {
    if temp_scaled >= CRITICAL_TEMP {
        2
    } else if temp_scaled >= WARN_TEMP {
        1
    } else {
        0
    }
}

#[inline(never)]
fn absolute_delta(a: i64, b: i64) -> i64 {
    if a >= b {
        a.wrapping_sub(b)
    } else {
        b.wrapping_sub(a)
    }
}

#[inline(never)]
fn safe_average(a: i64, b: i64) -> i64 {
    (a >> 1)
        .wrapping_add(b >> 1)
        .wrapping_add((a & b) & 1)
}

#[inline(never)]
fn mix_attestation(mut acc: i64, value: i64, round: i64) -> i64 {
    acc = acc.rotate_left(((round * 7 + 3) as u32) & 31);
    acc ^= value.wrapping_mul(97 + round * 13);
    acc.wrapping_add(0x5f3759df_i64 ^ (round * 0x1f1f))
}

#[inline(never)]
fn compute_commitment(
    sensor_a: i64,
    sensor_b: i64,
    fused: i64,
    delta: i64,
    run_nonce: i64,
    flags: i64,
) -> i64 {
    let mut acc = 0x4658_455a_4b57_i64;
    acc = mix_attestation(acc, sensor_a, 1);
    acc = mix_attestation(acc, sensor_b, 2);
    acc = mix_attestation(acc, fused, 3);
    acc = mix_attestation(acc, delta, 4);
    acc = mix_attestation(acc, run_nonce, 5);
    acc = mix_attestation(acc, flags, 6);

    // Six rounds keep the number of mixer calls equal to the base workload;
    // the additional trace cost comes from two preprocessing paths and fusion.
    let mut i = 0i64;
    while i < 6 {
        let shifted = fused
            .wrapping_add(delta * (i + 1))
            .wrapping_add(run_nonce.rotate_left((i as u32) & 31));
        acc = mix_attestation(acc, shifted ^ flags, i + 7);
        i += 1;
    }
    acc
}

#[no_mangle]
pub extern "C" fn zkmain() -> i64 {
    let dht_temperature = unsafe { wasm_input(PUBLIC_INPUT) };
    let bmp_temperature = unsafe { wasm_input(PUBLIC_INPUT) };
    let run_nonce = unsafe { wasm_input(PUBLIC_INPUT) };

    let dht_filtered = preprocess_temperature(dht_temperature, -2_500);
    let bmp_filtered = preprocess_temperature(bmp_temperature, 1_500);
    let delta = absolute_delta(dht_filtered, bmp_filtered);
    let fused = safe_average(dht_filtered, bmp_filtered);
    let dht_status = classify_temperature(dht_filtered);
    let bmp_status = classify_temperature(bmp_filtered);
    let max_status = if dht_status >= bmp_status {
        dht_status
    } else {
        bmp_status
    };
    let disagreement = if delta > MAX_SENSOR_DELTA { 1 } else { 0 };
    let flags = max_status | (disagreement << 2);

    let commitment = compute_commitment(
        dht_filtered,
        bmp_filtered,
        fused,
        delta,
        run_nonce,
        flags,
    );
    let output = commitment ^ (flags << 56);
    unsafe { wasm_output(output) };
    output
}
