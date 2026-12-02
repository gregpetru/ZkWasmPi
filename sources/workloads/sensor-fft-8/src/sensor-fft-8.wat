(module
  (type (;0;) (func (param i32) (result i64)))
  (type (;1;) (func (param i64)))
  (type (;2;) (func (param i32 i32 i64)))
  (type (;3;) (func (param i64 i64 i64 i64 i64) (result i64)))
  (type (;4;) (func (result i64)))
  (import "env" "wasm_input" (func (;0;) (type 0)))
  (import "env" "wasm_output" (func (;1;) (type 1)))
  (func (;2;) (type 2) (param i32 i32 i64)
    (local i64 i64 i64 i64 i64 i64 i64 i64 i64 i32 i32)
    local.get 0
    local.get 1
    i64.load offset=32
    local.tee 3
    local.get 3
    local.get 1
    i64.load offset=8
    local.tee 4
    local.get 1
    i64.load
    i64.add
    local.get 1
    i64.load offset=16
    local.tee 5
    i64.add
    local.get 1
    i64.load offset=24
    local.tee 6
    i64.add
    i64.add
    local.get 1
    i64.load offset=40
    local.tee 7
    i64.add
    local.get 1
    i64.load offset=48
    local.tee 8
    i64.add
    local.get 1
    i64.load offset=56
    i64.add
    i64.const 8
    i64.div_s
    local.tee 3
    i64.sub
    i64.const 31145
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 9
    local.get 8
    local.get 3
    i64.sub
    i64.const 6169
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 8
    local.get 5
    local.get 3
    i64.sub
    i64.const 20030
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 10
    i64.add
    local.tee 11
    i64.add
    local.get 6
    local.get 3
    i64.sub
    i64.const 31145
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 5
    local.get 7
    local.get 3
    i64.sub
    i64.const 20030
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 6
    local.get 4
    local.get 3
    i64.sub
    i64.const 6169
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 3
    i64.add
    local.tee 4
    i64.add
    i64.sub
    local.tee 7
    local.get 7
    i64.mul
    local.tee 7
    local.get 3
    local.get 6
    i64.sub
    local.tee 3
    local.get 5
    i64.add
    i64.const -23170
    i64.mul
    i64.const 15
    i64.shr_s
    local.tee 6
    local.get 10
    local.get 8
    i64.sub
    local.tee 8
    i64.add
    local.tee 10
    local.get 10
    i64.mul
    local.get 5
    local.get 3
    i64.sub
    i64.const 23170
    i64.mul
    i64.const 15
    i64.shr_s
    local.get 9
    i64.sub
    local.tee 10
    local.get 10
    i64.mul
    i64.add
    local.tee 10
    local.get 5
    local.get 4
    i64.sub
    local.tee 4
    local.get 4
    i64.mul
    local.get 9
    local.get 11
    i64.sub
    local.tee 4
    local.get 4
    i64.mul
    i64.add
    local.tee 4
    local.get 6
    local.get 8
    i64.sub
    local.tee 6
    local.get 6
    i64.mul
    local.get 3
    local.get 5
    i64.sub
    i64.const 23170
    i64.mul
    i64.const 15
    i64.shr_s
    local.get 9
    i64.sub
    local.tee 3
    local.get 3
    i64.mul
    i64.add
    local.tee 3
    local.get 4
    local.get 3
    i64.gt_s
    local.tee 1
    select
    local.tee 3
    local.get 10
    local.get 3
    i64.gt_s
    local.tee 12
    select
    local.tee 3
    local.get 7
    local.get 3
    i64.gt_s
    local.tee 13
    select
    i64.store offset=16
    local.get 0
    i64.const 4
    i64.const 3
    i64.const 2
    i64.const 1
    local.get 1
    select
    local.get 12
    select
    local.get 13
    select
    local.tee 3
    i64.store
    local.get 0
    local.get 3
    local.get 2
    i64.const 0
    local.get 2
    i64.const 0
    i64.gt_s
    select
    i64.mul
    i64.const 8
    i64.div_s
    i64.store offset=8)
  (func (;3;) (type 3) (param i64 i64 i64 i64 i64) (result i64)
    local.get 0
    i64.const 522133279
    i64.mul
    i64.const 77344950988856
    i64.xor
    i64.const 11
    i64.rotl
    local.get 1
    i64.xor
    i64.const 17
    i64.rotl
    local.get 2
    i64.xor
    i64.const 23
    i64.rotl
    local.get 3
    i64.xor
    i64.const 29
    i64.rotl
    local.get 4
    i64.xor)
  (func (;4;) (type 4) (result i64)
    (local i32 i64 i64 i64 i64 i64 i64 i64 i64)
    global.get 0
    i32.const 96
    i32.sub
    local.tee 0
    global.set 0
    i32.const 1
    call 0
    local.set 1
    i32.const 1
    call 0
    local.set 2
    i32.const 1
    call 0
    local.set 3
    i32.const 1
    call 0
    local.set 4
    i32.const 1
    call 0
    local.set 5
    i32.const 1
    call 0
    local.set 6
    i32.const 1
    call 0
    local.set 7
    i32.const 1
    call 0
    local.set 8
    local.get 0
    local.get 4
    i64.const 8000000
    local.get 4
    i64.const 8000000
    i64.lt_s
    select
    local.tee 4
    i64.const -8000000
    local.get 4
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=32
    local.get 0
    local.get 3
    i64.const 8000000
    local.get 3
    i64.const 8000000
    i64.lt_s
    select
    local.tee 3
    i64.const -8000000
    local.get 3
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=24
    local.get 0
    local.get 2
    i64.const 8000000
    local.get 2
    i64.const 8000000
    i64.lt_s
    select
    local.tee 2
    i64.const -8000000
    local.get 2
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=16
    local.get 0
    local.get 1
    i64.const 8000000
    local.get 1
    i64.const 8000000
    i64.lt_s
    select
    local.tee 1
    i64.const -8000000
    local.get 1
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=8
    local.get 0
    local.get 5
    i64.const 8000000
    local.get 5
    i64.const 8000000
    i64.lt_s
    select
    local.tee 1
    i64.const -8000000
    local.get 1
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=40
    local.get 0
    local.get 6
    i64.const 8000000
    local.get 6
    i64.const 8000000
    i64.lt_s
    select
    local.tee 1
    i64.const -8000000
    local.get 1
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=48
    local.get 0
    local.get 7
    i64.const 8000000
    local.get 7
    i64.const 8000000
    i64.lt_s
    select
    local.tee 1
    i64.const -8000000
    local.get 1
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=56
    local.get 0
    local.get 8
    i64.const 8000000
    local.get 8
    i64.const 8000000
    i64.lt_s
    select
    local.tee 1
    i64.const -8000000
    local.get 1
    i64.const -8000000
    i64.gt_s
    select
    i64.store offset=64
    i32.const 1
    call 0
    local.set 1
    i32.const 1
    call 0
    local.set 2
    i32.const 1
    call 0
    local.set 3
    local.get 0
    i32.const 72
    i32.add
    local.get 0
    i32.const 8
    i32.add
    local.get 1
    call 2
    local.get 0
    i64.load offset=72
    local.tee 4
    local.get 0
    i64.load offset=80
    local.tee 5
    local.get 0
    i64.load offset=88
    local.tee 6
    local.get 2
    local.get 3
    call 3
    local.set 1
    local.get 4
    call 1
    local.get 5
    call 1
    local.get 6
    call 1
    local.get 1
    call 1
    local.get 0
    i32.const 96
    i32.add
    global.set 0
    local.get 1)
  (memory (;0;) 1 2)
  (global (;0;) (mut i32) (i32.const 65536))
  (global (;1;) i32 (i32.const 65536))
  (global (;2;) i32 (i32.const 65536))
  (export "memory" (memory 0))
  (export "zkmain" (func 4))
  (export "__data_end" (global 1))
  (export "__heap_base" (global 2)))
