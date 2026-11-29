# Reflections

## CA2 Reflection Questions

### Question 1: The Dangling Else

The lines that settle this are `src/parser.rs:161`, where `then_branch` gets parsed with `self.statement()`, and `src/parser.rs:162-166` right after it, the `else` check. It's recursion deciding this and not the grammar because when the `then` branch happens to be another `if`, that call on line 161 recurses straight into a second, inner `if_statement()`. That inner call runs its own lines 162-166 and grabs the `else` for itself before it ever returns to the outer call. So by the time the outer call checks for its own `else`, there's nothing left — it's already been eaten.

For `if (false) if (true) print "a"; else print "b";` my parser prints `(if false (if true (print "a") (print "b")))`, so the else goes to the inner if. If it bound to the outer one it'd print `(if false (if true (print "a")) (print "b"))` instead.

**History:** `src/parser.rs:104` in commit `d8edcc2` was just `todo!("if_statement")` — no answer at all, it would've panicked. It became the real version in `1691d0f`, where line 161 above first shows up.

---

### Question 2: Assignment and the LL(1) Problem

The actual check is `src/parser.rs:221`, `return match expr {`, with the identifier case right under it on line 222. The reason it can't happen before the left side is parsed is that "is this a valid assignment target" isn't really a question you can ask a token — it's a question about the shape of a tree. Before `self.or()` (line 215) even runs there's no tree yet, just tokens that could turn into basically anything. The only way to know is to let it finish parsing as a normal expression and then look at what came out. A bare `Expr::Variable` becomes an `Expr::Assign`; anything else gets rejected.

