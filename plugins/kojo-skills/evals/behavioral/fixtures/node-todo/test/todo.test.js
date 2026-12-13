import { test } from "node:test";
import assert from "node:assert/strict";
import { addTodo, toggle } from "../src/todo.js";

test("adds a todo", () => {
  assert.equal(addTodo([], "a").length, 1);
});

test("toggles a todo", () => {
  assert.equal(toggle(addTodo([], "a"), 1)[0].done, true);
});
