# Contributing

Bug reports, ideas and questions are welcome as issues, in English. Search first: if someone already asked for
the same thing, add a 👍 there instead of opening a new issue.

## Pull requests

gloof does not accept pull requests. It is a one-person project, developed first for the use of its
author, who wants to understand and test every line of it. You are free to fork it under the terms of
the [license](LICENSE) and of the [name and logo](TRADEMARK.md).

If you found the cause of a bug in the code, say where in the issue: that is often most of the fix.

## Reporting a bug

Give the version of gloof (Settings › System › About), your version of Windows, the number of screens
and their scale, and the steps to reproduce. After a crash, gloof offers a report that you can save.
Read it before you attach it: an issue is public.

Security problems go through [SECURITY.md](SECURITY.md), not through a public issue.

## Working on a fork

- `dev-run.ps1` builds and starts the checkout.
- `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`, from the
  root and from `crates/loof-gpui-host`, which is a workspace of its own.
- A change to GPUI is a patch in `third_party/gpui`, never an edit of the generated sources.
- Code, comments, log messages and commits are in English.
