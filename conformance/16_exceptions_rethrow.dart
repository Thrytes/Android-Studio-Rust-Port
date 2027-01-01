int risky(int x) {
  if (x < 0) {
    throw 'negative';
  }
  return x * 10;
}

void main() {
  try {
    print(risky(3));
    print(risky(-1));
  } catch (e) {
    print('caught:$e');
  } finally {
    print('cleanup');
  }
  print('after');
}
