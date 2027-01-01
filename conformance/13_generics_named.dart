class Box<T> {
  final T value;
  Box(this.value);
  T getValue() => value;
}

class Animal {
  String speak() => 'sound';
}

class Dog extends Animal {
  @override
  String speak() => 'woof';
}

String describe({required String name, int count = 1}) {
  return '$name:$count';
}

void main() {
  final b = Box<int>(42);
  print(b.getValue());
  final d = Dog();
  print(d.speak());
  print(describe(name: 'dart', count: 3));
  print(describe(name: 'rust'));
}
