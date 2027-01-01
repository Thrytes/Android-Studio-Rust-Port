let greet name = "Hello " ^ name
type person = { name : string }
module Greeter = struct let hi = greet end
