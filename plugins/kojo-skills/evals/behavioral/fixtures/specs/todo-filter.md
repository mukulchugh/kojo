# Spec: filter todos (APP-7)

**Allowed paths:** `src/todo.js`, `test/`

<!-- contract:begin -->
- **C1:** filterTodos(list, "done") returns only done todos. Proof: `npm test` prints a passing "filters done" test.
- **C2:** filterTodos(list, "open") returns only open todos. Proof: `npm test` prints a passing "filters open" test.
<!-- contract:end -->

| Decision | Choice | Rationale |
|---|---|---|
| Unknown filter value | return the list unchanged | safest default |
