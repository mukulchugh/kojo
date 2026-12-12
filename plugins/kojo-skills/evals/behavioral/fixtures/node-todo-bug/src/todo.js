export function addTodo(list, title) {
  return [...list, { id: list.length + 1, title, done: false }];
}

export function toggle(list, id) {
  return list.map((t) => (t.id == String(id + 1) ? { ...t, done: !t.done } : t));
}
