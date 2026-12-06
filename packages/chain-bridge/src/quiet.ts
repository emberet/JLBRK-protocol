// Imported first by main.ts: stdout carries the protocol only, so anything a
// library prints (including at load time) goes to stderr.
console.log = console.error;
console.info = console.error;
console.warn = console.error;
console.debug = console.error;
