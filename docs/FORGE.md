# Forge: the IDE

Decision (2026-12-08, owner): **the IDE lives in the Mac app. No Zed fork.** Terminal first; the editor is for reading,
small edits and jumping from compiler errors.

What exists: a project workspace in Files (tree, tabs, VM language servers, quick open and content search in cmd+K),
environment buttons per project (Rust, Node, Python, Go, CMake, Meson, Make, Maven, Gradle, Zig, Nix) that run in a
visible terminal, cmd-click on `file:line` in a terminal, and the Tasks screen for git.

Next, in this order, only if the owner misses it: project search with replace (asks before writing), rename and
go-to-definition keys, a diagnostics list. Not planned: debugger, devcontainers, a fork of another editor.

"Open project in Zed" in cmd+K stays as an optional shortcut for anyone who has Zed; Bramble does not depend on it.
