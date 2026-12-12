use anyhow::{Context, Result};
use clap::Parser;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(name = "factorio-mod-downloader", about = "Download Factorio mods and their dependencies")]
struct Cli {
    /// Mod URLs, mod IDs, or paths to text files listing them
    #[arg(value_name = "INPUT")]
    inputs: Vec<String>,

    #[arg(short, long, default_value = "./mods")]
    output: PathBuf,

    /// Download optional dependencies of the explicitly provided inputs
    #[arg(long = "all-optionals", alias = "all")]
    all_optionals: bool,

    /// Skip conflict checks between mods
    #[arg(long)]
    allow_conflict: bool,
}

#[derive(Deserialize, Debug)]
struct ModInfo {
    name: String,
    releases: Vec<Release>,
}

#[derive(Deserialize, Debug, Clone)]
struct Release {
    version: String,
    file_name: String,
    info_json: InfoJson,
}

#[derive(Deserialize, Debug, Clone, Default)]
struct InfoJson {
    dependencies: Option<Vec<String>>,
    factorio_version: Option<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    fs::create_dir_all(&cli.output)
        .with_context(|| format!("creating output dir {}", cli.output.display()))?;

    let mut mod_ids: Vec<(String, String)> = Vec::new();
    for input in &cli.inputs {
        let path = Path::new(input);
        if path.is_file() {
            let content = fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            let trimmed = content.trim();
            if trimmed.starts_with('[') {
                if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
                    for item in arr {
                        mod_ids.push(parse_input(&item));
                    }
                } else {
                    for line in content.lines() {
                        let line = line.trim();
                        if line.is_empty() || line.starts_with('#') {
                            continue;
                        }
                        mod_ids.push(parse_input(line));
                    }
                }
            } else if trimmed.starts_with('{') {
                #[derive(serde::Deserialize)]
                struct ModEntry { name: String, enabled: Option<bool>, version: Option<String> }
                #[derive(serde::Deserialize)]
                struct ModList { mods: Vec<ModEntry> }
                if let Ok(list) = serde_json::from_str::<ModList>(trimmed) {
                    for m in list.mods {
                        if m.enabled.unwrap_or(true) {
                            let id = parse_mod_id(&m.name);
                            if !id.is_empty() && id != "base" && id != "core" {
                                let v = m.version.clone().unwrap_or_default();
                                let constraint = if v.is_empty() || v.starts_with(|c: char| matches!(c, '>'|'<'|'='|'~')) {
                                    v
                                } else {
                                    format!("={}", v)
                                };
                                mod_ids.push((id, constraint));
                            }
                        }
                    }
                } else {
                    for line in content.lines() {
                        let line = line.trim();
                        if line.is_empty() || line.starts_with('#') {
                            continue;
                        }
                        mod_ids.push(parse_input(line));
                    }
                }
            } else {
                for line in content.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                        mod_ids.push(parse_input(line));
                }
            }
        } else {
            mod_ids.push(parse_input(input));
        }
    }

    let dlc = ["quality", "space-age", "elevated-rails", "recycler"];
    mod_ids.retain(|(id, _)| {
        let n = id.as_str();
        n != "base" && n != "core" && n != "base-graphics" && !dlc.contains(&n)
    });

    if mod_ids.is_empty() {
        println!("No mods specified. Usage: factorio-mod-downloader <url|id|file> [...] [--output DIR]");
        return Ok(());
    }

    let mut visited: HashSet<String> = HashSet::new();
    let mut resolved: HashMap<String, (Release, Vec<String>, String)> = HashMap::new();
    let mut queue: Vec<(String, String, bool)> = mod_ids.into_iter().map(|(id, c)| (id, c, true)).collect();

    while let Some((mod_id, constraint, include_optionals)) = queue.pop() {
        if visited.contains(&mod_id) {
            continue;
        }
        println!("\n==> Resolving {}", mod_id);
        let info = match fetch_modinfo(&mod_id) {
            Ok(i) => i,
            Err(e) => {
                println!("  Failed to resolve {}: {}", mod_id, e);
                visited.insert(mod_id);
                continue;
            }
        };
        let latest_version = info.releases.iter().map(|r| r.version.clone()).max_by(|a,b| version_cmp(a,b)).unwrap_or_default();
        let release = match select_release(&info, &constraint) {
            Some(r) => r,
            None => {
                println!("  No release satisfying constraint '{}' for {}, skipping.", constraint, mod_id);
                visited.insert(mod_id);
                continue;
            }
        };

        if let Some(fv) = &release.info_json.factorio_version {
            if fv.starts_with("1.") {
                println!(
                    "  Warning: {} {} targets Factorio {} (older game version).",
                    info.name, release.version, fv
                );
            }
        }

        let deps = release.info_json.dependencies.clone().unwrap_or_default();
        visited.insert(info.name.clone());
        resolved.insert(info.name.clone(), (release, deps.clone(), latest_version));

        for dep in &deps {
            let dep = dep.trim();
            if dep.is_empty() {
                continue;
            }
            let first = dep.chars().next().unwrap_or(' ');
            let is_incompatible = first == '!';
            if is_incompatible {
                continue;
            }
            let optional = dep.contains('?')
                || dep.contains('(')
                || matches!(first, '+' | '~' | '?');
            if optional && !(cli.all_optionals && include_optionals) {
                continue;
            }
            let (dep_name, dep_constraint) = parse_dependency(dep);
            if dep_name.is_empty() {
                continue;
            }
            if dep_name == "base" || dep_name == "core" || dep_name == "base-graphics" {
                continue;
            }
            if dep_name == "quality" || dep_name == "space-age" || dep_name == "elevated-rails" || dep_name == "recycler" {
                continue;
            }
            if visited.contains(&dep_name) || resolved.contains_key(&dep_name) {
                continue;
            }
            queue.push((dep_name, dep_constraint, false));
        }
    }

    if !cli.allow_conflict {
        let names: HashSet<String> = resolved.keys().cloned().collect();
        let mut conflicts: Vec<String> = Vec::new();
        for (name, (_rel, deps, _latest)) in &resolved {
            for dep in deps {
                let dep = dep.trim();
                if !dep.starts_with('!') {
                    continue;
                }
                let (dep_name, _) = parse_dependency(dep);
                if names.contains(&dep_name) {
                    conflicts.push(format!("{} is incompatible with {}", name, dep_name));
                }
            }
        }
        if !conflicts.is_empty() {
            println!("\nConflict(s) detected:");
            for c in &conflicts {
                println!("  - {}", c);
            }
            println!("\nAborting. Use --allow-conflict to skip this check.");
            return Ok(());
        }
    }

    let mut downloaded: HashSet<String> = HashSet::new();
    let mut dlc_requires: Vec<(String, String)> = Vec::new();
    let mut version_warnings: Vec<String> = Vec::new();
    for (name, (release, deps, latest)) in &resolved {
        download_mod(name, &release.version, &release.file_name, &cli.output)?;
        downloaded.insert(name.clone());
        if !latest.is_empty() && *latest != release.version {
            version_warnings.push(format!("{} {} is not the latest (latest: {})", name, release.version, latest));
        }
        for dep in deps {
            let (dep_name, _) = parse_dependency(dep);
            if dep_name == "quality" || dep_name == "space-age" || dep_name == "elevated-rails" || dep_name == "recycler" {
                let optional = dep.contains('?') || dep.contains('(');
                if !optional {
                    dlc_requires.push((name.clone(), dep_name));
                }
            }
        }
    }

    if !version_warnings.is_empty() {
        println!("\nVersion warnings:");
        for w in &version_warnings {
            println!("  {}", w);
        }
    }

    if !dlc_requires.is_empty() {
        println!("\nDLC requirements:");
        for (mod_name, dlc) in &dlc_requires {
            println!("  {} requires {}", mod_name, dlc);
        }
    }

    println!("\nDone. Downloaded {} mod(s) to {}", downloaded.len(), cli.output.display());
    Ok(())
}

