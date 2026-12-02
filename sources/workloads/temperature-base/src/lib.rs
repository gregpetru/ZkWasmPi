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
const MIN_VALID_TEMP: i64 = -4_000_000; // -40.00000 C
const MAX_VALID_TEMP: i64 = 8_500_000; // 85.00000 C
const WARN_TEMP: i64 = 3_000_000; // 30.00000 C
const CRITICAL_TEMP: i64 = 4_000_000; // 40.00000 C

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
    // Mixer dimostrativo, non un hash crittografico e non collision-resistant.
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
    let mut acc = 0x4658_455a_4b57_i64; // "FXEZKW" tag.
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
    let temp_scaled = unsafe { wasm_input(PUBLIC_INPUT) };
    let sensor_type_code = unsafe { wasm_input(PUBLIC_INPUT) };
    let run_nonce = unsafe { wasm_input(PUBLIC_INPUT) };

    let status = classify_temperature(temp_scaled);
    let commitment = compute_commitment(temp_scaled, sensor_type_code, run_nonce, status);
    let output = commitment ^ (status << 56);

    unsafe {
        wasm_output(output);
    }

    output
}
