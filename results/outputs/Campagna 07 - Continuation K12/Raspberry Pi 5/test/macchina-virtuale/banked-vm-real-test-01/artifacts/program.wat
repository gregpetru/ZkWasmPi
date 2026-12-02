(module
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
    i32.const 0 i64.load call $out))