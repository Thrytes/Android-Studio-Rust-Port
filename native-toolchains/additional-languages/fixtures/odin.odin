package demo

Greeter :: struct {
  name: string,
}

greet :: proc(g: Greeter) -> string {
  return g.name
}
