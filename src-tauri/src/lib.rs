use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write, BufRead, BufReader};
use sha1::{Digest, Sha1};
use sha2::Sha512;
use zip::ZipArchive;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
struct PrismInstance { id: String, name: String }
#[derive(Debug, Clone, Serialize)]
struct ModFile { filename: String, display_name: String, enabled: bool, size_bytes: u64 }

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "Could not determine the home directory.".to_string())
}
fn prism_data_dir() -> Result<PathBuf, String> {
    let home = home_dir()?;
    let flatpak = home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher");
    if flatpak.exists() { return Ok(flatpak); }
    Ok(home.join(".local/share/PrismLauncher"))
}
fn app_log_path() -> Result<PathBuf, String> { Ok(home_dir()?.join(".local/state/nova/logs/nova.log")) }
fn append_log(level: &str, message: &str) {
    if let Ok(path) = app_log_path() {
        if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let safe_message = message.replace('\n', " ").replace('\r', " ");
            let _ = writeln!(file, "[{stamp}] [{level}] {safe_message}");
        }
    }
}
fn safe_instance_dir(id: &str) -> Result<PathBuf, String> {
    let mut components = Path::new(id).components();
    let safe = matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    if !safe || id.trim().is_empty() { return Err("Invalid Prism instance ID.".into()); }
    let path = prism_data_dir()?.join("instances").join(id);
    if !path.is_dir() { return Err(format!("Prism profile '{id}' was not found.")); }
    Ok(path)
}
fn read_instance_name(instance_dir: &Path, fallback: &str) -> String {
    let Ok(contents) = fs::read_to_string(instance_dir.join("instance.cfg")) else { return fallback.to_string(); };
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("name=") { let name = value.trim().trim_matches('"'); if !name.is_empty() { return name.to_string(); } }
    }
    fallback.to_string()
}
fn fetch_text(url: &str) -> Result<String, String> {
    let output = Command::new("curl").args(["-fsSL", "--connect-timeout", "8", "--max-time", "25", url]).output()
        .map_err(|e| format!("Could not run curl to retrieve launcher metadata: {e}"))?;
    if !output.status.success() { return Err(format!("Metadata request failed: {}", String::from_utf8_lossy(&output.stderr).trim())); }
    String::from_utf8(output.stdout).map_err(|e| format!("Metadata response was not UTF-8: {e}"))
}
fn valid_version(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')) && value.chars().any(|c| c.is_ascii_digit())
}

#[tauri::command]
fn get_prism_instances() -> Result<Vec<PrismInstance>, String> {
    let dir = prism_data_dir()?.join("instances");
    let entries = fs::read_dir(&dir).map_err(|e| format!("Cannot read Prism profiles at {}: {e}", dir.display()))?;
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read profile entry: {e}"))?;
        let path = entry.path();
        if !path.is_dir() || !path.join("instance.cfg").is_file() { continue; }
        let Some(id) = path.file_name().and_then(|v| v.to_str()).map(str::to_string) else { continue; };
        result.push(PrismInstance { name: read_instance_name(&path, &id), id });
    }
    result.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(result)
}

#[tauri::command]
fn launch_prism_instance(id: String) -> Result<(), String> {
    safe_instance_dir(&id)?;
    const APP_ID: &str = "org.prismlauncher.PrismLauncher";
    let mut child = Command::new("flatpak")
        .args(["run", APP_ID, "--launch", id.as_str()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start Prism Launcher: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    append_log("INFO", &format!("Started Prism CLI for instance {id}"));
    std::thread::spawn(move || {
        let out_thread = stdout.map(|stream| std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().flatten() { append_log("INFO", &format!("Prism: {line}")); }
        }));
        let err_thread = stderr.map(|stream| std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().flatten() { append_log("WARN", &format!("Prism: {line}")); }
        }));
        match child.wait() {
            Ok(status) => append_log("INFO", &format!("Prism process exited with {status}")),
            Err(error) => append_log("ERROR", &format!("Could not wait for Prism process: {error}")),
        }
        if let Some(handle) = out_thread { let _ = handle.join(); }
        if let Some(handle) = err_thread { let _ = handle.join(); }
    });
    Ok(())
}


fn set_ini_general_value(contents: &str, key: &str, value: &str) -> String {
    let lines: Vec<&str> = contents.lines().collect();
    let mut output: Vec<String> = Vec::new();
    let mut in_general = false;
    let mut found_section = false;
    let mut replaced = false;
    for line in &lines {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_general && !replaced {
                output.push(format!("{key}={value}"));
                replaced = true;
            }
            in_general = trimmed.eq_ignore_ascii_case("[General]");
            if in_general { found_section = true; }
            output.push((*line).to_string());
            continue;
        }
        if in_general && trimmed.split_once('=').map(|(k, _)| k.trim().eq_ignore_ascii_case(key)).unwrap_or(false) {
            output.push(format!("{key}={value}"));
            replaced = true;
        } else {
            output.push((*line).to_string());
        }
    }
    if in_general && !replaced { output.push(format!("{key}={value}")); replaced = true; }
    if !found_section {
        output.push("[General]".to_string());
        output.push(format!("{key}={value}"));
    } else if !replaced {
        output.push(format!("{key}={value}"));
    }
    output.join("\n") + "\n"
}


#[tauri::command]
fn rename_prism_instance(instance_id: String, name: String) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() || clean.len() > 48 || clean.chars().any(|c| c.is_control() || c == '=') { return Err("Profile name must be 1–48 characters and cannot contain control characters or '='.".into()); }
    let instance = safe_instance_dir(&instance_id)?;
    let config = instance.join("instance.cfg");
    let original = fs::read_to_string(&config).map_err(|e| format!("Could not read profile config: {e}"))?;
    let safe_name = clean.replace('\\', " ");
    let updated = set_ini_general_value(&original, "name", &safe_name);
    fs::write(&config, updated).map_err(|e| format!("Could not save profile name: {e}"))?;
    append_log("INFO", &format!("Renamed Prism profile {instance_id} to '{safe_name}'"));
    Ok(format!("Profile renamed to '{safe_name}'."))
}

#[tauri::command]
fn open_prism_instance_folder(instance_id: String) -> Result<(), String> {
    let instance = safe_instance_dir(&instance_id)?;
    Command::new("xdg-open").arg(&instance).spawn().map(|_| ()).map_err(|e| format!("Could not open profile folder: {e}"))
}

#[tauri::command]
fn configure_prism_auto_close() -> Result<String, String> {
    let config = prism_data_dir()?.join("prismlauncher.cfg");
    let original = fs::read_to_string(&config)
        .map_err(|e| format!("Could not read Prism settings at {}: {e}", config.display()))?;
    let updated = set_ini_general_value(&original, "CloseAfterLaunch", "true");
    let updated = set_ini_general_value(&updated, "QuitAfterGameStop", "true");
    if updated == original { return Ok("Prism already uses the seamless close-after-launch settings.".into()); }
    let backup_dir = home_dir()?.join(".local/state/nova/backups");
    fs::create_dir_all(&backup_dir).map_err(|e| format!("Could not create NOVA backup folder: {e}"))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let backup = backup_dir.join(format!("prismlauncher-{stamp}.cfg.bak"));
    fs::copy(&config, &backup).map_err(|e| format!("Could not back up Prism settings: {e}"))?;
    fs::write(&config, updated).map_err(|e| format!("Could not update Prism settings: {e}"))?;
    append_log("INFO", &format!("Enabled Prism close-after-launch settings; backup at {}", backup.display()));
    Ok(format!("Enabled Prism's built-in close-after-launch options. Backup: {}", backup.display()))
}

#[tauri::command]
fn get_minecraft_versions() -> Result<Vec<String>, String> {
    let text = fetch_text("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Minecraft version manifest: {e}"))?;
    let versions = data["versions"].as_array().ok_or_else(|| "Minecraft version list was missing.".to_string())?;
    let result: Vec<String> = versions.iter().filter(|v| v["type"].as_str() == Some("release"))
        .filter_map(|v| v["id"].as_str().map(str::to_string)).take(120).collect();
    if result.is_empty() { return Err("No Minecraft releases were returned.".into()); }
    Ok(result)
}

fn xml_versions(xml: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        rest = &rest[start + 9..];
        if let Some(end) = rest.find("</version>") {
            let value = rest[..end].trim();
            if !value.is_empty() { values.push(value.to_string()); }
            rest = &rest[end + 10..];
        } else { break; }
    }
    values
}

fn prism_component_versions(uid: &str, minecraft_version: &str) -> Result<Vec<String>, String> {
    let url = format!("https://meta.prismlauncher.org/v1/{uid}/index.json");
    let text = fetch_text(&url)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Prism {uid} metadata: {e}"))?;
    let versions = data["versions"].as_array().ok_or_else(|| format!("Prism metadata for {uid} has no versions list."))?;
    let mut result = Vec::new();
    for item in versions {
        let compatible = item["requires"].as_array().map(|requirements| requirements.iter().any(|requirement| {
            requirement["uid"].as_str() == Some("net.minecraft")
                && requirement["equals"].as_str() == Some(minecraft_version)
        })).unwrap_or(false);
        if compatible {
            if let Some(version) = item["version"].as_str() { result.push(version.to_string()); }
        }
    }
    Ok(result)
}

