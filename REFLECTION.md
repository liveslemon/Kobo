# Reflections

## CA2 Reflection Questions

### Question 1: The Dangling Else

The lines that explain this are `src/parser.rs:161`, where `then_branch` is parsed using `self.statement()`, and `src/parser.rs:162-166`, where the parser checks for an `else`. It's recursion that determines where the `else` goes. When the `then` branch is another `if`, the call on line 161 enters another `if_statement()`. That inner call then runs its own `else` check and picks up the `else` before returning to the outer call. By the time the outer call checks for an `else`, there isn't one left.

For `if (false) if (true) print "a"; else print "b";`, my parser prints `(if false (if true (print "a") (print "b")))`, which shows that the `else` belongs to the inner `if`. If it belonged to the outer one, the output would be `(if false (if true (print "a")) (print "b"))` instead.

**History:** In commit `d8edcc2`, `src/parser.rs:104` was still `todo!("if_statement")`, so the parser would have panicked instead of handling an `if` statement. The actual implementation was added in `1691d0f`, where line 161 first appears.

---

### Question 2: Assignment and the LL(1) Problem

The assignment check happens in `src/parser.rs:221`, at `return match expr {`, with the identifier case immediately below it on line 222. The reason the parser cannot check the assignment target before parsing the left side is that it needs to know what kind of expression it has. Before `self.or()` (line 215) runs, there is no expression tree to inspect, only tokens.

So the parser first reads the expression normally and then checks what it has produced. If it gets an `Expr::Variable`, it converts it into an `Expr::Assign`. If it gets anything else, the assignment is rejected.

I tested this with `1 = 2;`, and it produces `[line 1] Error at '=': Cannot assign to this expression.`, which is the error message from section 5.1. The error points to the `=` token (`equals` on line 217), rather than the `1`, because that is where the parser detects the invalid assignment.

**History:** In commit `d8edcc2`, `src/parser.rs:142` only contained `self.or()`. There was no assignment check, so it skipped straight past assignment handling. The check was added in commit `2d2bcf0`, at line 146.

---

### Question 3: Synchronise and Error Recovery

`synchronise` is implemented in `src/parser.rs:420-445`. It stops in two situations: when the token it just consumed is a `;` (line 431), or when the next token is one of `fun var if while print return` (lines 434-440). These six keywords can start a new declaration or statement according to section 3.1, so they give the parser a reasonable place to start again after an error.

I tested what happens without this recovery by commenting out the `synchronise()` call in `parse()` and running all the files in `tests/phase-2/invalid/`. Most of them still behaved the same because the next token after the error was already a valid statement start. However, `expect_expression.kobo` (`print 1 + * 2;`) hangs forever. The parser gets stuck at `*` because its position never advances, so `declaration()` keeps producing the same `Expect expression.` error. Instead of returning the normal error and exit code 65, it gets stuck in a loop.

I also encountered an issue with this while testing. In commit `7b093f1`, `src/parser.rs:425` contained `self.current += 1;` without checking whether the parser had reached EOF. This caused a panic when an error occurred at EOF, such as with `print 1 +`. I found it by testing incomplete input that wasn't included in the provided tests. I fixed it in commit `4a94b9b`, lines 427-429, by adding `if !self.at_end() { self.current += 1; }`.

---

# CA3 Reflection Questions

## Question 1: Short-Circuit Evaluation

The `and` and `or` operators are implemented in `src/interpreter.rs:180`. They use short-circuit evaluation and return one of their operands instead of always returning a boolean.

For example, `nil or "fallback"` returns `"fallback"`, while `0 and 1` returns `1` because zero is truthy in Kobo. Returning only `true` or `false` might work when the result is used as a condition, but it would give the wrong result when the program prints, assigns, or uses the actual value of the expression. Short-circuiting also means the right operand is only evaluated when it is needed.

## Question 2: Static Resolution and Local Variables

The resolver's `lookup` function in `src/resolver.rs:82` searches for local variables, starting from the innermost scope and moving outward. Variables that aren't local are left for runtime global lookup.

The compiler uses the slots assigned by the resolver when generating local-variable instructions (`src/compiler.rs:159`). This means it doesn't have to search for variable names again. When a block ends, it also emits a `Pop` for each local variable (`src/compiler.rs:283`).

The difference between Phase 3 and Phase 4 matters here. The Phase 3 tests cover the resolver and tree-walking interpreter, so they won't catch a missing `Pop` in the bytecode compiler. Phase 4 introduces the compiler and VM, where removing local variables from the stack becomes important.

