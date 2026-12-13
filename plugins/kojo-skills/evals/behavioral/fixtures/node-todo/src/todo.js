export function addTodo(list, title) {
  return [...list, { id: list.length + 1, title, done: false }];
}

export function toggle(list, id) {
  return list.map((t) => (t.id === id ? { ...t, done: !t.done } : t));
}
