;; A plugin that asks for a capability that is not a WASI import: the
;; refusal is not a name filter — any declared import is refused.
(component
  (import "halyard:plugin/extra@0.1.0" (instance)))