#[tauri::command]
fn get_loader_versions(loader: String, minecraft_version: String) -> Result<Vec<String>, String> {
    if !valid_version(&minecraft_version) { return Err("Invalid Minecraft version.".into()); }
    let kind = loader.to_lowercase();
    let (mut result, reverse) = match kind.as_str() {
        "fabric" => {
            let url = format!("https://meta.fabricmc.net/v2/versions/loader/{minecraft_version}");
            let text = fetch_text(&url)?;
            let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Fabric metadata: {e}"))?;
            let list = data.as_array().ok_or_else(|| "Fabric metadata did not contain a version list.".to_string())?;
            (list.iter().filter_map(|v| v["loader"]["version"].as_str().map(str::to_string)).collect(), false)
        }
        "quilt" => {
            let url = format!("https://meta.quiltmc.org/v3/versions/loader/{minecraft_version}");
            let text = fetch_text(&url)?;
            let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Quilt metadata: {e}"))?;
            let list = data.as_array().ok_or_else(|| "Quilt metadata did not contain a version list.".to_string())?;
            (list.iter().filter_map(|v| v["loader"]["version"].as_str().map(str::to_string)).collect(), false)
        }
        "forge" => {
            if let Ok(versions) = prism_component_versions("net.minecraftforge", &minecraft_version) {
                if !versions.is_empty() { (versions, false) }
                else {
                    let xml = fetch_text("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
                    (xml_versions(&xml).into_iter().filter_map(|v| v.strip_prefix(&format!("{minecraft_version}-")).map(str::to_string)).collect(), true)
                }
            } else {
                let xml = fetch_text("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
                (xml_versions(&xml).into_iter().filter_map(|v| v.strip_prefix(&format!("{minecraft_version}-")).map(str::to_string)).collect(), true)
            }
        }
        "neoforge" => (prism_component_versions("net.neoforged", &minecraft_version)?, false),
        _ => return Err(format!("Unsupported mod loader: {loader}")),
    };
    if reverse { result.reverse(); }
    result.dedup();
    result.truncate(80);
    Ok(result)
}

#[tauri::command]
fn create_prism_profile(name: String, minecraft_version: String, loader: String, loader_version: String) -> Result<String, String> {
    let clean_name = name.trim();
    if clean_name.is_empty() || clean_name.len() > 48 || clean_name.chars().any(|c| matches!(c, '\n' | '\r' | '\0')) {
        return Err("Profile name must be 1–48 characters and cannot contain line breaks.".into());
    }
    if !valid_version(&minecraft_version) { return Err("Choose a valid Minecraft release.".into()); }
    let kind = loader.to_lowercase();
    let component_uid = match kind.as_str() { "vanilla" => None, "fabric" => Some("net.fabricmc.fabric-loader"), "forge" => Some("net.minecraftforge"), "neoforge" => Some("net.neoforged"), "quilt" => Some("org.quiltmc.quilt-loader"), _ => return Err("Unsupported mod loader selected.".into()) };
    if component_uid.is_some() && !valid_version(&loader_version) { return Err("Choose a compatible mod-loader version.".into()); }
    if kind == "forge" && !valid_version(&loader_version) { return Err("Choose a compatible Forge build.".into()); }

    let instances_dir = prism_data_dir()?.join("instances");
    fs::create_dir_all(&instances_dir).map_err(|e| format!("Cannot access Prism instances: {e}"))?;
    let mut base_id: String = clean_name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else if c.is_whitespace() || c == '-' || c == '_' { '-' } else { '-' }).collect();
    while base_id.contains("--") { base_id = base_id.replace("--", "-"); }
    let base_id = base_id.trim_matches('-').to_string();
    let base_id = if base_id.is_empty() { "nova-profile".to_string() } else { base_id };
    let mut id = base_id.clone();
    let mut suffix = 2;
    while instances_dir.join(&id).exists() { id = format!("{base_id}-{suffix}"); suffix += 1; }

    let instance_dir = instances_dir.join(&id);
    fs::create_dir(&instance_dir).map_err(|e| format!("Could not create Prism instance directory: {e}"))?;
    let create_result = (|| -> Result<(), String> {
        let minecraft_dir = instance_dir.join("minecraft");
        for folder in ["mods", "saves", "logs", "resourcepacks", "shaderpacks", "screenshots", "config"] {
            fs::create_dir_all(minecraft_dir.join(folder)).map_err(|e| format!("Could not prepare {folder} folder: {e}"))?;
        }
        let cfg = format!("[General]\nConfigVersion=1.2\nInstanceType=OneSix\niconKey=default\nname={}\n", clean_name.replace('\\', " ").replace('=', "-"));
        fs::write(instance_dir.join("instance.cfg"), cfg).map_err(|e| format!("Could not write instance.cfg: {e}"))?;
        let mut components = vec![json!({"uid":"net.minecraft", "version":minecraft_version.clone(), "important":true})];
        if let Some(uid) = component_uid { components.push(json!({"uid":uid, "version":loader_version.clone(), "important":false})); }
        let manifest = json!({"formatVersion":1, "components":components});
        let manifest_text = serde_json::to_string_pretty(&manifest).map_err(|e| format!("Could not build instance manifest: {e}"))?;
        fs::write(instance_dir.join("mmc-pack.json"), manifest_text + "\n").map_err(|e| format!("Could not write mmc-pack.json: {e}"))?;
        Ok(())
    })();
    if let Err(error) = create_result { let _ = fs::remove_dir_all(&instance_dir); return Err(error); }
    append_log("INFO", &format!("Created Prism profile '{clean_name}' ({minecraft_version}, {kind} {loader_version}) as {id}"));
    Ok(format!("Created '{clean_name}' in your Prism library with Minecraft {minecraft_version} and {}.", if kind == "vanilla" { "Vanilla".to_string() } else { format!("{} {loader_version}", match kind.as_str() { "fabric"=>"Fabric", "forge"=>"Forge", "neoforge"=>"NeoForge", "quilt"=>"Quilt", _=>"Loader" }) }))
}

fn mods_dir_for(instance_dir: &Path) -> PathBuf {
    let current = instance_dir.join("minecraft/mods");
    let legacy = instance_dir.join(".minecraft/mods");
    if current.is_dir() { current } else if legacy.is_dir() { legacy } else { current }
}
fn display_mod_name(filename: &str) -> String {
    filename.strip_suffix(".disabled").unwrap_or(filename).strip_suffix(".jar").unwrap_or(filename).replace('_', " ").replace('-', " ")
}
#[derive(Debug, Clone, Serialize)]
struct ModrinthHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
}

fn instance_game_loader(instance_id: &str) -> Result<(String, String), String> {
    let instance = safe_instance_dir(instance_id)?;
    let manifest_path = instance.join("mmc-pack.json");
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Could not read the profile's mmc-pack.json: {e}"))?;
    let manifest: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("Could not parse the profile's component manifest: {e}"))?;
    let components = manifest["components"].as_array()
        .ok_or_else(|| "This profile has no Prism component list. Recreate it in NOVA or select another profile.".to_string())?;
    let mut game_version = None;
    let mut loader = "vanilla".to_string();
    for component in components {
        let uid = component["uid"].as_str().unwrap_or_default();
        let version = component["version"].as_str().unwrap_or_default();
        if uid == "net.minecraft" { game_version = Some(version.to_string()); }
        else if uid == "net.fabricmc.fabric-loader" { loader = "fabric".into(); }
        else if uid == "net.minecraftforge" { loader = "forge".into(); }
        else if uid == "net.neoforged" { loader = "neoforge".into(); }
        else if uid == "org.quiltmc.quilt-loader" { loader = "quilt".into(); }
    }
    let game_version = game_version.ok_or_else(|| "Could not determine the Minecraft version for this profile.".to_string())?;
    if loader == "vanilla" {
        return Err("This profile uses Vanilla. Create or select a Fabric, Forge, NeoForge or Quilt profile to install mods.".into());
    }
    Ok((game_version, loader))
}

fn modrinth_get(path: &str, params: &[(&str, String)]) -> Result<String, String> {
    let url = format!("https://api.modrinth.com/v2{path}");
    let mut command = Command::new("curl");
    command.args([
        "--fail", "--silent", "--show-error", "--location",
        "--connect-timeout", "10", "--max-time", "45",
        "--proto", "=https", "--proto-redir", "=https",
        "--user-agent", "NOVA/0.9.0 (desktop Minecraft content manager)",
        "--get",
    ]);
    for (key, value) in params {
        command.arg("--data-urlencode").arg(format!("{key}={value}"));
    }
    let output = command.arg(&url).output()
        .map_err(|e| format!("Could not run curl for Modrinth: {e}"))?;
    if !output.status.success() {
        return Err(format!("Modrinth request failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("Modrinth returned invalid UTF-8: {e}"))
}

fn valid_modrinth_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[tauri::command]
fn search_modrinth_mods(instance_id: String, query: String) -> Result<Vec<ModrinthHit>, String> {
    let (game_version, loader) = instance_game_loader(&instance_id)?;
    let query = query.trim();
    if query.len() > 100 { return Err("Search text is too long (maximum 100 characters).".into()); }
    let facets = json!([
        ["project_type:mod"],
        [format!("categories:{loader}")],
        [format!("versions:{game_version}")]
    ]).to_string();
    let mut params = vec![
        ("facets", facets),
        ("limit", "24".to_string()),
        ("index", "downloads".to_string()),
    ];
    if !query.is_empty() { params.push(("query", query.to_string())); }
    let text = modrinth_get("/search", &params)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Modrinth search results: {e}"))?;
    let hits = data["hits"].as_array().ok_or_else(|| "Modrinth returned no results list.".to_string())?;
    let mut result = Vec::new();
    for hit in hits {
        let Some(project_id) = hit["project_id"].as_str() else { continue; };
        let Some(title) = hit["title"].as_str() else { continue; };
        result.push(ModrinthHit {
            project_id: project_id.to_string(),
            slug: hit["slug"].as_str().unwrap_or_default().to_string(),
            title: title.to_string(),
            description: hit["description"].as_str().unwrap_or_default().to_string(),
            author: hit["author"].as_str().unwrap_or("Unknown author").to_string(),
            downloads: hit["downloads"].as_u64().unwrap_or(0),
        });
    }
    Ok(result)
}

fn compatible_project_version(project_id: &str, game_version: &str, loader: &str) -> Result<Value, String> {
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let loaders = json!([loader]).to_string();
    let game_versions = json!([game_version]).to_string();
    let params = vec![
        ("loaders", loaders),
        ("game_versions", game_versions),
        ("include_changelog", "false".to_string()),
    ];
    let text = modrinth_get(&format!("/project/{project_id}/version"), &params)?;
    let versions: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse compatible versions: {e}"))?;
    let versions = versions.as_array().ok_or_else(|| "Modrinth returned an invalid version list.".to_string())?;
    versions.iter().find(|v| v["version_type"].as_str() == Some("release"))
        .or_else(|| versions.first())
        .cloned()
        .ok_or_else(|| format!("No version of {project_id} supports Minecraft {game_version} with {loader}."))
}

fn download_modrinth_file(version: &Value, mods_dir: &Path) -> Result<String, String> {
    let files = version["files"].as_array().ok_or_else(|| "This Modrinth version has no downloadable files.".to_string())?;
    let selected = files.iter().find(|file| {
        file["primary"].as_bool() == Some(true) && file["filename"].as_str().unwrap_or_default().to_ascii_lowercase().ends_with(".jar")
    }).or_else(|| files.iter().find(|file| file["filename"].as_str().unwrap_or_default().to_ascii_lowercase().ends_with(".jar")))
      .ok_or_else(|| "No .jar file was provided for this mod version.".to_string())?;
    let filename = selected["filename"].as_str().ok_or_else(|| "Modrinth file has no filename.".to_string())?;
    let basename = Path::new(filename).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if basename != filename || !filename.to_ascii_lowercase().ends_with(".jar") || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) {
        return Err("Modrinth returned an unsafe file name; download was blocked.".into());
    }
    let url = selected["url"].as_str().ok_or_else(|| "Modrinth file has no download URL.".to_string())?;
    let hashes = &selected["hashes"];
    fs::create_dir_all(mods_dir).map_err(|e| format!("Could not create mods folder: {e}"))?;
    let destination = mods_dir.join(filename);
    download_to_destination(url, &destination, selected["size"].as_u64(), hashes["sha1"].as_str(), hashes["sha512"].as_str())?;
    let mut signature = [0u8; 2];
    let mut file = fs::File::open(&destination).map_err(|e| format!("Could not verify the downloaded JAR: {e}"))?;
    file.read_exact(&mut signature).map_err(|e| format!("Downloaded JAR is incomplete: {e}"))?;
    if signature != *b"PK" { return Err("The downloaded file is not a valid JAR archive.".into()); }
    Ok(format!("Downloaded {filename}"))
}
struct ModrinthInstallContext {
    mods_dir: PathBuf,
    instance_id: String,
    game_version: String,
    loader: String,
    seen_projects: HashSet<String>,
    seen_versions: HashSet<String>,
    installed: Vec<String>,
    tracked: Vec<NovaTrackedMod>,
}

fn install_modrinth_version(version: Value, ctx: &mut ModrinthInstallContext, depth: usize) -> Result<(), String> {
    if depth > 8 { return Err("Mod dependencies were nested too deeply; installation stopped for safety.".into()); }
    let version_id = version["id"].as_str().unwrap_or_default().to_string();
    if !version_id.is_empty() && !ctx.seen_versions.insert(version_id) { return Ok(()); }
    let dependencies = version["dependencies"].as_array().cloned().unwrap_or_default();
    for dependency in dependencies {
        if dependency["dependency_type"].as_str() != Some("required") { continue; }
        if let Some(version_id) = dependency["version_id"].as_str() {
            if valid_modrinth_id(version_id) {
                let text = modrinth_get(&format!("/version/{version_id}"), &[])?;
                let pinned: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse a required dependency version: {e}"))?;
                let game_ok = pinned["game_versions"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(ctx.game_version.as_str()))).unwrap_or(false);
                let loader_ok = pinned["loaders"].as_array().map(|v| v.iter().any(|x| x.as_str() == Some(ctx.loader.as_str()))).unwrap_or(false);
                if game_ok && loader_ok { install_modrinth_version(pinned, ctx, depth + 1)?; }
                else { return Err("A required Modrinth dependency is not compatible with this profile.".into()); }
            }
        } else if let Some(project_id) = dependency["project_id"].as_str() {
            install_modrinth_project(project_id, ctx, depth + 1)?;
        }
    }
    let outcome = download_modrinth_file(&version, &ctx.mods_dir)?;
    nova_record_version(ctx, &version, &outcome);
    ctx.installed.push(outcome);
    Ok(())
}

fn install_modrinth_project(project_id: &str, ctx: &mut ModrinthInstallContext, depth: usize) -> Result<(), String> {
    if depth > 8 { return Err("Mod dependencies were nested too deeply; installation stopped for safety.".into()); }
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth dependency project ID.".into()); }
    if !ctx.seen_projects.insert(project_id.to_string()) { return Ok(()); }
    if ctx.seen_projects.len() > 32 { return Err("This mod has too many required dependencies; installation stopped.".into()); }
    let version = compatible_project_version(project_id, &ctx.game_version, &ctx.loader)?;
    install_modrinth_version(version, ctx, depth)
}

#[tauri::command]
fn install_modrinth_mod(instance_id: String, project_id: String) -> Result<String, String> {
    if !valid_modrinth_id(&project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let (game_version, loader) = instance_game_loader(&instance_id)?;
    let instance = safe_instance_dir(&instance_id)?;
    let mods_dir = mods_dir_for(&instance);
    let mut context = ModrinthInstallContext {
        mods_dir,
        instance_id: instance_id.clone(),
        game_version: game_version.clone(),
        loader: loader.clone(),
        seen_projects: HashSet::new(),
        seen_versions: HashSet::new(),
        installed: Vec::new(),
        tracked: Vec::new(),
    };
    install_modrinth_project(&project_id, &mut context, 0)?;
    if let Err(error) = nova_merge_tracked_mods(&context.tracked) {
        append_log("WARN", &format!("Installed {project_id}, but update tracking could not be saved: {error}"));
    }
    append_log("INFO", &format!("Installed Modrinth project {project_id} into {instance_id} ({game_version}, {loader})"));
    let file_count = context.installed.len();
    Ok(format!("Installed {file_count} mod/dependency file(s) into the selected profile. Switch to Installed to review them."))
}


#[derive(Debug, Clone, Serialize)]
struct CatalogHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
    icon_url: String,
}

fn instance_game_details(instance_id: &str) -> Result<(String, String), String> {
    let instance = safe_instance_dir(instance_id)?;
    let manifest_text = fs::read_to_string(instance.join("mmc-pack.json"))
        .map_err(|e| format!("Could not read this profile's component manifest: {e}"))?;
    let manifest: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("Could not parse this profile's component manifest: {e}"))?;
    let components = manifest["components"].as_array()
        .ok_or_else(|| "This profile has no Prism component list.".to_string())?;
    let mut game = None;
    let mut loader = "vanilla".to_string();
    for component in components {
        let uid = component["uid"].as_str().unwrap_or_default();
        if uid == "net.minecraft" {
            game = component["version"].as_str().map(str::to_string);
        } else if uid == "net.fabricmc.fabric-loader" { loader = "fabric".into(); }
        else if uid == "net.minecraftforge" { loader = "forge".into(); }
        else if uid == "net.neoforged" { loader = "neoforge".into(); }
        else if uid == "org.quiltmc.quilt-loader" { loader = "quilt".into(); }
    }
    Ok((game.ok_or_else(|| "Could not determine this profile's Minecraft version.".to_string())?, loader))
}

