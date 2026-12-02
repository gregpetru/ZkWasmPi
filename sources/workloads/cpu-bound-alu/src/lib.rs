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
const MAX_WORK_FACTOR: i64 = 128;

#[inline(always)]
fn mix(mut value: i64, lane: i64, round: i64) -> i64 {
    value = value.wrapping_add(lane.rotate_left(((round + 5) as u32) & 63));
    value ^= value.rotate_left(((round * 7 + 11) as u32) & 63);
    value = value.wrapping_mul(0x5851_f42d_4c95_7f2d_i64);
    value ^= value >> 29;
    value = value.wrapping_add(round.wrapping_mul(0x27d4_eb2d_i64));
    value ^ value.rotate_left(17)
}

/// Register-only integer workload: no linear-memory access occurs in the hot
/// loop, so dynamic work is dominated by Wasm ALU instructions.
#[inline(never)]
fn compute(seed: i64, work_factor: i64, run_nonce: i64) -> i64 {
    let rounds = if work_factor < 1 {
        1
    } else if work_factor > MAX_WORK_FACTOR {
        MAX_WORK_FACTOR
    } else {
        work_factor
    };

    let mut lane0 = seed ^ 0x4658_4350_5530_i64; // "FXCPU0"
    let mut lane1 = run_nonce ^ 0x1357_9bdf_2468_ace0_i64;
    let mut lane2 = seed.rotate_left(23) ^ run_nonce.rotate_right(7);
    let mut lane3 = seed.wrapping_add(run_nonce).wrapping_mul(97);
    let mut round = 0i64;

    while round < rounds {
        lane0 = mix(lane0, lane1 ^ seed, round);
        lane1 = mix(lane1, lane2 ^ run_nonce, round + 1);
        lane2 = mix(lane2, lane3 ^ lane0, round + 2);
        lane3 = mix(lane3, lane0 ^ lane1 ^ lane2, round + 3);

        // Cross-lane dependency prevents the four chains from collapsing into
        // independent constant computations.
        lane0 ^= lane2.rotate_left(((lane3 as u32) & 31) + 1);
        lane1 = lane1.wrapping_add(lane3 ^ round);
        round += 1;
    }

    lane0 ^ lane1.rotate_left(13) ^ lane2.rotate_left(29) ^ lane3.rotate_left(47)
}

#[no_mangle]
pub extern "C" fn zkmain() -> i64 {
    let seed = unsafe { wasm_input(PUBLIC_INPUT) };
    let work_factor = unsafe { wasm_input(PUBLIC_INPUT) };
    let run_nonce = unsafe { wasm_input(PUBLIC_INPUT) };

    let digest = compute(seed, work_factor, run_nonce);
    unsafe { wasm_output(digest) };
    digest
}
