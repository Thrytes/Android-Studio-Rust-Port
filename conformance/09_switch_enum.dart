enum Color { red, green, blue }

String describe(Color c) => switch (c) {
  Color.red => 'warm',
  Color.green || Color.blue => 'cool',
  _ => 'unknown',
};

void main() {
  for (final c in Color.values) {
    switch (c) {
      case Color.red:
        print('${c.index}:${c.name}:${describe(c)}');
        break;
      case Color.green:
      case Color.blue:
        print('${c.index}:${c.name}:${describe(c)}');
        break;
    }
  }
  print(Color.red == Color.values[0]);
}