fn valid_content_type(value: &str) -> bool {
    matches!(value, "mod" | "shader" | "resourcepack" | "datapack" | "modpack" | "world")
}

fn content_game_dir(instance_dir: &Path) -> PathBuf {
    let modern = instance_dir.join("minecraft");
    let legacy = instance_dir.join(".minecraft");
    if modern.is_dir() || !legacy.is_dir() { modern } else { legacy }
}

#[tauri::command]
fn search_modrinth_catalog(instance_id: String, query: String, content_type: String) -> Result<Vec<CatalogHit>, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported catalogue category.".into()); }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" {
        return Err("Mods need a mod loader. Create or select a Fabric, Forge, NeoForge or Quilt profile first.".into());
    }
    let q = query.trim();
    if q.len() > 100 { return Err("Search text is too long (maximum 100 characters).".into()); }
    let type_facet = if content_type == "datapack" { "all_project_types:datapack" } else { match content_type.as_str() {
        "mod" => "project_type:mod", "shader" => "project_type:shader", "resourcepack" => "project_type:resourcepack", "modpack" => "project_type:modpack", _ => return Err("Unsupported catalogue category.".into())
    }};
    let mut facets = vec![vec![type_facet.to_string()], vec![format!("versions:{game_version}")]];
    if content_type == "mod" { facets.insert(1, vec![format!("categories:{loader}")]); }
    let mut params = vec![
        ("facets", serde_json::to_string(&facets).map_err(|e| e.to_string())?),
        ("limit", "48".to_string()),
        ("index", "downloads".to_string()),
    ];
    if !q.is_empty() { params.push(("query", q.to_string())); }
    let text = modrinth_get("/search", &params)?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse Modrinth catalogue results: {e}"))?;
    let hits = data["hits"].as_array().ok_or_else(|| "Modrinth returned no results list.".to_string())?;
    let mut results = Vec::new();
    for hit in hits {
        let Some(project_id) = hit["project_id"].as_str() else { continue; };
        let Some(title) = hit["title"].as_str() else { continue; };
        results.push(CatalogHit {
            project_id: project_id.to_string(),
            slug: hit["slug"].as_str().unwrap_or_default().to_string(),
            title: title.to_string(),
            description: hit["description"].as_str().unwrap_or_default().to_string(),
            author: hit["author"].as_str().unwrap_or("Unknown author").to_string(),
            downloads: hit["downloads"].as_u64().unwrap_or(0),
            icon_url: hit["icon_url"].as_str().unwrap_or_default().to_string(),
        });
    }
    append_log("INFO", &format!("Searched Modrinth {content_type} catalogue for {game_version} ({loader})"));
    Ok(results)
}


fn safe_relative_path(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.contains('\\') || value.starts_with('/') || value.contains('\0') {
        return Err("Archive contains an unsafe path; the operation was stopped.".into());
    }
    let path = Path::new(value);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            _ => return Err("Archive contains a path outside the target folder; the operation was stopped.".into()),
        }
    }
    if clean.as_os_str().is_empty() { return Err("Archive contains an empty path.".into()); }
    Ok(clean)
}

fn allowed_modrinth_download(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false; };
    if !scheme.eq_ignore_ascii_case("https") { return false; }
    let authority = rest.split('/').next().unwrap_or_default().to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') || authority.contains(':') { return false; }
    matches!(authority.as_str(),
        "cdn.modrinth.com" | "cdn-raw.modrinth.com" | "github.com" |
        "raw.githubusercontent.com" | "gitlab.com" | "release-assets.githubusercontent.com" |
        "objects.githubusercontent.com" | "github-releases.githubusercontent.com")
        || authority.ends_with(".githubusercontent.com")
        || authority.ends_with(".gitlabusercontent.com")
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 0x0f) as usize] as char);
    }
    result
}

fn file_hashes(path: &Path) -> Result<(u64, String, String), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("Could not open downloaded file for verification: {e}"))?;
    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| format!("Could not read downloaded file for verification: {e}"))?;
        if read == 0 { break; }
        total = total.saturating_add(read as u64);
        sha1.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
    }
    let sha1_digest = sha1.finalize();
    let sha512_digest = sha512.finalize();
    Ok((total, bytes_to_hex(&sha1_digest), bytes_to_hex(&sha512_digest)))
}

fn verify_file(path: &Path, expected_size: Option<u64>, expected_sha1: Option<&str>, expected_sha512: Option<&str>) -> Result<(), String> {
    let (size, sha1, sha512) = file_hashes(path)?;
    if size == 0 || size > 2 * 1024 * 1024 * 1024 {
        return Err("Downloaded file is empty or larger than the 2 GiB safety limit.".into());
    }
    if let Some(expected) = expected_size {
        if size != expected { return Err(format!("Download size mismatch: expected {expected} bytes, received {size}.")); }
    }
    if let Some(expected) = expected_sha1 {
        if !sha1.eq_ignore_ascii_case(expected) { return Err("Downloaded file failed its SHA-1 integrity check.".into()); }
    }
    if let Some(expected) = expected_sha512 {
        if !sha512.eq_ignore_ascii_case(expected) { return Err("Downloaded file failed its SHA-512 integrity check.".into()); }
    }
    Ok(())
}

fn download_to_destination(
    url: &str,
    destination: &Path,
    expected_size: Option<u64>,
    expected_sha1: Option<&str>,
    expected_sha512: Option<&str>,
) -> Result<(), String> {
    if !allowed_modrinth_download(url) {
        return Err("Download blocked: the source URL is not an allowed HTTPS Modrinth/modpack host.".into());
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not create download folder: {e}"))?;
    }
    if destination.exists() {
        if verify_file(destination, expected_size, expected_sha1, expected_sha512).is_ok() { return Ok(()); }
        return Err(format!("A different file named '{}' already exists. It was left untouched; remove or rename it before retrying.", destination.file_name().and_then(|n| n.to_str()).unwrap_or("download")));
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let file_name = destination.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let temporary = destination.with_file_name(format!(".{file_name}.{}.{}.part", std::process::id(), nonce));
    let max_bytes = expected_size.filter(|size| *size > 0).unwrap_or(2 * 1024 * 1024 * 1024).min(2 * 1024 * 1024 * 1024);
    let output = Command::new("curl").args([
        "--fail", "--silent", "--show-error", "--location", "--retry", "2",
        "--connect-timeout", "12", "--max-time", "300", "--max-filesize",
    ]).arg(max_bytes.to_string()).args([
        "--proto", "=https", "--proto-redir", "=https",
        "--user-agent", "NOVA/0.9.0 (desktop Minecraft content manager)", "--output",
    ]).arg(&temporary).args(["--write-out", "\nNOVA_EFFECTIVE_URL:%{url_effective}"]).arg(url)
        .output().map_err(|e| format!("Could not start download: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Download failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let final_url = String::from_utf8_lossy(&output.stdout);
    let final_url = final_url.rsplit("NOVA_EFFECTIVE_URL:").next().unwrap_or_default().trim();
    if !allowed_modrinth_download(final_url) {
        let _ = fs::remove_file(&temporary);
        return Err("Download blocked: the final HTTPS redirect target is not an approved content host.".into());
    }
    if let Err(error) = verify_file(&temporary, expected_size, expected_sha1, expected_sha512) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, destination).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("Could not finalize downloaded file: {e}")
    })?;
    Ok(())
}

fn latest_compatible_catalog_version(project_id: &str, game_version: &str, loader: Option<&str>) -> Result<Value, String> {
    if !valid_modrinth_id(project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let mut params = vec![("game_versions", json!([game_version]).to_string()), ("include_changelog", "false".to_string())];
    if let Some(loader) = loader { params.push(("loaders", json!([loader]).to_string())); }
    let text = modrinth_get(&format!("/project/{project_id}/version"), &params)?;
    let versions: Value = serde_json::from_str(&text).map_err(|e| format!("Could not parse compatible project versions: {e}"))?;
    let list = versions.as_array().ok_or_else(|| "Modrinth returned an invalid version list.".to_string())?;
    list.iter().find(|v| v["version_type"].as_str() == Some("release"))
        .or_else(|| list.first()).cloned()
        .ok_or_else(|| format!("No compatible version was found for Minecraft {game_version}."))
}

fn download_project_archive(version: &Value, destination_dir: &Path, extensions: &[&str]) -> Result<PathBuf, String> {
    let files = version["files"].as_array().ok_or_else(|| "This project version has no downloadable files.".to_string())?;
    let chosen = files.iter().find(|f| f["primary"].as_bool() == Some(true) && extensions.iter().any(|ext| f["filename"].as_str().unwrap_or_default().to_lowercase().ends_with(ext)))
        .or_else(|| files.iter().find(|f| extensions.iter().any(|ext| f["filename"].as_str().unwrap_or_default().to_lowercase().ends_with(ext))))
        .ok_or_else(|| format!("No supported file ({}) was provided for this project.", extensions.join(", ")))?;
    let filename = chosen["filename"].as_str().ok_or_else(|| "Modrinth file has no filename.".to_string())?;
    let basename = Path::new(filename).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if basename != filename || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) { return Err("Modrinth returned an unsafe file name.".into()); }
    let url = chosen["url"].as_str().ok_or_else(|| "Modrinth file has no download URL.".to_string())?;
    let destination = destination_dir.join(filename);
    let hashes = &chosen["hashes"];
    download_to_destination(
        url,
        &destination,
        chosen["size"].as_u64(),
        hashes["sha1"].as_str(),
        hashes["sha512"].as_str(),
    )?;
    let mut magic = [0u8; 2];
    let mut file = fs::File::open(&destination).map_err(|e| format!("Could not verify archive: {e}"))?;
    file.read_exact(&mut magic).map_err(|e| format!("Downloaded file is incomplete: {e}"))?;
    if magic != *b"PK" { let _ = fs::remove_file(&destination); return Err("Downloaded file is not a valid ZIP/JAR archive.".into()); }
    Ok(destination)
}

