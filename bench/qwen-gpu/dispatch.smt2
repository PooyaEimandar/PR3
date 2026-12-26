; Run with z3 dispatch.smt2. Model the launch count as unsigned 32-bit
; arithmetic and specify minimal coverage independently with 64-bit products.
(set-logic QF_BV)
(declare-const n (_ BitVec 32))
(define-fun original () (_ BitVec 32)
  (bvudiv (bvadd n #x000000ff) #x00000100))
(define-fun fixed () (_ BitVec 32)
  (ite (= n #x00000000) #x00000000
    (bvadd #x00000001 (bvudiv (bvsub n #x00000001) #x00000100))))
(define-fun valid ((g (_ BitVec 32))) Bool
  (let ((threads (bvmul ((_ zero_extend 32) g) (_ bv256 64)))
        (length ((_ zero_extend 32) n)))
    (and (bvuge threads length)
         (bvult threads (bvadd length (_ bv256 64))))))
; Original, with the prompt's limit. Expect unsat (no counterexample).
(push)
(assert (bvule n (_ bv8000000 32)))
(assert (not (valid original)))
(check-sat)
(pop)
; Remove the limit. Expect sat, with a length that wraps the addition.
(push)
(assert (not (valid original)))
(check-sat)
(get-value (n original))
(pop)
; Guarded alternative for all 32-bit lengths. Expect unsat.
(push)
(assert (not (valid fixed)))
(check-sat)
(pop)
