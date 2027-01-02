;; A plugin that asks for a capability: it imports a WASI interface the
;; sandbox does not grant. The host must refuse it (E-PLUGIN-CAP) before
;; instantiating anything.
(component
  (import "wasi:filesystem/types@0.2.0" (instance)))