fn next_profile_id(name: &str) -> Result<String, String> {
    let clean = name.trim();
    let mut base: String = clean.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else if c.is_whitespace() || c == '-' || c == '_' { '-' } else { '-' }).collect();
    while base.contains("--") { base = base.replace("--", "-"); }
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() { "nova-profile".to_string() } else { base };
    let dir = prism_data_dir()?.join("instances");
    let mut id = base.clone();
    let mut suffix = 2;
    while dir.join(&id).exists() { id = format!("{base}-{suffix}"); suffix += 1; }
    Ok(id)
}

fn copy_mrpack_overrides(archive: &mut ZipArchive<fs::File>, prefix: &str, minecraft_dir: &Path, total_bytes: &mut u64) -> Result<(), String> {
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| format!("Could not read modpack archive entry: {e}"))?;
        let raw_name = entry.name().to_string();
        if !raw_name.starts_with(prefix) || entry.is_dir() { continue; }
        if entry.size() > 1024 * 1024 * 1024 { return Err("A modpack override file exceeds the 1 GiB safety limit.".into()); }
        *total_bytes = total_bytes.saturating_add(entry.size());
        if *total_bytes > 3 * 1024 * 1024 * 1024 { return Err("Modpack contents exceed the 3 GiB extraction safety limit.".into()); }
        let relative = raw_name.strip_prefix(prefix).unwrap_or_default();
        if relative.is_empty() { continue; }
        let clean = safe_relative_path(relative)?;
        let target = minecraft_dir.join(clean);
        if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|e| format!("Could not create modpack override folder: {e}"))?; }
        let mut output = fs::File::create(&target).map_err(|e| format!("Could not create modpack override: {e}"))?;
        std::io::copy(&mut entry, &mut output).map_err(|e| format!("Could not extract modpack override: {e}"))?;
    }
    Ok(())
}

fn install_modrinth_modpack(project_id: &str, pack_name: &str, game_version: &str) -> Result<String, String> {
    let version = latest_compatible_catalog_version(project_id, game_version, None)?;
    let cache_dir = home_dir()?.join(".cache/nova/modpacks");
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Could not create modpack cache: {e}"))?;
    let archive_path = download_project_archive(&version, &cache_dir, &[".mrpack"])?;
    let index_bytes = {
        let file = fs::File::open(&archive_path).map_err(|e| format!("Could not open downloaded modpack: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("Downloaded modpack is not a valid ZIP archive: {e}"))?;
        let mut index = archive.by_name("modrinth.index.json").map_err(|e| format!("This .mrpack has no modrinth.index.json: {e}"))?;
        if index.size() > 8 * 1024 * 1024 { return Err("Modpack index is unexpectedly large.".into()); }
        let mut bytes = Vec::new();
        index.read_to_end(&mut bytes).map_err(|e| format!("Could not read modpack index: {e}"))?;
        bytes
    };
    let manifest: Value = serde_json::from_slice(&index_bytes).map_err(|e| format!("Could not parse modpack index: {e}"))?;
    if manifest["formatVersion"].as_u64() != Some(1) { return Err("Unsupported Modrinth modpack format. Only format version 1 is supported.".into()); }
    let deps = &manifest["dependencies"];
    let mc = deps["minecraft"].as_str().ok_or_else(|| "Modpack does not declare its Minecraft version.".to_string())?.to_string();
    let (loader, loader_version) = if let Some(v) = deps["fabric-loader"].as_str() { ("fabric", v.to_string()) }
        else if let Some(v) = deps["forge"].as_str() { ("forge", v.to_string()) }
        else if let Some(v) = deps["neoforge"].as_str() { ("neoforge", v.to_string()) }
        else if let Some(v) = deps["quilt-loader"].as_str() { ("quilt", v.to_string()) }
        else { ("vanilla", String::new()) };
    if !valid_version(&mc) || (!loader_version.is_empty() && !valid_version(&loader_version)) { return Err("Modpack contains an invalid game or loader version.".into()); }
    let safe_name = if pack_name.trim().is_empty() { manifest["name"].as_str().unwrap_or("Modrinth Modpack") } else { pack_name };
    let new_id = next_profile_id(safe_name)?;
    create_prism_profile(safe_name.to_string(), mc.clone(), loader.to_string(), loader_version.clone())?;
    let instance_dir = safe_instance_dir(&new_id)?;
    let minecraft_dir = instance_dir.join("minecraft");
    let install_result = (|| -> Result<usize, String> {
        let files = manifest["files"].as_array().ok_or_else(|| "Modpack index has no files list.".to_string())?;
        if files.len() > 20000 { return Err("Modpack lists too many files; installation was stopped.".into()); }
        let mut installed = 0usize;
        let mut downloaded_bytes = 0u64;
        for entry in files {
            if entry["env"]["client"].as_str() == Some("unsupported") { continue; }
            let rel = entry["path"].as_str().ok_or_else(|| "A modpack file entry has no path.".to_string())?;
            let clean = safe_relative_path(rel)?;
            let urls = entry["downloads"].as_array().ok_or_else(|| format!("Modpack entry {rel} has no download URLs."))?;
            let target = minecraft_dir.join(clean);
            let mut last_error = None;
            let mut success = false;
            for url in urls.iter().filter_map(Value::as_str) {
                let hashes = &entry["hashes"];
                match download_to_destination(url, &target, entry["fileSize"].as_u64(), hashes["sha1"].as_str(), hashes["sha512"].as_str()) {
                    Ok(()) => { success = true; break; },
                    Err(e) => last_error = Some(e),
                }
            }
            if !success { return Err(last_error.unwrap_or_else(|| format!("No usable download URL for {rel}."))); }
            downloaded_bytes = downloaded_bytes.saturating_add(fs::metadata(&target).map(|m| m.len()).unwrap_or(0));
            if downloaded_bytes > 3 * 1024 * 1024 * 1024 { return Err("Modpack downloads exceed the 3 GiB safety limit.".into()); }
            installed += 1;
        }
        let mut archive = ZipArchive::new(fs::File::open(&archive_path).map_err(|e| format!("Could not reopen modpack: {e}"))?)
            .map_err(|e| format!("Could not reopen modpack archive: {e}"))?;
        let mut extracted = downloaded_bytes;
        copy_mrpack_overrides(&mut archive, "overrides/", &minecraft_dir, &mut extracted)?;
        copy_mrpack_overrides(&mut archive, "client-overrides/", &minecraft_dir, &mut extracted)?;
        Ok(installed)
    })();
    let _ = fs::remove_file(&archive_path);
    match install_result {
        Ok(count) => {
            append_log("INFO", &format!("Installed Modrinth modpack {project_id} as profile {new_id}"));
            Ok(format!("Installed modpack '{safe_name}' as a new Prism profile with {count} downloaded files. Refresh the Library to see it."))
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&instance_dir);
            append_log("ERROR", &format!("Modpack install failed for {project_id}: {error}"));
            Err(format!("Modpack installation was rolled back: {error}"))
        }
    }
}

#[tauri::command]
fn install_modrinth_catalog_item(instance_id: String, project_id: String, content_type: String, world_name: Option<String>) -> Result<String, String> {
    if !valid_content_type(&content_type) { return Err("Unsupported content type.".into()); }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" { return install_modrinth_mod(instance_id, project_id); }
    if content_type == "modpack" {
        let project_text = modrinth_get(&format!("/project/{project_id}"), &[])?;
        let project: Value = serde_json::from_str(&project_text).map_err(|e| format!("Could not read modpack details: {e}"))?;
        let name = project["title"].as_str().unwrap_or("Modrinth Modpack");
        return install_modrinth_modpack(&project_id, name, &game_version);
    }
    if content_type == "mod" && loader == "vanilla" { return Err("Mods need a mod loader.".into()); }
    let version = latest_compatible_catalog_version(&project_id, &game_version, None)?;
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (target_dir, extensions) = match content_type.as_str() {
        "shader" => (minecraft.join("shaderpacks"), vec![".zip"]),
        "resourcepack" => (minecraft.join("resourcepacks"), vec![".zip"]),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose a world before installing a datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) || world == "." || world == ".." { return Err("Invalid world name.".into()); }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("The selected world was not found or has no level.dat file.".into()); }
            (world_dir.join("datapacks"), vec![".zip"])
        }
        _ => return Err("This package type cannot be installed into the selected profile.".into()),
    };
    fs::create_dir_all(&target_dir).map_err(|e| format!("Could not create target folder: {e}"))?;
    let downloaded = download_project_archive(&version, &target_dir, &extensions)?;
    let filename = downloaded.file_name().and_then(|n| n.to_str()).unwrap_or("package.zip").to_string();
    append_log("INFO", &format!("Installed Modrinth {content_type} {project_id} to profile {instance_id}"));
    Ok(format!("Installed {filename} into {content_type} folder."))
}


// NOVA_1_0_MODRINTH_EXPLORER
#[derive(Debug, Clone, Serialize)]
struct NovaModrinthGalleryImage {
    url: String,
    title: String,
    description: String,
    featured: bool,
}

#[derive(Debug, Clone, Serialize)]
struct NovaModrinthProjectDetails {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    body: String,
    project_type: String,
    downloads: u64,
    followers: u64,
    categories: Vec<String>,
    client_side: String,
    server_side: String,
    license: String,
    source_url: String,
    issues_url: String,
    wiki_url: String,
    discord_url: String,
    gallery: Vec<NovaModrinthGalleryImage>,
}

#[derive(Debug, Clone, Serialize)]
struct NovaModrinthVersionInfo {
    id: String,
    name: String,
    version_number: String,
    version_type: String,
    date_published: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    featured: bool,
    primary_file: String,
}

