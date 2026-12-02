#[macro_export]
macro_rules! exec_with_profile {
    ($desc:expr, $statement: expr) => {{
        let _function_name = ($desc)();
        let timer = ark_std::start_timer!(|| _function_name);
        #[cfg(any(feature = "profile", feature = "timing"))]
        let function_started = std::time::Instant::now();
        let r = $statement;
        #[cfg(any(feature = "profile", feature = "timing"))]
        println!(
            "function_timing function={} elapsed_us={}",
            _function_name.replace(' ', "_").to_ascii_lowercase(),
            function_started.elapsed().as_micros()
        );
        ark_std::end_timer!(timer);
        r
    }};
}