I ran `1 = 2;` through it to check, and it gives `[line 1] Error at '=': Cannot assign to this expression.`, the message from section 5.1. It reports at the `=` token (that's `equals` on line 217), not the `1`, since that's where the parser actually notices something's wrong.

**History:** `src/parser.rs:142` in `d8edcc2` was just `self.or()` — no check at all, it skipped straight past assignment. It became the real check in `2d2bcf0`, line 146.

---

### Question 3: Synchronise and Error Recovery

`synchronise` is `src/parser.rs:420-445`. It stops on two things — either the token it just consumed was a `;` (line 431), or the upcoming token is one of `fun var if while print return` (lines 434-440). Those six keywords are the only things that can legally start a new declaration or statement per section 3.1, so one of them, or just past a semicolon, is basically the only time it's safe to try parsing again.

Didn't want to guess on the test question so I tried it — commented out the `synchronise()` call in `parse()` and ran every file in `tests/phase-2/invalid/`. Most were unaffected, weirdly, since the next token after the error already happened to be a valid statement start. But `expect_expression.kobo` (`print 1 + * 2;`) hangs forever: the position never moves past the `*`, so `declaration()` keeps hitting the same `Expect expression.` error in a loop. The normal output (one error, exit 65) never happens, it just never ends.

Good history here too, I actually broke this for real while testing. `src/parser.rs:425` in commit `7b093f1` was `self.current += 1;` with no guard, which panics if an error hits while sitting on EOF, like `print 1 +`. Found it by throwing unterminated input at it that wasn't in the given tests. Fixed in `4a94b9b`, lines 427-429: `if !self.at_end() { self.current += 1; }`.

---

# CA3 Reflection Questions

## Question 1: Short-Circuit Evaluation

The `and` and `or` operators are implemented in `src/interpreter.rs:180`. They use short-circuit evaluation and return one of their operands instead of always producing a boolean.

For example, `nil or "fallback"` returns `"fallback"`, while `0 and 1` returns `1` because zero is truthy in Kobo. Returning only `true` or `false` could still appear to work when the result is used only as a condition, but would fail when the program prints, assigns, or otherwise uses the actual operand value. Short-circuiting also ensures that the right operand is only evaluated when necessary.

## Question 2: Static Resolution and Local Variables

The resolver’s `lookup` function in `src/resolver.rs:82` searches local variables from the innermost scope outward. Variables that are not local are left for runtime global lookup.

The compiler uses the resolver’s assigned slots when generating local-variable instructions (`src/compiler.rs:159`), avoiding repeated name searches. When leaving a block, it emits a `Pop` for each local variable (`src/compiler.rs:283`).

The difference between Phase 3 and Phase 4 is important here. The Phase 3 tests check the resolver and tree-walking interpreter, so they do not catch a missing `Pop` in bytecode generation. Phase 4 introduces the compiler and VM, where stack cleanup becomes important.

If a `Pop` is missing, a local value remains on the VM stack after its block has ended. That value should have been removed, and leaving it there can interfere with subsequent stack operations and produce incorrect results. Phase 4 therefore catches a problem that the Phase 3 tests do not, because the two phases test different execution mechanisms.

## Question 3: Assertion Extension

The `assert` extension evaluates its expression once, then checks whether the result is falsey. A falsey result reports a runtime error; a truthy result lets execution continue. The tree walker evaluates the condition once in `src/interpreter.rs:91-95`, and the bytecode compiler emits the expression once before `ASSERT` in `src/compiler.rs:83-86`; the VM pops and checks that value in `src/vm.rs:135-139`.

The extension is supported by both the tree-walking interpreter and the bytecode VM. The `assert` keyword is added in `src/token.rs:32,80,101`, parsed as a statement in `src/parser.rs:125-131`, and represented in the AST and printer in `src/ast.rs:98-101` and `src/printer.rs:20`. The tree-walking check is in `src/interpreter.rs:91-95`. For the bytecode path, the compiler emits `Op::Assert` in `src/compiler.rs:83-86`, the opcode is defined in `src/chunk.rs:47` and disassembled in `src/disassembler.rs:63`, and the VM checks it in `src/vm.rs:135-139`.

The tests cover false and nil failures in `tests/extension/assert_false.kobo:1-3` and `tests/extension/assert_nil.kobo:1`, successful values in `tests/extension/assert_success.kobo:1-4`, exactly-once evaluation and block-local access in `tests/extension/assert_evaluates_once.kobo:1-11`, and parser recovery in `tests/extension/assert_recovery.kobo:1-3`.

In the bytecode path, the extra coordination is that an assertion needs an opcode as well as a compiler case and a VM case; the disassembler also needs to recognize the opcode. The tree walker can check the evaluated value directly, but the VM must preserve the same failure behavior through its instruction dispatch. The extension documentation is in `docs/extension-assert.md:1-9`. The extension tests first covered three runtime cases; adding exactly-once evaluation and block-local access made four, and the parser-recovery test brings the suite to five.

The parser-recovery test exposed a real CA3 issue: `synchronise` skipped an `assert` statement after an earlier parse error, so the malformed assertion's own diagnostic was missed. The failing regression was committed in `7ddf4ca`; at that point, `src/parser.rs:448` ended the recovery list with `| TokenType::Return => return,`. The test failed because the second expected error was absent. In fix commit `0e8831d`, `src/parser.rs:448-449` became `| TokenType::Return` followed by `| TokenType::Assert => return,`. The regression now passes on both engines.

---

# CA3 Progress Notes

## Resolver and Interpreter

The resolver and tree-walking interpreter are complete. The resolver checks local variables from the innermost scope outward, while non-local variables are left for runtime global lookup.

The interpreter also supports short-circuit evaluation for `and` and `or`, returning operands rather than booleans. This ensures that expressions produce the expected values while avoiding unnecessary evaluation of the right operand.

All 29 Phase 3 tests and the three initial assertion tests passed on the interpreter. Adding an exactly-once evaluation and block-local test expanded the assertion suite to four; the parser-recovery regression test brings it to five.

## Bytecode Compiler

The compiler translates statements and expressions into bytecode. It uses the local-variable slots assigned by the resolver (`src/compiler.rs:159`), rather than searching for variable names again.

The `patch` function fills in jump destinations for branches and loops (`src/compiler.rs:289`), while block cleanup emits a `Pop` for each local variable (`src/compiler.rs:283`).

This makes sure that local variables are removed from the stack when their blocks end.

## Virtual Machine

The VM executes compiled chunks using a value stack. The dispatch loop in `src/vm.rs:47` processes instructions, while `call` in `src/vm.rs:163` sets up function frames.

Failed assertions are also handled through the VM's runtime-error mechanism (`src/vm.rs:135`).

At this stage, the published phase tests and assertion extension tests pass on both engines.

## Assertion Edge Case

The assertion tests first covered three basic success and failure cases. An exactly-once evaluation test and block-local assertion were then added; the suite had four tests at that point. A separate parser-recovery regression test now brings the suite to five.

These tests help ensure that assertions do not accidentally evaluate expressions multiple times and that they work correctly inside local scopes.

The parser-recovery regression exposed that `synchronise` did not recognize `assert` as a statement start. After an earlier parse error, it skipped the malformed assertion and missed its diagnostic. Adding `TokenType::Assert` to the recovery keywords fixes that case; all five extension tests now pass on both engines.