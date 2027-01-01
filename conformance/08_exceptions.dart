void risky() {
  throw 'boom';
}

void main() {
  try {
    risky();
  } catch (e) {
    print('caught: $e');
  } finally {
    print('finally');
  }
}
