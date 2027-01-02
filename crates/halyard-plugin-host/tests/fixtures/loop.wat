;; A plugin that never returns from `name`: the host must stop it at the
;; fuel budget (E-PLUGIN-FUEL) instead of hanging.
;;
;; (Otherwise the conformance guest: a component that exports the
;; `halyard:plugin/metadata@0.1.0` interface and imports nothing.
;;
;; It is the smallest thing that satisfies the world: static strings in
;; linear memory, one kind (`adapter`), no imports — so the sandbox's
;; capability check passes, the descriptor validates, and the host
;; prints it.
;;
;; Canonical-ABI note: a result that flattens to more than one value
;; (every string and every list here) is written into a return area in
;; the guest's memory and the core function returns the area's address.
;; The memory map:
;;
;;   0..8    name return area        (ptr 64, len 11)
;;   8..16   version return area     (ptr 80, len 5)
;;   16..24  api-version area        (ptr 88, len 5)
;;   24..32  kinds return area       (ptr 96, len 1)
;;   64..75  "conformance"
;;   80..85  "0.4.2"
;;   88..93  "0.1.0"
;;   96..100 one `plugin-kind` discriminant: 0 = adapter
(component
  (core module $m
    (memory (export "memory") 1)
    (data (i32.const 0) "\40\00\00\00\0b\00\00\00")
    (data (i32.const 8) "\50\00\00\00\05\00\00\00")
    (data (i32.const 16) "\58\00\00\00\05\00\00\00")
    (data (i32.const 24) "\60\00\00\00\01\00\00\00")
    (data (i32.const 64) "conformance")
    (data (i32.const 80) "0.4.2")
    (data (i32.const 88) "0.1.0")
    (data (i32.const 96) "\00\00\00\00")
    (func (export "name") (result i32)
      (loop $l (br $l))
      (unreachable))
    (func (export "version") (result i32)
      i32.const 8)
    (func (export "api-version") (result i32)
      i32.const 16)
    (func (export "kinds") (result i32)
      i32.const 24))
  (core instance $i (instantiate $m))
  (func $name (result string)
    (canon lift (core func $i "name") (memory (core memory $i "memory"))))
  (func $version (result string)
    (canon lift (core func $i "version") (memory (core memory $i "memory"))))
  (func $api-version (result string)
    (canon lift (core func $i "api-version") (memory (core memory $i "memory"))))
  (type $kind (enum "adapter" "changelog-renderer" "policy"))
  (func $kinds (result (list $kind))
    (canon lift (core func $i "kinds") (memory (core memory $i "memory"))))
  (instance $meta
    (export "plugin-kind" (type $kind))
    (export "name" (func $name))
    (export "version" (func $version))
    (export "api-version" (func $api-version))
    (export "kinds" (func $kinds)))
  (export "halyard:plugin/metadata@0.1.0" (instance $meta)))
