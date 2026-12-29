//! Collect notices for the selected targets, not build or test dependencies.
#![forbid(unsafe_code)]

use serde_json::Value;
use std::{collections::BTreeSet, env, fs, path::Path, process::Command};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn dependencies(resolve: &Value) -> Result<BTreeSet<&str>> {
    let root = resolve["root"].as_str().ok_or("no root package")?;
    let nodes = resolve["nodes"].as_array().ok_or("no dependency graph")?;
    let mut used = BTreeSet::new();
    let mut waiting = vec![root];
    while let Some(id) = waiting.pop() {
        if !used.insert(id) {
            continue;
        }
        let node = nodes
            .iter()
            .find(|n| n["id"] == id)
            .ok_or("missing dependency")?;
        for dep in node["deps"].as_array().ok_or("no dependency list")? {
            if dep["dep_kinds"]
                .as_array()
                .ok_or("no dependency kind")?
                .iter()
                .any(|k| k["kind"].is_null())
            {
                waiting.push(dep["pkg"].as_str().ok_or("missing package ID")?);
            }
        }
    }
    used.remove(root);
    Ok(used)
}

fn notice(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_uppercase();
    [
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "COPYRIGHT",
        "UNLICENSE",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn main() -> Result<()> {
    let output = Command::new("cargo")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .args(["metadata", "--locked", "--format-version", "1"])
        .args(
            env::args()
                .skip(1)
                .map(|target| format!("--filter-platform={target}")),
        )
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let data: Value = serde_json::from_slice(&output.stdout)?;
    let used = dependencies(&data["resolve"])?;
    let mut packages: Vec<_> = data["packages"]
        .as_array()
        .ok_or("no package list")?
        .iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| used.contains(id)))
        .collect();
    if packages.len() != used.len() || packages.is_empty() {
        return Err("incomplete package list".into());
    }
    packages.sort_by_key(|p| (p["name"].as_str(), p["version"].as_str()));
    let mut texts: Vec<(String, Vec<String>)> = Vec::new();
    println!(
        "yhfolio contains these open-source packages. Each keeps its own licence; the texts follow the list.\n"
    );
    for p in packages {
        let field = |key: &str| p[key].as_str().unwrap_or_default();
        let name = format!("{} {}", field("name"), field("version"));
        println!("{name}  ({})  {}", field("license"), field("repository"));
        let dir = Path::new(field("manifest_path"))
            .parent()
            .ok_or("missing package directory")?;
        let mut files = Vec::new();
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path.is_file() && notice(&path) {
                files.push(path);
            }
        }
        files.sort();
        if field("name") == "aws-lc-sys" {
            files.extend([
                dir.join("aws-lc/LICENSE"),
                dir.join("aws-lc/third_party/fiat/LICENSE"),
            ]);
        }
        if files.is_empty() {
            return Err(format!("Missing licence text: {name}").into());
        }
        for path in files {
            let text = fs::read_to_string(path)?.replace("\r\n", "\n");
            let text = text.trim();
            if let Some((_, names)) = texts.iter_mut().find(|(other, _)| other == text) {
                names.push(name.clone());
            } else {
                texts.push((text.to_owned(), vec![name.clone()]));
            }
        }
    }
    for (text, names) in texts {
        println!("\n{}\n{}\n\n{text}", "=".repeat(100), names.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_runtime_dependencies_including_transitive_and_mixed_kinds() -> Result<()> {
        let graph = json!({"root":"app", "nodes":[
            {"id":"app", "deps":[
                {"pkg":"lib", "dep_kinds":[{"kind":"dev"},{"kind":null}]},
                {"pkg":"test", "dep_kinds":[{"kind":"dev"}]},
                {"pkg":"tool", "dep_kinds":[{"kind":"build"}]}
            ]},
            {"id":"lib", "deps":[{"pkg":"child", "dep_kinds":[{"kind":null}]}]},
            {"id":"child", "deps":[]}
        ]});
        assert_eq!(dependencies(&graph)?, BTreeSet::from(["child", "lib"]));
        assert!(notice(Path::new("LICENCE-APACHE")));
        assert!(!notice(Path::new("readme.md")));
        Ok(())
    }
}
