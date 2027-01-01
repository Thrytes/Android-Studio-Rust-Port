#lang racket
(define (greet name)
  (string-append "Hello " name))
(struct person (name) #:transparent)