fn parse_mod_id(input: &str) -> String {
    let input = input.trim();
    if let Some(pos) = input.find("/mod/") {
        let rest = &input[pos + 5..];
        let name = rest.split(&['/', '?', '#'][..]).next().unwrap_or(rest);
        if !name.is_empty() {
            return name.to_string();
        }
    }
    if let Some(pos) = input.find("id=") {
        let rest = &input[pos + 3..];
        let name = rest.split(&['&', '#'][..]).next().unwrap_or(rest);
        if !name.is_empty() {
            return name.to_string();
        }
    }
    input.to_string()
}

fn parse_input(input: &str) -> (String, String) {
    let input = input.trim();
    let (base, ver) = if let Some(pos) = input.rfind('@') {
        (&input[..pos], Some(&input[pos + 1..]))
    } else {
        (input, None)
    };
    let id = parse_mod_id(base);
    let constraint = match ver {
        Some(v) if !v.trim().is_empty() => {
            let v = v.trim();
            if v.starts_with(|c: char| matches!(c, '>' | '<' | '=' | '~')) {
                v.to_string()
            } else {
                format!("={}", v)
            }
        }
        _ => String::new(),
    };
    (id, constraint)
}

fn fetch_modinfo(mod_id: &str) -> Result<ModInfo> {
    let url = format!(
        "https://re146.dev/factorio/mods/modinfo?rand=0&id={}",
        mod_id
    );
    let resp = ureq::get(&url)
        .call()
        .with_context(|| format!("fetching modinfo for {}", mod_id))?;
    let body = resp.into_body().read_to_string().context("reading response body")?;
    let info: ModInfo = serde_json::from_str(&body)
        .with_context(|| format!("parsing modinfo for {}", mod_id))?;
    Ok(info)
}

