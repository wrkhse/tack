// Helpers for every rule in JavaScript, as lib/base.lua is for Lua. The files in this folder run in name order, each before
// the rule itself.

// The words of a string as a set: set("a b") is { a: true, b: true }.
function set(words) {
  return Object.fromEntries(
    words
      .split(/\s+/)
      .filter(Boolean)
      .map((word) => [word, true]),
  );
}