#[tauri::command]
fn get_modrinth_project_details(project_id: String) -> Result<NovaModrinthProjectDetails, String> {
    if !valid_modrinth_id(&project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let text = modrinth_get(&format!("/project/{project_id}"), &[])?;
    let data: Value = serde_json::from_str(&text)
        .map_err(|e| format!("Could not parse Modrinth project details: {e}"))?;
    let gallery = data["gallery"].as_array().map(|items| items.iter().filter_map(|item| {
        let url = item["url"].as_str()?.to_string();
        Some(NovaModrinthGalleryImage {
            url,
            title: item["title"].as_str().unwrap_or_default().to_string(),
            description: item["description"].as_str().unwrap_or_default().to_string(),
            featured: item["featured"].as_bool().unwrap_or(false),
        })
    }).collect()).unwrap_or_default();
    let categories = data["categories"].as_array().map(|items| items.iter()
        .filter_map(|item| item.as_str().map(str::to_string)).collect()).unwrap_or_default();
    Ok(NovaModrinthProjectDetails {
        project_id: data["id"].as_str().unwrap_or(&project_id).to_string(),
        slug: data["slug"].as_str().unwrap_or_default().to_string(),
        title: data["title"].as_str().unwrap_or("Untitled Modrinth project").to_string(),
        description: data["description"].as_str().unwrap_or_default().to_string(),
        body: data["body"].as_str().unwrap_or_default().to_string(),
        project_type: data["project_type"].as_str().unwrap_or_default().to_string(),
        downloads: data["downloads"].as_u64().unwrap_or(0),
        followers: data["followers"].as_u64().unwrap_or(0),
        categories,
        client_side: data["client_side"].as_str().unwrap_or("unknown").to_string(),
        server_side: data["server_side"].as_str().unwrap_or("unknown").to_string(),
        license: data["license"]["id"].as_str().unwrap_or("Unknown").to_string(),
        source_url: data["source_url"].as_str().unwrap_or_default().to_string(),
        issues_url: data["issues_url"].as_str().unwrap_or_default().to_string(),
        wiki_url: data["wiki_url"].as_str().unwrap_or_default().to_string(),
        discord_url: data["discord_url"].as_str().unwrap_or_default().to_string(),
        gallery,
    })
}

#[tauri::command]
fn get_modrinth_project_versions(
    instance_id: String,
    project_id: String,
    content_type: String,
) -> Result<Vec<NovaModrinthVersionInfo>, String> {
    if !valid_modrinth_id(&project_id) { return Err("Invalid Modrinth project ID.".into()); }
    if !matches!(content_type.as_str(), "mod" | "shader" | "resourcepack" | "datapack" | "modpack") {
        return Err("Unsupported Modrinth project category.".into());
    }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" {
        return Err("Mods need a mod loader. Select a Fabric, Forge, NeoForge or Quilt profile.".into());
    }
    let mut params = vec![
        ("game_versions", json!([game_version]).to_string()),
        ("include_changelog", "false".to_string()),
    ];
    if content_type == "mod" { params.push(("loaders", json!([loader]).to_string())); }
    let text = modrinth_get(&format!("/project/{project_id}/version"), &params)?;
    let data: Value = serde_json::from_str(&text)
        .map_err(|e| format!("Could not parse Modrinth project versions: {e}"))?;
    let versions = data.as_array().ok_or_else(|| "Modrinth returned an invalid version list.".to_string())?;
    let result = versions.iter().filter_map(|version| {
        let id = version["id"].as_str()?.to_string();
        let game_versions = version["game_versions"].as_array().map(|items| items.iter()
            .filter_map(|item| item.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
        let loaders = version["loaders"].as_array().map(|items| items.iter()
            .filter_map(|item| item.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
        if !game_versions.iter().any(|item| item == &game_version) { return None; }
        if content_type == "mod" && !loaders.iter().any(|item| item == &loader) { return None; }
        let primary_file = version["files"].as_array().and_then(|files| files.iter()
            .find(|file| file["primary"].as_bool() == Some(true))
            .or_else(|| files.first()))
            .and_then(|file| file["filename"].as_str()).unwrap_or_default().to_string();
        Some(NovaModrinthVersionInfo {
            id,
            name: version["name"].as_str().unwrap_or_default().to_string(),
            version_number: version["version_number"].as_str().unwrap_or("unknown").to_string(),
            version_type: version["version_type"].as_str().unwrap_or("release").to_string(),
            date_published: version["date_published"].as_str().unwrap_or_default().to_string(),
            game_versions,
            loaders,
            featured: version["featured"].as_bool().unwrap_or(false),
            primary_file,
        })
    }).collect();
    Ok(result)
}

#[tauri::command]
fn install_modrinth_project_version(
    instance_id: String,
    project_id: String,
    version_id: String,
    content_type: String,
    world_name: Option<String>,
) -> Result<String, String> {
    if !valid_modrinth_id(&project_id) || !valid_modrinth_id(&version_id) {
        return Err("Invalid Modrinth project or version ID.".into());
    }
    if !matches!(content_type.as_str(), "mod" | "shader" | "resourcepack" | "datapack") {
        return Err("This project type does not support direct version installation here. Modpacks use the dedicated profile installer.".into());
    }
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if content_type == "mod" && loader == "vanilla" {
        return Err("Mods need a mod loader. Select a compatible modded profile.".into());
    }
    let version_text = modrinth_get(&format!("/version/{version_id}"), &[])?;
    let version: Value = serde_json::from_str(&version_text)
        .map_err(|e| format!("Could not parse selected Modrinth version: {e}"))?;
    if version["project_id"].as_str() != Some(project_id.as_str()) {
        return Err("The selected version does not belong to this Modrinth project.".into());
    }
    let game_ok = version["game_versions"].as_array().map(|items| items.iter()
        .any(|item| item.as_str() == Some(game_version.as_str()))).unwrap_or(false);
    if !game_ok { return Err(format!("This version is not compatible with Minecraft {game_version}.")); }

    if content_type == "mod" {
        let loader_ok = version["loaders"].as_array().map(|items| items.iter()
            .any(|item| item.as_str() == Some(loader.as_str()))).unwrap_or(false);
        if !loader_ok { return Err(format!("This version is not compatible with the {loader} loader.")); }
        let instance = safe_instance_dir(&instance_id)?;
        let mut context = ModrinthInstallContext {
            mods_dir: mods_dir_for(&instance),
            instance_id: instance_id.clone(),
            game_version: game_version.clone(),
            loader: loader.clone(),
            seen_projects: HashSet::new(),
            seen_versions: HashSet::new(),
            installed: Vec::new(),
            tracked: Vec::new(),
        };
        context.seen_projects.insert(project_id.clone());
        install_modrinth_version(version, &mut context, 0)?;
        if let Err(error) = nova_merge_tracked_mods(&context.tracked) {
            append_log("WARN", &format!("Installed selected Modrinth version {project_id}, but update tracking could not be saved: {error}"));
        }
        append_log("INFO", &format!("Installed selected Modrinth version for {project_id} into {instance_id} ({game_version}, {loader})"));
        return Ok(format!("Installed the selected version and {} required file(s)/dependency file(s).", context.installed.len()));
    }

    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (target_dir, world_label) = match content_type.as_str() {
        "shader" => (minecraft.join("shaderpacks"), String::new()),
        "resourcepack" => (minecraft.join("resourcepacks"), String::new()),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose a world before installing a datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || world == "." || world == ".." {
                return Err("Invalid world name.".into());
            }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("The selected world was not found or has no level.dat file.".into()); }
            (world_dir.join("datapacks"), world)
        }
        _ => return Err("Unsupported project type.".into()),
    };
    let downloaded = download_project_archive(&version, &target_dir, &[".zip"])?;
    let filename = downloaded.file_name().and_then(|name| name.to_str()).unwrap_or("package.zip").to_string();
    append_log("INFO", &format!("Installed selected Modrinth {content_type} version {version_id} into profile {instance_id}"));
    if world_label.is_empty() { Ok(format!("Installed selected version {filename} into {content_type}.")) }
    else { Ok(format!("Installed selected datapack {filename} into world '{world_label}'.")) }
}

#[tauri::command]
fn get_instance_worlds(instance_id: String) -> Result<Vec<String>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let saves = content_game_dir(&instance).join("saves");
    if !saves.is_dir() { return Ok(Vec::new()); }
    let mut result = Vec::new();
    for entry in fs::read_dir(saves).map_err(|e| format!("Could not read worlds folder: {e}"))? {
        let entry = entry.map_err(|e| format!("Could not read world entry: {e}"))?;
        let path = entry.path();
        if path.is_dir() && path.join("level.dat").is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) { result.push(name.to_string()); }
        }
    }
    result.sort_by_key(|s| s.to_lowercase());
    Ok(result)
}

#[tauri::command]
fn open_worlds_folder(instance_id: String) -> Result<(), String> {
    let instance = safe_instance_dir(&instance_id)?;
    let worlds = content_game_dir(&instance).join("saves");
    fs::create_dir_all(&worlds).map_err(|e| format!("Could not create worlds folder: {e}"))?;
    Command::new("xdg-open").arg(&worlds).spawn().map(|_| ()).map_err(|e| format!("Could not open worlds folder: {e}"))
}

#[tauri::command]
fn import_world_archive(instance_id: String, archive_path: String, world_name: String) -> Result<String, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let name = world_name.trim();
    if name.is_empty() || name.len() > 100 || name.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || name == "." || name == ".." {
        return Err("World name must be 1–100 characters and cannot contain path separators.".into());
    }
    let source = PathBuf::from(&archive_path);
    if !source.is_file() || source.extension().and_then(|e| e.to_str()).map(|e| !e.eq_ignore_ascii_case("zip")).unwrap_or(true) {
        return Err("Choose a valid .zip world archive.".into());
    }
    let save_dir = content_game_dir(&instance).join("saves");
    fs::create_dir_all(&save_dir).map_err(|e| format!("Could not create saves folder: {e}"))?;
    let destination = save_dir.join(name);
    if destination.exists() { return Err(format!("A world named '{name}' already exists in this profile.")); }
    let result = (|| -> Result<(), String> {
        let file = fs::File::open(&source).map_err(|e| format!("Could not open world ZIP: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("This file is not a valid ZIP archive: {e}"))?;
        if archive.len() > 50000 { return Err("World archive contains too many entries.".into()); }
        let mut world_roots: Vec<PathBuf> = Vec::new();
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| format!("Could not inspect world ZIP: {e}"))?;
            if entry.is_dir() { continue; }
            let rel = safe_relative_path(entry.name())?;
            if rel.file_name().and_then(|n| n.to_str()) == Some("level.dat") {
                let root = rel.parent().map(Path::to_path_buf).unwrap_or_default();
                if !world_roots.contains(&root) { world_roots.push(root); }
            }
        }
        if world_roots.len() != 1 { return Err("ZIP must contain exactly one Java world with a level.dat file. Bedrock worlds are not supported by this importer.".into()); }
        let root = world_roots.remove(0);
        let mut total = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| format!("Could not read world file: {e}"))?;
            if entry.is_dir() { continue; }
            let rel = safe_relative_path(entry.name())?;
            let stripped = if root.as_os_str().is_empty() { Some(rel.as_path()) } else { rel.strip_prefix(&root).ok() };
            let Some(relative) = stripped else { continue; };
            if relative.as_os_str().is_empty() { continue; }
            total = total.saturating_add(entry.size());
            if total > 4 * 1024 * 1024 * 1024 { return Err("World archive expands beyond the 4 GiB safety limit.".into()); }
            let target = destination.join(relative);
            if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|e| format!("Could not create world folder: {e}"))?; }
            let mut output = fs::File::create(&target).map_err(|e| format!("Could not write world file: {e}"))?;
            std::io::copy(&mut entry, &mut output).map_err(|e| format!("Could not extract world file: {e}"))?;
        }
        if !destination.join("level.dat").is_file() { return Err("The archive did not produce a valid world folder.".into()); }
        Ok(())
    })();
    if let Err(error) = result { let _ = fs::remove_dir_all(&destination); return Err(error); }
    append_log("INFO", &format!("Imported world '{name}' into profile {instance_id}"));
    Ok(format!("Imported world '{name}' into this profile."))
}


#[derive(Debug, Clone, Serialize)]
struct InstalledContent {
    category: String,
    filename: String,
    display_name: String,
    enabled: bool,
    size_bytes: u64,
    world_name: Option<String>,
}

