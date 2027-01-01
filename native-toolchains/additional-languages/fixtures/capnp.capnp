struct Person {
  name @0 :Text;
}

interface Greeter {
  greet @0 (person :Person) -> (reply :Text);
}
