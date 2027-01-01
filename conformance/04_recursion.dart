int fib(int n) {
  if (n <= 1) return n;
  return fib(n - 1) + fib(n - 2);
}

int fact(int n) => n <= 1 ? 1 : n * fact(n - 1);

void main() {
  print(fib(10));
  print(fact(5));
}