fn append_installed_files(
    result: &mut Vec<InstalledContent>,
    dir: &Path,
    category: &str,
    extension: &str,
    world_name: Option<String>,
) -> Result<(), String> {
    if !dir.is_dir() { return Ok(()); }
    for entry in fs::read_dir(dir).map_err(|e| format!("Could not read {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("Could not read content entry: {e}"))?;
        let path = entry.path();
        if !path.is_file() { continue; }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue; };
        let disabled_suffix = format!("{extension}.disabled");
        let enabled = if filename.to_ascii_lowercase().ends_with(&disabled_suffix) { false }
            else if filename.to_ascii_lowercase().ends_with(extension) { true }
            else { continue; };
        let without_disabled = filename.strip_suffix(".disabled").unwrap_or(&filename);
        let display_name = without_disabled.strip_suffix(extension).unwrap_or(without_disabled)
            .replace('_', " ").replace('-', " ");
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        result.push(InstalledContent { category: category.to_string(), filename, display_name, enabled, size_bytes, world_name: world_name.clone() });
    }
    Ok(())
}

#[tauri::command]
fn get_installed_content(instance_id: String) -> Result<Vec<InstalledContent>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let mut result = Vec::new();
    append_installed_files(&mut result, &mods_dir_for(&instance), "mod", ".jar", None)?;
    append_installed_files(&mut result, &minecraft.join("shaderpacks"), "shader", ".zip", None)?;
    append_installed_files(&mut result, &minecraft.join("resourcepacks"), "resourcepack", ".zip", None)?;
    let saves = minecraft.join("saves");
    if saves.is_dir() {
        for entry in fs::read_dir(&saves).map_err(|e| format!("Could not read saved worlds: {e}"))? {
            let entry = entry.map_err(|e| format!("Could not read saved world: {e}"))?;
            let world_dir = entry.path();
            if !world_dir.is_dir() || !world_dir.join("level.dat").is_file() { continue; }
            let Some(world_name) = world_dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue; };
            result.push(InstalledContent { category: "world".into(), filename: world_name.clone(), display_name: world_name.clone(), enabled: true, size_bytes: 0, world_name: None });
            append_installed_files(&mut result, &world_dir.join("datapacks"), "datapack", ".zip", Some(world_name))?;
        }
    }
    result.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())));
    Ok(result)
}

#[tauri::command]
fn toggle_installed_content(instance_id: String, category: String, filename: String, enabled: bool, world_name: Option<String>) -> Result<(), String> {
    if filename.is_empty() || filename.len() > 255 || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || filename == "." || filename == ".." {
        return Err("Invalid content filename.".into());
    }
    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (directory, extension) = match category.as_str() {
        "mod" => (mods_dir_for(&instance), ".jar"),
        "shader" => (minecraft.join("shaderpacks"), ".zip"),
        "resourcepack" => (minecraft.join("resourcepacks"), ".zip"),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose the world that owns this datapack.".to_string())?;
            if world.is_empty() || world.len() > 100 || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0')) || world == "." || world == ".." {
                return Err("Invalid world name.".into());
            }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() { return Err("The selected world was not found.".into()); }
            (world_dir.join("datapacks"), ".zip")
        }
        _ => return Err("This content type cannot be toggled.".into()),
    };
    fs::create_dir_all(&directory).map_err(|e| format!("Could not access content folder: {e}"))?;
    let source = directory.join(&filename);
    let target = if enabled {
        if !filename.ends_with(&format!("{extension}.disabled")) { return Err("This item is not currently disabled.".into()); }
        directory.join(filename.trim_end_matches(".disabled"))
    } else {
        if !filename.ends_with(extension) { return Err("This item is not currently enabled.".into()); }
        directory.join(format!("{filename}.disabled"))
    };
    if target.exists() { return Err("A file with the target name already exists; no files were changed.".into()); }
    fs::rename(&source, &target).map_err(|e| format!("Could not change content state: {e}"))?;
    append_log("INFO", &format!("Set {category} {filename} in {instance_id} enabled={enabled}"));
    Ok(())
}

#[tauri::command]
fn uninstall_installed_content(
    instance_id: String,
    category: String,
    filename: String,
    world_name: Option<String>,
) -> Result<String, String> {
    if filename.is_empty()
        || filename.len() > 255
        || filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0'))
        || filename == "."
        || filename == ".."
    {
        return Err("Invalid content filename.".into());
    }

    let instance = safe_instance_dir(&instance_id)?;
    let minecraft = content_game_dir(&instance);
    let (directory, extension) = match category.as_str() {
        "mod" => (mods_dir_for(&instance), ".jar"),
        "shader" => (minecraft.join("shaderpacks"), ".zip"),
        "resourcepack" => (minecraft.join("resourcepacks"), ".zip"),
        "datapack" => {
            let world = world_name.ok_or_else(|| "Choose the world that owns this datapack.".to_string())?;
            if world.is_empty()
                || world.len() > 100
                || world.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0'))
                || world == "."
                || world == ".."
            {
                return Err("Invalid world name.".into());
            }
            let world_dir = minecraft.join("saves").join(&world);
            if !world_dir.join("level.dat").is_file() {
                return Err("The selected world was not found.".into());
            }
            (world_dir.join("datapacks"), ".zip")
        }
        "world" => return Err("World saves are protected from this uninstall action.".into()),
        _ => return Err("Unsupported content category.".into()),
    };

    let lower_name = filename.to_ascii_lowercase();
    let enabled_suffix = extension;
    let disabled_suffix = format!("{extension}.disabled");
    if !lower_name.ends_with(enabled_suffix) && !lower_name.ends_with(&disabled_suffix) {
        return Err("The selected file does not match the expected content type.".into());
    }

    let source = directory.join(&filename);
    let metadata = fs::symlink_metadata(&source)
        .map_err(|e| format!("Could not inspect installed content: {e}"))?;
    if !metadata.file_type().is_file() {
        return Err("Only regular installed files can be uninstalled.".into());
    }

    // Keep the Modrinth update registry in sync. Save it before removing the
    // JAR; restore the original registry if the file removal itself fails.
    let original_registry = if category == "mod" {
        Some(nova_load_tracked_mods()?)
    } else {
        None
    };
    if let Some(records) = original_registry.as_ref() {
        let tracked_filename = filename.strip_suffix(".disabled").unwrap_or(&filename);
        let remaining: Vec<NovaTrackedMod> = records
            .iter()
            .filter(|record| {
                !(record.instance_id == instance_id
                    && (record.filename == filename || record.filename == tracked_filename))
            })
            .cloned()
            .collect();
        nova_save_tracked_mods(&remaining)
            .map_err(|e| format!("Could not update Modrinth tracking; file was left untouched: {e}"))?;
    }

    if let Err(error) = fs::remove_file(&source) {
        if let Some(records) = original_registry.as_ref() {
            if let Err(restore_error) = nova_save_tracked_mods(records) {
                append_log("ERROR", &format!("Could not restore Modrinth registry after uninstall failure: {restore_error}"));
            }
        }
        return Err(format!("Could not uninstall {filename}: {error}"));
    }

    append_log("INFO", &format!("Uninstalled {category} {filename} from Prism profile {instance_id}"));
    Ok(format!("Uninstalled {filename} from this profile."))
}

#[tauri::command]
fn get_installed_mods(instance_id: String) -> Result<Vec<ModFile>, String> {
    let instance_dir = safe_instance_dir(&instance_id)?;
    let mods_dir = mods_dir_for(&instance_dir);
    if !mods_dir.is_dir() { return Ok(Vec::new()); }
    let entries = fs::read_dir(&mods_dir).map_err(|e| format!("Cannot read mods folder: {e}"))?;
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read mod entry: {e}"))?;
        let path = entry.path(); if !path.is_file() { continue; }
        let Some(filename) = path.file_name().and_then(|v| v.to_str()).map(str::to_string) else { continue; };
        let enabled = filename.ends_with(".jar");
        if !enabled && !filename.ends_with(".jar.disabled") { continue; }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        result.push(ModFile { display_name: display_mod_name(&filename), filename, enabled, size_bytes });
    }
    result.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    Ok(result)
}
#[tauri::command]
fn toggle_mod(instance_id: String, filename: String, enabled: bool) -> Result<(), String> {
    if filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r')) || filename == "." || filename == ".." { return Err("Invalid mod filename.".into()); }
    let instance_dir = safe_instance_dir(&instance_id)?; let mods_dir = mods_dir_for(&instance_dir);
    fs::create_dir_all(&mods_dir).map_err(|e| format!("Cannot access mods folder: {e}"))?;
    let source = mods_dir.join(&filename);
    if enabled {
        if !filename.ends_with(".jar.disabled") { return Err("This mod is not a disabled .jar file.".into()); }
        let destination = mods_dir.join(filename.trim_end_matches(".disabled"));
        if destination.exists() { return Err("An enabled file with that name already exists.".into()); }
        fs::rename(source, destination).map_err(|e| format!("Could not enable mod: {e}"))?;
    } else {
        if !filename.ends_with(".jar") { return Err("Only .jar mods can be disabled.".into()); }
        let destination = mods_dir.join(format!("{filename}.disabled"));
        if destination.exists() { return Err("A disabled copy with that name already exists.".into()); }
        fs::rename(source, destination).map_err(|e| format!("Could not disable mod: {e}"))?;
    }
    append_log("INFO", &format!("Toggled mod {filename} in instance {instance_id}; enabled={enabled}"));
    Ok(())
}
#[tauri::command]
fn open_mods_folder(instance_id: String) -> Result<(), String> {
    let instance_dir = safe_instance_dir(&instance_id)?; let mods_dir = mods_dir_for(&instance_dir);
    fs::create_dir_all(&mods_dir).map_err(|e| format!("Could not create mods folder: {e}"))?;
    Command::new("xdg-open").arg(&mods_dir).spawn().map(|_| ()).map_err(|e| format!("Could not open mods folder: {e}"))
}
#[tauri::command]
fn get_nova_logs() -> Result<String, String> {
    let path = app_log_path()?;
    match fs::read_to_string(path) { Ok(text) => { let lines: Vec<&str> = text.lines().collect(); Ok(lines.iter().rev().take(800).rev().copied().collect::<Vec<_>>().join("\n")) }, Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("No NOVA log entries yet. Application actions will appear here.".into()), Err(e) => Err(format!("Could not read NOVA logs: {e}")) }
}
#[tauri::command]
fn get_instance_log(instance_id: String) -> Result<String, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let candidates = [instance.join("minecraft/logs/latest.log"), instance.join(".minecraft/logs/latest.log"), instance.join("logs/latest.log")];
    let Some(path) = candidates.iter().find(|p| p.is_file()) else { return Ok("No latest.log exists for this profile yet. Start Minecraft once and check again.".into()); };
    let text = fs::read_to_string(path).map_err(|e| format!("Could not read Minecraft log: {e}"))?;
    let lines: Vec<&str> = text.lines().collect();
    Ok(lines.iter().rev().take(2500).rev().copied().collect::<Vec<_>>().join("\n"))
}
#[tauri::command]
fn write_nova_log(level: String, message: String) -> Result<(), String> {
    let safe_level = match level.to_uppercase().as_str() { "ERROR"=>"ERROR", "WARN"=>"WARN", "DEBUG"=>"DEBUG", _=>"INFO" };
    if message.len() > 4000 { return Err("Log message is too long.".into()); }
    append_log(safe_level, &message); Ok(())
}


// NOVA_1_0_CORE_FEATURES
#[derive(Debug, Clone, Serialize)]
struct NovaBackupInfo {
    id: String,
    profile_name: String,
    created_at: String,
    size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct NovaSystemInfo {
    operating_system: String,
    kernel: String,
    processor: String,
    memory_total: String,
    graphics: String,
    storage: String,
}

fn nova_backup_root(instance_id: &str) -> Result<PathBuf, String> {
    // instance_id is validated by safe_instance_dir before this helper is called.
    if instance_id.is_empty() || instance_id.contains('/') || instance_id.contains('\\') || instance_id == "." || instance_id == ".." {
        return Err("Invalid profile ID for backup.".into());
    }
    Ok(home_dir()?.join(".local/state/nova/backups/profiles").join(instance_id))
}

fn nova_copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    if !source.is_dir() {
        return Err(format!("Backup source is not a directory: {}", source.display()));
    }
    fs::create_dir_all(destination).map_err(|e| format!("Could not create {}: {e}", destination.display()))?;
    for entry in fs::read_dir(source).map_err(|e| format!("Could not read {}: {e}", source.display()))? {
        let entry = entry.map_err(|e| format!("Could not read backup entry: {e}"))?;
        let file_type = entry.file_type().map_err(|e| format!("Could not inspect backup entry: {e}"))?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        // Never follow symlinks while making or restoring a backup.
        if file_type.is_symlink() {
            continue;
        } else if file_type.is_dir() {
            nova_copy_directory(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to).map_err(|e| format!("Could not copy {}: {e}", from.display()))?;
        }
    }
    Ok(())
}

