;; Collect network IDs in guest memory after each owned host reply.
;; LevelRef comes from the active client level or the legacy dimension lookup. Its
;; representation passes straight through to the generated backend import.
(func $survey (param $width i32) (param $legacy i32) (result i32)
  (local $length i32) (local $args i32) (local $col i32)
  (local $size i32) (local $rows i32) (local $i i32) (local $j i32)
  (local $count i32) (local $id i32)
  ;; The first byte of both replies is an Option tag.
  i32.const 3072 i32.const 23 local.get $legacy i32.mul i32.const 4095 i32.const 512 call $call0
  local.tee $length i32.const 1 i32.le_s if i32.const 1 return end
  i32.const 4095 i32.load8_u i32.const 1 i32.ne if i32.const 1 return end
  i32.const 4095 local.get $length i32.add local.set $args
  loop $columns
    local.get $args
    local.get $col i32.const 3 i32.mul i32.const 113 i32.add f64.convert_i32_u f64.store
    local.get $args f64.const 83.5 f64.store offset=8
    local.get $args f64.const 53 f64.store offset=16
    local.get $args
    local.get $col local.get $width i32.add i32.const 3 i32.mul i32.const 113 i32.add f64.convert_i32_u f64.store offset=24
    local.get $args f64.const 86 f64.store offset=32
    local.get $args f64.const 65 f64.store offset=40
    i32.const 4096 local.get $length i32.const 47 i32.add i32.const 8192 i32.const 773 call $call1
    local.tee $size i32.const 5 i32.lt_s if i32.const 1 return end
    i32.const 8192 i32.load8_u i32.const 1 i32.ne if i32.const 1 return end
    i32.const 8193 i32.load local.tee $rows i32.const 64 i32.gt_u if i32.const 1 return end
    ;; Legacy returns a Vec of handles. Batch returns a count and 64 inline IDs.
    local.get $legacy if (result i32)
      local.get $rows i32.const 12 i32.mul i32.const 5 i32.add
    else
      i32.const 261
    end
    local.get $size i32.ne if i32.const 1 return end
    i32.const 0 local.set $i
    block $next
      loop $copy
        local.get $i local.get $rows i32.ge_u br_if $next
        local.get $count i32.const 32 i32.ge_u if i32.const 1 return end
        local.get $count i32.const 4 i32.mul
        local.get $legacy if (result i32)
          local.get $i i32.const 12 i32.mul i32.load offset=8205
        else
          local.get $i i32.const 4 i32.mul i32.load offset=8197
        end
        i32.store offset=10000
        local.get $count i32.const 1 i32.add local.set $count
        local.get $i i32.const 1 i32.add local.set $i
        br $copy
      end
    end
    local.get $col local.get $width i32.add local.tee $col i32.const 8 i32.lt_u br_if $columns
  end
  local.get $count i32.const 32 i32.ne if i32.const 1 return end
  i32.const 0 local.set $i
  loop $validate
    local.get $i i32.const 4 i32.mul i32.load offset=10000 local.tee $id i32.eqz if i32.const 1 return end
    i32.const 0 local.set $j
    block $done
      loop $previous
        local.get $j local.get $i i32.ge_u br_if $done
        local.get $j i32.const 4 i32.mul i32.load offset=10000 local.get $id i32.eq if i32.const 1 return end
        local.get $j i32.const 1 i32.add local.set $j
        br $previous
      end
    end
    local.get $i i32.const 1 i32.add local.tee $i i32.const 32 i32.lt_u br_if $validate
  end
  i32.const 0)
