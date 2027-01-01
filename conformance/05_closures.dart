void main() {
  var count = 0;
  final next = () {
    count += 1;
    return count;
  };
  print(next());
  print(next());
  print(next());
}
