//! What a project needs, read from the file names in its root. Suggestions only: nothing runs until the human clicks.

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Env {
    pub name: &'static str,
    /// (label, shell script) pairs, first one is the setup step.
    pub tasks: Vec<(&'static str, &'static str)>,
}

/// `root` is the list of names directly inside the project folder.
pub fn detect(root: &[String]) -> Vec<Env> {
    let has = |n: &str| root.iter().any(|f| f == n);
    let mut v = Vec::new();
    if has("Cargo.toml") {
        v.push(Env { name: "Rust", tasks: vec![("fetch", "cargo fetch"), ("build", "cargo build"), ("test", "cargo test")] });
    }
    if has("package.json") {
        let install = if has("pnpm-lock.yaml") { "pnpm install" } else if has("yarn.lock") { "yarn" } else { "npm install" };
        v.push(Env { name: "Node", tasks: vec![("install", install), ("dev", "npm run dev"), ("test", "npm test")] });
    }
    if has("pyproject.toml") || has("requirements.txt") {
        let setup = if has("requirements.txt") {
            "python3 -m venv .venv && . .venv/bin/activate && pip install -r requirements.txt"
        } else {
            "python3 -m venv .venv && . .venv/bin/activate && pip install -e ."
        };
        v.push(Env { name: "Python", tasks: vec![("venv", setup), ("test", ". .venv/bin/activate && python -m pytest")] });
    }
    if has("go.mod") {
        v.push(Env { name: "Go", tasks: vec![("download", "go mod download"), ("build", "go build ./..."), ("test", "go test ./...")] });
    }
    if has("CMakeLists.txt") {
        v.push(Env { name: "C/C++", tasks: vec![("configure", "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON"), ("build", "cmake --build build -j"), ("test", "ctest --test-dir build --output-on-failure")] });
    } else if has("meson.build") {
        v.push(Env { name: "C/C++", tasks: vec![("setup", "meson setup build"), ("build", "meson compile -C build"), ("test", "meson test -C build")] });
    } else if has("Makefile") || has("makefile") || has("GNUmakefile") {
        v.push(Env { name: "Make", tasks: vec![("build", "make -j"), ("test", "make test"), ("clean", "make clean")] });
    }
    if has("pom.xml") {
        v.push(Env { name: "Java", tasks: vec![("build", "mvn -q package"), ("test", "mvn -q test")] });
    } else if has("build.gradle") || has("build.gradle.kts") {
        v.push(Env { name: "Java", tasks: vec![("build", "./gradlew build"), ("test", "./gradlew test")] });
    }
    if has("build.zig") {
        v.push(Env { name: "Zig", tasks: vec![("build", "zig build"), ("test", "zig build test")] });
    }
    if has("flake.nix") {
        v.push(Env { name: "Nix", tasks: vec![("shell", "nix develop")] });
    }
    if has("mise.toml") || has(".tool-versions") {
        v.push(Env { name: "Tools", tasks: vec![("install", "mise install")] });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::detect;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_the_root() {
        let e = detect(&names(&["Cargo.toml", "package.json", "pnpm-lock.yaml", "README.md"]));
        assert_eq!(e.iter().map(|e| e.name).collect::<Vec<_>>(), ["Rust", "Node"]);
        assert_eq!(e[1].tasks[0].1, "pnpm install");
        assert!(detect(&names(&["README.md"])).is_empty());
    }
}