fn select_release(info: &ModInfo, constraint: &str) -> Option<Release> {
    let mut candidates: Vec<&Release> = info
        .releases
        .iter()
        .filter(|r| satisfies(&r.version, constraint))
        .collect();
    candidates.sort_by(|a, b| version_cmp_desc(&a.version, &b.version));
    candidates.first().cloned().cloned()
}

fn download_mod(name: &str, version: &str, file_name: &str, output: &Path) -> Result<()> {
    let dest = output.join(file_name);
    if dest.exists() {
        println!("  Already present: {}", dest.display());
        return Ok(());
    }
    let url = format!("https://mods-storage.re146.dev/{}/{}.zip", name, version);
    println!("  Downloading {} {} -> {}", name, version, dest.display());
    let resp = ureq::get(&url)
        .call()
        .with_context(|| format!("downloading {}", url))?;
    let total: Option<u64> = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    let mut reader = resp.into_body().into_reader();
    let mut file = fs::File::create(&dest)
        .with_context(|| format!("creating {}", dest.display()))?;
    let mut buf = [0u8; 8192];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut buf).context("reading download stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("writing file")?;
        done += n as u64;
        if let Some(t) = total {
            let pct = (done as f64 / t as f64 * 100.0) as u64;
            print!("\r  {} {}% ({}/{} bytes)", name, pct, done, t);
            std::io::stdout().flush().ok();
        }
    }
    if total.is_some() {
        println!();
    }
    file.flush()?;
    Ok(())
}

fn parse_dependency(dep: &str) -> (String, String) {
    let dep = dep.trim().trim_start_matches(|c| {
        matches!(c, '?' | '+' | '~' | '!' | '(' | ')')
    });
    let mut parts: Vec<&str> = dep.split_whitespace().collect();
    while let Some(first) = parts.first() {
        let t = first.trim_matches(|c| matches!(c, '?' | '+' | '~' | '!' | '(' | ')'));
        if t.is_empty() {
            parts.remove(0);
        } else {
            break;
        }
    }
    if parts.is_empty() {
        return (String::new(), String::new());
    }
    let name = parts
        .remove(0)
        .trim_matches(|c| matches!(c, '?' | '+' | '~' | '!' | '(' | ')'))
        .to_string();
    let constraint = parts.join(" ").replace('(', "").replace(')', "");
    (name, constraint.trim().to_string())
}

fn satisfies(version: &str, constraint: &str) -> bool {
    let c = constraint.trim();
    if c.is_empty() {
        return true;
    }
    let c = c.replace(' ', "");
    let ops = [">=", "<=", ">", "<", "=", "~"];
    for op in ops {
        if let Some(rest) = c.strip_prefix(op) {
            let target = rest.trim();
            if target.is_empty() {
                return true;
            }
            let ord = version_cmp(version, target);
            return match op {
                ">=" => ord != std::cmp::Ordering::Less,
                "<=" => ord != std::cmp::Ordering::Greater,
                ">" => ord == std::cmp::Ordering::Greater,
                "<" => ord == std::cmp::Ordering::Less,
                "=" => ord == std::cmp::Ordering::Equal,
                "~" => {
                    let v: Vec<&str> = version.split('.').collect();
                    let t: Vec<&str> = target.split('.').collect();
                    v.get(0) == t.get(0) && v.get(1) == t.get(1) && ord != std::cmp::Ordering::Less
                }
                _ => true,
            };
        }
    }
    version_cmp(version, &c) != std::cmp::Ordering::Less
}

fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let pa = parse_version(a);
    let pb = parse_version(b);
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => {}
            o => return o,
        }
    }
    std::cmp::Ordering::Equal
}

fn version_cmp_desc(a: &str, b: &str) -> std::cmp::Ordering {
    version_cmp(b, a)
}

fn parse_version(s: &str) -> Vec<u64> {
    s.trim()
        .split('.')
        .map(|p| {
            let num: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            num.parse().unwrap_or(0)
        })
        .collect()
}