If a `Pop` is missing, the local variable stays on the VM stack even after its block has ended. That value should have been removed, and leaving it there can affect later stack operations and cause incorrect results. This is why Phase 4 can catch a problem that the Phase 3 tests don't.

## Question 3: Assertion Extension

The `assert` extension evaluates its expression once and then checks whether the result is falsey. If it is falsey, a runtime error is reported. Otherwise, execution continues. The tree walker evaluates the expression once in `src/interpreter.rs:91-95`, while the bytecode compiler emits the expression once before `ASSERT` in `src/compiler.rs:83-86`. The VM then pops the value and checks it in `src/vm.rs:135-139`.

The extension works with both the tree-walking interpreter and the bytecode VM. The `assert` keyword is added in `src/token.rs:32,80,101`, parsed as a statement in `src/parser.rs:125-131`, and represented in the AST and printer in `src/ast.rs:98-101` and `src/printer.rs:20`. The interpreter handles the check in `src/interpreter.rs:91-95`.

For the bytecode implementation, the compiler emits `Op::Assert` in `src/compiler.rs:83-86`. The opcode is defined in `src/chunk.rs:47`, disassembled in `src/disassembler.rs:63`, and handled by the VM in `src/vm.rs:135-139`.

The tests cover failed assertions with false and nil in `tests/extension/assert_false.kobo:1-3` and `tests/extension/assert_nil.kobo:1`. Successful assertions are tested in `tests/extension/assert_success.kobo:1-4`. The test in `tests/extension/assert_evaluates_once.kobo:1-11` checks that expressions are evaluated only once and that assertions can access block-local variables. There is also a parser-recovery test in `tests/extension/assert_recovery.kobo:1-3`.

One thing I had to handle differently for the bytecode implementation was making sure the new opcode was supported everywhere it was needed. Adding it to the compiler and VM wasn't enough; the disassembler also needed to recognise it. The tree walker can simply check the evaluated value, while the VM has to handle the same behaviour through its instruction dispatch. The extension is also documented in `docs/extension-assert.md:1-9`.

The extension initially had three tests covering basic success and failure cases. I later added tests for exactly-once evaluation and block-local access, bringing the total to four. The parser-recovery test brought the suite to five.

The parser-recovery test also exposed an issue in CA3. After an earlier parsing error, `synchronise` was skipping an `assert` statement, which meant the error inside the malformed assertion was never reported. The failing regression test was committed in `7ddf4ca`. At that point, `src/parser.rs:448` ended the recovery list with `| TokenType::Return => return,`. The test failed because the second expected error was missing.

I fixed this in commit `0e8831d` by adding `TokenType::Assert` to the recovery list at `src/parser.rs:448-449`. The regression test now passes on both engines.

---

# CA3 Progress Notes

## Resolver and Interpreter

The resolver and tree-walking interpreter are complete. The resolver searches for local variables from the innermost scope outward, while variables that aren't local are left for runtime global lookup.

The interpreter also supports short-circuit evaluation for `and` and `or`. Instead of always returning booleans, the operators return their actual operands and only evaluate the right side when necessary.

All 29 Phase 3 tests and the three initial assertion tests passed on the interpreter. I later added tests for exactly-once evaluation and block-local access, bringing the assertion suite to four tests. The parser-recovery test increased it to five.

## Bytecode Compiler

The compiler translates statements and expressions into bytecode. It uses the local-variable slots assigned by the resolver (`src/compiler.rs:159`) instead of searching for variable names again.

The `patch` function fills in jump destinations for branches and loops (`src/compiler.rs:289`). When a block ends, the compiler also emits a `Pop` for each local variable (`src/compiler.rs:283`).

This ensures that local variables are removed from the stack when their blocks end.

## Virtual Machine

The VM executes compiled chunks using a value stack. The dispatch loop in `src/vm.rs:47` handles instruction execution, while `call` in `src/vm.rs:163` sets up function frames.

Failed assertions are also handled through the VM's runtime-error mechanism in `src/vm.rs:135`.

At this stage, the published phase tests and assertion extension tests pass on both engines.

## Assertion Edge Case

The assertion tests initially covered three basic success and failure cases. I then added tests for exactly-once evaluation and block-local access, bringing the total to four. A separate parser-recovery test brought the suite to five.

These tests check that assertion expressions aren't evaluated more than once and that assertions work correctly with local variables inside blocks.

The parser-recovery test exposed that `synchronise` didn't recognise `assert` as a statement start. After an earlier parsing error, it skipped the malformed assertion and missed its error message. Adding `TokenType::Assert` to the recovery keywords fixed the issue.

All five extension tests now pass on both the interpreter and VM.