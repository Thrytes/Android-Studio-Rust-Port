interface Greeter {
  greet(name: string): string;
}
const greet: Greeter = {
  greet(name) { return `Hello \${name}`; }
};
