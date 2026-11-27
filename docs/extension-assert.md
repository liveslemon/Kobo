# `assert` extension

This Kobo implementation adds the statement `assert(expression);`. It evaluates the
expression once; truthy values continue execution without output, while `false` and `nil`
stop execution with `[line N] Runtime error: Assertion failed.` The reported line is the
line containing `assert`.

The check is implemented in both the tree-walking interpreter and the bytecode VM.
`tests/extension/` exercises successful assertions and failures for both false and nil.