fn nova_directory_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else { return 0; };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue; };
        if kind.is_symlink() { continue; }
        if kind.is_dir() {
            total = total.saturating_add(nova_directory_size(&entry.path()));
        } else if kind.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

fn nova_timestamp_id() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().to_string()
}

#[tauri::command]
fn duplicate_prism_instance(instance_id: String) -> Result<String, String> {
    let source = safe_instance_dir(&instance_id)?;
    let original_name = read_instance_name(&source, &instance_id);
    let short_name: String = original_name.chars().take(40).collect();
    let new_name = format!("{short_name} Copy");
    let new_id = next_profile_id(&new_name)?;
    let destination = prism_data_dir()?.join("instances").join(&new_id);
    if let Err(error) = nova_copy_directory(&source, &destination) {
        let _ = fs::remove_dir_all(&destination);
        return Err(error);
    }
    let result = (|| -> Result<(), String> {
        let config = destination.join("instance.cfg");
        let contents = fs::read_to_string(&config).map_err(|e| format!("Could not read duplicated profile config: {e}"))?;
        let updated = set_ini_general_value(&contents, "name", &new_name);
        fs::write(&config, updated).map_err(|e| format!("Could not rename duplicated profile: {e}"))?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&destination);
        return Err(error);
    }
    append_log("INFO", &format!("Duplicated Prism profile {instance_id} as {new_id}"));
    Ok(format!("Created '{new_name}' as a separate Prism profile."))
}

#[tauri::command]
fn backup_prism_instance(instance_id: String) -> Result<NovaBackupInfo, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let profile_name = read_instance_name(&instance, &instance_id);
    let root = nova_backup_root(&instance_id)?;
    fs::create_dir_all(&root).map_err(|e| format!("Could not create profile backup folder: {e}"))?;
    let backup_id = nova_timestamp_id();
    let destination = root.join(&backup_id);
    if let Err(error) = nova_copy_directory(&instance, &destination) {
        let _ = fs::remove_dir_all(&destination);
        return Err(error);
    }
    let size_bytes = nova_directory_size(&destination);
    append_log("INFO", &format!("Created profile backup for {instance_id}: {backup_id} ({size_bytes} bytes)"));
    Ok(NovaBackupInfo { id: backup_id.clone(), profile_name, created_at: backup_id, size_bytes })
}

#[tauri::command]
fn get_prism_backups(instance_id: String) -> Result<Vec<NovaBackupInfo>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let _ = instance;
    let root = nova_backup_root(&instance_id)?;
    if !root.is_dir() { return Ok(Vec::new()); }
    let mut backups = Vec::new();
    for entry in fs::read_dir(&root).map_err(|e| format!("Could not read profile backups: {e}"))? {
        let entry = entry.map_err(|e| format!("Could not read backup entry: {e}"))?;
        let path = entry.path();
        if !path.is_dir() { continue; }
        let Some(id) = path.file_name().and_then(|v| v.to_str()).map(str::to_string) else { continue; };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) { continue; }
        let profile_name = read_instance_name(&path, &instance_id);
        let size_bytes = nova_directory_size(&path);
        backups.push(NovaBackupInfo { id: id.clone(), profile_name, created_at: id, size_bytes });
    }
    backups.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(backups)
}

#[tauri::command]
fn restore_prism_backup(instance_id: String, backup_id: String) -> Result<String, String> {
    let instance = safe_instance_dir(&instance_id)?;
    if backup_id.is_empty() || backup_id.len() > 32 || !backup_id.chars().all(|c| c.is_ascii_digit()) {
        return Err("Invalid backup ID.".into());
    }
    let backup = nova_backup_root(&instance_id)?.join(&backup_id);
    if !backup.is_dir() || !backup.join("instance.cfg").is_file() {
        return Err("The selected backup was not found or is incomplete.".into());
    }
    let instances_dir = prism_data_dir()?.join("instances");
    let staging = instances_dir.join(format!(".nova-restore-{}", nova_timestamp_id()));
    let rollback = instances_dir.join(format!(".nova-rollback-{}", nova_timestamp_id()));
    if let Err(error) = nova_copy_directory(&backup, &staging) {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = fs::rename(&instance, &rollback) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("Could not stage the current profile safely: {error}"));
    }
    if let Err(error) = fs::rename(&staging, &instance) {
        let _ = fs::rename(&rollback, &instance);
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("Could not restore the backup; the current profile was put back: {error}"));
    }
    if let Err(error) = fs::remove_dir_all(&rollback) {
        append_log("WARN", &format!("Restored {instance_id}, but could not remove rollback folder {}: {error}", rollback.display()));
    }
    append_log("INFO", &format!("Restored profile {instance_id} from backup {backup_id}"));
    Ok(format!("Restored profile '{instance_id}' from the selected backup."))
}

fn nova_command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() { return None; }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

#[tauri::command]
fn get_nova_system_info() -> Result<NovaSystemInfo, String> {
    let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let operating_system = os_release.lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    let kernel = nova_command_output("uname", &["-r"]).unwrap_or_else(|| "Unknown".into());
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let processor = cpuinfo.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() == "model name" || key.trim() == "Hardware" { Some(value.trim().to_string()) } else { None }
    }).unwrap_or_else(|| "Not detected".into());
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let memory_total = meminfo.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() == "MemTotal" {
            let kib = value.split_whitespace().next()?.parse::<u64>().ok()?;
            Some(format!("{:.1} GiB", kib as f64 / 1024.0 / 1024.0))
        } else { None }
    }).unwrap_or_else(|| "Not detected".into());
    let graphics = nova_command_output("nvidia-smi", &["--query-gpu=name,memory.total", "--format=csv,noheader"])
        .or_else(|| nova_command_output("sh", &["-c", "lspci | grep -Ei 'VGA|3D|Display' | head -n 2"]))
        .unwrap_or_else(|| "GPU details unavailable".into());
    let storage = nova_command_output("df", &["-h", "--output=source,size,avail,pcent", "/"])
        .unwrap_or_else(|| "Storage details unavailable".into());
    Ok(NovaSystemInfo { operating_system, kernel, processor, memory_total, graphics, storage })
}

fn install_nova_optimization_pack(instance_id: &str, preset: &str) -> Result<String, String> {
    if preset != "balanced" { return Err("Unknown NOVA optimization preset.".into()); }
    let (game_version, loader) = instance_game_details(instance_id)?;
    if loader == "vanilla" { return Err("The optimization preset requires a mod loader. Select Fabric, Forge, NeoForge or Quilt.".into()); }
    let instance = safe_instance_dir(instance_id)?;
    let staging_root = instance.join(format!(".nova-optimization-stage-{}", nova_timestamp_id()));
    let staging_mods = staging_root.join("mods");
    fs::create_dir_all(&staging_mods).map_err(|e| format!("Could not prepare optimization staging folder: {e}"))?;
    let slugs: &[&str] = match loader.as_str() {
        "fabric" | "quilt" => &["sodium", "lithium", "ferrite-core", "immediatelyfast", "modernfix"],
        "forge" | "neoforge" => &["embeddium", "ferrite-core", "immediatelyfast", "modernfix"],
        _ => { let _ = fs::remove_dir_all(&staging_root); return Err("This mod loader is not supported by the optimization preset.".into()); }
    };
    let mut context = ModrinthInstallContext {
        mods_dir: staging_mods.clone(),
        instance_id: instance_id.to_string(),
        game_version: game_version.clone(),
        loader: loader.clone(),
        seen_projects: HashSet::new(),
        seen_versions: HashSet::new(),
        installed: Vec::new(),
        tracked: Vec::new(),
    };
    let mut resolved = 0usize;
    let stage_result = (|| -> Result<(), String> {
        for slug in slugs {
            let text = match modrinth_get(&format!("/project/{slug}"), &[]) {
                Ok(text) => text,
                Err(_) => continue, // Presets are optional; one unavailable project must not block the rest.
            };
            let project: Value = match serde_json::from_str(&text) { Ok(value) => value, Err(_) => continue };
            let Some(project_id) = project["id"].as_str() else { continue; };
            if !valid_modrinth_id(project_id) { continue; }
            let version = match compatible_project_version(project_id, &game_version, &loader) {
                Ok(version) => version,
                Err(_) => continue, // Modrinth compatibility metadata decides what is safe for this profile.
            };
            install_modrinth_version(version, &mut context, 0)?;
            resolved += 1;
        }
        if resolved == 0 || context.installed.is_empty() {
            return Err(format!("No compatible optimization mods were found for Minecraft {game_version} with {loader}. The profile was left unchanged."));
        }
        Ok(())
    })();
    if let Err(error) = stage_result {
        let _ = fs::remove_dir_all(&staging_root);
        return Err(error);
    }

    let destination = mods_dir_for(&instance);
    fs::create_dir_all(&destination).map_err(|e| format!("Could not access profile mods folder: {e}"))?;
    let mut moved: Vec<PathBuf> = Vec::new();
    let commit_result = (|| -> Result<usize, String> {
        let entries = fs::read_dir(&staging_mods).map_err(|e| format!("Could not read staged optimization mods: {e}"))?;
        let mut count = 0usize;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Could not read staged mod: {e}"))?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() { continue; }
            let target = destination.join(entry.file_name());
            if target.exists() {
                // Never overwrite a mod already installed by the user.
                continue;
            }
            fs::rename(entry.path(), &target).map_err(|e| format!("Could not add optimization mod {}: {e}", target.display()))?;
            moved.push(target);
            count += 1;
        }
        if count == 0 { return Err("All compatible optimization mods are already installed. No files were changed.".into()); }
        Ok(count)
    })();
    let _ = fs::remove_dir_all(&staging_root);
    match commit_result {
        Ok(count) => {
            if let Err(error) = nova_merge_tracked_mods(&context.tracked) {
                for path in moved { let _ = fs::remove_file(path); }
                return Err(format!("Optimization mods were installed, but NOVA could not save update tracking: {error}"));
            }
            append_log("INFO", &format!("Installed NOVA balanced optimization preset in {instance_id}: {count} files"));
            Ok(format!("Installed {count} compatible optimization mod file(s) for {game_version} ({loader})."))
        }
        Err(error) => {
            for path in moved { let _ = fs::remove_file(path); }
            Err(format!("Optimization preset was rolled back: {error}"))
        }
    }
}

#[tauri::command]
fn create_prism_profile_with_optimization(
    name: String,
    minecraft_version: String,
    loader: String,
    loader_version: String,
    optimization_preset: Option<String>,
) -> Result<String, String> {
    let preset = optimization_preset.unwrap_or_default();
    if !preset.is_empty() && preset != "balanced" { return Err("Unknown optimization preset.".into()); }
    if !preset.is_empty() && loader.eq_ignore_ascii_case("vanilla") {
        return Err("Choose Fabric, Forge, NeoForge or Quilt to use the optimization preset.".into());
    }
    let profile_id = next_profile_id(&name)?;
    let created = create_prism_profile(name, minecraft_version, loader, loader_version)?;
    if preset.is_empty() { return Ok(created); }
    match install_nova_optimization_pack(&profile_id, &preset) {
        Ok(summary) => Ok(format!("{created} {summary}")),
        Err(error) => {
            if let Ok(instance) = safe_instance_dir(&profile_id) { let _ = fs::remove_dir_all(instance); }
            Err(format!("Profile creation was rolled back because optimization setup failed: {error}"))
        }
    }
}


