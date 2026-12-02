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

    // Remove the lowest four fixed-point bits as a tiny deterministic noise
    // filter. This is intentionally light preprocessing, not sensor fusion.
    bounded & !0x0f_i64
}

#[inline(never)]
fn classify_temperature(temp_scaled: i64) -> i64 {
    if !(MIN_VALID_TEMP..=MAX_VALID_TEMP).contains(&temp_scaled) {
        return 3;
    }
    if temp_scaled >= CRITICAL_TEMP {
        2
    } else if temp_scaled >= WARN_TEMP {
        1
    } else {
        0
    }
}

#[inline(never)]
fn mix_attestation(mut acc: i64, value: i64, round: i64) -> i64 {
    acc = acc.rotate_left(((round * 7 + 3) as u32) & 31);
    acc ^= value.wrapping_mul(97 + round * 13);
    acc.wrapping_add(0x5f3759df_i64 ^ (round * 0x1f1f))
}

#[inline(never)]
fn compute_commitment(
    temp_scaled: i64,
    sensor_type_code: i64,
    run_nonce: i64,
    status: i64,
) -> i64 {
    let mut acc = 0x4658_455a_4b57_i64;
    acc = mix_attestation(acc, temp_scaled, 1);
    acc = mix_attestation(acc, sensor_type_code, 2);
    acc = mix_attestation(acc, run_nonce, 3);
    acc = mix_attestation(acc, status, 4);

    let mut i = 0i64;
    while i < 8 {
        let shifted = temp_scaled
            .wrapping_add(sensor_type_code * 101 + i * 17)
            .wrapping_add(run_nonce.rotate_left((i as u32) & 31));
        acc = mix_attestation(acc, shifted ^ status, i + 5);
        i += 1;
    }
    acc
}

#[no_mangle]
pub extern "C" fn zkmain() -> i64 {
    let raw_temperature = unsafe { wasm_input(PUBLIC_INPUT) };
    let calibration_offset = unsafe { wasm_input(PUBLIC_INPUT) };
    let sensor_type_code = unsafe { wasm_input(PUBLIC_INPUT) };
    let run_nonce = unsafe { wasm_input(PUBLIC_INPUT) };

    let filtered_temperature = preprocess_temperature(raw_temperature, calibration_offset);
    let status = classify_temperature(filtered_temperature);
    let commitment = compute_commitment(
        filtered_temperature,
        sensor_type_code,
        run_nonce,
        status,
    );
    let output = commitment ^ (status << 56);
    unsafe { wasm_output(output) };
    output
}
