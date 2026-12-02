#![no_std]
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { loop {} }

extern "C" {
    #[link_name = "wasm_input"] fn wasm_input(arg: i32) -> i64;
    #[link_name = "wasm_output"] fn wasm_output(value: i64);
}

const PUBLIC_INPUT: i32 = 1;
const MAX_N: usize = 4096;
const SAMPLE_LIMIT: i64 = 8_000_000;
const Q30: i64 = 1 << 30;
static mut REAL: [i64; MAX_N] = [0; MAX_N];
static mut IMAG: [i64; MAX_N] = [0; MAX_N];

#[inline(always)]
fn clamp_sample(value: i64) -> i64 {
    if value < -SAMPLE_LIMIT { -SAMPLE_LIMIT }
    else if value > SAMPLE_LIMIT { SAMPLE_LIMIT }
    else { value }
}

#[inline(always)]
fn mul_q30(value: i64, coefficient: i64) -> i64 {
    value.wrapping_mul(coefficient) >> 30
}

#[inline(always)]
fn stage_root(length: usize) -> (i64, i64) {
    match length {
        2 => (-1_073_741_824, 0),
        4 => (0, -1_073_741_824),
        8 => (759_250_125, -759_250_125),
        16 => (992_008_094, -410_903_207),
        32 => (1_053_110_176, -209_476_638),
        64 => (1_068_571_464, -105_245_103),
        128 => (1_072_448_455, -52_686_014),
        256 => (1_073_418_433, -26_350_943),
        512 => (1_073_660_973, -13_176_464),
        1024 => (1_073_721_611, -6_588_356),
        2048 => (1_073_736_771, -3_294_193),
        4096 => (1_073_740_561, -1_647_099),
        _ => (Q30, 0),
    }
}

#[inline(never)]
unsafe fn bit_reverse(n: usize) {
    let mut j = 0usize;
    let mut i = 1usize;
    while i < n {
        let mut bit = n >> 1;
        while j & bit != 0 { j ^= bit; bit >>= 1; }
        j ^= bit;
        if i < j { REAL.swap(i, j); IMAG.swap(i, j); }
        i += 1;
    }
}

/// In-place radix-2 FFT. Every stage divides butterfly outputs by two,
/// preventing overflow at N=4096 and producing an overall 1/N scale.
#[inline(never)]
unsafe fn fft(n: usize) {
    bit_reverse(n);
    let mut length = 2usize;
    while length <= n {
        let (root_real, root_imag) = stage_root(length);
        let half = length >> 1;
        let mut block = 0usize;
        while block < n {
            let mut w_real = Q30;
            let mut w_imag = 0i64;
            let mut offset = 0usize;
            while offset < half {
                let even = block + offset;
                let odd = even + half;
                let odd_real = REAL[odd];
                let odd_imag = IMAG[odd];
                let t_real = mul_q30(odd_real, w_real).wrapping_sub(mul_q30(odd_imag, w_imag));
                let t_imag = mul_q30(odd_real, w_imag).wrapping_add(mul_q30(odd_imag, w_real));
                let u_real = REAL[even];
                let u_imag = IMAG[even];
                REAL[even] = u_real.wrapping_add(t_real) >> 1;
                IMAG[even] = u_imag.wrapping_add(t_imag) >> 1;
                REAL[odd] = u_real.wrapping_sub(t_real) >> 1;
                IMAG[odd] = u_imag.wrapping_sub(t_imag) >> 1;
                let next_real = mul_q30(w_real, root_real).wrapping_sub(mul_q30(w_imag, root_imag));
                let next_imag = mul_q30(w_real, root_imag).wrapping_add(mul_q30(w_imag, root_real));
                w_real = next_real;
                w_imag = next_imag;
                offset += 1;
            }
            block += length;
        }
        length <<= 1;
    }
}

#[inline(never)]
unsafe fn analyse(n: usize, sample_rate_millihz: i64) -> (i64, i64, i64) {
    fft(n);
    let mut dominant_bin = 1usize;
    let mut peak_power = REAL[1].wrapping_mul(REAL[1]).wrapping_add(IMAG[1].wrapping_mul(IMAG[1]));
    let mut bin = 2usize;
    while bin <= n / 2 {
        let power = REAL[bin].wrapping_mul(REAL[bin]).wrapping_add(IMAG[bin].wrapping_mul(IMAG[bin]));
        if power > peak_power { dominant_bin = bin; peak_power = power; }
        bin += 1;
    }
    let rate = if sample_rate_millihz < 0 { 0 } else { sample_rate_millihz };
    (dominant_bin as i64, rate.wrapping_mul(dominant_bin as i64) / n as i64, peak_power)
}

#[inline(never)]
fn output_tag(n: i64, bin: i64, frequency: i64, power: i64, sensor: i64, nonce: i64) -> i64 {
    let mut tag = 0x4658_4654_344b_i64;
    tag ^= n.wrapping_mul(0x0101_0101);
    tag = tag.rotate_left(7) ^ bin;
    tag = tag.rotate_left(11) ^ frequency;
    tag = tag.rotate_left(17) ^ power;
    tag = tag.rotate_left(23) ^ sensor;
    tag.rotate_left(29) ^ nonce
}

#[no_mangle]
pub extern "C" fn zkmain() -> i64 {
    let requested_n = unsafe { wasm_input(PUBLIC_INPUT) };
    let n = if requested_n >= 8 && requested_n <= MAX_N as i64 && (requested_n & (requested_n - 1)) == 0 {
        requested_n as usize
    } else { 8usize };
    let mut sum = 0i64;
    let mut i = 0usize;
    while i < n {
        let sample = clamp_sample(unsafe { wasm_input(PUBLIC_INPUT) });
        unsafe { REAL[i] = sample; IMAG[i] = 0; }
        sum = sum.wrapping_add(sample);
        i += 1;
    }
    let mean = sum / n as i64;
    i = 0;
    while i < n { unsafe { REAL[i] = REAL[i].wrapping_sub(mean); } i += 1; }
    let sample_rate = unsafe { wasm_input(PUBLIC_INPUT) };
    let sensor_type = unsafe { wasm_input(PUBLIC_INPUT) };
    let nonce = unsafe { wasm_input(PUBLIC_INPUT) };
    let (bin, frequency, power) = unsafe { analyse(n, sample_rate) };
    let tag = output_tag(n as i64, bin, frequency, power, sensor_type, nonce);
    unsafe {
        wasm_output(n as i64); wasm_output(bin); wasm_output(frequency);
        wasm_output(power); wasm_output(tag);
    }
    tag
}