// NOVA_1_0_DOWNLOAD_UPDATE_MANAGER
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NovaTrackedMod {
    instance_id: String,
    project_id: String,
    version_id: String,
    version_number: String,
    game_version: String,
    loader: String,
    filename: String,
}

#[derive(Debug, Clone, Serialize)]
struct NovaModrinthUpdate {
    project_id: String,
    title: String,
    current_version: String,
    latest_version: String,
    filename: String,
}

fn nova_tracked_mods_path() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".local/state/nova/modrinth/installed-mods.json"))
}

fn nova_load_tracked_mods() -> Result<Vec<NovaTrackedMod>, String> {
    let path = nova_tracked_mods_path()?;
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Could not parse NOVA's Modrinth install registry: {e}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("Could not read NOVA's Modrinth install registry: {error}")),
    }
}

fn nova_save_tracked_mods(records: &[NovaTrackedMod]) -> Result<(), String> {
    let path = nova_tracked_mods_path()?;
    let parent = path.parent().ok_or_else(|| "Could not determine Modrinth registry folder.".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Could not create Modrinth registry folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(records).map_err(|e| format!("Could not serialize Modrinth registry: {e}"))?;
    let temporary = parent.join(format!("installed-mods.{}.tmp", nova_timestamp_id()));
    fs::write(&temporary, bytes).map_err(|e| format!("Could not write Modrinth registry: {e}"))?;
    fs::rename(&temporary, &path).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("Could not finalize Modrinth registry: {e}")
    })?;
    Ok(())
}

fn nova_merge_tracked_mods(new_records: &[NovaTrackedMod]) -> Result<(), String> {
    if new_records.is_empty() { return Ok(()); }
    let mut records = nova_load_tracked_mods()?;
    for new_record in new_records {
        records.retain(|record| !(record.instance_id == new_record.instance_id && record.project_id == new_record.project_id));
        records.push(new_record.clone());
    }
    nova_save_tracked_mods(&records)
}

fn nova_safe_jar_filename(filename: &str) -> bool {
    !filename.is_empty()
        && filename.len() <= 255
        && filename.to_ascii_lowercase().ends_with(".jar")
        && !filename.chars().any(|c| matches!(c, '/' | '\\' | '\n' | '\r' | '\0'))
        && Path::new(filename).file_name().and_then(|v| v.to_str()) == Some(filename)
}

fn nova_record_version(ctx: &mut ModrinthInstallContext, version: &Value, outcome: &str) {
    let Some(project_id) = version["project_id"].as_str() else { return; };
    let Some(filename) = outcome.strip_prefix("Downloaded ") else { return; };
    if !valid_modrinth_id(project_id) || !nova_safe_jar_filename(filename) { return; }
    let record = NovaTrackedMod {
        instance_id: ctx.instance_id.clone(),
        project_id: project_id.to_string(),
        version_id: version["id"].as_str().unwrap_or_default().to_string(),
        version_number: version["version_number"].as_str().unwrap_or("unknown").to_string(),
        game_version: ctx.game_version.clone(),
        loader: ctx.loader.clone(),
        filename: filename.to_string(),
    };
    if let Some(existing) = ctx.tracked.iter_mut().find(|r| r.project_id == record.project_id) {
        *existing = record;
    } else {
        ctx.tracked.push(record);
    }
}

#[tauri::command]
fn get_modrinth_updates(instance_id: String) -> Result<Vec<NovaModrinthUpdate>, String> {
    let instance = safe_instance_dir(&instance_id)?;
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if loader == "vanilla" { return Ok(Vec::new()); }
    let mods_dir = mods_dir_for(&instance);
    let records = nova_load_tracked_mods()?;
    let mut updates = Vec::new();
    for record in records.into_iter().filter(|r| r.instance_id == instance_id) {
        if record.game_version != game_version || record.loader != loader { continue; }
        if !nova_safe_jar_filename(&record.filename) || !mods_dir.join(&record.filename).is_file() { continue; }
        let latest = compatible_project_version(&record.project_id, &game_version, &loader)?;
        let latest_id = latest["id"].as_str().unwrap_or_default();
        if latest_id.is_empty() || latest_id == record.version_id { continue; }
        let title = modrinth_get(&format!("/project/{}", record.project_id), &[])
            .ok().and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|project| project["title"].as_str().map(str::to_string))
            .unwrap_or_else(|| record.project_id.clone());
        updates.push(NovaModrinthUpdate {
            project_id: record.project_id,
            title,
            current_version: record.version_number,
            latest_version: latest["version_number"].as_str().unwrap_or("unknown").to_string(),
            filename: record.filename,
        });
    }
    updates.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    Ok(updates)
}

#[tauri::command]
fn update_modrinth_project(instance_id: String, project_id: String) -> Result<String, String> {
    if !valid_modrinth_id(&project_id) { return Err("Invalid Modrinth project ID.".into()); }
    let instance = safe_instance_dir(&instance_id)?;
    let (game_version, loader) = instance_game_details(&instance_id)?;
    if loader == "vanilla" { return Err("Mod updates require a mod-loader profile.".into()); }
    let mut registry = nova_load_tracked_mods()?;
    let current = registry.iter().find(|r| r.instance_id == instance_id && r.project_id == project_id)
        .cloned().ok_or_else(|| "This mod was not installed or tracked by NOVA. Reinstall it through the Modrinth catalogue to enable update tracking.".to_string())?;
    if current.game_version != game_version || current.loader != loader {
        return Err("This profile's Minecraft version or loader differs from the tracked installation. Reinstall a compatible version before updating.".into());
    }
    if !nova_safe_jar_filename(&current.filename) {
        return Err("The tracked filename is invalid; the update was blocked.".into());
    }
    let latest = compatible_project_version(&project_id, &game_version, &loader)?;
    let latest_id = latest["id"].as_str().unwrap_or_default();
    if latest_id.is_empty() { return Err("Modrinth did not return a valid version ID.".into()); }
    if latest_id == current.version_id { return Ok(format!("{} is already up to date.", current.filename)); }

    let token = nova_timestamp_id();
    let stage_root = instance.join(format!(".nova-update-stage-{token}"));
    let stage_mods = stage_root.join("mods");
    let rollback_dir = stage_root.join("rollback");
    fs::create_dir_all(&stage_mods).map_err(|e| format!("Could not prepare update staging folder: {e}"))?;
    let mut context = ModrinthInstallContext {
        mods_dir: stage_mods.clone(),
        instance_id: instance_id.clone(),
        game_version: game_version.clone(),
        loader: loader.clone(),
        seen_projects: HashSet::new(),
        seen_versions: HashSet::new(),
        installed: Vec::new(),
        tracked: Vec::new(),
    };
    context.seen_projects.insert(project_id.clone());
    if let Err(error) = install_modrinth_version(latest.clone(), &mut context, 0) {
        let _ = fs::remove_dir_all(&stage_root);
        return Err(format!("Update download failed; the installed mod was left unchanged: {error}"));
    }
    let new_records = context.tracked.clone();
    if !new_records.iter().any(|r| r.project_id == project_id) {
        let _ = fs::remove_dir_all(&stage_root);
        return Err("The downloaded update did not contain trackable Modrinth project metadata. The installed mod was left unchanged.".into());
    }
    let mut new_files = Vec::new();
    for entry in fs::read_dir(&stage_mods).map_err(|e| format!("Could not inspect staged update: {e}"))? {
        let entry = entry.map_err(|e| format!("Could not inspect staged update file: {e}"))?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() { continue; }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue; };
        if !nova_safe_jar_filename(&name) { let _ = fs::remove_dir_all(&stage_root); return Err("The update contained an unsafe JAR filename.".into()); }
        new_files.push(name);
    }
    if new_files.is_empty() { let _ = fs::remove_dir_all(&stage_root); return Err("The update did not produce any JAR files.".into()); }

    let touched_projects: HashSet<String> = new_records.iter().map(|r| r.project_id.clone()).collect();
    let old_records: Vec<NovaTrackedMod> = registry.iter().filter(|r| r.instance_id == instance_id && touched_projects.contains(&r.project_id)).cloned().collect();
    let old_files: HashSet<String> = old_records.iter().map(|r| r.filename.clone()).collect();
    if old_files.iter().any(|filename| !nova_safe_jar_filename(filename)) {
        let _ = fs::remove_dir_all(&stage_root);
        return Err("The local update registry contains an unsafe filename; no files were changed.".into());
    }
    let destination = mods_dir_for(&instance);
    fs::create_dir_all(&destination).map_err(|e| format!("Could not access mods folder: {e}"))?;
    for filename in &new_files {
        if destination.join(filename).exists() && !old_files.contains(filename) {
            let _ = fs::remove_dir_all(&stage_root);
            return Err(format!("Update would overwrite an untracked file named '{filename}'. No files were changed."));
        }
    }

    let mut backed_up = Vec::<String>::new();
    let mut moved_new = Vec::<String>::new();
    let commit = (|| -> Result<(), String> {
        fs::create_dir_all(&rollback_dir).map_err(|e| format!("Could not prepare update rollback: {e}"))?;
        for filename in &old_files {
            let source = destination.join(filename);
            if !source.exists() { continue; }
            let metadata = fs::symlink_metadata(&source).map_err(|e| format!("Could not inspect old mod {filename}: {e}"))?;
            if !metadata.file_type().is_file() { return Err(format!("Tracked mod '{filename}' is not a regular file; update stopped.")); }
            fs::rename(&source, rollback_dir.join(filename)).map_err(|e| format!("Could not stage old mod {filename}: {e}"))?;
            backed_up.push(filename.clone());
        }
        for filename in &new_files {
            let from = stage_mods.join(filename);
            let to = destination.join(filename);
            fs::rename(&from, &to).map_err(|e| format!("Could not install updated mod {filename}: {e}"))?;
            moved_new.push(filename.clone());
        }
        registry.retain(|r| !(r.instance_id == instance_id && touched_projects.contains(&r.project_id)));
        registry.extend(new_records.clone());
        nova_save_tracked_mods(&registry)?;
        Ok(())
    })();
    if let Err(error) = commit {
        for filename in &moved_new { let _ = fs::remove_file(destination.join(filename)); }
        for filename in &backed_up { let _ = fs::rename(rollback_dir.join(filename), destination.join(filename)); }
        let _ = fs::remove_dir_all(&stage_root);
        return Err(format!("Update was rolled back; the previous mod files were restored: {error}"));
    }
    let _ = fs::remove_dir_all(&stage_root);
    let title = modrinth_get(&format!("/project/{project_id}"), &[]).ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|project| project["title"].as_str().map(str::to_string))
        .unwrap_or_else(|| project_id.clone());
    append_log("INFO", &format!("Updated Modrinth mod {project_id} in profile {instance_id}"));
    Ok(format!("Updated {title} to {} ({}) with compatible required dependencies.", latest["version_number"].as_str().unwrap_or("latest"), game_version))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_prism_instances, launch_prism_instance, get_minecraft_versions, get_loader_versions,
            create_prism_profile, search_modrinth_mods, install_modrinth_mod, get_installed_mods, toggle_mod, open_mods_folder,
            get_nova_logs, get_instance_log, write_nova_log,
            search_modrinth_catalog, install_modrinth_catalog_item, get_modrinth_project_details, get_modrinth_project_versions, install_modrinth_project_version, get_instance_worlds, open_worlds_folder, import_world_archive,
            rename_prism_instance, open_prism_instance_folder, get_installed_content, toggle_installed_content, uninstall_installed_content, configure_prism_auto_close, duplicate_prism_instance, backup_prism_instance, get_prism_backups, restore_prism_backup, get_nova_system_info, create_prism_profile_with_optimization, get_modrinth_updates, update_modrinth_project
        ])
        .run(tauri::generate_context!())
        .expect("error while running NOVA");
}
