class Animal {
  final String name;
  Animal(this.name);
  String speak() => '$name makes a sound';
}

class Dog extends Animal {
  Dog(String name) : super(name);
  String speak() => '$name barks';
}

void main() {
  final d = Dog('Rex');
  print(d.speak());
  final a = Animal('Whiskers');
  print(a.name);
}
